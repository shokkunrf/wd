//! The errors of `wd internal open`.

use std::fmt;

use crate::error::{DETAIL_LINES, Error, more_lines};
use crate::output::{fit, fit_lines, quote};

#[derive(Debug)]
pub enum InternalOpenError {
    /// An argument of `wd internal open` is missing.
    MissingOpenArgument { what: &'static str },
    /// An argument of `wd internal open` is not in its format.
    BadOpenArgument {
        what: &'static str,
        /// Says what is wrong with the value, without the value when it may be long.
        reason: String,
    },
    /// An instance cannot be opened at a pull request yet.
    RefsUnsupported { refs: Vec<String> },
    /// Several repos stop `wd internal open` before anything is made, each with a message of one line.
    OpenBlocked {
        instance: String,
        problems: Vec<Error>,
    },
}

impl fmt::Display for InternalOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InternalOpenError::MissingOpenArgument { what } => write!(
                f,
                "wd internal open is missing {what}\nit takes <instance> <purpose> [<repo>=pr:<N>...], which wd open on the host gives"
            ),
            InternalOpenError::BadOpenArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal open is invalid\n{}\nwd open on the host gives it, so run wd open again with a valid one",
                fit_lines("", reason)
            ),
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
            InternalOpenError::OpenBlocked { instance, problems } => {
                write!(
                    f,
                    "{} repos stop opening the instance {}, so nothing was made:",
                    problems.len(),
                    quote(instance)
                )?;
                // Each problem is its own lines, the first at the margin and the rest set in.
                let lines: Vec<String> = problems
                    .iter()
                    .flat_map(|problem| {
                        problem
                            .to_string()
                            .lines()
                            .enumerate()
                            .map(|(at, line)| {
                                if at == 0 {
                                    line.to_owned()
                                } else {
                                    format!("  {line}")
                                }
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                for line in lines.iter().take(DETAIL_LINES) {
                    write!(f, "\n{line}")?;
                }
                if lines.len() > DETAIL_LINES {
                    write!(f, "\n{}", more_lines(lines.len() - DETAIL_LINES))?;
                }
                Ok(())
            }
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
            InternalOpenError::MissingOpenArgument { what: "<instance>" },
            InternalOpenError::BadOpenArgument {
                what: "<instance>",
                reason: "x".repeat(400),
            },
            InternalOpenError::RefsUnsupported {
                refs: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
