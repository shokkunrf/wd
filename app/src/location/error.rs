//! The errors of a command in the wrong place.

use std::fmt;

use crate::output::fit_lines;

#[derive(Debug)]
pub enum LocationError {
    WrongPlace {
        command: &'static str,
    },
    /// A command of the container was run on the host.
    NotInContainer {
        command: &'static str,
    },
    /// The value of WD_WORKSPACE is not a canonical name, which says why.
    BadWorkspaceVar {
        reason: String,
    },
}

impl fmt::Display for LocationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LocationError::WrongPlace { command } => write!(
                f,
                "`wd {command}` runs only on the host, but WD_WORKSPACE is set, which marks the inside of a container; run it on the host{}",
                match *command {
                    "delete" => {
                        "; inside the container, wd internal delete <instance> deletes an instance"
                    }
                    "exec" => {
                        "; inside the container, wd internal exec <instance> -- <command> runs a command in an instance"
                    }
                    "new" => "; inside the container, wd internal new <instance> makes an instance",
                    _ => "",
                }
            ),
            LocationError::NotInContainer { command } => write!(
                f,
                "`wd {command}` runs only inside the container, but WD_WORKSPACE is not set, which marks the host; do not run it on the host"
            ),
            LocationError::BadWorkspaceVar { reason } => write!(
                f,
                "{}\nrun wd down and then wd up on the host to write the generated files again",
                fit_lines("WD_WORKSPACE is not usable: ", reason)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::assert_lines_shown;

    #[test]
    fn a_workspace_variable_that_is_long_gives_lines_that_the_host_shows_whole() {
        for reason in [
            format!(
                "\"{}\" is not a canonical name; use 2 to 30 lowercase letters, digits and hyphens, starting with a letter, with no trailing or doubled hyphen",
                "x".repeat(60)
            ),
            format!("\"{}\" is not valid UTF-8", "x".repeat(400)),
        ] {
            let text = assert_lines_shown(&LocationError::BadWorkspaceVar { reason });
            assert!(text.starts_with("WD_WORKSPACE is not usable: "), "{text}");
            let last = text.lines().last().unwrap();
            assert_eq!(
                last,
                "run wd down and then wd up on the host to write the generated files again"
            );
        }
    }
}
