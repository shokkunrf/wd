//! The making of an instance in the container: the worktree of every repo.

use std::path::{Path, PathBuf};

use crate::bare::error::BareError;
use crate::bare::{Bare, Listed, Local};
use crate::error::Error;
use crate::fs;
use crate::instance::error::InstanceError;
use crate::instance::{self, Start};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, quote};
use crate::workspace::{Repo, Workspace};

const DIR_MODE: u32 = 0o755;
/// The command that makes the worktrees that an instance lacks.
const REST: &str = "wd up";

/// What a repo of the instance is made from, and where.
struct Based {
    repo: Name,
    start: Start,
    path: PathBuf,
    /// What the local branch of the instance is, which is not `Kept`.
    local: Local,
}

/// What the check of a repo finds.
enum Checked {
    Ready(Based),
    /// What stops the making of the instance, as an error of one line.
    Blocked(Error),
}

/// Makes the instance `name`, which must not be there, with the worktree of every repo. `retry` is the command that the user runs again after a stop. It tells the repos that go on from the branch that origin has.
pub fn create(
    lock: &Lock,
    root: &Path,
    declared: &Workspace,
    name: &Name,
    retry: &'static str,
) -> Result<(), Error> {
    // The check of every repo comes before the claim, so that it leaves nothing behind and names every repo that stops the instance.
    for repo in declared.repos() {
        Bare::new(root, repo.name(), retry).fetch_only(repo.url())?;
    }
    let based = check(root, declared, name, retry)?;
    claim(root, name)?;
    add_worktrees(lock, root, name, &based).inspect_err(|_| {
        output::notice(&format!(
            "the instance {} is left without some of its worktrees; {REST} on the host makes the rest",
            quote(name.as_str())
        ));
    })?;
    let own = format!("origin/{}", instance::branch(name));
    for one in based.iter().filter(|one| one.start.origin_ref == own) {
        output::notice(&instance::continued(&one.repo, name));
    }
    Ok(())
}

/// Makes `instances/<instance>/`, which must not be there, so that two runs never make one instance.
fn claim(root: &Path, name: &Name) -> Result<(), Error> {
    let instances = root.join("instances");
    fs::ensure_dir(&instances).map_err(|err| Error::dir("create", &instances, err))?;
    let dir = instance::dir(root, name);
    fs::make_dir(&dir, DIR_MODE).map_err(|err| Error::Filesystem {
        action: "create",
        path: dir,
        reason: err.to_string(),
    })
}

/// The base and the state of the branch and of the path of each repo, read and not changed. Every repo that stops the instance is named in the error.
fn check(
    root: &Path,
    declared: &Workspace,
    instance: &Name,
    retry: &'static str,
) -> Result<Vec<Based>, Error> {
    let mut based = Vec::new();
    let mut problems = Vec::new();
    for repo in declared.repos() {
        match check_repo(root, repo, instance, retry)? {
            Checked::Ready(one) => based.push(one),
            Checked::Blocked(problem) => problems.push(problem),
        }
    }
    match problems.len() {
        0 => Ok(based),
        1 => Err(problems.remove(0)),
        _ => Err(Error::Instance(InstanceError::InstanceBlocked {
            instance: instance.as_str().to_owned(),
            problems,
        })),
    }
}

/// What one repo starts from, up to the point where something is changed.
fn check_repo(
    root: &Path,
    repo: &Repo,
    instance: &Name,
    retry: &'static str,
) -> Result<Checked, Error> {
    let bare = Bare::new(root, repo.name(), retry);
    let Some(start) = instance::start(&bare, repo, instance)? else {
        return Ok(Checked::Blocked(Error::Instance(
            InstanceError::BaseMissing {
                repo: repo.name().as_str().to_owned(),
                branch: repo.default_branch().to_owned(),
                retry: Some(retry),
            },
        )));
    };
    let branch = instance::branch(instance);
    let mut one = Based {
        repo: repo.name().clone(),
        start,
        path: instance::worktree(root, instance, repo.name()),
        local: Local::Absent,
    };
    let sha = one.start.sha.as_str();
    if let Some(problem) = one.in_the_way(bare.check_stale_at(&one.path, sha)?, retry) {
        return Ok(Checked::Blocked(problem));
    }
    if let Some(other) = bare.branch_worktree(&branch, &one.path)? {
        return Ok(Checked::Blocked(Error::Bare(BareError::BranchCheckedOut {
            repo: repo.name().as_str().to_owned(),
            branch,
            path: other.path,
            retry,
        })));
    }
    let local = bare.local_branch(&branch, sha)?;
    if let Local::Kept = local {
        return Ok(Checked::Blocked(Error::Instance(
            InstanceError::BranchKept {
                repo: repo.name().as_str().to_owned(),
                branch,
                base: one.start.origin_ref,
                retry,
            },
        )));
    }
    one.local = local;
    Ok(Checked::Ready(one))
}

impl Based {
    /// The stop that what git lists at the path of the worktree makes, if it makes one.
    fn in_the_way(&self, listed: Listed, retry: &'static str) -> Option<Error> {
        match listed {
            Listed::Free => None,
            Listed::StaleDetached(head) => Some(Error::Bare(BareError::stale_detached(
                self.repo.as_str(),
                &self.path,
                head.as_str(),
                &self.start.origin_ref,
                retry,
            ))),
            Listed::Live => Some(Error::Bare(BareError::WorktreeInTheWay {
                repo: self.repo.as_str().to_owned(),
                path: self.path.clone(),
                reason: format!(
                    "repos/{}.git lists a worktree there that git does not prune, for example because it is locked",
                    self.repo.as_str()
                ),
                retry,
            })),
        }
    }
}

fn add_worktrees(lock: &Lock, root: &Path, instance: &Name, based: &[Based]) -> Result<(), Error> {
    let branch = instance::branch(instance);
    for one in based {
        let bare = Bare::new(root, &one.repo, REST);
        // Forgetting the stale entry is the first change, and the listing is read again, since a moment has passed.
        let listed = bare.forget_stale_at(lock, &one.path, one.start.sha.as_str())?;
        if let Some(problem) = one.in_the_way(listed, REST) {
            return Err(problem);
        }
        bare.add_worktree(lock, &one.path, &branch, &one.start.sha, &one.local)?;
    }
    Ok(())
}
