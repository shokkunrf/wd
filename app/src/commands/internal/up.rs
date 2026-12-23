//! `wd internal up <name> <SHA> <control repo> <control URL>`: sets up the shared bares and the instances of the workspace in the container.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::bare::error::BareError;
use crate::bare::{Bare, Listed, Origin, same_path};
use crate::commands::internal::up::error::InternalUpError;
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::executable;
use crate::fs::{self, Kind};
use crate::git_version;
use crate::instance::error::InstanceError;
use crate::instance::{self, Instance};
use crate::location::{self, Runs};
use crate::name::Name;
use crate::output::{self, CLIP, clip, quote};
use crate::process;
use crate::repo_url::RepoUrl;
use crate::token;
use crate::workspace::{self, Workspace};

pub mod error;

pub const RUNS: Runs = Runs::Container;

/// The directory of the `gh` shim, which the real gh is looked for without.
const SHIMS: &str = "/usr/local/wd";
/// Where the container has the pre-push hook, which every bare uses as its hooks directory.
const HOOKS: &str = "/usr/local/wd/hooks";
/// The mode of the copy of workspace.yaml, which a verb of any user of the container reads.
const COPY_MODE: u32 = 0o644;
const TOOLS: [&str; 3] = ["git", "gh", "tmux"];
/// The oldest git that has `git worktree list --porcelain -z`, as (major, minor).
const MIN_GIT: (u32, u32) = (2, 36);

/// The command that the user runs again after a stop.
const RETRY: &str = "wd up";

/// The four arguments, each checked in its format.
struct Args {
    name: Name,
    sha: CommitId,
    control: Name,
    control_url: RepoUrl,
}

/// `parser` has consumed the verb.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args = parse(parser)?;
    let workspace = location::workspace()?;
    // Step 1: the name of the host is the name of this container.
    if args.name != workspace {
        return Err(Error::VerbUp(InternalUpError::NameDiffers {
            given: args.name.as_str().to_owned(),
            workspace: workspace.as_str().to_owned(),
        }));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    check_tools(&path)?;
    check_git_version()?;
    check_socket()?;
    let root = location::container_root(&workspace);
    let control = control_bare(&root, &args)?;
    let (declared, bytes) = read_workspace(&control, &args)?;
    let mut listing = instance::list(&root)?;
    for skipped in &listing.skipped {
        output::notice(&format!(
            "the entry {} of instances/ is left alone: {}",
            skipped.name, skipped.reason
        ));
    }
    let removed = removed_repos(&root, &declared)?;
    check_saved(&root, &removed, &listing.instances)?;
    set_up_bares(&root, &declared, &control)?;
    add_worktrees(&root, &declared, &mut listing.instances)?;
    remove_leftovers(&root)?;
    remove_repos(&root, &removed, &mut listing.instances)?;
    copy_workspace_yaml(&root, &bytes)
}

/// Steps 4 to 6: the bare of the control is there with the origin that the host gave, is fetched, and has the commit that the host read.
fn control_bare(root: &Path, args: &Args) -> Result<Bare, Error> {
    let bare = Bare::new(root, &args.control, RETRY);
    if let Origin::Differs(found) = bare.ensure(&args.control_url)? {
        return Err(Error::VerbUp(InternalUpError::ControlOriginDiffers {
            repo: args.control.as_str().to_owned(),
            expected: args.control_url.identifier().to_owned(),
            found,
        }));
    }
    bare.fetch(&args.control_url)?;
    if !bare.has_commit(&args.sha)? {
        return Err(Error::VerbUp(InternalUpError::CommitMissing {
            sha: args.sha.as_str().to_owned(),
        }));
    }
    Ok(bare)
}

/// Step 8, the first part: the repos that have a bare, and that workspace.yaml does not have any more. An entry of `repos/` that is not named `<repo>.git` is left alone.
fn removed_repos(root: &Path, declared: &Workspace) -> Result<Vec<Name>, Error> {
    let dir = root.join("repos");
    let entries = fs::list_dir(&dir).map_err(|err| Error::dir("list", &dir, err))?;
    let mut removed = Vec::new();
    for (entry, kind) in entries {
        let repo = entry
            .to_str()
            .and_then(|text| text.strip_suffix(".git"))
            .and_then(|text| Name::parse(text).ok());
        match repo {
            Some(repo) if kind == Kind::Dir => {
                if !declared.repos().iter().any(|own| *own.name() == repo) {
                    removed.push(repo);
                }
            }
            _ if kind == Kind::Dir && Bare::leftover_repo(&entry).is_some() => {}
            _ => output::notice(&format!(
                "the entry {} of repos/ is not the bare repo of a repo and is left alone",
                quote(&entry.to_string_lossy())
            )),
        }
    }
    Ok(removed)
}

/// What of the removed repos is not saved, or would be lost with the bare.
#[derive(Default)]
struct Unsaved {
    dirty: Vec<(String, String)>,
    unpushed: Vec<String>,
    worktrees: Vec<(String, PathBuf)>,
}

impl Unsaved {
    /// `worktrees_removed` tells that this run has taken worktrees of the repos out of the instances already.
    fn stop(self, worktrees_removed: bool) -> Result<(), Error> {
        if self.dirty.is_empty() && self.unpushed.is_empty() && self.worktrees.is_empty() {
            Ok(())
        } else {
            Err(Error::VerbUp(InternalUpError::UnsavedWork {
                dirty: self.dirty,
                unpushed: self.unpushed,
                worktrees: self.worktrees,
                worktrees_removed,
            }))
        }
    }
}

/// Step 8, the second part: none of the removed repos has a change in a worktree, a commit that only the bare has, a worktree of the bare that is not one of the instances that were read, or a locked worktree.
fn check_saved(root: &Path, removed: &[Name], instances: &[Instance]) -> Result<(), Error> {
    let mut found = Unsaved::default();
    for repo in removed {
        look_for_unsaved(root, repo, instances, &mut found)?;
    }
    found.stop(false)
}

fn look_for_unsaved(
    root: &Path,
    repo: &Name,
    instances: &[Instance],
    found: &mut Unsaved,
) -> Result<(), Error> {
    let bare = Bare::new(root, repo, RETRY);
    let mut known = Vec::new();
    for instance in instances {
        let worktree = instance.worktree(root, repo);
        if exists(&worktree)? && bare.is_dirty(&worktree)? {
            found.dirty.push((
                repo.as_str().to_owned(),
                instance.name().as_str().to_owned(),
            ));
        }
        known.push(worktree);
    }
    if bare.has_unpushed(&bases(instances, repo).iter().collect::<Vec<_>>())? {
        found.unpushed.push(repo.as_str().to_owned());
    }
    for worktree in bare.worktrees()? {
        // A locked worktree stays whoever it is of, since git will not remove it, and a stop after other worktrees are removed would be a partial removal.
        if worktree.locked
            || (!worktree.prunable && !known.iter().any(|path| same_path(path, &worktree.path)))
        {
            found
                .worktrees
                .push((repo.as_str().to_owned(), worktree.path));
        }
    }
    Ok(())
}

/// The commits that the instances made the worktrees of `repo` from, which are not work of anyone.
fn bases(instances: &[Instance], repo: &Name) -> Vec<CommitId> {
    instances
        .iter()
        .filter_map(|instance| instance.lock.sha(repo).cloned())
        .collect()
}

fn exists(path: &Path) -> Result<bool, Error> {
    fs::entry_exists(path).map_err(|err| Error::Filesystem {
        action: "check",
        path: path.to_owned(),
        reason: err.to_string(),
    })
}

/// Whether something is at `path` that git would not make a worktree in, which is anything but an empty directory.
fn taken(path: &Path) -> Result<bool, Error> {
    Ok(exists(path)? && !matches!(fs::list_dir(path), Ok(entries) if entries.is_empty()))
}

/// Step 10: each instance has a worktree of each repo that its instance.lock does not know, from `origin/<branch>` of `default_ref`, and the lock then has the commit. The lock is written after each worktree. A stop between the two leaves a worktree that the next run records in the lock when it is on the branch of the instance at a commit that origin has, and a directory that is gone since then leaves a stale entry, which is forgotten before the worktree is made again.
fn add_worktrees(
    root: &Path,
    declared: &Workspace,
    instances: &mut [Instance],
) -> Result<(), Error> {
    for instance in instances {
        for repo in declared.repos() {
            if instance.lock.has_sha(repo.name()) {
                continue;
            }
            let bare = Bare::new(root, repo.name(), RETRY);
            let base = format!("refs/remotes/origin/{}", repo.default_branch());
            let sha = bare.resolve(&base)?.ok_or_else(|| {
                Error::Instance(InstanceError::BaseMissing {
                    repo: repo.name().as_str().to_owned(),
                    branch: repo.default_branch().to_owned(),
                    open: false,
                })
            })?;
            let branch = format!("wt/{}", instance.name().as_str());
            let path = instance.worktree(root, repo.name());
            let in_the_way = |reason: String| {
                Error::Bare(BareError::WorktreeInTheWay {
                    repo: repo.name().as_str().to_owned(),
                    path: path.clone(),
                    reason,
                    retry: RETRY,
                })
            };
            // The entry of a worktree whose directory is gone is stale, so it is forgotten, and the worktree is made again.
            let listed = match bare.forget_stale_at(&path, &base)? {
                Listed::StaleDetached(head) => {
                    return Err(Error::Bare(BareError::stale_detached(
                        repo.name().as_str(),
                        &path,
                        head.as_str(),
                        &format!("origin/{}", repo.default_branch()),
                        RETRY,
                    )));
                }
                Listed::Live(worktree) => Some(worktree),
                Listed::Free => None,
            };
            let sha = match listed {
                Some(worktree) => {
                    if fs::check_dir(&path).is_err() {
                        return Err(in_the_way(
                            "git lists a worktree there, but its directory is missing or not a plain directory, and git keeps the entry, for example because it is locked".to_owned(),
                        ));
                    }
                    let expected = format!("refs/heads/{branch}");
                    let head = match worktree.head {
                        Some(head) if worktree.branch.as_deref() == Some(expected.as_str()) => head,
                        _ => {
                            return Err(in_the_way(format!(
                                "a worktree that is not on the branch {} is there",
                                quote(&branch)
                            )));
                        }
                    };
                    if !bare.is_ancestor(head.as_str(), &base)? {
                        return Err(in_the_way(format!(
                            "the worktree there has commits that {} does not have",
                            quote(&clip(&format!("origin/{}", repo.default_branch()), CLIP))
                        )));
                    }
                    head
                }
                None => {
                    if taken(&path)? {
                        return Err(in_the_way(
                            "something that is not a worktree of the repo is there".to_owned(),
                        ));
                    }
                    bare.add_worktree(
                        &path,
                        &branch,
                        &sha,
                        &format!("origin/{}", repo.default_branch()),
                    )?;
                    sha
                }
            };
            instance.lock.add_sha(repo.name().clone(), sha);
            instance.save(root)?;
        }
    }
    Ok(())
}

/// Step 11, the first part: what an earlier run left of a bare that it was removing is removed.
fn remove_leftovers(root: &Path) -> Result<(), Error> {
    let dir = root.join("repos");
    let entries = fs::list_dir(&dir).map_err(|err| Error::dir("list", &dir, err))?;
    for (entry, kind) in entries {
        if kind == Kind::Dir
            && let Some(repo) = Bare::leftover_repo(&entry)
        {
            output::notice(&format!(
                "the entry {} of repos/ is what a stopped run left of the bare of the repo {}, and it is removed",
                quote(&entry.to_string_lossy()),
                quote(repo.as_str())
            ));
            Bare::new(root, &repo, RETRY).remove_leftover()?;
        }
    }
    Ok(())
}

/// Step 11, the second part: the worktrees of the removed repos are taken out of every instance, then the bare is removed and the repo is taken out of every instance.lock. What step 8 checked is checked again before anything of the repo is removed and again before its bare is, since fetching and the other repos take time. The lock keeps the commit that each worktree was made from until the last check has passed, since a stop there must leave those commits counted as saved.
fn remove_repos(root: &Path, removed: &[Name], instances: &mut [Instance]) -> Result<(), Error> {
    for repo in removed {
        let bare = Bare::new(root, repo, RETRY);
        let mut found = Unsaved::default();
        look_for_unsaved(root, repo, instances, &mut found)?;
        found.stop(false)?;
        let mut worktrees_removed = false;
        for instance in instances.iter() {
            let worktree = instance.worktree(root, repo);
            if exists(&worktree)? {
                if !bare.remove_worktree(&worktree)? {
                    return Err(Error::VerbUp(InternalUpError::UnsavedWork {
                        dirty: vec![(
                            repo.as_str().to_owned(),
                            instance.name().as_str().to_owned(),
                        )],
                        unpushed: Vec::new(),
                        worktrees: Vec::new(),
                        worktrees_removed,
                    }));
                }
                worktrees_removed = true;
            }
        }
        bare.prune_worktrees()?;
        let mut found = Unsaved::default();
        if bare.has_unpushed(&bases(instances, repo).iter().collect::<Vec<_>>())? {
            found.unpushed.push(repo.as_str().to_owned());
        }
        for worktree in bare.worktrees()? {
            found
                .worktrees
                .push((repo.as_str().to_owned(), worktree.path));
        }
        found.stop(worktrees_removed)?;
        for instance in instances.iter_mut() {
            if instance.lock.remove(repo) {
                instance.save(root)?;
            }
        }
        bare.remove()?;
    }
    Ok(())
}

/// Step 12: the workspace.yaml that was applied is kept in `.wd/` for the verbs that read the repos of the workspace, as the bytes of the commit.
fn copy_workspace_yaml(root: &Path, bytes: &[u8]) -> Result<(), Error> {
    let dir = root.join(".wd");
    fs::ensure_dir(&dir).map_err(|err| Error::dir("create", &dir, err))?;
    let path = dir.join("workspace.yaml");
    fs::write_replace(&path, bytes, COPY_MODE).map_err(|err| Error::write(&path, err))
}

/// Step 9: each repo of workspace.yaml has its bare with the origin that workspace.yaml gives, fetched, and with the hooks. The bare of the control has been made and fetched by steps 4 and 5, so only its hooks remain.
fn set_up_bares(root: &Path, declared: &Workspace, control: &Bare) -> Result<(), Error> {
    for repo in declared.repos() {
        if repo.name() == declared.control() {
            control.set_hooks_path(HOOKS)?;
            continue;
        }
        let bare = Bare::new(root, repo.name(), RETRY);
        if let Origin::Differs(found) = bare.ensure(repo.url())? {
            return Err(Error::VerbUp(InternalUpError::RepoOriginDiffers {
                repo: repo.name().as_str().to_owned(),
                expected: repo.url().identifier().to_owned(),
                found,
            }));
        }
        bare.fetch(repo.url())?;
        bare.set_hooks_path(HOOKS)?;
    }
    Ok(())
}

/// Step 7: workspace.yaml of the commit passes validate and is the workspace that the arguments name.
fn read_workspace(control: &Bare, args: &Args) -> Result<(Workspace, Vec<u8>), Error> {
    let bytes = control.workspace_yaml(&args.sha)?;
    let workspace = workspace::read(&bytes).map_err(|problems| {
        Error::VerbUp(InternalUpError::WorkspaceInvalid {
            sha: args.sha.as_str().to_owned(),
            problems,
        })
    })?;
    let differs = |reason: String| {
        Error::VerbUp(InternalUpError::WorkspaceDiffers {
            sha: args.sha.as_str().to_owned(),
            reason,
        })
    };
    if *workspace.name() != args.name {
        return Err(differs(format!(
            "its name is {}, not {}",
            quote(workspace.name().as_str()),
            quote(args.name.as_str())
        )));
    }
    if *workspace.control() != args.control {
        return Err(differs(format!(
            "its control is {}, not {}",
            quote(workspace.control().as_str()),
            quote(args.control.as_str())
        )));
    }
    if workspace.control_url().identifier() != args.control_url.identifier() {
        return Err(differs(format!(
            "the url of its control gives the identifier {}, not {}",
            quote(workspace.control_url().identifier()),
            quote(args.control_url.identifier())
        )));
    }
    Ok((workspace, bytes))
}

fn parse(parser: &mut lexopt::Parser) -> Result<Args, Error> {
    let name = argument(parser, "<name>")?;
    let sha = argument(parser, "<SHA>")?;
    let control = argument(parser, "<control repo>")?;
    let control_url = argument(parser, "<control URL>")?;
    if let Some(arg) = parser.next()? {
        return Err(arg.unexpected().into());
    }
    Ok(Args {
        name: Name::parse(&name).map_err(|reason| bad("<name>", reason))?,
        sha: CommitId::parse(&sha).map_err(|reason| bad("<SHA>", reason))?,
        control: Name::parse(&control).map_err(|reason| bad("<control repo>", reason))?,
        control_url: RepoUrl::parse(&control_url).map_err(|reason| bad("<control URL>", reason))?,
    })
}

fn bad(what: &'static str, reason: String) -> Error {
    Error::VerbUp(InternalUpError::BadArgument { what, reason })
}

/// The next argument, which must be UTF-8.
fn argument(parser: &mut lexopt::Parser, what: &'static str) -> Result<String, Error> {
    use lexopt::prelude::*;

    match parser.next()? {
        Some(Value(value)) => value.into_string().map_err(|value| {
            bad(
                what,
                format!("{} is not valid UTF-8", quote(&value.to_string_lossy())),
            )
        }),
        Some(arg) => Err(arg.unexpected().into()),
        None => Err(Error::VerbUp(InternalUpError::MissingArgument { what })),
    }
}

/// Step 2: `git`, `gh` and `tmux` are in PATH, all of the missing named at once. `gh` is looked for outside the shims, since the shim is not the real one.
fn check_tools(path: &OsStr) -> Result<(), Error> {
    let missing: Vec<&'static str> = TOOLS
        .into_iter()
        .filter(|tool| {
            // An empty path to skip leaves nothing out, as only gh has a shim.
            let skip = if *tool == "gh" { SHIMS } else { "" };
            executable::find_all(tool, path, Path::new(skip)).is_empty()
        })
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Error::VerbUp(InternalUpError::ToolsMissing {
            names: missing,
        }))
    }
}

/// Step 2, the second part: the git of the container is at least `MIN_GIT`.
fn check_git_version() -> Result<(), Error> {
    let unreadable = |reason: String| {
        Error::VerbUp(InternalUpError::GitVersionUnreadable {
            reason,
            minimum: MIN_GIT,
        })
    };
    // The version does not depend on the directory, so any that exists will do.
    let out =
        process::container_git(Path::new("/"), &[OsStr::new("--version")]).map_err(|err| {
            Error::GitSpawn {
                reason: err.to_string(),
            }
        })?;
    if !out.status.success() {
        return Err(unreadable(format!("failed with {}", out.status)));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or_default().trim();
    match git_version::parse(line) {
        Some(version) if version >= MIN_GIT => Ok(()),
        Some(_) => Err(Error::VerbUp(InternalUpError::GitTooOld {
            printed: line.to_owned(),
            minimum: MIN_GIT,
        })),
        None => Err(unreadable(format!("printed {}", quote(&clip(line, CLIP))))),
    }
}

/// Step 3: something answers at the token socket, which is gone when the issuer on the host was restarted.
fn check_socket() -> Result<(), Error> {
    let socket = token::container_socket();
    fs::connect(&socket).map(drop).map_err(|err| {
        Error::VerbUp(InternalUpError::SocketGone {
            socket,
            reason: format!("cannot connect: {err}"),
        })
    })
}
