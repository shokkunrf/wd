//! `wd open <name> <instance>`: makes an instance in the container of a brought-up workspace and starts its session.

pub mod error;
mod screen;
mod session;

use std::ffi::OsStr;

use self::session::Session;
use crate::args;
use crate::commands::open::error::OpenError;
use crate::containers;
use crate::error::Error;
use crate::exec::{self, Place};
use crate::location::Runs;
use crate::name::Name;
use crate::output::Untrusted;
use crate::root;
use crate::scan;
use crate::workspace::Agent;

pub const RUNS: Runs = Runs::Host;

const COMMAND: &str = "open";

/// `parser` has consumed the command name. The checks come in the order that the spec lists the stops, and nothing is started by wd open.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let values = args::values(COMMAND, parser)?;
    let (workspace, instance) = args::instance(COMMAND, values)?;
    let root = root::resolve()?;
    let found = scan::one(&root, &workspace)?;
    let container = containers::running(&root, &workspace)?;
    if container.agent.is(Agent::None.word()) {
        return Err(Error::Open(OpenError::OpenWithoutAgent {
            workspace: workspace.as_str().into(),
            instance: instance.as_str().into(),
        }));
    }
    let place = Place::of(&root, &workspace);
    logged_in(&workspace, &place)?;
    // The name of the instance is its purpose.
    exec::make(
        &workspace,
        &place,
        found.record().repos(),
        COMMAND,
        &instance,
        &[instance.as_str(), instance.as_str()],
    )?;
    session::start(&Session {
        workspace,
        name: found.record().name().clone(),
        instance,
        place,
    })
}

/// Stops unless `claude auth status` succeeds in the container, naming the command that logs in. An exit that the devcontainer CLI or the shell caused, such as a missing container or a missing `claude`, is told from a login that is missing, since the output shows which it was.
fn logged_in(name: &Name, place: &Place) -> Result<(), Error> {
    let command = [
        OsStr::new("claude"),
        OsStr::new("auth"),
        OsStr::new("status"),
    ];
    let logged = exec::run(name, place, &command, &[])?;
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
