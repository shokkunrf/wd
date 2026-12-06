//! The version that `git --version` prints.

/// The (major, minor) of `git version <major>.<minor>[.…]`, whatever follows the minor number.
pub fn parse(line: &str) -> Option<(u32, u32)> {
    let (major, rest) = line.strip_prefix("git version ")?.split_once('.')?;
    let minor_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((major.parse().ok()?, rest[..minor_len].parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suffix_after_the_version_is_ignored() {
        for line in [
            "git version 2.39.5 (Apple Git-154)",
            "git version 2.39.0.windows.1",
            "git version 2.39.rc1",
        ] {
            assert_eq!(parse(line), Some((2, 39)), "{line}");
        }
        assert_eq!(parse("git version 2.32.0.rc1"), Some((2, 32)));
    }

    #[test]
    fn output_that_is_not_a_git_version_is_not_read() {
        for line in [
            "",
            "git",
            "git version",
            "git version 2",
            "git version 2.",
            "git version two.thirty",
            "git version .32",
            "git version -2.40.0",
            "git version 2.x",
            "version 2.40.0",
            "git version 99999999999.1",
        ] {
            assert_eq!(parse(line), None, "{line}");
        }
    }
}
