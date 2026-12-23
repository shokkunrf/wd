//! The errors of the commands that the host runs in the container.

use std::fmt;

use crate::error::write_output;
use crate::output::{Untrusted, escape, fit, quote};

#[derive(Debug)]
pub enum ExecError {
    /// devcontainer cannot be run.
    DevcontainerSpawn {
        /// What it was to run, such as `devcontainer up`.
        command: &'static str,
        reason: String,
    },
    /// The command cannot be tied to wd on the host.
    Watch { reason: String },
    /// A verb of `wd internal` that makes an instance or runs a command in one ended without success in the container.
    InternalFailed {
        verb: &'static str,
        // Not String here and in `instance` and `status`, which would make the error larger than clippy lets it be.
        workspace: Box<str>,
        instance: Box<str>,
        status: Box<str>,
        /// The last lines that `devcontainer exec` wrote to its standard error, which hold what the verb wrote.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecError::DevcontainerSpawn { command, reason } => write!(
                f,
                "cannot run {command}: {reason}; check the installation of the devcontainer CLI"
            ),
            ExecError::Watch { reason } => write!(
                f,
                "{}\nno command was started\nrun wd exec again",
                fit(
                    "the command cannot be tied to wd exec on the host: ",
                    reason
                )
            ),
            ExecError::InternalFailed {
                verb,
                workspace,
                instance,
                status,
                stderr,
                stderr_cut,
                stdout,
            } => {
                write!(
                    f,
                    "wd internal {verb} failed with {status} in the container of the workspace {} for the instance {}; ",
                    quote(workspace),
                    quote(instance)
                )?;
                if stderr.is_empty() && stdout.is_empty() {
                    write!(
                        f,
                        "it wrote nothing; run wd {verb} {} {} again",
                        escape(workspace),
                        escape(instance)
                    )?;
                } else {
                    write!(f, "its output below shows the cause")?;
                }
                write_output(f, stderr, *stderr_cut, stdout)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name};

    #[test]
    fn the_error_fits_in_lines_that_the_host_shows_whole() {
        assert_shows_whole(&ExecError::Watch {
            reason: long_name(),
        });
    }
}
