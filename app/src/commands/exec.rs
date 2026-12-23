//! `wd exec <name> <instance> -- <command> [<args>…]`: runs a command in an instance, whose standard streams and status are those of the command.

use std::ffi::OsString;
use std::process::ExitCode;

use crate::args;
use crate::args::error::ArgsError;
use crate::containers;
use crate::error::Error;
use crate::exec::{self, Place};
use crate::location::Runs;
use crate::root;
use crate::scan;

pub const RUNS: Runs = Runs::Host;

const COMMAND: &str = "exec";

/// `parser` has consumed the command name. The checks come in the order of those of wd open.
pub fn run(parser: &mut lexopt::Parser) -> Result<ExitCode, Error> {
    let (before, command) = args::command(parser)?;
    if command.is_empty() {
        return Err(Error::Arguments(ArgsError::MissingCommand {
            command: COMMAND,
            takes: "<name> <instance>",
        }));
    }
    let values = args::values(COMMAND, &mut lexopt::Parser::from_args(before))?;
    let (workspace, instance) = args::instance(COMMAND, values)?;
    let command = command
        .into_iter()
        .map(OsString::into_string)
        .collect::<Result<Vec<String>, OsString>>()
        .map_err(|value| {
            Error::Arguments(ArgsError::ArgumentNotUtf8 {
                command: COMMAND,
                value,
            })
        })?;
    let root = root::resolve()?;
    scan::one(&root, &workspace)?;
    containers::running(&root, &workspace)?;
    exec::attach(
        &workspace,
        &Place::of(&root, &workspace),
        &instance,
        &command,
    )
}
