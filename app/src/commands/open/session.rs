//! The tmux session of an instance, which the host starts in the container with one `devcontainer exec` per step and drives through the screen of Claude Code.

use std::ffi::OsStr;
use std::time::Duration;

use super::screen::{Screen, Trust};
use crate::commands::open::error::OpenError;
use crate::commands::open::error::TmuxNext;
use crate::error::Error;
use crate::exec::{self, Place};
use crate::instance;
use crate::name::Name;
use crate::output::{self, TAIL_CUT, Untrusted};
use crate::process::Logged;

const POLLS: usize = 30;
const POLL_MS: u64 = 1000;
/// The most looks at the screen after the session said that it is connected, to see the URL that may be drawn later.
const URL_POLLS: usize = 5;
/// The size of the screen of the session, wide enough that the path of the instance and the URL are not broken over lines and tall enough for the dialogs.
const COLUMNS: &str = "250";
const ROWS: &str = "50";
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
        instance::session(&self.instance)
    }

    /// The session target that matches only the session of this exact name, not another one that starts with it.
    fn target(&self) -> String {
        format!("={}", self.tmux_name())
    }

    /// The pane target that matches the session by its whole name.
    fn pane(&self) -> String {
        format!("{}:", self.target())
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
            .command_line(&["tmux", "attach", "-t", &self.target()])
    }

    fn tmux(&self, args: &[&str]) -> Result<Logged, Error> {
        let mut command = vec![OsStr::new("tmux")];
        command.extend(args.iter().map(OsStr::new));
        exec::run(&self.workspace, &self.place, &command, &[])
    }

    /// The stop for a tmux command that failed. Only a session that new-session has not made is surely not there.
    fn failed(&self, what: &'static str, logged: Logged) -> Error {
        let running = (what != "new-session").then(|| {
            let kill = self
                .place
                .command_line(&["tmux", "kill-session", "-t", &self.target()]);
            (self.attach_line(), kill)
        });
        Error::Open(OpenError::TmuxFailed {
            what,
            session: self.tmux_name(),
            status: logged.status.to_string(),
            stderr: logged.stderr.into_iter().map(Untrusted::new).collect(),
            stderr_cut: logged.stderr_cut,
            next: Box::new(TmuxNext {
                workspace: self.workspace.as_str().to_owned(),
                instance: self.instance.as_str().to_owned(),
                running,
            }),
        })
    }

    fn has_session(&self) -> Result<bool, Error> {
        Ok(self
            .tmux(&["has-session", "-t", &self.target()])?
            .status
            .success())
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
        already_running(session, &attach);
        return Ok(());
    }
    let started = match drive_new(session, &attach, true) {
        // A conversation to continue may not exist, which ends claude at once, so one more start without it has a fresh budget of looks.
        Err(Error::Open(OpenError::ClaudeExited { .. })) => {
            drive_new(session, &attach, false).map_err(exited_again)?
        }
        other => other?,
    };
    let Some(screen) = started else {
        already_running(session, &attach);
        return Ok(());
    };
    let screen = wait_for_url(session, screen)?;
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

fn already_running(session: &Session, attach: &str) {
    output::notice(&format!(
        "the session {} is already running",
        session.tmux_name()
    ));
    output::notice(&format!("to attach from a terminal, run: {attach}"));
}

/// Starts the session, with the last conversation continued or not, and drives it to the connected screen. It is None when another run started the session meanwhile.
fn drive_new(session: &Session, attach: &str, resume: bool) -> Result<Option<Screen>, Error> {
    let tmux_name = session.tmux_name();
    let directory = session.directory();
    let label = format!("{}/{}", session.name.as_str(), session.instance.as_str());
    let mut args = vec![
        "new-session",
        "-d",
        "-x",
        COLUMNS,
        "-y",
        ROWS,
        "-s",
        &tmux_name,
        "-c",
        &directory,
        "claude",
    ];
    if resume {
        args.push("--continue");
    }
    args.extend(["--remote-control", "--name", &label]);
    let logged = session.tmux(&args)?;
    if !logged.status.success() {
        if session.has_session()? {
            return Ok(None);
        }
        return Err(session.failed("new-session", logged));
    }
    drive(session, attach).map(Some)
}

/// The stop for the session that is gone again after the start without `--continue`.
fn exited_again(err: Error) -> Error {
    match err {
        Error::Open(OpenError::ClaudeExited {
            session, tail, cut, ..
        }) => Error::Open(OpenError::ClaudeExited {
            session,
            tail,
            cut,
            without_continue: true,
        }),
        other => other,
    }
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
        last = look(session, &last)?;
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
    Err(Error::Open(OpenError::FirstRunStuck {
        session: session.tmux_name(),
        tail,
        cut,
        attach: attach.to_owned(),
    }))
}

/// The screen now, or the stop when the session is gone, which names the last screen that was seen.
fn look(session: &Session, last: &Screen) -> Result<Screen, Error> {
    match session.capture() {
        Ok(screen) => Ok(screen),
        Err(err) => {
            if session.has_session()? {
                return Err(err);
            }
            let (tail, cut) = last.tail();
            Err(Error::Open(OpenError::ClaudeExited {
                session: session.tmux_name(),
                tail,
                cut,
                without_continue: false,
            }))
        }
    }
}

/// Looks a few more times for the URL when the session says it is connected without one on the screen yet.
fn wait_for_url(session: &Session, mut screen: Screen) -> Result<Screen, Error> {
    for _ in 0..URL_POLLS {
        if screen.url().is_some() {
            break;
        }
        std::thread::sleep(poll_interval());
        screen = look(session, &screen)?;
    }
    Ok(screen)
}

fn not_approved(session: &Session, attach: &str) -> Error {
    Error::Open(OpenError::TrustNotApproved {
        session: session.tmux_name(),
        attach: attach.to_owned(),
    })
}

fn shown(lines: &[Untrusted], cut: bool) -> String {
    let lines: Vec<String> = lines.iter().map(Untrusted::sanitized).collect();
    let mut text = output::quote_block(&lines);
    if cut {
        text.push_str(TAIL_CUT);
    }
    text.trim_end().to_owned()
}
