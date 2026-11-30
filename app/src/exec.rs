//! The paths that the devcontainer CLI is pointed to for a workspace.

use std::path::{Path, PathBuf};

use crate::name::Name;
use crate::root::Root;

/// The `--workspace-folder` and the `--config` of the devcontainer CLI, which are the paths that wd shows a person for `devcontainer exec`.
#[derive(Debug, Clone)]
pub struct Place {
    pub folder: PathBuf,
    pub config: PathBuf,
}

impl Place {
    pub fn of(root: &Root, name: &Name) -> Place {
        let workdir = root.workdir(name);
        let folder = workdir
            .parent()
            .map_or_else(|| root.workspaces().join(name.as_str()), Path::to_owned);
        Place {
            folder,
            config: workdir.join("devcontainer.json"),
        }
    }

    /// The directory that wd wrote the generated files to, in which the CLI runs.
    pub fn cwd(&self) -> &Path {
        self.config.parent().unwrap_or(&self.folder)
    }
}
