//! The entry point: reads the name of the command, checks that it may run here, and hands the rest of the arguments to its module.

mod args;
mod bare;
mod commands;
mod commit_id;
mod config;
mod containers;
mod control;
mod create;
mod docker;
mod error;
mod exec;
mod executable;
mod fs;
mod gh;
mod git_version;
mod instance;
mod instance_files;
mod ledger;
mod location;
mod lock;
mod name;
mod output;
mod process;
mod record;
mod repo_url;
mod root;
mod scan;
mod token;
mod unwritable;
mod workspace;
mod yaml;

use std::ffi::OsString;
use std::io::ErrorKind;
use std::process::ExitCode;

use error::Error;
use location::Runs;

type RunCommand = fn(&mut lexopt::Parser) -> Result<(), Error>;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    match run(std::env::args_os().skip(1).collect()) {
        Ok(code) => code,
        // The reader closed stdout early, as in `wd --version | head -c0`.
        Err(Error::Stdout(err)) if err.kind() == ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(err) => {
            output::report(&err);
            ExitCode::FAILURE
        }
    }
}

/// `args` excludes the program name.
fn run(args: Vec<OsString>) -> Result<ExitCode, Error> {
    use lexopt::prelude::*;

    let mut parser = lexopt::Parser::from_args(args);
    match parser.next()? {
        Some(Long("version")) => {
            if let Some(extra) = parser.raw_args()?.next() {
                return Err(Value(extra).unexpected().into());
            }
            output::line(VERSION)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Value(command)) => {
            let (name, runs, run): (&'static str, Runs, RunCommand) = match command.to_str() {
                Some("delete") => ("delete", commands::delete::RUNS, commands::delete::run),
                Some("down") => ("down", commands::down::RUNS, commands::down::run),
                // The only command whose status is not that of wd.
                Some("exec") => {
                    location::check("exec", commands::exec::RUNS)?;
                    return commands::exec::run(&mut parser);
                }
                Some("init") => ("init", commands::init::RUNS, commands::init::run),
                Some("internal") => {
                    internal(&mut parser)?;
                    return Ok(ExitCode::SUCCESS);
                }
                Some("new") => ("new", commands::new::RUNS, commands::new::run),
                Some("open") => ("open", commands::open::RUNS, commands::open::run),
                Some("up") => ("up", commands::up::RUNS, commands::up::run),
                Some("validate") => (
                    "validate",
                    commands::validate::RUNS,
                    commands::validate::run,
                ),
                _ => return Err(Error::UnknownCommand(command)),
            };
            location::check(name, runs)?;
            run(&mut parser)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(arg) => Err(arg.unexpected().into()),
        None => Err(Error::NoCommand),
    }
}

/// `parser` has consumed `internal`.
fn internal(parser: &mut lexopt::Parser) -> Result<(), Error> {
    use lexopt::prelude::*;

    let verb = match parser.next()? {
        Some(Value(verb)) => verb,
        Some(arg) => return Err(arg.unexpected().into()),
        None => return Err(Error::NoVerb),
    };
    let (name, runs, run): (&'static str, Runs, RunCommand) = match verb.to_str() {
        Some("credential") => (
            "internal credential",
            commands::internal::credential::RUNS,
            commands::internal::credential::run,
        ),
        Some("delete") => (
            "internal delete",
            commands::internal::delete::RUNS,
            commands::internal::delete::run,
        ),
        Some("exec") => (
            "internal exec",
            commands::internal::exec::RUNS,
            commands::internal::exec::run,
        ),
        Some("gh") => (
            "internal gh",
            commands::internal::gh::RUNS,
            commands::internal::gh::run,
        ),
        Some("new") => (
            "internal new",
            commands::internal::new::RUNS,
            commands::internal::new::run,
        ),
        Some("open") => (
            "internal open",
            commands::internal::open::RUNS,
            commands::internal::open::run,
        ),
        Some("pre-push") => (
            "internal pre-push",
            commands::internal::pre_push::RUNS,
            commands::internal::pre_push::run,
        ),
        Some("up") => (
            "internal up",
            commands::internal::up::RUNS,
            commands::internal::up::run,
        ),
        _ => return Err(Error::UnknownVerb(verb)),
    };
    location::check(name, runs)?;
    run(parser)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_of(args: &[&str]) -> String {
        run(args.iter().map(OsString::from).collect())
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn version_rejects_extra_arguments() {
        for extra in ["extra", "--version", "-v", "-vx"] {
            assert_eq!(
                error_of(&["--version", extra]),
                format!("unexpected argument \"{extra}\"")
            );
        }
    }

    #[test]
    fn version_rejects_a_value() {
        assert_eq!(
            error_of(&["--version=1"]),
            "unexpected argument for option '--version': \"1\""
        );
    }
}
