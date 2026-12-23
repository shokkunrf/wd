//! The errors of `wd internal open`.

use std::fmt;

use crate::output::escape;

#[derive(Debug)]
pub enum InternalOpenError {
    /// `wd internal open` in a workspace in which wd handles no agent.
    InternalOpenWithoutAgent { instance: String },
    /// The container was made for an agent that is not the one of the workspace.yaml that `wd up` applied.
    AgentDiffers {
        container: &'static str,
        applied: &'static str,
    },
}

impl fmt::Display for InternalOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InternalOpenError::InternalOpenWithoutAgent { instance } => write!(
                f,
                "this workspace has agent: none, so wd starts no agent in it and nothing was made\nmake the instance with wd internal new {}\nrun a command in it with wd internal exec {} -- <command>",
                escape(instance),
                escape(instance)
            ),
            InternalOpenError::AgentDiffers { container, applied } => write!(
                f,
                "this container was made for agent: {container}, but workspace.yaml that wd up applied has agent: {applied}\nrun wd up for this workspace on the host"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name};

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            InternalOpenError::InternalOpenWithoutAgent {
                instance: long_name(),
            },
            InternalOpenError::AgentDiffers {
                container: "claude",
                applied: "none",
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
