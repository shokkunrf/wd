//! `wd internal delete <instance> [--force]`: deletes an instance with its worktrees and its local branches, in the container.

use std::path::Path;

use crate::args::error::ArgsError;
use crate::args::{self, utf8};
use crate::bare::{self, Worktree};
use crate::commands::internal::delete::error::InternalDeleteError;
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::fs;
use crate::instance;
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, quote, shell_word};

pub mod error;
mod part;
mod session;
mod unsaved;

use part::Part;

pub const RUNS: Runs = Runs::Container;

/// The command that the user runs again after a stop.
const RETRY: &str = "wd delete";
const WHAT: &str = "<instance>";

/// `parser` has consumed the verb.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let (name, force) = parse(parser)?;
    let root = location::container_root(&location::workspace()?);
    let lock = Lock::take(&root)?;
    let declared = instance::applied(&root, RETRY)?;
    if !instance::is_present(&root, &name)? {
        return Err(Error::VerbDelete(InternalDeleteError::NothingToDelete {
            instance: name.as_str().to_owned(),
        }));
    }
    let mut parts = Part::all(&root, &declared, &name)?;
    if !force {
        unsaved::check(&root, &declared, &name, &parts)?;
    }
    // What ran in the session may have written until it ended.
    if session::end(&name)? {
        parts = Part::all(&root, &declared, &name)?;
        if !force {
            unsaved::check(&root, &declared, &name, &parts)?;
        }
    }
    let dir = instance::dir(&root, &name);
    if force {
        output::notice(
            "until git gc removes their commits, the git commands on the standard output bring the branches back in the container",
        );
        remove_worktrees_by_force(&lock, &name, &dir, &parts)?;
    } else {
        remove_worktrees(&lock, &name, &parts)?;
    }
    delete_branches(&name, &parts, force)?;
    fs::remove_dir_tree(&dir).map_err(|err| Error::dir("remove", &dir, err))?;
    output::notice(&format!("the instance {} is deleted", quote(name.as_str())));
    Ok(())
}

/// The worktrees of the instance, with one that is inside another before that one.
fn inner_first(parts: &[Part]) -> Vec<(&Part, &Worktree)> {
    let mut worktrees: Vec<_> = parts
        .iter()
        .flat_map(|part| part.worktrees.iter().map(move |worktree| (part, worktree)))
        .collect();
    worktrees.sort_by_key(|(_, worktree)| std::cmp::Reverse(worktree.path.components().count()));
    worktrees
}

fn remove_worktrees(lock: &Lock, name: &Name, parts: &[Part]) -> Result<(), Error> {
    for (at, (part, worktree)) in inner_first(parts).into_iter().enumerate() {
        let path = &worktree.path;
        if worktree.unfinished {
            part.bare.discard_unfinished(lock, path)?;
        } else if worktree.prunable {
            bare::remove_empty(path)?;
            part.bare.forget_worktree(lock, path)?;
        } else if !part.bare.remove_worktree(lock, path)? {
            return Err(Error::VerbDelete(InternalDeleteError::InstanceUnsaved {
                instance: name.as_str().to_owned(),
                found: vec![unsaved::changes(part, path)],
                worktrees_removed: at > 0,
            }));
        }
    }
    Ok(())
}

/// Removes the worktrees whatever they hold. git refuses one that is broken, but forgets it once its directory is gone, for which the directory of the instance is emptied from its top, so that no symlink in the path of the worktree is followed.
fn remove_worktrees_by_force(
    lock: &Lock,
    name: &Name,
    dir: &Path,
    parts: &[Part],
) -> Result<(), Error> {
    let mut refused = false;
    for (part, worktree) in inner_first(parts) {
        if let (None, Some(head)) = (&worktree.branch, &worktree.head)
            && part.tip.as_ref() != Some(head)
        {
            let short: String = head.as_str().chars().take(8).collect();
            restore(part, &format!("{}-{short}", instance::branch(name)), head)?;
        }
        refused |= part.bare.discard_worktree(lock, &worktree.path).is_err();
    }
    if !refused {
        return Ok(());
    }
    fs::empty_dir(dir).map_err(|err| Error::dir("empty", dir, err))?;
    for part in parts {
        for left in part.bare.worktrees()? {
            if part.worktrees.iter().any(|own| own.path == left.path) {
                part.bare.discard_worktree(lock, &left.path)?;
            }
        }
    }
    Ok(())
}

/// Writes the command that brings a branch back at `commit`. It comes before the removal, so that no stop in between loses it, and on the standard output, of which the host shows every line.
fn restore(part: &Part, branch: &str, commit: &CommitId) -> Result<(), Error> {
    output::line(&format!(
        "git -C {} branch {branch} {}",
        shell_word(&part.bare.path().to_string_lossy()),
        commit.as_str()
    ))
    .map_err(|err| {
        Error::VerbDelete(InternalDeleteError::RestoreNotWritten {
            reason: match err {
                Error::Stdout(err) => err.to_string(),
                err => err.to_string(),
            },
        })
    })
}

/// Deletes the local branch of the instance in each repo, and tells which branches stay.
fn delete_branches(name: &Name, parts: &[Part], force: bool) -> Result<(), Error> {
    let branch = instance::branch(name);
    for part in parts {
        for other in part.other_branches(&branch) {
            output::notice(&format!(
                "the branch {} of the repo {}, which a worktree of the instance had checked out, stays",
                quote(other),
                quote(part.repo.as_str())
            ));
        }
        let Some(tip) = &part.tip else {
            continue;
        };
        if let Some(other) = part.bare.branch_worktree(&branch, &part.main)? {
            output::notice(&format!(
                "the branch {} of the repo {} stays, since another worktree has it checked out: {}",
                quote(&branch),
                quote(part.repo.as_str()),
                quote(&other.path.to_string_lossy())
            ));
            continue;
        }
        if force {
            restore(part, &branch, tip)?;
        }
        part.bare.delete_branch(&branch, tip)?;
    }
    Ok(())
}

fn parse(parser: &mut lexopt::Parser) -> Result<(Name, bool), Error> {
    use lexopt::prelude::*;

    let mut name = None;
    let mut force = false;
    while let Some(arg) = parser.next()? {
        match arg {
            Long(args::FORCE) => force = true,
            Value(value) if name.is_none() => {
                name = Some(utf8(value, "the argument of wd internal delete")?);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    let name = name.ok_or(Error::Arguments(ArgsError::MissingInternalArgument {
        verb: "delete",
        what: WHAT,
        takes: "<instance> [--force]",
    }))?;
    let name = Name::parse(&output::clip(&name, output::CLIP)).map_err(|reason| {
        Error::Arguments(ArgsError::BadInternalArgument {
            verb: "delete",
            what: WHAT,
            reason,
        })
    })?;
    Ok((name, force))
}
