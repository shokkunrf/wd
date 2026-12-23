//! The errors of `wd init`.

use std::fmt;
use std::path::PathBuf;

use crate::error::quote_path;
use crate::output::quote;

#[derive(Debug)]
pub enum InitError {
    MissingRootFlag,
    RootConflict {
        config: PathBuf,
        recorded: String,
        given: String,
        resolved: Option<String>,
    },
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InitError::MissingRootFlag => write!(
                f,
                "wd init needs --root <dir>; give the absolute path of the directory where wd keeps controls/ and workspaces/"
            ),
            InitError::RootConflict {
                config,
                recorded,
                given,
                resolved,
            } => {
                write!(
                    f,
                    "{} records the root {}, but --root gives {}",
                    quote_path(config),
                    quote(recorded),
                    quote(given)
                )?;
                if let Some(resolved) = resolved {
                    write!(f, ", which resolves to {}", quote(resolved))?;
                }
                write!(
                    f,
                    "; nothing was written; to change the root, edit {} yourself",
                    quote_path(config)
                )
            }
        }
    }
}
