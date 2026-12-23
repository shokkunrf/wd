//! What an instance has in one repo: its worktrees and its local branch.

use std::path::{Path, PathBuf};

use super::RETRY;
use crate::bare::{Bare, Worktree};
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::fs;
use crate::instance;
use crate::name::Name;
use crate::repo_url::RepoUrl;
use crate::workspace::Workspace;

pub struct Part {
    pub repo: Name,
    pub url: RepoUrl,
    pub bare: Bare,
    /// `instances/<instance>/repos/<repo>/`.
    pub main: PathBuf,
    /// The worktrees of the repo that are in the instance, the ones that a person made there included.
    pub worktrees: Vec<Worktree>,
    /// Where the local branch of the instance is.
    pub tip: Option<CommitId>,
}

impl Part {
    /// The part of each repo of the workspace.
    pub fn all(root: &Path, declared: &Workspace, name: &Name) -> Result<Vec<Part>, Error> {
        let dir = instance::dir(root, name);
        let branch = format!("refs/heads/{}", instance::branch(name));
        declared
            .repos()
            .iter()
            .map(|repo| {
                let bare = Bare::new(root, repo.name(), RETRY);
                let mut worktrees = bare.worktrees()?;
                worktrees.retain(|worktree| is_in(&worktree.path, &dir));
                Ok(Part {
                    repo: repo.name().clone(),
                    url: repo.url().clone(),
                    main: instance::worktree(root, name, repo.name()),
                    worktrees,
                    tip: bare.resolve(&branch)?,
                    bare,
                })
            })
            .collect()
    }

    /// The branches other than `own` that the worktrees have checked out.
    pub fn other_branches(&self, own: &str) -> Vec<&str> {
        self.worktrees
            .iter()
            .filter_map(|worktree| worktree.branch.as_deref())
            .map(|branch| branch.strip_prefix("refs/heads/").unwrap_or(branch))
            .filter(|branch| *branch != own)
            .collect()
    }
}

/// Whether `path` is below `dir`, also when one of them is spelled through a symlink.
fn is_in(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
        || matches!(
            (fs::realpath(path), fs::realpath(dir)),
            (Ok(path), Ok(dir)) if path.starts_with(&dir)
        )
}
