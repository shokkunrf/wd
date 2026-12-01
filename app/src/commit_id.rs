//! The 40-digit hexadecimal ID of a commit.

use crate::output::quote;

const LEN: usize = 40;

/// 40 hexadecimal digits, in lowercase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitId(String);

impl CommitId {
    pub fn parse(text: &str) -> Result<CommitId, String> {
        if text.len() == LEN && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            Ok(CommitId(text.to_ascii_lowercase()))
        } else {
            Err(format!(
                "{} is not a commit ID; use {LEN} hexadecimal digits",
                quote(text)
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forty_hexadecimal_digits_are_accepted_in_lowercase() {
        let id = CommitId::parse("0123456789ABCDEFabcdef0123456789ABCDEFab").unwrap();
        assert_eq!(id.as_str(), "0123456789abcdefabcdef0123456789abcdefab");
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "abc",
            &"a".repeat(39),
            &"a".repeat(41),
            &format!("{}g", "a".repeat(39)),
            &format!(" {}", "a".repeat(39)),
            "-".repeat(40).as_str(),
            &"é".repeat(20),
        ] {
            assert!(CommitId::parse(text).is_err(), "{text:?}");
        }
    }
}
