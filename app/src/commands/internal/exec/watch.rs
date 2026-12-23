//! The watch of a command of `wd exec`: it runs for as long as wd on the host does, and then ends the session of the command.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::session::Session;
use crate::error::Error;
use crate::exec;
use crate::exec::error::ExecError;
use crate::fs;
use crate::output;

/// The longest that either side waits for a line of the other.
const TIMEOUT: Duration = Duration::from_secs(10);
const LINE_LIMIT: u64 = 32;
const STARTED: &str = "started\n";

enum State {
    /// No command has joined.
    Waiting,
    Joined(Session),
    /// wd on the host has ended, so no command may start.
    Closed,
}

/// Writes the name of the socket that the command joins, and ends the session of the command when the standard input closes, which it does however wd on the host ends.
pub fn run() -> Result<(), Error> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let name = exec::socket(std::process::id(), since.as_nanos());
    let listener = fs::listen_abstract(&name).map_err(|err| failed(&err))?;
    output::line(&name)?;
    let state = Arc::new(Mutex::new(State::Waiting));
    let shared = Arc::clone(&state);
    std::thread::spawn(move || accept(&listener, &shared));
    // A failed read means that the connection is gone too.
    if let Err(err) = io::copy(&mut io::stdin().lock(), &mut io::sink()) {
        output::notice(&format!("the connection to the host failed: {err}"));
    }
    let last = std::mem::replace(&mut *locked(&state), State::Closed);
    match last {
        State::Joined(session) => session.end(),
        State::Waiting | State::Closed => Ok(()),
    }
}

/// Joins the session of this process to the watch `name`, after which the watch ends it. Nothing may start when this fails.
pub fn join(name: &str) -> Result<(), Error> {
    let answer = fs::connect_abstract(name)
        .and_then(|mut stream| {
            stream.set_read_timeout(Some(TIMEOUT))?;
            stream.write_all(format!("{}\n", std::process::id()).as_bytes())?;
            line(&stream)
        })
        .map_err(|err| failed(&err))?;
    if answer == STARTED {
        return Ok(());
    }
    Err(Error::DevcontainerExec(ExecError::Watch {
        reason: "its watch has ended or does not take it".to_owned(),
    }))
}

/// Takes the first command that joins, and refuses any other by closing the socket.
fn accept(listener: &UnixListener, state: &Mutex<State>) {
    for stream in listener.incoming().flatten() {
        // A connection that fails has started nothing.
        if matches!(joined(&stream, state), Ok(true)) {
            return;
        }
    }
}

/// Whether the process at the other end of `stream` joined. It is told while the state is held, so that the end of the host comes either before it starts or after its session is known.
fn joined(mut stream: &UnixStream, state: &Mutex<State>) -> io::Result<bool> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    let session = line(stream)?
        .trim_end()
        .parse()
        .ok()
        .and_then(Session::led_by);
    let mut state = locked(state);
    let (State::Waiting, Some(session)) = (&*state, session) else {
        return Ok(false);
    };
    stream.write_all(STARTED.as_bytes())?;
    *state = State::Joined(session);
    Ok(true)
}

fn line(stream: &UnixStream) -> io::Result<String> {
    let mut line = String::new();
    BufReader::new(stream.take(LINE_LIMIT)).read_line(&mut line)?;
    Ok(line)
}

fn locked(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failed(err: &io::Error) -> Error {
    Error::DevcontainerExec(ExecError::Watch {
        reason: err.to_string(),
    })
}
