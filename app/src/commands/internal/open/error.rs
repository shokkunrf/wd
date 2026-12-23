//! The errors of `wd internal open`.

use std::fmt;

use crate::error::{DETAIL_LINES, more_lines};
use crate::output::{escape, fit, quote};

#[derive(Debug)]
pub enum InternalOpenError {
    /// An instance cannot be opened at a pull request yet.
    RefsUnsupported { refs: Vec<String> },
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
            InternalOpenError::RefsUnsupported { refs } => {
                write!(
                    f,
                    "opening an instance at a pull request is not supported yet, but these were given:"
                )?;
                for text in refs.iter().take(DETAIL_LINES - 2) {
                    write!(f, "\n{}", fit("", &quote(text)))?;
                }
                if refs.len() > DETAIL_LINES - 2 {
                    write!(f, "\n{}", more_lines(refs.len() - (DETAIL_LINES - 2)))?;
                }
                write!(f, "\nopen the instance by its name alone")
            }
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
            InternalOpenError::RefsUnsupported {
                refs: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
