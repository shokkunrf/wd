//! The errors of `wd init`.

use std::fmt;
use std::path::PathBuf;

use crate::error::quote_path;
use crate::output::quote;

#[derive(Debug)]
pub enum InitError {
    /// `wd init` was given neither or both of its two options.
    InitUsage,
    /// `--workspace` of `wd init` is no name.
    BadWorkspaceName { reason: String },
    /// Files that `wd init --workspace` would make are there.
    TemplatesExist { files: Vec<&'static str> },
    /// `wd init --workspace` was run in the root.
    InRoot { dir: PathBuf, root: PathBuf },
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
            InitError::InitUsage => write!(
                f,
                "wd init needs one of --root and --workspace, so nothing was created\nwd init --root <dir> makes the directory where wd keeps controls/ and workspaces/ on this host; give its absolute path\nwd init --workspace <name> makes the templates of workspace.yaml and .devcontainer/ in the current directory, which is to be the worktree of the control"
            ),
            InitError::BadWorkspaceName { reason } => write!(f, "--workspace is invalid: {reason}"),
            InitError::TemplatesExist { files } => {
                write!(
                    f,
                    "wd init writes over no file, and there is already: {}; remove or edit by hand what is there",
                    files.join(", ")
                )
            }
            InitError::InRoot { dir, root } => write!(
                f,
                "the current directory {} is in the root {}, which only wd writes to; run it in a clone of the control elsewhere, or in the worktree of the control inside the container",
                quote_path(dir),
                quote_path(root)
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
