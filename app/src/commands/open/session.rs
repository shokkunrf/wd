//! The tmux session of an instance, which the host starts in the container with one `devcontainer exec` per step and drives through the screen of Claude Code.

use std::ffi::OsStr;
use std::time::Duration;

use super::screen::{Screen, Trust};
use crate::error::Error;
use crate::exec::{self, Place};
use crate::name::Name;
use crate::output::{self, TAIL_CUT, Untrusted};
use crate::process::Logged;

const POLLS: usize = 30;
const POLL_MS: u64 = 1000;
/// The most times that the selection of the trust dialog is moved.
const MOST_DOWNS: usize = 3;

/// How long to wait between two looks at the screen. Only a build with debug assertions, which the tests use, lets WD_TEST_POLL_MS name another time, so that a release build has the one fixed interval.
#[cfg(debug_assertions)]
fn poll_interval() -> Duration {
    let ms = std::env::var("WD_TEST_POLL_MS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(POLL_MS);
    Duration::from_millis(ms)
}

#[cfg(not(debug_assertions))]
fn poll_interval() -> Duration {
    Duration::from_millis(POLL_MS)
}

/// What the session of one instance needs to be started and driven.
pub struct Session {
    /// The name of the workspace that the host calls it by.
    pub workspace: Name,
    /// The `name` of workspace.yaml, which the container has as `/workspaces/<name>`.
    pub name: Name,
    pub instance: Name,
    pub place: Place,
}

impl Session {
    fn tmux_name(&self) -> String {
        format!("wd-{}", self.instance.as_str())
    }

    /// The pane target that matches the session by its whole name.
    fn pane(&self) -> String {
        format!("={}:", self.tmux_name())
    }

    /// The directory of the instance in the container, which Claude Code starts in and names in the trust dialog.
    fn directory(&self) -> String {
        format!(
            "/workspaces/{}/instances/{}",
            self.name.as_str(),
            self.instance.as_str()
        )
    }

    fn attach_line(&self) -> String {
        self.place
            .command_line(&["tmux", "attach", "-t", &self.tmux_name()])
    }

    fn tmux(&self, args: &[&str]) -> Result<Logged, Error> {
        let mut command = vec![OsStr::new("tmux")];
        command.extend(args.iter().map(OsStr::new));
        exec::run(&self.workspace, &self.place, &command)
    }

    fn failed(&self, what: &'static str, logged: Logged) -> Error {
        Error::TmuxFailed {
            what,
            session: self.tmux_name(),
            status: logged.status.to_string(),
            stderr: logged.stderr.into_iter().map(Untrusted::new).collect(),
            stderr_cut: logged.stderr_cut,
        }
    }

    fn has_session(&self) -> Result<bool, Error> {
        let target = format!("={}", self.tmux_name());
        Ok(self.tmux(&["has-session", "-t", &target])?.status.success())
    }

    fn send(&self, key: &str) -> Result<(), Error> {
        let logged = self.tmux(&["send-keys", "-t", &self.pane(), key])?;
        if logged.status.success() {
            return Ok(());
        }
        Err(self.failed("send-keys", logged))
    }

    fn capture(&self) -> Result<Screen, Error> {
        let logged = self.tmux(&["capture-pane", "-p", "-J", "-t", &self.pane()])?;
        if logged.status.success() {
            return Ok(Screen::new(
                String::from_utf8_lossy(&logged.stdout).into_owned(),
            ));
        }
        Err(self.failed("capture-pane", logged))
    }
}

/// Starts the session unless it runs, lets Claude Code pass its first screens, and shows the URL that connects to it and the command line that attaches to it.
pub fn start(session: &Session) -> Result<(), Error> {
    let attach = session.attach_line();
    if session.has_session()? {
        output::notice(&format!(
            "the session {} is already running",
            session.tmux_name()
        ));
        output::notice(&format!("to attach from a terminal, run: {attach}"));
        return Ok(());
    }
    let tmux_name = session.tmux_name();
    let directory = session.directory();
    let label = format!("{}/{}", session.name.as_str(), session.instance.as_str());
    let logged = session.tmux(&[
        "new-session",
        "-d",
        "-s",
        &tmux_name,
        "-c",
        &directory,
        "claude",
        "--remote-control",
        "--name",
        &label,
    ])?;
    if !logged.status.success() {
        return Err(session.failed("new-session", logged));
    }
    let screen = drive(session, &attach)?;
    match screen.url() {
        Some(url) => output::line(&url)?,
        None => {
            let (tail, cut) = screen.tail();
            output::notice(&format!(
                "the session says that remote control is active, but no URL that connects to it is on its screen; the end of the screen:\n{}",
                shown(&tail, cut)
            ));
        }
    }
    output::notice(&format!("to attach from a terminal, run: {attach}"));
    Ok(())
}

/// Looks at the screen once per interval, answers the trust dialog and the first-run screens, and returns the first screen that shows the session connected. It stops when the polls run out, since the session then waits for something that wd does not answer.
fn drive(session: &Session, attach: &str) -> Result<Screen, Error> {
    let directory = session.directory();
    let mut trusted = false;
    let mut downs = 0;
    let mut answered: Vec<usize> = Vec::new();
    let mut last = Screen::new(String::new());
    for _ in 0..POLLS {
        std::thread::sleep(poll_interval());
        last = match session.capture() {
            Ok(screen) => screen,
            Err(err) => {
                if session.has_session()? {
                    return Err(err);
                }
                let (tail, cut) = last.tail();
                return Err(Error::ClaudeExited {
                    session: session.tmux_name(),
                    tail,
                    cut,
                });
            }
        };
        if last.is_connected() {
            return Ok(last);
        }
        // At most one key goes to a screen that was looked at, so that no key lands on the screen that follows.
        if !trusted {
            match last.trust_dialog(&directory) {
                Some(Trust::Trusted) => {
                    session.send("Enter")?;
                    trusted = true;
                    continue;
                }
                Some(Trust::Other) if downs < MOST_DOWNS => {
                    session.send("Down")?;
                    downs += 1;
                    continue;
                }
                Some(Trust::Other) => return Err(not_approved(session, attach)),
                // Enter on a screen that shows the dialog and is not clearly it could answer another one.
                Some(Trust::Unclear) => continue,
                None => {}
            }
        }
        if let Some(screen) = last.first_run(&answered) {
            session.send("Enter")?;
            answered.push(screen);
        }
    }
    if !trusted && last.trust_dialog(&directory).is_some() {
        return Err(not_approved(session, attach));
    }
    let (tail, cut) = last.tail();
    Err(Error::FirstRunStuck {
        session: session.tmux_name(),
        tail,
        cut,
        attach: attach.to_owned(),
    })
}

fn not_approved(session: &Session, attach: &str) -> Error {
    Error::TrustNotApproved {
        session: session.tmux_name(),
        attach: attach.to_owned(),
    }
}

fn shown(lines: &[Untrusted], cut: bool) -> String {
    let lines: Vec<String> = lines.iter().map(Untrusted::sanitized).collect();
    let mut text = output::quote_block(&lines);
    if cut {
        text.push_str(TAIL_CUT);
    }
    text.trim_end().to_owned()
}
