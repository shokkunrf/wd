//! `wd internal gh [<args>…]`: becomes the real gh with a token of the token socket.

use std::ffi::OsString;
use std::io::ErrorKind;

use crate::error::Error;
use crate::gh::Gh;
use crate::location::Runs;
use crate::process;

pub const RUNS: Runs = Runs::Container;

/// `parser` has consumed the verb. Everything after it is for gh, options included.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args: Vec<OsString> = parser.raw_args()?.collect();
    let gh = Gh::find()?;
    let mut failure = None;
    for real in &gh.programs {
        let reason = process::replace_with(real, "gh", &args, &gh.env());
        let denied = reason.kind() == ErrorKind::PermissionDenied;
        failure = Some(Error::ReplaceFailed {
            program: real.clone(),
            reason: reason.to_string(),
        });
        // Like execvp, go on to the next entry of PATH when this one is not allowed to run.
        if !denied {
            break;
        }
    }
    Err(failure.unwrap_or_else(Gh::missing))
}
