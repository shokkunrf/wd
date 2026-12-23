//! `wd internal exec <instance> -- <command> [<args>…]`: becomes the command in the directory of the instance. The host runs it with the options of `exec`, which tie the command to wd on the host.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::args::error::ArgsError;
use crate::args::{self, utf8};
use crate::commands::internal::exec::error::InternalExecError;
use crate::error::Error;
use crate::exec;
use crate::instance;
use crate::instance::error::InstanceError;
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output;
use crate::process;

pub mod error;
mod session;
mod watch;

pub const RUNS: Runs = Runs::Container;

const RETRY: &str = "wd exec";
const WHAT: &str = "<instance>";

struct Args {
    /// The name of the socket of the watch that the command is tied to.
    watched: Option<String>,
    name: Name,
    command: Vec<OsString>,
}

/// `parser` has consumed the verb. It returns only when the command does not run, and at the end of a watch.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let (before, command) = args::command(parser)?;
    if before == [exec::WATCH] {
        return watch::run();
    }
    let args = parse(before, command)?;
    let Some((program, rest)) = args.command.split_first() else {
        return Err(Error::Arguments(ArgsError::MissingCommand {
            command: "internal exec",
            takes: "<instance>",
        }));
    };
    let program = PathBuf::from(program);
    let root = location::container_root(&location::workspace()?);
    check(&root, &args.name)?;
    if let Some(socket) = &args.watched {
        watch::join(socket)?;
    }
    let dir = instance::dir(&root, &args.name);
    let reason = process::replace_in(&dir, &program, rest);
    Err(Error::ReplaceFailed {
        program,
        reason: reason.to_string(),
    })
}

fn parse(before: Vec<OsString>, command: Vec<OsString>) -> Result<Args, Error> {
    use lexopt::prelude::*;

    let mut parser = lexopt::Parser::from_args(before);
    let mut watched = None;
    let mut name = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Long(exec::WATCHED) if watched.is_none() => {
                watched = Some(utf8(
                    parser.value()?,
                    "the socket given to wd internal exec",
                )?);
            }
            Value(value) if name.is_none() => {
                name = Some(value);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    let name = name.ok_or(Error::Arguments(ArgsError::MissingInternalArgument {
        verb: "exec",
        what: WHAT,
        takes: "<instance> -- <command>",
    }))?;
    let given = |arg: OsString| match watched {
        None => Ok(arg),
        Some(_) => exec::given(&arg).ok_or(Error::VerbExec(InternalExecError::BadCommandArgument)),
    };
    let name = utf8(given(name)?, "the argument of wd internal exec")?;
    let command = command.into_iter().map(given).collect::<Result<_, _>>()?;
    Ok(Args {
        watched,
        name: Name::parse(&output::clip(&name, output::CLIP)).map_err(|reason| {
            Error::Arguments(ArgsError::BadInternalArgument {
                verb: "exec",
                what: WHAT,
                reason,
            })
        })?,
        command,
    })
}

/// Stops unless the instance has every worktree. Only what stops is read again under the lock, so that a run that makes another instance does not delay the command, and one that makes this instance is waited for.
fn check(root: &Path, name: &Name) -> Result<(), Error> {
    if is_complete(root, name).is_ok() {
        return Ok(());
    }
    let _lock = Lock::take(root)?;
    is_complete(root, name)
}

fn is_complete(root: &Path, name: &Name) -> Result<(), Error> {
    let declared = instance::applied(root, RETRY)?;
    let instance = name.as_str().to_owned();
    if !instance::is_present(root, name)? {
        return Err(Error::Instance(InstanceError::InstanceAbsent { instance }));
    }
    let repos = instance::lacking(root, &declared, name, RETRY)?;
    if repos.is_empty() {
        return Ok(());
    }
    Err(Error::Instance(InstanceError::InstanceIncomplete {
        instance,
        repos,
        retry: Some(RETRY),
    }))
}
