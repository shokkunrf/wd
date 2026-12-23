//! Ends the tmux session that wd open started for an instance.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use crate::commands::internal::delete::error::InternalDeleteError;
use crate::error::Error;
use crate::executable;
use crate::fs;
use crate::instance;
use crate::name::Name;
use crate::output::{self, quote};
use crate::process;

/// How long the processes of the session have to end, which tmux does not wait for.
const ENDING: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_millis(20);

/// Ends the session and tells whether there was one.
pub fn end(name: &Name) -> Result<bool, Error> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if executable::find_all("tmux", &path, Path::new("")).is_empty() {
        return Ok(false);
    }
    let session = instance::session(name);
    // `=` keeps tmux from taking a session whose name only starts like this one.
    let target = format!("={session}");
    let not_ended = |reason: String| {
        Error::VerbDelete(InternalDeleteError::SessionNotEnded {
            session: session.clone(),
            reason,
        })
    };
    let tmux = |args: &[&str]| -> Result<Output, Error> {
        process::tmux(args).map_err(|err| not_ended(err.to_string()))
    };
    let is_there =
        || -> Result<bool, Error> { Ok(tmux(&["has-session", "-t", &target])?.status.success()) };
    if !is_there()? {
        return Ok(false);
    }
    let format = "#{pid} #{pane_id} #{pane_pid}";
    let listed = tmux(&["list-panes", "-s", "-t", &target, "-F", format])?;
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    let panes: Vec<(&str, &str)> = listed
        .lines()
        .filter_map(|line| line.rsplit_once(' '))
        .collect();
    let own = own_pane();
    if panes.iter().any(|(pane, _)| Some(*pane) == own.as_deref()) {
        return Err(Error::VerbDelete(InternalDeleteError::InSession {
            session,
        }));
    }
    let killed = tmux(&["kill-session", "-t", &target])?;
    // The session may have ended by itself in between.
    if !killed.status.success() && is_there()? {
        let stderr = String::from_utf8_lossy(&killed.stderr);
        return Err(not_ended(stderr.trim().to_owned()));
    }
    let begin = Instant::now();
    while panes.iter().any(|(_, pid)| is_running(pid)) && begin.elapsed() < ENDING {
        std::thread::sleep(INTERVAL);
    }
    output::notice(&format!("the tmux session {} is ended", quote(&session)));
    Ok(true)
}

/// The process ID of the tmux server in whose pane wd runs, and the pane, which is unique only in its server.
fn own_pane() -> Option<String> {
    let tmux = std::env::var("TMUX").ok()?;
    let server = tmux.rsplit(',').nth(1)?;
    let pane = std::env::var("TMUX_PANE").ok()?;
    Some(format!("{server} {pane}"))
}

fn is_running(pid: &str) -> bool {
    matches!(
        fs::entry_exists(&PathBuf::from("/proc").join(pid)),
        Ok(true)
    )
}
