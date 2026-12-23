//! The only place that writes to standard output and standard error, the quoting and cutting of text for them, and the type of the text that came from a container or from docker.

use std::io::{self, Write};

use crate::error::Error;

pub fn line(text: &str) -> Result<(), Error> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{text}")
        .and_then(|()| stdout.flush())
        .map_err(Error::Stdout)
}

/// Escapes `text` so that it fits in one line and shows control characters visibly.
pub fn escape(text: &str) -> String {
    text.escape_debug().to_string()
}

/// Escapes `text` and puts it in double quotes.
pub fn quote(text: &str) -> String {
    format!("\"{}\"", escape(text))
}

/// The most characters of a value from outside that a line of an error of `wd internal` holds, so that the line stays within what the host shows.
pub const CLIP: usize = 60;

/// The first `max` characters of `text`, and `...` when there were more.
pub fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().nth(max).is_some() {
        out.push_str("...");
    }
    out
}

/// The most characters that a line of an error of `wd internal` holds after its `wd: error: ` prefix, which leaves a margin to the 200 that the host shows.
pub const LINE_MAX: usize = 179;

/// The least room that `fit` leaves for the text.
const MIN_ROOM: usize = 20;

/// `head` and `text`, with `text` cut so that the line stays within `LINE_MAX`.
pub fn fit(head: &str, text: &str) -> String {
    let room = LINE_MAX.saturating_sub(head.chars().count()).max(MIN_ROOM);
    if text.chars().count() <= room {
        format!("{head}{text}")
    } else {
        format!("{head}{}", clip(text, room - 3))
    }
}

/// Like `fit`, with what follows the first `; ` of `reason` on a line of its own, since it is the rule or the step that the reason gives.
pub fn fit_lines(head: &str, reason: &str) -> String {
    match reason.split_once("; ") {
        Some((problem, rest)) => format!("{}\n{}", fit(head, problem), fit("", rest)),
        None => fit(head, reason),
    }
}

/// Writes one `wd: error: ` line per line of the message.
pub fn report(err: &Error) {
    write_lines("wd: error: ", &err.to_string());
}

/// What a line that stops nothing starts with.
pub const NOTICE: &str = "wd: ";

/// Writes one `wd: ` line per line of `text`, for what stops nothing.
pub fn notice(text: &str) {
    write_lines(NOTICE, text);
}

fn write_lines(prefix: &str, text: &str) {
    let mut stderr = io::stderr().lock();
    for line in text.lines() {
        // If stderr is not writable either, there is no other way to tell.
        #[allow(clippy::let_underscore_must_use)]
        let _ = writeln!(stderr, "{prefix}{line}");
    }
}

/// A string that came from a container or from docker, whose content wd neither runs nor writes to a file. Its text leaves only to be compared or shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untrusted(String);

impl Untrusted {
    pub fn new(text: String) -> Untrusted {
        Untrusted(text)
    }

    pub fn is(&self, expected: &str) -> bool {
        self.0 == expected
    }

    /// The text as it is, for the check that makes a validated value from it, and for nothing else.
    pub fn to_check(&self) -> &str {
        &self.0
    }

    /// The text without escape sequences, control characters, zero-width characters and the characters that change the direction or break the line, for a line of a quote block.
    pub fn sanitized(&self) -> String {
        sanitize(&self.0)
    }
}

/// Drops CSI escape sequences (`ESC [` or U+009B, parameters, then a final byte), control characters, U+2028, U+2029, the bidirectional controls and the zero-width characters.
fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let csi = c == '\u{9b}' || (c == '\u{1b}' && chars.next_if_eq(&'[').is_some());
        if csi {
            while let Some(next) = chars.peek() {
                match next {
                    '\u{20}'..='\u{3f}' => {
                        chars.next();
                    }
                    '\u{40}'..='\u{7e}' => {
                        chars.next();
                        break;
                    }
                    _ => break,
                }
            }
        } else if !c.is_control()
            && !matches!(
                c,
                '\u{61c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            )
        {
            out.push(c);
        }
    }
    out
}

/// `word` as one word of a POSIX shell, quoted when it starts with `=` since zsh expands that to a command's path.
pub fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && !word.starts_with('=')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// What follows a line of a block that had more characters than are shown.
const LINE_CUT: &str = " (the rest of the line is omitted)";

/// What follows a block of the last lines of an output that had more.
pub const TAIL_CUT: &str = "(the lines before these are omitted)";

const BLOCK_LINES: usize = 20;
const BLOCK_WIDTH: usize = 200;

/// Lines that the host did not write, each behind `> ` without control characters, within 20 lines of 200 characters.
pub fn quote_block(lines: &[String]) -> String {
    let mut out = quote_lines(&lines[..lines.len().min(BLOCK_LINES)]);
    if lines.len() > BLOCK_LINES {
        out.push_str("(the rest is omitted)\n");
    }
    out
}

/// Like `quote_block` without a limit on the number of lines, for what is of no use in part.
pub fn quote_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        let clean = sanitize(line);
        out.push_str("> ");
        out.extend(clean.chars().take(BLOCK_WIDTH));
        if clean.chars().nth(BLOCK_WIDTH).is_some() {
            out.push_str(LINE_CUT);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untrusted_text_is_compared_whole_and_shown_without_control_characters() {
        let text = Untrusted::new("a\x1b[31m\nb".to_owned());
        assert!(text.is("a\x1b[31m\nb"));
        assert!(!text.is("a[31mb"));
        assert_eq!(text.sanitized(), "ab");
    }

    #[test]
    fn escape_sequences_line_breaks_and_direction_controls_are_dropped() {
        for (text, expected) in [
            ("a\x1b[31;1mb\x1b[0m", "ab"),
            ("a\x1b[?25lb\x1b[2Kc", "abc"),
            ("a\u{9b}31mb", "ab"),
            ("a\x1b[31", "a"),
            ("a\x1b[31\nb", "ab"),
            ("a\x1bb", "ab"),
            ("a\u{2028}b\u{2029}c", "abc"),
            ("a\u{202a}b\u{202e}c\u{2066}d\u{2069}e", "abcde"),
            ("日本語\u{202d}", "日本語"),
            ("a\u{200e}b\u{200f}c\u{61c}d", "abcd"),
            ("a\u{200b}b\u{200c}c\u{200d}d\u{2060}e\u{feff}f", "abcdef"),
        ] {
            assert_eq!(
                Untrusted::new(text.to_owned()).sanitized(),
                expected,
                "{text:?}"
            );
            assert_eq!(quote_block(&[text.to_owned()]), format!("> {expected}\n"));
        }
    }

    #[test]
    fn a_value_is_cut_to_its_most_characters_with_a_mark_only_when_it_was_longer() {
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip("abcd", 3), "abc...");
        assert_eq!(clip("\u{e9}\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}...");
    }

    #[test]
    fn escape_keeps_one_line() {
        assert_eq!(escape("a\nb\r\tc\"d\\"), "a\\nb\\r\\tc\\\"d\\\\");
        assert_eq!(escape("日本語"), "日本語");
        assert_eq!(quote("a\nb"), "\"a\\nb\"");
    }

    #[test]
    fn a_block_drops_control_characters_and_cuts_long_lines_and_many_lines() {
        let lines = vec!["a\x1b[31m\nb".to_owned(), "x".repeat(300)];
        let block = quote_block(&lines);
        let mut rows = block.lines();
        assert_eq!(rows.next(), Some("> ab"));
        assert_eq!(
            rows.next(),
            Some(format!("> {}{LINE_CUT}", "x".repeat(200)).as_str())
        );
        assert_eq!(
            quote_block(&["x".repeat(200)]),
            format!("> {}\n", "x".repeat(200))
        );
        let many: Vec<String> = (0..21).map(|n| n.to_string()).collect();
        let block = quote_block(&many);
        assert_eq!(block.lines().count(), 21);
        assert!(block.ends_with("> 19\n(the rest is omitted)\n"));
        assert_eq!(quote_block(&many[..20]).lines().count(), 20);
        assert_eq!(quote_lines(&many).lines().count(), 21);
    }

    #[test]
    fn a_word_is_quoted_for_the_shell_only_when_it_needs_it() {
        assert_eq!(shell_word("/a/b-c_d.json"), "/a/b-c_d.json");
        assert_eq!(shell_word("/my root/x"), "'/my root/x'");
        assert_eq!(shell_word("/it's"), "'/it'\\''s'");
        assert_eq!(shell_word("/a$b"), "'/a$b'");
        assert_eq!(shell_word("=wd-work"), "'=wd-work'");
        assert_eq!(shell_word("a=b"), "a=b");
        assert_eq!(shell_word(""), "''");
    }
}
