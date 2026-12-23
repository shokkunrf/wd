//! `wd open <name> <instance>`: makes an instance in the container of a brought-up workspace and starts its session.

pub mod error;
mod screen;
mod session;

use std::ffi::OsStr;

use self::session::Session;
use crate::args::error::ArgsError;
use crate::args::{self, utf8};
use crate::commands::open::error::OpenError;
use crate::containers;
use crate::docker::Container;
use crate::docker::error::DockerError;
use crate::error::Error;
use crate::exec::{self, CONTAINER_WD, Place};
use crate::location::Runs;
use crate::name::Name;
use crate::output::Untrusted;
use crate::root::{self, Root};
use crate::scan;

pub const RUNS: Runs = Runs::Host;

const USAGE: &str = "wd open <name> <instance>";

struct Args {
    workspace: Name,
    instance: Name,
}

/// `parser` has consumed the command name. The checks come in the order that the spec lists the stops, and nothing is started by wd open.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args = parse(parser)?;
    let root = root::resolve()?;
    let name = &args.workspace;
    let found = scan::one(&root, name)?;
    running_container(&root, name)?;
    let place = Place::of(&root, name);
    logged_in(name, &place)?;
    make_instance(&args, &place)?;
    session::start(&Session {
        workspace: args.workspace,
        name: found.record().name().clone(),
        instance: args.instance,
        place,
    })
}

fn parse(parser: &mut lexopt::Parser) -> Result<Args, Error> {
    use lexopt::prelude::*;

    let mut values = Vec::new();
    while let Some(arg) = parser.next()? {
        match arg {
            Value(value) => values.push(utf8(value, "the argument of wd open")?),
            _ => return Err(arg.unexpected().into()),
        }
    }
    let mut values = values.into_iter();
    let first = values
        .next()
        .ok_or(Error::Arguments(ArgsError::MissingName {
            command: "open",
            usage: USAGE,
        }))?;
    let workspace = args::name_only("open", &first)?;
    let rest: Vec<String> = values.collect();
    if let Some(reference) = rest.iter().find(|arg| arg.contains('#')) {
        return Err(Error::Open(OpenError::OpenReference {
            arg: reference.clone(),
        }));
    }
    let instance = match rest.as_slice() {
        [] => return Err(Error::Arguments(ArgsError::OpenNoInstance)),
        [one] => Name::parse(one)
            .map_err(|reason| Error::Arguments(ArgsError::BadInstanceName { reason }))?,
        _ => return Err(Error::Open(OpenError::OpenManyNames { names: rest })),
    };
    Ok(Args {
        workspace,
        instance,
    })
}

/// Stops unless a container of this root runs, since open never starts one. Only the state and the working directory are used, so a label of a record that is broken does not stop it.
fn running_container(root: &Root, name: &Name) -> Result<(), Error> {
    let (own, _other) = containers::split(root, name)?;
    if own.iter().any(Container::is_running) {
        return Ok(());
    }
    Err(Error::Docker(DockerError::NoRunningContainer {
        name: name.as_str().to_owned(),
    }))
}

/// Stops unless `claude auth status` succeeds in the container, naming the command that logs in. An exit that the devcontainer CLI or the shell caused, such as a missing container or a missing `claude`, is told from a login that is missing, since the output shows which it was.
fn logged_in(name: &Name, place: &Place) -> Result<(), Error> {
    let command = [
        OsStr::new("claude"),
        OsStr::new("auth"),
        OsStr::new("status"),
    ];
    let logged = exec::run(name, place, &command)?;
    if logged.status.success() {
        return Ok(());
    }
    let name = name.as_str().to_owned();
    let status = logged.status.to_string();
    let stdout: Vec<Untrusted> = String::from_utf8_lossy(&logged.stdout)
        .lines()
        .map(|line| Untrusted::new(line.to_owned()))
        .collect();
    let stderr: Vec<Untrusted> = logged.stderr.into_iter().map(Untrusted::new).collect();
    let exec_failed = matches!(logged.status.code(), Some(126 | 127))
        || stdout.iter().chain(&stderr).any(|line| {
            let line = line.sanitized();
            line.contains("Dev container not found") || line.contains("\"outcome\":\"error\"")
        });
    if exec_failed {
        return Err(Error::Open(OpenError::ClaudeCheckFailed {
            name,
            status,
            stderr,
            stderr_cut: logged.stderr_cut,
            stdout,
        }));
    }
    Err(Error::Open(OpenError::NotLoggedIn {
        name,
        status: status.into(),
        login: place.command_line(&["claude", "auth", "login"]),
        stderr,
        stderr_cut: logged.stderr_cut,
        stdout,
    }))
}

/// Runs `wd internal open` with the name of the instance as its purpose, which shows what it stops with.
fn make_instance(args: &Args, place: &Place) -> Result<(), Error> {
    let instance = args.instance.as_str();
    let command = [
        OsStr::new(CONTAINER_WD),
        OsStr::new("internal"),
        OsStr::new("open"),
        OsStr::new(instance),
        OsStr::new(instance),
    ];
    let logged = exec::run(&args.workspace, place, &command)?;
    if logged.status.success() {
        return Ok(());
    }
    Err(Error::Open(OpenError::InternalOpen {
        workspace: args.workspace.as_str().to_owned(),
        instance: instance.to_owned(),
        status: logged.status.to_string().into(),
        stderr: logged.stderr.into_iter().map(Untrusted::new).collect(),
        stderr_cut: logged.stderr_cut,
        stdout: String::from_utf8_lossy(&logged.stdout)
            .lines()
            .map(|line| Untrusted::new(line.to_owned()))
            .collect(),
    }))
}
