//! The errors of the root on the host.

use std::fmt;
use std::path::PathBuf;

use crate::error::quote_path;
use crate::output::quote;
use crate::root;

#[derive(Debug)]
pub enum RootError {
    NotAbsolute {
        from: root::Source,
        value: String,
    },
    UnwritableChar {
        from: root::Source,
        value: String,
        found: char,
    },
    DotDot {
        from: root::Source,
        value: String,
        resolved: PathBuf,
    },
    InGit {
        root: PathBuf,
        found: PathBuf,
    },
    Undecided {
        config: PathBuf,
    },
    Missing {
        root: PathBuf,
        from: root::Source,
    },
}

impl fmt::Display for RootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RootError::NotAbsolute { from, value } => write!(
                f,
                "the root {} from {from} is not an absolute path; give a path that starts with \"/\"",
                quote(value)
            ),
            RootError::UnwritableChar { from, value, found } => write!(
                f,
                "the root {} from {from} has the character U+{:04X}, which compose.yaml cannot hold; choose a path without it",
                quote(value),
                u32::from(*found)
            ),
            RootError::DotDot {
                from,
                value,
                resolved,
            } => write!(
                f,
                "the root {} from {from} must not contain \"..\"; set it to the resolved path {} in WD_ROOT or `root` of config.yaml",
                quote(value),
                quote_path(resolved)
            ),
            RootError::InGit { root, found } => write!(
                f,
                "the root {} is inside a git working tree, since {} exists; remove that .git or choose a root outside any git working tree",
                quote_path(root),
                quote_path(found)
            ),
            RootError::Undecided { config } => write!(
                f,
                "the root is not decided: WD_ROOT is not set and {} does not exist; run wd init --root <dir>",
                quote_path(config)
            ),
            RootError::Missing { root, from } => write!(
                f,
                "the root {} from {from} does not exist; run wd init --root {}",
                quote_path(root),
                quote_path(root)
            ),
        }
    }
}
