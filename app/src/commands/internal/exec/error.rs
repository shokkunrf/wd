//! The errors of `wd internal exec`.

use std::fmt;

#[derive(Debug)]
pub enum InternalExecError {
    /// An argument that comes with `--watched` is not in the form in which the host gives it.
    BadCommandArgument,
    SignalNotSent {
        signal: String,
        reason: String,
    },
    /// Processes of a command are there after SIGKILL.
    ProcessesLeft {
        count: usize,
    },
}

impl fmt::Display for InternalExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InternalExecError::BadCommandArgument => write!(
                f,
                "an argument does not start with \"=\", which wd exec on the host puts before each; run wd exec on the host, or leave out --watched"
            ),
            InternalExecError::SignalNotSent { signal, reason } => write!(
                f,
                "cannot run the shell that sends {signal} to the processes that the command left: {reason}"
            ),
            InternalExecError::ProcessesLeft { count } => write!(
                f,
                "{count} processes that the command left in the container are there even after SIGKILL"
            ),
        }
    }
}
