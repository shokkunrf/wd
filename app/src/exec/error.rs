//! The errors of the commands that the host runs in the container.

use std::fmt;

#[derive(Debug)]
pub enum ExecError {
    /// devcontainer cannot be run.
    DevcontainerSpawn {
        /// What it was to run, such as `devcontainer up`.
        command: &'static str,
        reason: String,
    },
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecError::DevcontainerSpawn { command, reason } => write!(
                f,
                "cannot run {command}: {reason}; check the installation of the devcontainer CLI"
            ),
        }
    }
}
