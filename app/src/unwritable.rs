//! The characters that a double-quoted scalar of compose.yaml cannot hold.

/// A control character, a line separator, or a code point that the YAML reader of the compose CLI refuses.
pub fn is_unwritable(c: char) -> bool {
    c < ' '
        || c == '\u{7f}'
        || ('\u{80}'..='\u{9f}').contains(&c)
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controls_the_line_separators_and_the_two_non_characters_are_unwritable() {
        for c in ['\0', '\n', '\u{1f}', '\u{7f}', '\u{80}', '\u{9f}'] {
            assert!(is_unwritable(c), "{c:?}");
        }
        for c in ['\u{2028}', '\u{2029}', '\u{fffe}', '\u{ffff}'] {
            assert!(is_unwritable(c), "{c:?}");
        }
        for c in [
            ' ',
            '/',
            '~',
            '\u{a0}',
            '\u{2027}',
            '\u{202a}',
            '\u{fffd}',
            '\u{10000}',
            'あ',
        ] {
            assert!(!is_unwritable(c), "{c:?}");
        }
    }
}
