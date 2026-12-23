//! `wd internal gh [<args>…]`: runs the real gh with a token of the token socket in GH_TOKEN, or as it is when the container has no token socket.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::Path;

use crate::error::Error;
use crate::executable;
use crate::fs;
use crate::location::Runs;
use crate::process;
use crate::token;

pub const RUNS: Runs = Runs::Container;

/// The directory of the `gh` shim, which the real gh is looked for without.
const SHIMS: &str = "/usr/local/wd";

/// `parser` has consumed the verb. Everything after it is for gh, options included.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args: Vec<OsString> = parser.raw_args()?.collect();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let candidates = executable::find_all("gh", &path, Path::new(SHIMS));
    if candidates.is_empty() {
        return Err(Error::NoExecutable {
            name: "gh",
            skipped: SHIMS,
        });
    }
    let socket = token::container_socket();
    let has_socket = fs::is_socket(&socket).map_err(|err| Error::Filesystem {
        action: "examine",
        path: socket.clone(),
        reason: err.to_string(),
    })?;
    let token = if has_socket {
        Some(token::issue_in_container(&socket)?)
    } else {
        None
    };
    let env: Vec<(&str, &str)> = token
        .iter()
        .map(|token| ("GH_TOKEN", token.as_str()))
        .collect();
    let mut failure = None;
    for real in candidates {
        let reason = process::replace_with(&real, "gh", &args, &env);
        let denied = reason.kind() == ErrorKind::PermissionDenied;
        failure = Some(Error::ReplaceFailed {
            program: real,
            reason: reason.to_string(),
        });
        // Like execvp, go on to the next entry of PATH when this one is not allowed to run.
        if !denied {
            break;
        }
    }
    Err(failure.unwrap_or(Error::NoExecutable {
        name: "gh",
        skipped: SHIMS,
    }))
}
