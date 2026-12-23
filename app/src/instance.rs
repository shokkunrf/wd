//! The instances of a workspace in the container, `instances/<instance>/`.

use std::path::{Path, PathBuf};

use crate::bare::{self, Bare, Lack};
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::fs::{self, DirError, Kind};
use crate::instance::error::InstanceError;
use crate::name::Name;
use crate::output::quote;
use crate::workspace::{self, Repo, Workspace};
use crate::yaml;

pub mod error;

/// The copy of workspace.yaml that `internal up` leaves, below the root.
const WORKSPACE_COPY: [&str; 2] = [".wd", "workspace.yaml"];

/// `instances/<instance>/`.
pub fn dir(root: &Path, name: &Name) -> PathBuf {
    root.join("instances").join(name.as_str())
}

/// `instances/<instance>/repos/<repo>/`, where the worktree of the repo is.
pub fn worktree(root: &Path, name: &Name, repo: &Name) -> PathBuf {
    dir(root, name).join("repos").join(repo.as_str())
}

/// The branch that the worktrees of the instance are made on.
pub fn branch(name: &Name) -> String {
    format!("wt/{}", name.as_str())
}

/// The tmux session that wd open starts for the instance.
pub fn session(name: &Name) -> String {
    format!("wd-{}", name.as_str())
}

/// What a worktree of an instance starts from.
pub struct Start {
    /// The ref of origin, as `origin/<branch>`.
    pub origin_ref: String,
    pub sha: CommitId,
}

/// The branch of the instance in origin, or the default branch of the repo when origin has none, or None when it has neither.
pub fn start(bare: &Bare, repo: &Repo, name: &Name) -> Result<Option<Start>, Error> {
    for branch in [branch(name), repo.default_branch().to_owned()] {
        let origin_ref = format!("origin/{branch}");
        if let Some(sha) = bare.resolve(&format!("refs/remotes/{origin_ref}"))? {
            return Ok(Some(Start { origin_ref, sha }));
        }
    }
    Ok(None)
}

/// Whether `instances/<instance>/` is there. Anything there that is not a directory is an error.
pub fn is_present(root: &Path, name: &Name) -> Result<bool, Error> {
    // `instances/` is checked like `list` does, so that a symlink there does not lead to an instance of another place.
    for dir in [root.join("instances"), dir(root, name)] {
        match fs::check_dir(&dir) {
            Ok(()) => {}
            Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(false);
            }
            Err(err) => return Err(Error::dir("open", &dir, err)),
        }
    }
    Ok(true)
}

/// An entry of `instances/` that is left alone, with why.
#[derive(Debug)]
pub struct Skipped {
    /// The name as it is shown, with control characters made visible.
    pub name: String,
    pub reason: &'static str,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub instances: Vec<Name>,
    pub skipped: Vec<Skipped>,
}

/// The instances under `root`, by name, which are the directories that are named as an instance.
pub fn list(root: &Path) -> Result<Listing, Error> {
    let dir = root.join("instances");
    let entries = match fs::list_dir(&dir) {
        Ok(entries) => entries,
        Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Listing::default());
        }
        Err(err) => return Err(Error::dir("list", &dir, err)),
    };
    let mut listing = Listing::default();
    for (entry, kind) in entries {
        let reason = match entry.to_str().map(Name::parse) {
            Some(Ok(name)) if kind == Kind::Dir => {
                listing.instances.push(name);
                continue;
            }
            Some(Ok(_)) => "it is not a directory",
            _ => "its name is not a canonical name",
        };
        listing.skipped.push(Skipped {
            name: quote(&entry.to_string_lossy()),
            reason,
        });
    }
    Ok(listing)
}

/// Whether anything is at a path of an instance, a dangling symlink included.
pub fn exists(path: &Path) -> Result<bool, Error> {
    fs::entry_exists(path).map_err(|err| Error::Filesystem {
        action: "check",
        path: path.to_owned(),
        reason: err.to_string(),
    })
}

/// The workspace.yaml that `internal up` applied last, whose every repo has a bare.
pub fn applied(root: &Path, retry: &'static str) -> Result<Workspace, Error> {
    let path = WORKSPACE_COPY
        .iter()
        .fold(root.to_owned(), |path, part| path.join(part));
    let bytes = match fs::read_nofollow(&path, yaml::MAX_BYTES as u64) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err(Error::Instance(InstanceError::WorkspaceCopyMissing {
                path,
            }));
        }
        Err(err) => return Err(Error::read(&path, err)),
    };
    let declared = workspace::read(&bytes).map_err(|problems| {
        Error::Instance(InstanceError::WorkspaceCopyInvalid { path, problems })
    })?;
    for repo in declared.repos() {
        let bare = Bare::new(root, repo.name(), retry);
        if !bare.is_present()? {
            return Err(Error::Instance(InstanceError::BareMissing {
                repo: repo.name().as_str().to_owned(),
                path: bare.path().to_owned(),
            }));
        }
    }
    Ok(declared)
}

/// The repos whose worktree the instance `name`, which is there, lacks, each with why.
pub fn lacking(
    root: &Path,
    declared: &Workspace,
    name: &Name,
    retry: &'static str,
) -> Result<Vec<(String, Lack)>, Error> {
    let mut repos = Vec::new();
    for repo in declared.repos() {
        let listed = Bare::new(root, repo.name(), retry).worktrees()?;
        if let Some(lack) = bare::lack_at(&listed, &worktree(root, name, repo.name())) {
            repos.push((repo.name().as_str().to_owned(), lack));
        }
    }
    Ok(repos)
}

/// What tells that a new instance goes on from the branch that origin has. The host shows it only when it is this text for a repo of the workspace.
pub fn continued(repo: &Name, instance: &Name) -> String {
    format!(
        "the repo {} goes on from the branch {} that origin has",
        quote(repo.as_str()),
        branch(instance)
    )
}
