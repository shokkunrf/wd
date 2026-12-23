//! What of an instance would be lost with it: changes, commits that GitHub does not have, and files that wd did not make.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;

use super::part::Part;
use crate::bare::{self, Lack, Worktree};
use crate::commands::internal::delete::error::InternalDeleteError;
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::fs;
use crate::gh::Gh;
use crate::instance;
use crate::instance_files;
use crate::name::Name;
use crate::output::quote;
use crate::process;
use crate::workspace::Workspace;

/// Of a worktree in which git cannot be asked.
const UNKNOWN: &str = "cannot be used, so that wd cannot tell whether its files have changes";

/// Stops with everything that would be lost, and changes nothing.
pub fn check(root: &Path, declared: &Workspace, name: &Name, parts: &[Part]) -> Result<(), Error> {
    let mut found = Vec::new();
    for part in parts {
        look_at_worktrees(part, &mut found)?;
    }
    look_at_commits(name, parts, &mut found)?;
    let dir = instance::dir(root, name);
    found.extend(instance_files::others(&dir, name, declared)?);
    if found.is_empty() {
        return Ok(());
    }
    Err(Error::VerbDelete(InternalDeleteError::InstanceUnsaved {
        instance: name.as_str().to_owned(),
        found,
        worktrees_removed: false,
    }))
}

/// What tells that the worktree at `path` has changes.
pub fn changes(part: &Part, path: &Path) -> String {
    format!("{} has changes", subject(part, path))
}

/// Names the worktree at `path`, with where it is when it is not the one that wd made.
fn subject(part: &Part, path: &Path) -> String {
    let repo = quote(part.repo.as_str());
    if bare::same_path(path, &part.main) {
        return format!("the worktree of the repo {repo}");
    }
    // Above `repos/<repo>/` is the instance.
    let instance = part.main.ancestors().nth(2).unwrap_or(&part.main);
    let place = path.strip_prefix(instance).unwrap_or(path);
    format!(
        "the worktree of the repo {repo} at {}",
        quote(&place.to_string_lossy())
    )
}

/// A worktree that git would refuse to remove counts as well, since the others would be gone by then.
fn look_at_worktrees(part: &Part, found: &mut Vec<String>) -> Result<(), Error> {
    for worktree in &part.worktrees {
        let path = &worktree.path;
        let what = if worktree.unfinished {
            match part.bare.check_unfinished(path) {
                Ok(()) => continue,
                Err(_) => "is unfinished, but holds files that git did not put there",
            }
        } else if worktree.locked {
            "is locked"
        } else if is_gone(worktree) {
            if !holds_files(path)? {
                continue;
            }
            UNKNOWN
        } else if let Some(entry) = part.bare.entry(path) {
            if part.bare.is_dirty(path)? {
                "has changes"
            } else if holds_files(&entry.join("rebase-merge"))?
                || holds_files(&entry.join("rebase-apply"))?
            {
                "is in the middle of a rebase, which may have set changes aside"
            } else if part.bare.hides_files(path)? {
                "has files whose changes git does not show, since they are marked skip-worktree or assume-unchanged"
            } else if part.bare.has_submodules(path, &entry)? {
                "has submodules, with which git does not remove it"
            } else {
                continue;
            }
        } else {
            UNKNOWN
        };
        found.push(format!("{} {what}", subject(part, path)));
    }
    if bare::lack_at(&part.worktrees, &part.main) == Some(Lack::Absent) && holds_files(&part.main)?
    {
        found.push(format!(
            "repos/{} has files but is no worktree, so that wd cannot tell whether they have changes",
            part.repo.as_str()
        ));
    }
    Ok(())
}

fn is_gone(worktree: &Worktree) -> bool {
    worktree.prunable || !matches!(fs::is_dir(&worktree.path), Ok(true))
}

/// Whether anything but an empty directory is at `path`.
fn holds_files(path: &Path) -> Result<bool, Error> {
    Ok(instance::exists(path)? && !matches!(fs::list_dir(path), Ok(entries) if entries.is_empty()))
}

/// The heads of the worktrees and the local branch of the instance, each of which GitHub must have. A commit that GitHub once got counts, also when no branch there has it any more.
fn look_at_commits(name: &Name, parts: &[Part], found: &mut Vec<String>) -> Result<(), Error> {
    let mut gh = None;
    for part in parts {
        let branch = part.tip.iter().map(|tip| {
            let what = format!(
                "the branch {} of the repo {}",
                quote(&instance::branch(name)),
                quote(part.repo.as_str())
            );
            (what, tip)
        });
        let heads = part
            .worktrees
            .iter()
            .filter(|worktree| !worktree.unfinished)
            .filter_map(|worktree| {
                let head = worktree.head.as_ref()?;
                Some((subject(part, &worktree.path), head))
            });
        let mut known: HashMap<&str, bool> = HashMap::new();
        for (what, commit) in branch.chain(heads) {
            // Two names of one commit are one loss.
            if known.contains_key(commit.as_str()) {
                continue;
            }
            let saved = !part.bare.lacks_in_origin(commit)? || {
                let gh = match &gh {
                    Some(gh) => gh,
                    None => gh.insert(Gh::find()?),
                };
                is_on_github(gh, part, commit)?
            };
            known.insert(commit.as_str(), saved);
            if !saved {
                found.push(format!("{what} has commits that were not pushed"));
            }
        }
    }
    Ok(())
}

/// Whether GitHub has the commit, which it then has with all of its ancestors.
fn is_on_github(gh: &Gh, part: &Part, commit: &CommitId) -> Result<bool, Error> {
    let unknown = |reason: String| {
        Error::VerbDelete(InternalDeleteError::CommitUnknown {
            repo: part.repo.as_str().to_owned(),
            commit: commit.as_str().to_owned(),
            reason,
        })
    };
    let program = gh.programs.first().ok_or_else(Gh::missing)?;
    let endpoint = format!(
        "repos/{}/{}/commits/{}",
        part.url.owner(),
        part.url.repo(),
        commit.as_str()
    );
    let args = [
        "api",
        "--silent",
        "--hostname",
        part.url.host(),
        endpoint.as_str(),
    ];
    let out = process::container_gh(program, &args.map(OsStr::new), &gh.env())
        .map_err(|err| unknown(err.to_string()))?;
    if out.status.success() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    if stderr.contains("(HTTP 422)") {
        return Ok(false);
    }
    Err(unknown(if stderr.contains("(HTTP 404)") {
        format!(
            "the token of this container cannot see {}",
            part.url.identifier()
        )
    } else {
        stderr
            .lines()
            .next()
            .unwrap_or("gh wrote nothing")
            .to_owned()
    }))
}
