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

/// Writes one `wd: error: ` line per line of the message.
pub fn report(err: &Error) {
    write_lines("wd: error: ", &err.to_string());
}

/// Writes one `wd: ` line per line of `text`, for what stops nothing.
pub fn notice(text: &str) {
    write_lines("wd: ", text);
}

fn write_lines(prefix: &str, text: &str) {
    let mut stderr = io::stderr().lock();
    for line in text.lines() {
        // If stderr is not writable either, there is no other way to tell.
        #[allow(clippy::let_underscore_must_use)]
        let _ = writeln!(stderr, "{prefix}{line}");
    }
}

const BLOCK_LINES: usize = 20;
const BLOCK_WIDTH: usize = 200;

/// Lines that the host did not write, each behind `> ` without control characters, within 20 lines of 200 characters.
pub fn quote_block(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines.iter().take(BLOCK_LINES) {
        let shown: String = line
            .chars()
            .filter(|c| !c.is_control())
            .take(BLOCK_WIDTH)
            .collect();
        out.push_str("> ");
        out.push_str(&shown);
        out.push('\n');
    }
    if lines.len() > BLOCK_LINES {
        out.push_str("(the rest is omitted)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(rows.next(), Some("> a[31mb"));
        assert_eq!(rows.next().map(str::len), Some(2 + 200));
        let many: Vec<String> = (0..21).map(|n| n.to_string()).collect();
        let block = quote_block(&many);
        assert_eq!(block.lines().count(), 21);
        assert!(block.ends_with("> 19\n(the rest is omitted)\n"));
        assert_eq!(quote_block(&many[..20]).lines().count(), 20);
    }
}
