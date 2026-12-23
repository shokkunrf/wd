//! A shared bare repo `repos/<repo>.git` of the workspace in the container, which git runs on with the credentials of the container.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use crate::bare::error::BareError;
use crate::commit_id::CommitId;
use crate::control::{REGULAR_MODE, TreeEntry};
use crate::error::Error;
use crate::fs::{self, DirError};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, CLIP, clip, fit, quote};
use crate::process;
use crate::repo_url::RepoUrl;
use crate::yaml;

pub mod error;

const WORKSPACE_YAML: &str = "workspace.yaml";
/// The most bytes of a file by which git links a worktree and its entry.
const LINK_LIMIT: u64 = 64 * 1024;
/// How `git ls-files --stage` begins the entry of a submodule.
const SUBMODULE_MODE: &[u8] = b"160000 ";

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
    /// The lock is the one that git holds while it makes the worktree, which stays when git is killed.
    pub unfinished: bool,
}

/// Why a repo has no worktree in an instance that can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    /// The bare has none at the path.
    Absent,
    /// git was killed while it made it, or is making it.
    Unfinished,
    /// The bare has it, but its directory is gone or is not a worktree any more.
    Gone,
}

/// What the worktree at `path` lacks, given what `Bare::worktrees` lists, or None when it can be used. The branch and a lock that a person set do not matter.
pub fn lack_at(listed: &[Worktree], path: &Path) -> Option<Lack> {
    match listed
        .iter()
        .find(|worktree| same_path(&worktree.path, path))
    {
        None => Some(Lack::Absent),
        Some(worktree) if worktree.unfinished => Some(Lack::Unfinished),
        // git does not call a locked one prunable, so the directory is looked at too.
        Some(worktree) if worktree.prunable || !matches!(fs::is_dir(path), Ok(true)) => {
            Some(Lack::Gone)
        }
        Some(_) => None,
    }
}

/// The entry that `text`, of the `.git` file at `link`, names, if that entry is of this worktree.
fn entry_of(text: &[u8], link: &Path) -> Option<PathBuf> {
    // git writes relative paths when it is configured to, from the directory of the file.
    let from = |dir: &Path, text: &[u8]| dir.join(OsStr::from_bytes(text.trim_ascii_end()));
    let entry = from(link.parent()?, text.strip_prefix(b"gitdir: ")?);
    same_path(&from(&entry, &read_link(&entry.join("gitdir"))), link).then_some(entry)
}

/// The small file at `path`, or nothing when it cannot be read.
fn read_link(path: &Path) -> Vec<u8> {
    match fs::read_nofollow(path, LINK_LIMIT) {
        Ok(Some(text)) => text,
        _ => Vec::new(),
    }
}

/// Removes the empty directory at `path`, if one is there, since git does not forget an entry while it is.
pub fn remove_empty(path: &Path) -> Result<(), Error> {
    match fs::remove_empty_dir(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(Error::Filesystem {
            action: "remove",
            path: path.to_owned(),
            reason: err.to_string(),
        }),
        _ => Ok(()),
    }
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
    Live,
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

    /// Makes the bare, or takes the one that is there, and checks that its origin is `url`. A bare with another origin, or none, gets `url` when no worktree uses it.
    pub fn ensure(&self, url: &RepoUrl) -> Result<Origin, Error> {
        let present = self.is_present()?;
        let repos = self.root.join("repos");
        fs::ensure_dir(&repos).map_err(|err| Error::dir("create", &repos, err))?;
        // Only a bare that a killed git left is completed, since `git init` writes `core.bare` and the formats of the configuration into a whole one too. An empty template leaves out the sample hooks.
        if !self.is_whole()? {
            let init = [
                OsStr::new("init"),
                OsStr::new("--bare"),
                OsStr::new("--template="),
                self.path.as_os_str(),
            ];
            let out = self.run(&init, Stdio::null())?;
            self.succeeded("init", &out)?;
        }
        if present {
            return self.check_origin(url);
        }
        let add = [
            OsStr::new("remote"),
            OsStr::new("add"),
            OsStr::new("origin"),
            OsStr::new(url.as_str()),
        ];
        self.succeeded("remote add", &self.git(&add)?)?;
        Ok(Origin::Same)
    }

    /// Whether git takes the bare for a repo, which it does only when `git init` made everything of it.
    fn is_whole(&self) -> Result<bool, Error> {
        let out = self.git(&[OsStr::new("rev-parse"), OsStr::new("--git-dir")])?;
        Ok(out.status.success())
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
            if !self.git_of(worktree, command, args)?.stdout.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a commit of the bare is reachable from no ref of origin, which is the work that is only here. Every ref, the stash included, and the head of the bare count.
    pub fn has_unpushed(&self) -> Result<bool, Error> {
        let out = self.git(&[
            OsStr::new("rev-list"),
            OsStr::new("--max-count=1"),
            OsStr::new("--all"),
            OsStr::new("--not"),
            OsStr::new("--remotes=origin"),
        ])?;
        self.succeeded("rev-list", &out)?;
        Ok(!out.stdout.is_empty())
    }

    /// Whether the commit is reachable from no ref of origin.
    pub fn lacks_in_origin(&self, commit: &CommitId) -> Result<bool, Error> {
        let out = self.git(&[
            OsStr::new("rev-list"),
            OsStr::new("--max-count=1"),
            OsStr::new(commit.as_str()),
            OsStr::new("--not"),
            OsStr::new("--remotes=origin"),
        ])?;
        self.succeeded("rev-list", &out)?;
        Ok(!out.stdout.is_empty())
    }

    /// Where the bare keeps what is only of the worktree at `path`, or None when what is there is not that worktree, but a clone or a copy of another one.
    pub fn entry(&self, path: &Path) -> Option<PathBuf> {
        let link = path.join(".git");
        let entry = entry_of(&read_link(&link), &link)?;
        same_path(entry.parent()?.parent()?, &self.path).then_some(entry)
    }

    /// Whether the worktree has a file that git was told not to look at, with `skip-worktree` or `assume-unchanged`, so that `is_dirty` does not see its changes. A sparse checkout marks the files that it leaves out.
    pub fn hides_files(&self, worktree: &Path) -> Result<bool, Error> {
        let args = [
            OsStr::new("ls-files"),
            OsStr::new("-v"),
            OsStr::new("-z"),
            OsStr::new("--full-name"),
        ];
        let out = self.git_of(worktree, "ls-files", &args)?;
        Ok(out
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| matches!(entry.first(), Some(b'S' | b'a'..=b'z')))
            .filter_map(|entry| entry.get(2..))
            .any(|path| {
                matches!(
                    fs::entry_exists(&worktree.join(OsStr::from_bytes(path))),
                    Ok(true)
                )
            }))
    }

    /// Whether the worktree, whose entry is `entry`, has or had a submodule, with which `git worktree remove` refuses it unless it is forced.
    pub fn has_submodules(&self, worktree: &Path, entry: &Path) -> Result<bool, Error> {
        if matches!(fs::is_dir(&entry.join("modules")), Ok(true)) {
            return Ok(true);
        }
        let staged = [
            OsStr::new("ls-files"),
            OsStr::new("--stage"),
            OsStr::new("-z"),
        ];
        let out = self.git_of(worktree, "ls-files", &staged)?;
        Ok(out
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| entry.starts_with(SUBMODULE_MODE))
            .filter_map(|entry| entry.splitn(2, |byte| *byte == b'\t').nth(1))
            .any(|path| {
                let link = worktree.join(OsStr::from_bytes(path)).join(".git");
                matches!(fs::entry_exists(&link), Ok(true))
            }))
    }

    /// Deletes the local branch only if it is still at `tip`, and takes its upstream off, which a new branch of the name would have again.
    pub fn delete_branch(&self, branch: &str, tip: &CommitId) -> Result<(), Error> {
        let full = format!("refs/heads/{branch}");
        let deleted = self.git(&[
            OsStr::new("update-ref"),
            OsStr::new("-d"),
            OsStr::new(&full),
            OsStr::new(tip.as_str()),
        ])?;
        self.check_moved(branch, tip, &deleted)?;
        self.clear_upstream(branch)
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
                && !((worktree.prunable || worktree.unfinished) && same_path(&worktree.path, path))
        }))
    }

    /// Makes the worktree at `path` on `branch`, which `local_branch` found as `local` against `base`. A branch that `base` has all of is moved to `base` only if it is still where it was found, which `git update-ref` checks, and an absent one is made only if it is still absent, which `-b` checks, so that a commit that something adds to the branch after the check is not dropped. A branch with commits of its own is checked out where it is.
    pub fn add_worktree(
        &self,
        lock: &Lock,
        path: &Path,
        branch: &str,
        base: &CommitId,
        local: &Local,
    ) -> Result<(), Error> {
        if let Some(other) = self.branch_worktree(branch, path)? {
            return Err(Error::Bare(BareError::BranchCheckedOut {
                repo: self.repo.as_str().to_owned(),
                branch: branch.to_owned(),
                path: other.path,
                retry: self.retry,
            }));
        }
        match local {
            Local::Absent => {
                let out = self.git_holding(
                    lock,
                    &[
                        OsStr::new("worktree"),
                        OsStr::new("add"),
                        OsStr::new("--no-track"),
                        OsStr::new("-b"),
                        OsStr::new(branch),
                        path.as_os_str(),
                        OsStr::new(base.as_str()),
                    ],
                )?;
                return self.succeeded("worktree add", &out);
            }
            Local::Contained(tip) => self.move_branch(branch, tip, base)?,
            Local::Kept => {}
        }
        let out = self.git_holding(
            lock,
            &[
                OsStr::new("worktree"),
                OsStr::new("add"),
                path.as_os_str(),
                OsStr::new(branch),
            ],
        )?;
        self.succeeded("worktree add", &out)
    }

    /// Moves the local branch from `tip` to `base`, and takes its upstream off.
    fn move_branch(&self, branch: &str, tip: &CommitId, base: &CommitId) -> Result<(), Error> {
        let full = format!("refs/heads/{branch}");
        let moved = self.git(&[
            OsStr::new("update-ref"),
            OsStr::new(&full),
            OsStr::new(base.as_str()),
            OsStr::new(tip.as_str()),
        ])?;
        self.check_moved(branch, tip, &moved)?;
        self.clear_upstream(branch)
    }

    /// Tells an `update-ref` that failed since the branch is not at `tip` any more from one that failed otherwise.
    fn check_moved(&self, branch: &str, tip: &CommitId, out: &Output) -> Result<(), Error> {
        if out.status.success() {
            return Ok(());
        }
        if self.resolve(&format!("refs/heads/{branch}"))?.as_ref() == Some(tip) {
            return Err(self.failed("update-ref", out));
        }
        Err(Error::Bare(BareError::BranchMoved {
            repo: self.repo.as_str().to_owned(),
            branch: branch.to_owned(),
            stderr: out.stderr.clone(),
            retry: self.retry,
        }))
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

    /// Forgets the entry at `path` when its directory is gone or a killed git did not finish it, and no other entry. A branch keeps the commits of the entry, and a detached entry keeps them only when `base`, a rev, has them.
    pub fn forget_stale_at(&self, lock: &Lock, path: &Path, base: &str) -> Result<Listed, Error> {
        let (listed, stale) = self.inspect_at(path, base)?;
        match stale {
            Some(stale) if stale.unfinished => self.discard_unfinished(lock, &stale.path)?,
            Some(stale) => self.forget_worktree(lock, &stale.path)?,
            None => {}
        }
        Ok(listed)
    }

    /// What `forget_stale_at` finds, without forgetting anything: `Free` also stands for a stale entry that it would forget.
    pub fn check_stale_at(&self, path: &Path, base: &str) -> Result<Listed, Error> {
        Ok(self.inspect_at(path, base)?.0)
    }

    /// What is at `path`, and the stale entry that may be forgotten when that is `Free`.
    fn inspect_at(&self, path: &Path, base: &str) -> Result<(Listed, Option<Worktree>), Error> {
        let Some(worktree) = self.worktree_at(path)? else {
            return Ok((Listed::Free, None));
        };
        if !worktree.prunable && !worktree.unfinished {
            return Ok((Listed::Live, None));
        }
        if worktree.branch.is_none()
            && let Some(head) = &worktree.head
            && !self.is_ancestor(head.as_str(), base)?
        {
            return Ok((Listed::StaleDetached(head.clone()), None));
        }
        Ok((Listed::Free, Some(worktree)))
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
                    unfinished: false,
                });
            } else if let Some(last) = listed.last_mut() {
                if let Some(head) = field.strip_prefix(b"HEAD ") {
                    // git shows zeros for an entry whose HEAD is lost.
                    last.head = CommitId::parse(&String::from_utf8_lossy(head))
                        .ok()
                        .filter(|id| id.as_str().bytes().any(|byte| byte != b'0'));
                } else if let Some(branch) = field.strip_prefix(b"branch ") {
                    last.branch = Some(String::from_utf8_lossy(branch).into_owned());
                } else if field == b"prunable" || field.starts_with(b"prunable ") {
                    last.prunable = true;
                } else if field == b"locked" || field.starts_with(b"locked ") {
                    last.locked = true;
                    last.unfinished = field == b"locked initializing";
                }
            }
        }
        // The first entry is the bare.
        Ok(listed.into_iter().skip(1).collect())
    }

    /// Removes the worktree of the bare at `path` unless it has a change, and tells whether it did. The change is told by `is_dirty` and not by `git worktree remove`, which counts the untracked files by the configuration, and nothing is forced.
    pub fn remove_worktree(&self, lock: &Lock, path: &Path) -> Result<bool, Error> {
        if self.is_dirty(path)? {
            return Ok(false);
        }
        self.forget_worktree(lock, path)?;
        Ok(true)
    }

    /// Removes the worktree at `path` with whatever it holds. The second `--force` is for a locked one, as an unfinished one is.
    pub fn discard_worktree(&self, lock: &Lock, path: &Path) -> Result<(), Error> {
        let out = self.git_holding(
            lock,
            &[
                OsStr::new("worktree"),
                OsStr::new("remove"),
                OsStr::new("--force"),
                OsStr::new("--force"),
                path.as_os_str(),
            ],
        )?;
        self.succeeded("worktree remove", &out)
    }

    /// Stops when what is at `path`, where the bare has an unfinished worktree, is something else that a person put there. git writes the `.git` file before any other, so files without it are not of the unfinished worktree.
    pub fn check_unfinished(&self, path: &Path) -> Result<(), Error> {
        let link = path.join(".git");
        let unfinished = match fs::list_dir(path) {
            Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
            Ok(entries) => match fs::read_nofollow(&link, LINK_LIMIT) {
                Ok(Some(text)) if text.is_empty() => entries.len() == 1,
                Ok(Some(text)) => entry_of(&text, &link).is_some_and(|entry| {
                    read_link(&entry.join("locked")).trim_ascii_end() == b"initializing"
                }),
                Ok(None) => entries.is_empty(),
                Err(_) => false,
            },
        };
        if unfinished {
            return Ok(());
        }
        Err(Error::Bare(BareError::PathTaken {
            repo: self.repo.as_str().to_owned(),
            path: path.to_owned(),
            renamed_in: None,
        }))
    }

    /// Removes the worktree at `path` that a killed git did not finish, and tells it, since a person may have put a file there. The directory goes first, since git refuses to remove one whose `.git` file it had not written yet.
    pub fn discard_unfinished(&self, lock: &Lock, path: &Path) -> Result<(), Error> {
        self.check_unfinished(path)?;
        output::notice(&format!(
            "a run that was killed left this worktree of the repo {} unfinished, and it is removed\n{}",
            quote(self.repo.as_str()),
            fit("  ", &quote(&path.to_string_lossy()))
        ));
        fs::remove_dir_tree(path).map_err(|err| Error::dir("remove", path, err))?;
        self.discard_worktree(lock, path)
    }

    /// Forgets the one worktree of the bare at `path`, whose directory is gone or has no change, and no other entry. `git worktree remove` accepts a missing directory and refuses a locked entry.
    pub fn forget_worktree(&self, lock: &Lock, path: &Path) -> Result<(), Error> {
        let out = self.git_holding(
            lock,
            &[
                OsStr::new("worktree"),
                OsStr::new("remove"),
                path.as_os_str(),
            ],
        )?;
        self.succeeded("worktree remove", &out)
    }

    /// Forgets the worktrees of the bare whose directories are gone.
    pub fn prune_worktrees(&self, lock: &Lock) -> Result<(), Error> {
        let out = self.git_holding(lock, &[OsStr::new("worktree"), OsStr::new("prune")])?;
        self.succeeded("worktree prune", &out)
    }

    /// Removes the bare with everything in it.
    pub fn remove(&self) -> Result<(), Error> {
        fs::remove_dir_tree(&self.path).map_err(|err| Error::dir("remove", &self.path, err))
    }

    /// Runs git on this bare.
    fn git(&self, args: &[&OsStr]) -> Result<Output, Error> {
        self.git_in(&self.path, args)
    }

    /// Runs git in the worktree, and stops when it fails.
    fn git_of(
        &self,
        worktree: &Path,
        command: &'static str,
        args: &[&OsStr],
    ) -> Result<Output, Error> {
        let out = process::container_git(worktree, args, Stdio::null()).map_err(|err| {
            Error::GitSpawn {
                reason: err.to_string(),
            }
        })?;
        if out.status.success() {
            return Ok(out);
        }
        Err(Error::Bare(BareError::BareGit {
            command,
            path: worktree.to_owned(),
            status: out.status.to_string(),
            stderr: out.stderr,
            retry: self.retry,
        }))
    }

    /// Runs git on this bare for a change of its worktrees, which keeps the lock until it ends.
    fn git_holding(&self, lock: &Lock, args: &[&OsStr]) -> Result<Output, Error> {
        let stdin = lock.stdin().map_err(|err| Error::GitSpawn {
            reason: err.to_string(),
        })?;
        self.run(&on(&self.path, args), stdin)
    }

    /// Runs git on the bare at `dir`.
    fn git_in(&self, dir: &Path, args: &[&OsStr]) -> Result<Output, Error> {
        self.run(&on(dir, args), Stdio::null())
    }

    fn run(&self, args: &[&OsStr], stdin: Stdio) -> Result<Output, Error> {
        process::container_git(&self.root, args, stdin).map_err(|err| Error::GitSpawn {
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

/// The arguments of a git that runs on the bare at `dir`.
fn on<'a>(dir: &'a Path, args: &[&'a OsStr]) -> Vec<&'a OsStr> {
    let mut all = vec![OsStr::new("--git-dir"), dir.as_os_str()];
    all.extend_from_slice(args);
    all
}
