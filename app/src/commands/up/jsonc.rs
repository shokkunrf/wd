//! JSON with comments and trailing commas, read with positions and written back in one fixed layout.

use std::collections::HashMap;

use crate::output::quote;
use crate::yaml::{self, Error, Pos};

/// The limit of nested objects and arrays. The top-level object is level 1.
pub const MAX_DEPTH: usize = 16;

/// The position of a value that no file gave.
pub const NOWHERE: Pos = Pos { line: 0, column: 0 };

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub pos: Pos,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Null,
    Bool(bool),
    /// The number as it was written.
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<Member>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub key: String,
    pub key_pos: Pos,
    pub value: Value,
}

/// The top-level object of a document, with the place of its `{`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub pos: Pos,
    pub members: Vec<Member>,
}

impl Value {
    pub fn string(text: &str) -> Value {
        Value {
            pos: NOWHERE,
            kind: Kind::String(text.to_owned()),
        }
    }

    pub fn array(items: Vec<Value>) -> Value {
        Value {
            pos: NOWHERE,
            kind: Kind::Array(items),
        }
    }

    pub fn object(members: Vec<Member>) -> Value {
        Value {
            pos: NOWHERE,
            kind: Kind::Object(members),
        }
    }

    /// What the value is, as a message names it.
    pub fn describe(&self) -> &'static str {
        match self.kind {
            Kind::Null => "null",
            Kind::Bool(_) => "a boolean",
            Kind::Number(_) => "a number",
            Kind::String(_) => "a string",
            Kind::Array(_) => "an array",
            Kind::Object(_) => "an object",
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            Kind::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[Member]> {
        match &self.kind {
            Kind::Object(members) => Some(members),
            _ => None,
        }
    }
}

impl Member {
    pub fn new(key: &str, value: Value) -> Member {
        Member {
            key: key.to_owned(),
            key_pos: NOWHERE,
            value,
        }
    }
}

/// Reads one JSONC document whose top level is an object. A BOM at the start is dropped.
pub fn parse(bytes: &[u8]) -> Result<Document, Error> {
    let text =
        std::str::from_utf8(bytes).map_err(|err| yaml::utf8_error(bytes, err.valid_up_to()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader {
        chars: text.chars().collect(),
        at: 0,
        pos: Pos { line: 1, column: 1 },
    };
    reader.skip_trivia()?;
    let pos = reader.pos;
    match reader.peek() {
        Some('{') => {}
        Some(_) => {
            let value = reader.value(1)?;
            return Err(Error::new(
                value.pos,
                format!(
                    "the top level must be an object, but it is {}",
                    value.describe()
                ),
            ));
        }
        None => {
            return Err(Error::new(
                pos,
                "the file has no value; the top level must be an object",
            ));
        }
    }
    let members = reader.object(1, pos)?;
    reader.skip_trivia()?;
    if let Some(c) = reader.peek() {
        return Err(Error::new(
            reader.pos,
            format!("unexpected {} after the top-level object", describe_char(c)),
        ));
    }
    Ok(Document { pos, members })
}

fn describe_char(c: char) -> String {
    if c.is_control() {
        format!("control character U+{:04X}", u32::from(c))
    } else {
        format!("character {}", quote(&c.to_string()))
    }
}

struct Reader {
    chars: Vec<char>,
    /// The index in `chars` of the next character.
    at: usize,
    pos: Pos,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        match c {
            '\n' => self.new_line(),
            // A CRLF breaks the line once, at its LF.
            '\r' if self.peek() != Some('\n') => self.new_line(),
            _ => self.pos.column += 1,
        }
        Some(c)
    }

    fn new_line(&mut self) {
        self.pos.line += 1;
        self.pos.column = 1;
    }

    /// Skips whitespace and comments.
    fn skip_trivia(&mut self) -> Result<(), Error> {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\n' | '\r') => {
                    self.bump();
                }
                Some('/') => {
                    let start = self.pos;
                    self.bump();
                    match self.bump() {
                        Some('/') => {
                            while !matches!(self.peek(), None | Some('\n' | '\r')) {
                                self.bump();
                            }
                        }
                        Some('*') => self.block_comment(start)?,
                        _ => {
                            return Err(Error::new(
                                start,
                                "unexpected character \"/\"; a comment starts with \"//\" or \"/*\"",
                            ));
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn block_comment(&mut self, start: Pos) -> Result<(), Error> {
        let mut last = ' ';
        loop {
            match self.bump() {
                Some('/') if last == '*' => return Ok(()),
                Some(c) => last = c,
                None => return Err(Error::new(start, "the comment \"/*\" is never closed")),
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        let pos = self.pos;
        let kind = match self.peek() {
            Some('{') => Kind::Object(self.object(depth, pos)?),
            Some('[') => Kind::Array(self.array(depth, pos)?),
            Some('"') => Kind::String(self.string()?),
            Some('-' | '0'..='9') => Kind::Number(self.number()?),
            Some(c) if c.is_ascii_alphabetic() => self.word()?,
            Some(c) => {
                return Err(Error::new(
                    pos,
                    format!("unexpected {}; a value is expected here", describe_char(c)),
                ));
            }
            None => return Err(Error::new(pos, "the file ends where a value is expected")),
        };
        Ok(Value { pos, kind })
    }

    fn too_deep(depth: usize, pos: Pos) -> Result<(), Error> {
        if depth > MAX_DEPTH {
            Err(Error::new(
                pos,
                format!("objects and arrays are nested more than {MAX_DEPTH} levels"),
            ))
        } else {
            Ok(())
        }
    }

    fn object(&mut self, depth: usize, start: Pos) -> Result<Vec<Member>, Error> {
        Self::too_deep(depth, start)?;
        self.bump();
        let mut members: Vec<Member> = Vec::new();
        let mut places: HashMap<String, Pos> = HashMap::new();
        loop {
            self.skip_trivia()?;
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(members);
                }
                Some('"') => {}
                Some(c) => {
                    return Err(Error::new(
                        self.pos,
                        format!(
                            "unexpected {}; a key in double quotes or \"}}\" is expected here",
                            describe_char(c)
                        ),
                    ));
                }
                None => return Err(Error::new(start, "the object is never closed")),
            }
            let key_pos = self.pos;
            let key = self.string()?;
            if let Some(first) = places.get(&key) {
                return Err(Error::new(
                    key_pos,
                    format!(
                        "the key {} is repeated; its first place is line {}, column {}",
                        quote(&key),
                        first.line,
                        first.column
                    ),
                ));
            }
            places.insert(key.clone(), key_pos);
            self.skip_trivia()?;
            self.expect(':', "\":\" after the key")?;
            self.skip_trivia()?;
            let value = self.value(depth + 1)?;
            members.push(Member {
                key,
                key_pos,
                value,
            });
            self.skip_trivia()?;
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {}
                Some(c) => {
                    return Err(Error::new(
                        self.pos,
                        format!(
                            "unexpected {}; \",\" or \"}}\" is expected here",
                            describe_char(c)
                        ),
                    ));
                }
                None => return Err(Error::new(start, "the object is never closed")),
            }
        }
    }

    fn array(&mut self, depth: usize, start: Pos) -> Result<Vec<Value>, Error> {
        Self::too_deep(depth, start)?;
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_trivia()?;
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(items);
                }
                Some(',') => {
                    return Err(Error::new(
                        self.pos,
                        "unexpected \",\"; a value or \"]\" is expected here",
                    ));
                }
                None => return Err(Error::new(start, "the array is never closed")),
                Some(_) => {}
            }
            items.push(self.value(depth + 1)?);
            self.skip_trivia()?;
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {}
                Some(c) => {
                    return Err(Error::new(
                        self.pos,
                        format!(
                            "unexpected {}; \",\" or \"]\" is expected here",
                            describe_char(c)
                        ),
                    ));
                }
                None => return Err(Error::new(start, "the array is never closed")),
            }
        }
    }

    fn expect(&mut self, want: char, what: &str) -> Result<(), Error> {
        match self.peek() {
            Some(c) if c == want => {
                self.bump();
                Ok(())
            }
            Some(c) => Err(Error::new(
                self.pos,
                format!("unexpected {}; {what} is expected here", describe_char(c)),
            )),
            None => Err(Error::new(
                self.pos,
                format!("the file ends where {what} is expected"),
            )),
        }
    }

    fn string(&mut self) -> Result<String, Error> {
        let start = self.pos;
        self.bump();
        let mut text = String::new();
        loop {
            let at = self.pos;
            match self.bump() {
                None | Some('\n' | '\r') => {
                    return Err(Error::new(start, "the string is never closed"));
                }
                Some('"') => return Ok(text),
                Some('\\') => text.push(self.escape(at)?),
                Some(c) if u32::from(c) < 0x20 => {
                    return Err(Error::new(
                        at,
                        format!(
                            "the control character U+{:04X} must be written as an escape in a string",
                            u32::from(c)
                        ),
                    ));
                }
                Some(c) => text.push(c),
            }
        }
    }

    /// The character after a backslash at `at`.
    fn escape(&mut self, at: Pos) -> Result<char, Error> {
        let c = match self.bump() {
            Some('"') => '"',
            Some('\\') => '\\',
            Some('/') => '/',
            Some('b') => '\u{8}',
            Some('f') => '\u{c}',
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('u') => return self.unicode_escape(at),
            Some(c) => {
                return Err(Error::new(
                    at,
                    format!(
                        "the escape \"\\{}\" is not valid in a string",
                        c.escape_debug()
                    ),
                ));
            }
            None => return Err(Error::new(at, "the string is never closed")),
        };
        Ok(c)
    }

    fn hex4(&mut self, at: Pos) -> Result<u32, Error> {
        let mut value = 0;
        for _ in 0..4 {
            match self.peek().and_then(|c| c.to_digit(16)) {
                Some(digit) => {
                    self.bump();
                    value = value * 16 + digit;
                }
                None => {
                    return Err(Error::new(
                        at,
                        "\"\\u\" must be followed by 4 hexadecimal digits",
                    ));
                }
            }
        }
        Ok(value)
    }

    fn unicode_escape(&mut self, at: Pos) -> Result<char, Error> {
        let first = self.hex4(at)?;
        let unpaired = || {
            Error::new(
                at,
                "a \"\\u\" escape of a surrogate must be paired with the other half",
            )
        };
        let code = match first {
            0xD800..=0xDBFF => {
                if self.peek() != Some('\\') {
                    return Err(unpaired());
                }
                self.bump();
                if self.bump() != Some('u') {
                    return Err(unpaired());
                }
                let second = self.hex4(at)?;
                if !(0xDC00..=0xDFFF).contains(&second) {
                    return Err(unpaired());
                }
                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
            }
            0xDC00..=0xDFFF => return Err(unpaired()),
            code => code,
        };
        char::from_u32(code).ok_or_else(unpaired)
    }

    fn number(&mut self) -> Result<String, Error> {
        let start = self.pos;
        let mut text = String::new();
        let invalid = || Error::new(start, "this is not a valid JSON number");
        if self.peek() == Some('-') {
            text.push('-');
            self.bump();
        }
        match self.peek() {
            Some('0') => {
                text.push('0');
                self.bump();
            }
            Some('1'..='9') => self.digits(&mut text),
            _ => return Err(invalid()),
        }
        if self.peek() == Some('.') {
            text.push('.');
            self.bump();
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return Err(invalid());
            }
            self.digits(&mut text);
        }
        if let Some(e @ ('e' | 'E')) = self.peek() {
            text.push(e);
            self.bump();
            if let Some(sign @ ('+' | '-')) = self.peek() {
                text.push(sign);
                self.bump();
            }
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return Err(invalid());
            }
            self.digits(&mut text);
        }
        if self.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
            return Err(invalid());
        }
        Ok(text)
    }

    fn digits(&mut self, text: &mut String) {
        while let Some(c) = self.peek().filter(char::is_ascii_digit) {
            text.push(c);
            self.bump();
        }
    }

    /// `true`, `false` or `null`.
    fn word(&mut self) -> Result<Kind, Error> {
        let start = self.pos;
        let mut word = String::new();
        while let Some(c) = self
            .peek()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            word.push(c);
            self.bump();
        }
        match word.as_str() {
            "true" => Ok(Kind::Bool(true)),
            "false" => Ok(Kind::Bool(false)),
            "null" => Ok(Kind::Null),
            _ => Err(Error::new(
                start,
                format!(
                    "{} is not a value; use a string in double quotes, a number, an object, an array, true, false or null",
                    quote(&word)
                ),
            )),
        }
    }
}

/// Writes the value with 2-space indent and LF, one member or element per line, and a final LF.
pub fn write(root: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, root, 0);
    out.push('\n');
    out
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(out: &mut String, value: &Value, level: usize) {
    match &value.kind {
        Kind::Null => out.push_str("null"),
        Kind::Bool(true) => out.push_str("true"),
        Kind::Bool(false) => out.push_str("false"),
        Kind::Number(text) => out.push_str(text),
        Kind::String(text) => write_string(out, text),
        Kind::Array(items) if items.is_empty() => out.push_str("[]"),
        Kind::Array(items) => {
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                indent(out, level + 1);
                write_value(out, item, level + 1);
            }
            out.push('\n');
            indent(out, level);
            out.push(']');
        }
        Kind::Object(members) if members.is_empty() => out.push_str("{}"),
        Kind::Object(members) => {
            out.push_str("{\n");
            for (index, member) in members.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                indent(out, level + 1);
                write_string(out, &member.key);
                out.push_str(": ");
                write_value(out, &member.value, level + 1);
            }
            out.push('\n');
            indent(out, level);
            out.push('}');
        }
    }
}

/// Escapes only the double quote, the backslash and the characters below 0x20.
pub fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Value {
        let document = parse(text.as_bytes()).unwrap();
        Value {
            pos: document.pos,
            kind: Kind::Object(document.members),
        }
    }

    fn error(text: &str) -> String {
        parse(text.as_bytes()).unwrap_err().to_string()
    }

    fn keys(value: &Value) -> Vec<&str> {
        value
            .as_object()
            .unwrap()
            .iter()
            .map(|member| member.key.as_str())
            .collect()
    }

    #[test]
    fn comments_trailing_commas_and_a_bom_are_read() {
        let value = read(
            "\u{feff}// head\n{\n  /* block\n  comment */ \"a\": [1, 2,], // tail\n  \"b\": {\"c\": null,},\n}\n// end",
        );
        assert_eq!(keys(&value), ["a", "b"]);
        let a = &value.as_object().unwrap()[0];
        assert_eq!(
            a.value.kind,
            Kind::Array(vec![
                Value {
                    pos: Pos {
                        line: 4,
                        column: 20
                    },
                    kind: Kind::Number("1".into())
                },
                Value {
                    pos: Pos {
                        line: 4,
                        column: 23
                    },
                    kind: Kind::Number("2".into())
                },
            ])
        );
    }

    #[test]
    fn positions_count_lines_and_characters() {
        let value = read("{\r\n  \"日本\": true,\r\n  \"b\": {\"x\": 1}\r\n}");
        let members = value.as_object().unwrap();
        assert_eq!(value.pos, Pos { line: 1, column: 1 });
        assert_eq!(members[0].key_pos, Pos { line: 2, column: 3 });
        assert_eq!(members[0].value.pos, Pos { line: 2, column: 9 });
        assert_eq!(members[1].value.pos, Pos { line: 3, column: 8 });
        let lone_cr = read("{\r\"a\": 1}");
        assert_eq!(
            lone_cr.as_object().unwrap()[0].key_pos,
            Pos { line: 2, column: 1 }
        );
    }

    #[test]
    fn numbers_and_words_keep_their_written_form() {
        let value = read("{\"a\": [-0, 1.50, 1E+3, 0.1e-2, true, false, null]}");
        let Kind::Array(items) = &value.as_object().unwrap()[0].value.kind else {
            panic!("not an array");
        };
        let kinds: Vec<Kind> = items.iter().map(|item| item.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                Kind::Number("-0".into()),
                Kind::Number("1.50".into()),
                Kind::Number("1E+3".into()),
                Kind::Number("0.1e-2".into()),
                Kind::Bool(true),
                Kind::Bool(false),
                Kind::Null,
            ]
        );
    }

    #[test]
    fn escapes_are_decoded() {
        let value = read(r#"{"a": "\" \\ \/ \b\f\n\r\t \u0041 \ud83d\ude00 \u00e9"}"#);
        assert_eq!(
            value.as_object().unwrap()[0].value.as_str(),
            Some("\" \\ / \u{8}\u{c}\n\r\t A \u{1f600} \u{e9}")
        );
    }

    #[test]
    fn a_repeated_key_is_named_with_the_first_place() {
        assert_eq!(
            error("{\n  \"a\": 1,\n  \"b\": 2,\n  \"a\": 3\n}"),
            "line 4, column 3: the key \"a\" is repeated; its first place is line 2, column 3"
        );
        assert_eq!(
            error("{\"a\": 1, \"\\u0061\": 2}"),
            "line 1, column 10: the key \"a\" is repeated; its first place is line 1, column 2"
        );
        assert!(parse(b"{\"a\": {\"x\": 1}, \"b\": {\"x\": 2}}").is_ok());
    }

    #[test]
    fn the_top_level_must_be_one_object() {
        assert_eq!(
            error("[1]"),
            "line 1, column 1: the top level must be an object, but it is an array"
        );
        assert_eq!(
            error("// c\n  \"a\""),
            "line 2, column 3: the top level must be an object, but it is a string"
        );
        assert_eq!(
            error(""),
            "line 1, column 1: the file has no value; the top level must be an object"
        );
        assert_eq!(
            error("{} {}"),
            "line 1, column 4: unexpected character \"{\" after the top-level object"
        );
    }

    #[test]
    fn comment_markers_inside_strings_are_text() {
        let value = read("{\"a\": \"// not a comment\", \"b\": \"/* not */ either\", \"// c\": 1}");
        assert_eq!(keys(&value), ["a", "b", "// c"]);
        let members = value.as_object().unwrap();
        assert_eq!(members[0].value.as_str(), Some("// not a comment"));
        assert_eq!(members[1].value.as_str(), Some("/* not */ either"));
    }

    #[test]
    fn nesting_is_limited_to_16_levels_counting_the_top_level_as_1() {
        let sixteen = format!("{{\"a\": {}{}}}", "[".repeat(15), "]".repeat(15));
        assert!(parse(sixteen.as_bytes()).is_ok());
        let seventeen = format!("{{\"a\": {}{}}}", "[".repeat(16), "]".repeat(16));
        assert_eq!(
            parse(seventeen.as_bytes()).unwrap_err().to_string(),
            "line 1, column 22: objects and arrays are nested more than 16 levels"
        );
        let objects =
            |levels: usize| format!("{}1{}", "{\"a\": ".repeat(levels), "}".repeat(levels));
        assert!(parse(objects(16).as_bytes()).is_ok());
        assert_eq!(
            parse(objects(17).as_bytes()).unwrap_err().to_string(),
            "line 1, column 97: objects and arrays are nested more than 16 levels"
        );
    }

    #[test]
    fn many_keys_are_checked_for_repeats_without_slowing_down() {
        let count = 120_000;
        let members: Vec<String> = (0..count).map(|n| format!("\"k{n}\":0")).collect();
        let text = format!("{{{}}}", members.join(","));
        assert_eq!(parse(text.as_bytes()).unwrap().members.len(), count);
        let repeated = format!("{{{},\"k7\":1}}", members.join(","));
        let message = parse(repeated.as_bytes()).unwrap_err().to_string();
        assert!(
            message.ends_with("the key \"k7\" is repeated; its first place is line 1, column 51"),
            "{message}"
        );
    }

    #[test]
    fn syntax_errors_name_the_place_and_the_reason() {
        for (text, expected) in [
            (
                "{\"a\" 1}",
                "line 1, column 6: unexpected character \"1\"; \":\" after the key is expected here",
            ),
            (
                "{\"a\": }",
                "line 1, column 7: unexpected character \"}\"; a value is expected here",
            ),
            (
                "{\"a\": 1 \"b\": 2}",
                "line 1, column 9: unexpected character \"\\\"\"; \",\" or \"}\" is expected here",
            ),
            (
                "{,}",
                "line 1, column 2: unexpected character \",\"; a key in double quotes or \"}\" is expected here",
            ),
            (
                "{\"a\": [1,,2]}",
                "line 1, column 10: unexpected \",\"; a value or \"]\" is expected here",
            ),
            ("{\"a\": 1", "line 1, column 1: the object is never closed"),
            (
                "{\"a\": \"x",
                "line 1, column 7: the string is never closed",
            ),
            (
                "{\"a\": \"x\ny\"}",
                "line 1, column 7: the string is never closed",
            ),
            (
                "{\"a\": \"\t\"}",
                "line 1, column 8: the control character U+0009 must be written as an escape in a string",
            ),
            (
                "{\"a\": \"\\x\"}",
                "line 1, column 8: the escape \"\\x\" is not valid in a string",
            ),
            (
                "{\"a\": \"\\u12\"}",
                "line 1, column 8: \"\\u\" must be followed by 4 hexadecimal digits",
            ),
            (
                "{\"a\": \"\\ud800\"}",
                "line 1, column 8: a \"\\u\" escape of a surrogate must be paired with the other half",
            ),
            (
                "{\"a\": \"\\udc00\"}",
                "line 1, column 8: a \"\\u\" escape of a surrogate must be paired with the other half",
            ),
            (
                "{\"a\": 01}",
                "line 1, column 7: this is not a valid JSON number",
            ),
            (
                "{\"a\": 1.}",
                "line 1, column 7: this is not a valid JSON number",
            ),
            (
                "{\"a\": -}",
                "line 1, column 7: this is not a valid JSON number",
            ),
            (
                "{\"a\": 1e}",
                "line 1, column 7: this is not a valid JSON number",
            ),
            (
                "{\"a\": 1x}",
                "line 1, column 7: this is not a valid JSON number",
            ),
            (
                "{\"a\": tru}",
                "line 1, column 7: \"tru\" is not a value; use a string in double quotes, a number, an object, an array, true, false or null",
            ),
            (
                "{\"a\": 'x'}",
                "line 1, column 7: unexpected character \"\\'\"; a value is expected here",
            ),
            (
                "{a: 1}",
                "line 1, column 2: unexpected character \"a\"; a key in double quotes or \"}\" is expected here",
            ),
            (
                "{/ }",
                "line 1, column 2: unexpected character \"/\"; a comment starts with \"//\" or \"/*\"",
            ),
            (
                "{ /* x",
                "line 1, column 3: the comment \"/*\" is never closed",
            ),
        ] {
            assert_eq!(error(text), expected, "{text}");
        }
    }

    #[test]
    fn invalid_utf8_is_placed_by_line_and_column() {
        assert_eq!(
            parse(b"{\n  \"a\": \"\xff\"}").unwrap_err().to_string(),
            "line 2, column 9: the file is not valid UTF-8"
        );
    }

    #[test]
    fn a_bom_and_a_lone_cr_count_in_the_place_of_invalid_utf8_as_they_do_elsewhere() {
        assert_eq!(
            parse(b"\xef\xbb\xbf{\"a\": \"\xff\"}")
                .unwrap_err()
                .to_string(),
            "line 1, column 8: the file is not valid UTF-8"
        );
        assert_eq!(
            parse(b"{\r\"a\":\r\n\"\xff\"}").unwrap_err().to_string(),
            "line 3, column 2: the file is not valid UTF-8"
        );
    }

    #[test]
    fn the_layout_is_one_member_per_line_with_canonical_strings() {
        let value = read(
            "{\"a\":[],\"b\":{},\"c\":[1,{\"d\":null}],\"e\":\"\\u0000\\u001f\\u007f\\/\\\"\\\\\\b\\t\\n\\f\\r é\",\"f\":1E2}",
        );
        assert_eq!(
            write(&value),
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": null\n    }\n  ],\n  \"e\": \"\\u0000\\u001f\u{7f}/\\\"\\\\\\b\\t\\n\\f\\r é\",\n  \"f\": 1E2\n}\n"
        );
    }

    #[test]
    fn written_text_reads_back_the_same() {
        let value = read("{\"a\": [true, {\"b\": \"\\u0001\"}], \"c\": -0.5e1}");
        assert_eq!(write(&value), write(&read(&write(&value))));
    }

    #[test]
    fn built_values_are_written_like_read_ones() {
        let value = Value::object(vec![Member::new(
            "dockerComposeFile",
            Value::array(vec![Value::string("compose.yaml")]),
        )]);
        assert_eq!(
            write(&value),
            "{\n  \"dockerComposeFile\": [\n    \"compose.yaml\"\n  ]\n}\n"
        );
    }
}
