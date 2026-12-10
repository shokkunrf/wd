//! `wd internal credential <operation>`: the git credential helper, which answers `get` for github.com over https with a token of the token socket.

use std::io::{self, BufRead};

use crate::error::Error;
use crate::location::Runs;
use crate::output;
use crate::token;

pub const RUNS: Runs = Runs::Container;

const USERNAME: &str = "x-access-token";
/// The most bytes of the request that git writes, which has a few short lines.
const INPUT_LIMIT: u64 = 64 << 10;

/// `parser` has consumed the verb.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    use lexopt::prelude::*;

    let operation = match parser.next()? {
        Some(Value(operation)) => operation,
        Some(arg) => return Err(arg.unexpected().into()),
        None => return Err(Error::NoOperation),
    };
    if let Some(arg) = parser.next()? {
        return Err(arg.unexpected().into());
    }
    // Git asks a helper to ignore the operations that it does not know, which leaves room for new ones.
    if operation != "get" {
        return Ok(());
    }
    let request = Request::read(io::stdin().lock()).map_err(Error::Stdin)?;
    if !request.is_github_over_https() {
        return Ok(());
    }
    let token = token::issue_in_container(&token::container_socket())?;
    output::line(&format!("username={USERNAME}"))?;
    output::line(&format!("password={}", token.as_str()))
}

/// The attributes of the request that decide the answer.
#[derive(Debug, Default, PartialEq, Eq)]
struct Request {
    protocol: Vec<u8>,
    host: Vec<u8>,
}

impl Request {
    /// Reads `<key>=<value>` lines up to a blank line or the end, where a later line of a key replaces an earlier one.
    fn read(input: impl BufRead) -> io::Result<Request> {
        let mut request = Request::default();
        let mut lines = input.take(INPUT_LIMIT).split(b'\n');
        while let Some(line) = lines.next().transpose()? {
            if line.is_empty() {
                break;
            }
            let Some(at) = line.iter().position(|byte| *byte == b'=') else {
                continue;
            };
            match &line[..at] {
                b"protocol" => request.protocol = line[at + 1..].to_vec(),
                b"host" => request.host = line[at + 1..].to_vec(),
                _ => {}
            }
        }
        Ok(request)
    }

    fn is_github_over_https(&self) -> bool {
        self.protocol == b"https" && self.host == b"github.com"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &[u8]) -> Request {
        Request::read(input).unwrap()
    }

    #[test]
    fn only_https_to_github_com_gets_a_token() {
        for (input, expected) in [
            (&b"protocol=https\nhost=github.com\n\n"[..], true),
            (b"host=github.com\nprotocol=https\nusername=x\n\n", true),
            (b"protocol=https\nhost=github.com", true),
            (b"protocol=http\nhost=github.com\n\n", false),
            (b"protocol=https\nhost=gitlab.com\n\n", false),
            (b"protocol=https\nhost=github.com:443\n\n", false),
            (b"protocol=https\nhost=api.github.com\n\n", false),
            (b"protocol=https\nhost=GitHub.com\n\n", false),
            (b"protocol=https\n\n", false),
            (b"host=github.com\n\n", false),
            (b"\n", false),
            (b"", false),
        ] {
            assert_eq!(read(input).is_github_over_https(), expected, "{input:?}");
        }
    }

    #[test]
    fn a_later_line_replaces_an_earlier_one_and_nothing_after_a_blank_line_counts() {
        assert!(
            read(b"protocol=http\nhost=x\nprotocol=https\nhost=github.com\n\n")
                .is_github_over_https()
        );
        assert!(!read(b"protocol=https\n\nhost=github.com\n").is_github_over_https());
        assert!(!read(b"protocol=https\nhost=github.com\nhost=other\n").is_github_over_https());
    }

    #[test]
    fn a_value_keeps_everything_after_the_first_equals_sign() {
        assert_eq!(read(b"host=a=b\n").host, b"a=b");
        assert_eq!(read(b"protocol=\nhost=\n").protocol, b"");
        assert_eq!(read(b"novalue\n=x\n"), Request::default());
    }
}
