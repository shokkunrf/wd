//! A shared bare repo `repos/<repo>.git` of the workspace in the container, which git runs on with the credentials of the container.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Output;

use crate::bare::error::BareError;
use crate::commit_id::CommitId;
use crate::control::{REGULAR_MODE, TreeEntry};
use crate::error::Error;
use crate::fs;
use crate::instance::error::InstanceError;
use crate::name::Name;
use crate::output::{self, CLIP, clip, fit, quote};
use crate::process;
use crate::repo_url::RepoUrl;
use crate::yaml;

pub mod error;

const WORKSPACE_YAML: &str = "workspace.yaml";
/// The end of the name that the bare has while it is being removed, which is not that of a bare.
const LEFTOVER_SUFFIX: &str = ".git.removing";
/// The end of the name that the bare has until its origin is set, which is not that of a bare.
const MAKING_SUFFIX: &str = ".git.making";

/// What the `remote.origin.url` of a bare is, compared with the URL that workspace.yaml gives the repo.
#[derive(Debug, PartialEq, Eq)]
pub enum Origin {
    /// Both give the same identifier.
    Same,
    /// The identifier of the bare, or what it has when that is no URL of an accepted form, and a worktree uses the bare, so that its origin is left as it is.
    Differs(String),
}

/// A worktree that a bare has.
#[derive(Debug)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: Option<CommitId>,
    /// The full name of the branch, which a detached worktree does not have.
    pub branch: Option<String>,
    /// Its directory is gone, so that `worktree prune` forgets it.
    pub prunable: bool,
    /// `worktree lock` is set, so that git neither prunes nor removes it.
    pub locked: bool,
}

/// Whether two paths lead to the same place, the spelling and the symlinks aside.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (fs::realpath(a), fs::realpath(b)),
            (Ok(real_a), Ok(real_b)) if real_a == real_b
        )
}

/// What `Bare::forget_stale_at` finds at a path among the worktrees of the bare.
#[derive(Debug)]
pub enum Listed {
    /// No entry is there, or the stale one that was is forgotten now.
    Free,
    /// An entry that git does not prune.
    Live(Worktree),
    /// A stale entry that is detached at a commit that the base lacks, which is kept since forgetting it would leave the commit without a ref.
    StaleDetached(CommitId),
}

/// What `Bare::local_branch` finds of the local branch of an instance, against the base of a new worktree.
#[derive(Debug)]
pub enum Local {
    /// There is no such branch.
    Absent,
    /// The branch is at this commit, which the base has, so the branch can be moved to the base.
    Contained(CommitId),
    /// The branch has commits that the base lacks.
    Kept,
}

pub struct Bare {
    /// The root of the workspace, where every git call runs.
    root: PathBuf,
    path: PathBuf,
    repo: Name,
    /// The command that the user runs again after an error of git, as in `run wd open again`.
    retry: &'static str,
}

impl Bare {
    pub fn new(root: &Path, repo: &Name, retry: &'static str) -> Bare {
        Bare {
            root: root.to_owned(),
            path: root.join("repos").join(format!("{}.git", repo.as_str())),
            repo: repo.clone(),
            retry,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the bare is there, which must then be a directory and not a symlink.
    pub fn is_present(&self) -> Result<bool, Error> {
        let present = fs::entry_exists(&self.path).map_err(|err| Error::Filesystem {
            action: "check",
            path: self.path.clone(),
            reason: err.to_string(),
        })?;
        if present {
            fs::check_dir(&self.path).map_err(|err| Error::dir("open", &self.path, err))?;
        }
        Ok(present)
    }

    /// Makes the bare, or takes the one that is there, and checks that its origin is `url`. A new bare is made under another name and renamed into place with its origin set, so that a stop in the middle leaves no bare without an origin. A bare with another origin, or none, gets `url` when no worktree uses it.
    pub fn ensure(&self, url: &RepoUrl) -> Result<Origin, Error> {
        if self.is_present()? {
            return self.check_origin(url);
        }
        let repos = self.root.join("repos");
        fs::ensure_dir(&repos).map_err(|err| Error::dir("create", &repos, err))?;
        let making = self.making();
        fs::remove_dir_tree(&making).map_err(|err| Error::dir("remove", &making, err))?;
        // An empty template leaves out the sample hooks.
        let init = [
            OsStr::new("init"),
            OsStr::new("--bare"),
            OsStr::new("--template="),
            making.as_os_str(),
        ];
        let out = self.run(&init)?;
        self.succeeded("init", &out)?;
        let add = [
            OsStr::new("remote"),
            OsStr::new("add"),
            OsStr::new("origin"),
            OsStr::new(url.as_str()),
        ];
        self.succeeded("remote add", &self.git_in(&making, &add)?)?;
        fs::rename(&making, &self.path).map_err(|err| Error::Filesystem {
            action: "rename",
            path: making.clone(),
            reason: err.to_string(),
        })?;
        Ok(Origin::Same)
    }

    fn check_origin(&self, url: &RepoUrl) -> Result<Origin, Error> {
        let out = self.git(&[
            OsStr::new("config"),
            OsStr::new("--get"),
            OsStr::new("remote.origin.url"),
        ])?;
        let (missing, found) = match out.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&out.stdout);
                let text = text.trim_end_matches('\n');
                match RepoUrl::parse(text) {
                    Ok(found) if found.identifier() == url.identifier() => return Ok(Origin::Same),
                    Ok(found) => (false, quote(found.identifier())),
                    Err(_) => (
                        false,
                        format!("{}, which is not an accepted URL", quote(&clip(text, CLIP))),
                    ),
                }
            }
            // The key is absent.
            Some(1) => (true, "no origin URL".to_owned()),
            _ => return Err(self.failed("config", &out)),
        };
        // A worktree may hold commits of the old repo, which would count as unpushed and could be pushed to the new one.
        if self.has_worktrees()? {
            return Ok(Origin::Differs(found));
        }
        let verb = if missing { "add" } else { "set-url" };
        let command = if missing {
            "remote add"
        } else {
            "remote set-url"
        };
        let args = [
            OsStr::new("remote"),
            OsStr::new(verb),
            OsStr::new("origin"),
            OsStr::new(url.as_str()),
        ];
        self.succeeded(command, &self.git(&args)?)?;
        output::notice(&format!(
            "the bare of the repo {} has no worktree, so its origin is changed\nthe bare had the origin:\n{}\nthe bare now has the identifier:\n{}",
            quote(self.repo.as_str()),
            fit("  ", &found),
            fit("  ", &quote(url.identifier()))
        ));
        Ok(Origin::Same)
    }

    /// Whether git lists a worktree of the bare apart from the bare itself.
    fn has_worktrees(&self) -> Result<bool, Error> {
        Ok(!self.worktrees()?.is_empty())
    }

    /// Fetches origin and points `origin/HEAD` at its default branch. A failure to find that branch is no failure, since origin may have none yet.
    pub fn fetch(&self, url: &RepoUrl) -> Result<(), Error> {
        self.fetch_only(url)?;
        self.set_origin_head()
    }

    /// Fetches origin and prunes what it dropped, and leaves `origin/HEAD`, which the pre-push hook reads, as it is.
    pub fn fetch_only(&self, url: &RepoUrl) -> Result<(), Error> {
        let out = self.git(&[
            OsStr::new("fetch"),
            OsStr::new("--prune"),
            OsStr::new("origin"),
        ])?;
        if !out.status.success() {
            return Err(Error::Bare(BareError::FetchFailed {
                repo: self.repo.as_str().to_owned(),
                url: url.as_str().to_owned(),
                stderr: out.stderr,
            }));
        }
        Ok(())
    }

    fn set_origin_head(&self) -> Result<(), Error> {
        self.git(&[
            OsStr::new("remote"),
            OsStr::new("set-head"),
            OsStr::new("origin"),
            OsStr::new("-a"),
        ])?;
        let head = self.git(&[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--quiet"),
            OsStr::new("refs/remotes/origin/HEAD^{commit}"),
        ])?;
        if !head.status.success() {
            output::notice(&format!(
                "origin of the repo {} has no default branch, so origin/HEAD is not set and the pre-push hook refuses every push in it; push a branch to origin and run wd up again",
                quote(self.repo.as_str())
            ));
        }
        Ok(())
    }

    /// Points the hooks of the repo and of every worktree of it to `dir`, which holds the one hook that the container has.
    pub fn set_hooks_path(&self, dir: &str) -> Result<(), Error> {
        let out = self.git(&[
            OsStr::new("config"),
            OsStr::new("core.hooksPath"),
            OsStr::new(dir),
        ])?;
        self.succeeded("config", &out)
    }

    pub fn has_commit(&self, sha: &CommitId) -> Result<bool, Error> {
        let spec = format!("{}^{{commit}}", sha.as_str());
        let out = self.git(&[OsStr::new("cat-file"), OsStr::new("-e"), OsStr::new(&spec)])?;
        Ok(out.status.success())
    }

    /// The bytes of workspace.yaml in the commit, which must be a regular file of a size that the parser takes.
    pub fn workspace_yaml(&self, sha: &CommitId) -> Result<Vec<u8>, Error> {
        let unreadable = |reason: String| {
            Error::Bare(BareError::WorkspaceYamlUnreadable {
                sha: sha.as_str().to_owned(),
                reason,
            })
        };
        let out = self.git(&[
            OsStr::new("ls-tree"),
            OsStr::new("-l"),
            OsStr::new(sha.as_str()),
            OsStr::new("--"),
            OsStr::new(WORKSPACE_YAML),
        ])?;
        self.succeeded("ls-tree", &out)?;
        let entry = TreeEntry::parse(&out.stdout)
            .ok_or_else(|| unreadable("it has no workspace.yaml".to_owned()))?;
        if entry.mode != REGULAR_MODE {
            return Err(unreadable(format!(
                "workspace.yaml is not a regular file but has the mode {}",
                quote(&entry.mode)
            )));
        }
        if let Some(size) = entry.size
            && size > yaml::MAX_BYTES as u64
        {
            return Err(unreadable(yaml::Error::too_large(size).to_string()));
        }
        let spec = format!("{}:{WORKSPACE_YAML}", sha.as_str());
        let out = self.git(&[
            OsStr::new("cat-file"),
            OsStr::new("blob"),
            OsStr::new(&spec),
        ])?;
        self.succeeded("cat-file", &out)?;
        Ok(out.stdout)
    }

    /// The commit that `rev` names, or None when it names nothing.
    pub fn resolve(&self, rev: &str) -> Result<Option<CommitId>, Error> {
        let spec = format!("{rev}^{{commit}}");
        let out = self.git(&[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--quiet"),
            OsStr::new(&spec),
        ])?;
        match out.status.code() {
            Some(0) => CommitId::parse(String::from_utf8_lossy(&out.stdout).trim())
                .map(Some)
                .map_err(|_| self.failed("rev-parse", &out)),
            Some(1) => Ok(None),
            _ => Err(self.failed("rev-parse", &out)),
        }
    }

    /// Whether the worktree has a change, or an untracked file that the `.gitignore` files do not name. `status` does not show an untracked file that the user's `core.excludesFile` or the `info/exclude` of the bare names, whatever `status.showUntrackedFiles` says, so `ls-files` lists the untracked files with the `.gitignore` files as the only rules, since `git worktree remove` deletes both kinds. A path that is not a directory is an error.
    pub fn is_dirty(&self, worktree: &Path) -> Result<bool, Error> {
        fs::check_dir(worktree).map_err(|err| Error::dir("open", worktree, err))?;
        let status = [
            OsStr::new("status"),
            OsStr::new("--porcelain"),
            OsStr::new("--untracked-files=all"),
            OsStr::new("--ignore-submodules=none"),
        ];
        let untracked = [
            OsStr::new("ls-files"),
            OsStr::new("--others"),
            OsStr::new("--exclude-per-directory=.gitignore"),
        ];
        for (command, args) in [("status", &status[..]), ("ls-files", &untracked[..])] {
            let out = process::container_git(worktree, args).map_err(|err| Error::GitSpawn {
                reason: err.to_string(),
            })?;
            if !out.status.success() {
                return Err(Error::Bare(BareError::BareGit {
                    command,
                    path: worktree.to_owned(),
                    status: out.status.to_string(),
                    stderr: out.stderr,
                    retry: self.retry,
                }));
            }
            if !out.stdout.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a commit of the bare is reachable from no ref of origin and from none of `bases`, which is the work that is only here. Every ref, the stash included, and the head of the bare count.
    pub fn has_unpushed(&self, bases: &[&CommitId]) -> Result<bool, Error> {
        let mut args = vec![
            OsStr::new("rev-list"),
            OsStr::new("--max-count=1"),
            OsStr::new("--all"),
            OsStr::new("--not"),
            OsStr::new("--remotes=origin"),
        ];
        args.extend(bases.iter().map(|base| OsStr::new(base.as_str())));
        let out = self.git(&args)?;
        self.succeeded("rev-list", &out)?;
        Ok(!out.stdout.is_empty())
    }

    /// Makes the worktree at `path` on the local branch `branch` at `base`, the commit that was read, which has no upstream. A branch that is there already is moved to `base` when `base` has all of its commits, and kept with an error when it has commits that `base` does not. `base_name` is how the error names the base, as `origin/<branch>`.
    pub fn add_worktree(
        &self,
        path: &Path,
        branch: &str,
        base: &CommitId,
        base_name: &str,
    ) -> Result<(), Error> {
        let tip = match self.local_branch(branch, base.as_str())? {
            Local::Absent => None,
            Local::Contained(tip) => Some(tip),
            Local::Kept => {
                return Err(Error::Instance(InstanceError::BranchKept {
                    repo: self.repo.as_str().to_owned(),
                    branch: branch.to_owned(),
                    base: base_name.to_owned(),
                    push_makes_base: false,
                    retry: self.retry,
                }));
            }
        };
        self.add_worktree_over(path, branch, base.as_str(), tip.as_ref())
    }

    /// The local branch `branch` of the bare, and whether `base`, a rev, has all of its commits.
    pub fn local_branch(&self, branch: &str, base: &str) -> Result<Local, Error> {
        let Some(tip) = self.resolve(&format!("refs/heads/{branch}"))? else {
            return Ok(Local::Absent);
        };
        if self.is_ancestor(tip.as_str(), base)? {
            Ok(Local::Contained(tip))
        } else {
            Ok(Local::Kept)
        }
    }

    /// A worktree that has `branch` checked out, apart from the stale entry at `path`, which is forgotten before a worktree is made there. git refuses to check a branch out twice.
    pub fn branch_worktree(&self, branch: &str, path: &Path) -> Result<Option<Worktree>, Error> {
        let full = format!("refs/heads/{branch}");
        Ok(self.worktrees()?.into_iter().find(|worktree| {
            worktree.branch.as_deref() == Some(full.as_str())
                && !(worktree.prunable && same_path(&worktree.path, path))
        }))
    }

    /// Makes the worktree at `path` on `branch` at `base`. `tip` is the commit that `local_branch` found the branch at, or None when it found none. The branch is moved only if it is still at `tip`, which `git update-ref` checks, and made only if it is still absent, which `-b` checks, so that a commit that something adds to the branch after the check is not dropped.
    pub fn add_worktree_over(
        &self,
        path: &Path,
        branch: &str,
        base: &str,
        tip: Option<&CommitId>,
    ) -> Result<(), Error> {
        if let Some(other) = self.branch_worktree(branch, path)? {
            return Err(Error::Bare(BareError::BranchCheckedOut {
                repo: self.repo.as_str().to_owned(),
                branch: branch.to_owned(),
                path: other.path,
                retry: self.retry,
            }));
        }
        let out = match tip {
            None => self.git(&[
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("--no-track"),
                OsStr::new("-b"),
                OsStr::new(branch),
                path.as_os_str(),
                OsStr::new(base),
            ])?,
            Some(tip) => {
                let full = format!("refs/heads/{branch}");
                let moved = self.git(&[
                    OsStr::new("update-ref"),
                    OsStr::new(&full),
                    OsStr::new(base),
                    OsStr::new(tip.as_str()),
                ])?;
                if !moved.status.success() {
                    if self.resolve(&full)?.as_ref() == Some(tip) {
                        return Err(self.failed("update-ref", &moved));
                    }
                    return Err(Error::Bare(BareError::BranchMoved {
                        repo: self.repo.as_str().to_owned(),
                        branch: branch.to_owned(),
                        stderr: moved.stderr,
                        retry: self.retry,
                    }));
                }
                self.clear_upstream(branch)?;
                self.git(&[
                    OsStr::new("worktree"),
                    OsStr::new("add"),
                    path.as_os_str(),
                    OsStr::new(branch),
                ])?
            }
        };
        self.succeeded("worktree add", &out)
    }

    /// Takes the upstream off the local branch, which a branch that was made from a remote ref may have, so that it never tracks the default branch.
    fn clear_upstream(&self, branch: &str) -> Result<(), Error> {
        for key in ["remote", "merge"] {
            let name = format!("branch.{branch}.{key}");
            let out = self.git(&[
                OsStr::new("config"),
                OsStr::new("--unset-all"),
                OsStr::new(&name),
            ])?;
            // Exit 5 says that the key was not set.
            if out.status.code() != Some(5) {
                self.succeeded("config", &out)?;
            }
        }
        Ok(())
    }

    /// Whether every commit of `ancestor` is in `descendant`, which are both revs.
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, Error> {
        let out = self.git(&[
            OsStr::new("merge-base"),
            OsStr::new("--is-ancestor"),
            OsStr::new(ancestor),
            OsStr::new(descendant),
        ])?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(self.failed("merge-base", &out)),
        }
    }

    /// The worktree of the bare at `path`, which is found by where the path leads to.
    pub fn worktree_at(&self, path: &Path) -> Result<Option<Worktree>, Error> {
        Ok(self
            .worktrees()?
            .into_iter()
            .find(|worktree| same_path(&worktree.path, path)))
    }

    /// Forgets the entry at `path` when its directory is gone, and no other entry. A branch keeps the commits of the entry, and a detached entry keeps them only when `base`, a rev, has them.
    pub fn forget_stale_at(&self, path: &Path, base: &str) -> Result<Listed, Error> {
        let (listed, stale) = self.inspect_at(path, base)?;
        if let Some(stale) = stale {
            self.forget_worktree(&stale)?;
        }
        Ok(listed)
    }

    /// What `forget_stale_at` finds, without forgetting anything: `Free` also stands for a stale entry that it would forget.
    pub fn check_stale_at(&self, path: &Path, base: &str) -> Result<Listed, Error> {
        Ok(self.inspect_at(path, base)?.0)
    }

    /// What is at `path`, and the stale entry that may be forgotten when that is `Free`.
    fn inspect_at(&self, path: &Path, base: &str) -> Result<(Listed, Option<PathBuf>), Error> {
        let Some(worktree) = self.worktree_at(path)? else {
            return Ok((Listed::Free, None));
        };
        if !worktree.prunable {
            return Ok((Listed::Live(worktree), None));
        }
        if worktree.branch.is_none()
            && let Some(head) = &worktree.head
            && !self.is_ancestor(head.as_str(), base)?
        {
            return Ok((Listed::StaleDetached(head.clone()), None));
        }
        Ok((Listed::Free, Some(worktree.path)))
    }

    /// The worktrees that git lists for the bare, apart from the bare itself.
    pub fn worktrees(&self) -> Result<Vec<Worktree>, Error> {
        let out = self.git(&[
            OsStr::new("worktree"),
            OsStr::new("list"),
            OsStr::new("--porcelain"),
            OsStr::new("-z"),
        ])?;
        self.succeeded("worktree list", &out)?;
        let mut listed: Vec<Worktree> = Vec::new();
        for field in out.stdout.split(|byte| *byte == 0) {
            if let Some(path) = field.strip_prefix(b"worktree ") {
                listed.push(Worktree {
                    path: PathBuf::from(OsStr::from_bytes(path)),
                    head: None,
                    branch: None,
                    prunable: false,
                    locked: false,
                });
            } else if let Some(last) = listed.last_mut() {
                if let Some(head) = field.strip_prefix(b"HEAD ") {
                    last.head = CommitId::parse(&String::from_utf8_lossy(head)).ok();
                } else if let Some(branch) = field.strip_prefix(b"branch ") {
                    last.branch = Some(String::from_utf8_lossy(branch).into_owned());
                } else if field == b"prunable" || field.starts_with(b"prunable ") {
                    last.prunable = true;
                } else if field == b"locked" || field.starts_with(b"locked ") {
                    last.locked = true;
                }
            }
        }
        // The first entry is the bare.
        Ok(listed.into_iter().skip(1).collect())
    }

    /// Removes the worktree of the bare at `path` unless it has a change, and tells whether it did. The change is told by `is_dirty` and not by `git worktree remove`, which counts the untracked files by the configuration, and nothing is forced.
    pub fn remove_worktree(&self, path: &Path) -> Result<bool, Error> {
        if self.is_dirty(path)? {
            return Ok(false);
        }
        let out = self.git(&[
            OsStr::new("worktree"),
            OsStr::new("remove"),
            path.as_os_str(),
        ])?;
        self.succeeded("worktree remove", &out)?;
        Ok(true)
    }

    /// Removes the worktree at `path` with whatever it holds, which the caller made a moment ago and has not let anyone change.
    pub fn remove_new_worktree(&self, path: &Path) -> Result<(), Error> {
        let out = self.git(&[
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--force"),
            path.as_os_str(),
        ])?;
        self.succeeded("worktree remove", &out)
    }

    /// Forgets the one worktree of the bare at `path`, whose directory is gone, and no other entry. `git worktree remove` accepts a missing directory and refuses a locked entry.
    pub fn forget_worktree(&self, path: &Path) -> Result<(), Error> {
        let out = self.git(&[
            OsStr::new("worktree"),
            OsStr::new("remove"),
            path.as_os_str(),
        ])?;
        self.succeeded("worktree remove", &out)
    }

    /// Forgets the worktrees of the bare whose directories are gone.
    pub fn prune_worktrees(&self) -> Result<(), Error> {
        let out = self.git(&[OsStr::new("worktree"), OsStr::new("prune")])?;
        self.succeeded("worktree prune", &out)
    }

    /// Removes the bare with everything in it. It is renamed first, so that a stop in the middle of the removal does not leave what looks like a bare.
    pub fn remove(&self) -> Result<(), Error> {
        let leftover = self.leftover();
        match fs::rename(&self.path, &leftover) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                return Err(Error::Filesystem {
                    action: "rename",
                    path: self.path.clone(),
                    reason: err.to_string(),
                });
            }
        }
        self.remove_leftover()
    }

    /// Removes what is left of a removal or a making that stopped.
    pub fn remove_leftover(&self) -> Result<(), Error> {
        for leftover in [self.leftover(), self.making()] {
            fs::remove_dir_tree(&leftover).map_err(|err| Error::dir("remove", &leftover, err))?;
        }
        Ok(())
    }

    /// The repo of an entry of `repos/` that is what a stopped run left.
    pub fn leftover_repo(entry: &OsStr) -> Option<Name> {
        let text = entry.to_str()?;
        [LEFTOVER_SUFFIX, MAKING_SUFFIX]
            .into_iter()
            .find_map(|suffix| text.strip_suffix(suffix))
            .and_then(|repo| Name::parse(repo).ok())
    }

    fn leftover(&self) -> PathBuf {
        self.root
            .join("repos")
            .join(format!("{}{LEFTOVER_SUFFIX}", self.repo.as_str()))
    }

    fn making(&self) -> PathBuf {
        self.root
            .join("repos")
            .join(format!("{}{MAKING_SUFFIX}", self.repo.as_str()))
    }

    /// Runs git on this bare.
    fn git(&self, args: &[&OsStr]) -> Result<Output, Error> {
        self.git_in(&self.path, args)
    }

    /// Runs git on the bare at `dir`.
    fn git_in(&self, dir: &Path, args: &[&OsStr]) -> Result<Output, Error> {
        let mut all = vec![OsStr::new("--git-dir"), dir.as_os_str()];
        all.extend_from_slice(args);
        self.run(&all)
    }

    fn run(&self, args: &[&OsStr]) -> Result<Output, Error> {
        process::container_git(&self.root, args).map_err(|err| Error::GitSpawn {
            reason: err.to_string(),
        })
    }

    fn succeeded(&self, command: &'static str, out: &Output) -> Result<(), Error> {
        if out.status.success() {
            Ok(())
        } else {
            Err(self.failed(command, out))
        }
    }

    fn failed(&self, command: &'static str, out: &Output) -> Error {
        Error::Bare(BareError::BareGit {
            command,
            path: self.path.clone(),
            status: out.status.to_string(),
            stderr: out.stderr.clone(),
            retry: self.retry,
        })
    }
}
