//! The errors of `wd internal open`.

use std::fmt;

use crate::error::{DETAIL_LINES, more_lines};
use crate::output::{fit, quote};

#[derive(Debug)]
pub enum InternalOpenError {
    /// An instance cannot be opened at a pull request yet.
    RefsUnsupported { refs: Vec<String> },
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name};

    #[test]
    fn the_error_fits_in_lines_that_the_host_shows_whole() {
        assert_shows_whole(&InternalOpenError::RefsUnsupported {
            refs: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
        });
    }
}
