//! `wd internal up <name> <SHA> <control repo> <control URL>`: sets up the shared bares and the instances of the workspace in the container.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::bare::error::BareError;
use crate::bare::{self, Bare, Lack, Listed, Origin, Worktree, same_path};
use crate::commands::internal::up::error::InternalUpError;
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::executable;
use crate::fs::{self, Kind};
use crate::git_version;
use crate::instance;
use crate::instance::error::InstanceError;
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, CLIP, clip, quote};
use crate::process;
use crate::repo_url::RepoUrl;
use crate::token;
use crate::workspace::{self, Agent, Repo, Workspace};

pub mod error;

pub const RUNS: Runs = Runs::Container;

/// The directory of the `gh` shim, which the real gh is looked for without.
const SHIMS: &str = "/usr/local/wd";
/// Where the container has the pre-push hook, which every bare uses as its hooks directory.
const HOOKS: &str = "/usr/local/wd/hooks";
/// The mode of the copy of workspace.yaml, which a verb of any user of the container reads.
const COPY_MODE: u32 = 0o644;
const TOOLS: [&str; 2] = ["git", "gh"];
/// The oldest git that has `git worktree list --porcelain -z`, as (major, minor).
const MIN_GIT: (u32, u32) = (2, 36);

/// The command that the user runs again after a stop.
const RETRY: &str = "wd up";
/// The most lines about worktrees that were not made, which leaves room for others in the lines that the host shows.
const TOLD_LINES: usize = 16;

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
    check_tools(&path, location::agent())?;
    check_git_version()?;
    check_socket()?;
    let root = location::container_root(&workspace);
    // Held to the end, so that an instance that is listed below is not one that another run is still making.
    let lock = Lock::take(&root)?;
    let control = control_bare(&root, &args)?;
    let (declared, bytes) = read_workspace(&control, &args)?;
    let listing = instance::list(&root)?;
    for skipped in &listing.skipped {
        output::notice(&format!(
            "the entry {} of instances/ is left alone: {}",
            skipped.name, skipped.reason
        ));
    }
    let removed = removed_repos(&root, &declared)?;
    check_saved(&root, &removed, &listing.instances)?;
    set_up_bares(&root, &declared, &control)?;
    add_worktrees(&lock, &root, &declared, &listing.instances)?;
    remove_repos(&lock, &root, &removed, &listing.instances)?;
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

/// Step 8, the second part: none of the removed repos has a change in a worktree, a commit that only the bare has, a worktree of the bare that is not one of the instances, or a locked worktree.
fn check_saved(root: &Path, removed: &[Name], instances: &[Name]) -> Result<(), Error> {
    let mut found = Unsaved::default();
    for repo in removed {
        look_for_unsaved(root, repo, instances, &mut found)?;
    }
    found.stop(false)
}

fn look_for_unsaved(
    root: &Path,
    repo: &Name,
    instances: &[Name],
    found: &mut Unsaved,
) -> Result<(), Error> {
    let bare = Bare::new(root, repo, RETRY);
    let listed = bare.worktrees()?;
    let mut known = Vec::new();
    for instance in instances {
        let worktree = instance::worktree(root, instance, repo);
        match bare::lack_at(&listed, &worktree) {
            None => {
                if bare.is_dirty(&worktree)? {
                    found
                        .dirty
                        .push((repo.as_str().to_owned(), instance.as_str().to_owned()));
                }
            }
            Some(Lack::Unfinished) => bare.check_unfinished(&worktree)?,
            Some(Lack::Absent | Lack::Gone) => check_free(root, repo, &listed, &worktree)?,
        }
        known.push(worktree);
    }
    if bare.has_unpushed()? {
        found.unpushed.push(repo.as_str().to_owned());
    }
    for worktree in listed {
        let of_instance = known.iter().any(|path| same_path(path, &worktree.path));
        if worktree.unfinished && of_instance {
            continue;
        }
        // A locked worktree stays whoever it is of, since git will not remove it, and a stop after other worktrees are removed would be a partial removal.
        if worktree.locked || (!worktree.prunable && !of_instance) {
            found
                .worktrees
                .push((repo.as_str().to_owned(), worktree.path));
        }
    }
    Ok(())
}

/// Stops when something is at `path`, where the bare of `repo` has no worktree that can be used, apart from an empty directory. `git worktree repair` is not told while the bare has an unfinished worktree, since it changes every worktree of the bare and would make what a person put there look unfinished.
fn check_free(root: &Path, repo: &Name, listed: &[Worktree], path: &Path) -> Result<(), Error> {
    if !instance::exists(path)? || matches!(fs::list_dir(path), Ok(entries) if entries.is_empty()) {
        return Ok(());
    }
    Err(Error::Bare(BareError::PathTaken {
        repo: repo.as_str().to_owned(),
        path: path.to_owned(),
        renamed_in: (!listed.iter().any(|worktree| worktree.unfinished)).then(|| root.to_owned()),
    }))
}

/// Removes the empty directory at `path`, if one is there, since git does not forget an entry while it is.
fn remove_empty(path: &Path) -> Result<(), Error> {
    match fs::remove_empty_dir(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(Error::Filesystem {
            action: "remove",
            path: path.to_owned(),
            reason: err.to_string(),
        }),
        _ => Ok(()),
    }
}

/// Step 10: the worktrees that the instances lack are made. One that cannot be made is told with why and does not stop the rest.
fn add_worktrees(
    lock: &Lock,
    root: &Path,
    declared: &Workspace,
    instances: &[Name],
) -> Result<(), Error> {
    let mut not_made = Vec::new();
    for repo in declared.repos() {
        let bare = Bare::new(root, repo.name(), RETRY);
        let listed = bare.worktrees()?;
        for instance in instances {
            let path = instance::worktree(root, instance, repo.name());
            let Some(lack) = bare::lack_at(&listed, &path) else {
                continue;
            };
            if let Err(err) = add_worktree(lock, root, &bare, repo, instance, &path, lack) {
                not_made.push(format!(
                    "the worktree of the repo {} in the instance {} was not made\n{}",
                    quote(repo.name().as_str()),
                    quote(instance.as_str()),
                    indented(&err)
                ));
            }
        }
    }
    tell(&not_made);
    Ok(())
}

fn indented(err: &Error) -> String {
    let lines: Vec<String> = err
        .to_string()
        .lines()
        .map(|line| format!("  {line}"))
        .collect();
    lines.join("\n")
}

/// Tells the first of the worktrees that were not made, in as many lines as the host shows, and counts the others.
fn tell(not_made: &[String]) {
    let mut lines = 0;
    for (at, text) in not_made.iter().enumerate() {
        lines += text.lines().count();
        if at > 0 && lines > TOLD_LINES {
            output::notice(&format!(
                "{} more worktrees were not made; fix these and run {RETRY} again to see them",
                not_made.len() - at
            ));
            return;
        }
        output::notice(text);
    }
}

/// Makes the worktree of `repo` in the instance at `path`, which it lacks for `lack`. The local branch of the instance is checked out where it is when it has commits that the start lacks.
fn add_worktree(
    lock: &Lock,
    root: &Path,
    bare: &Bare,
    repo: &Repo,
    instance: &Name,
    path: &Path,
    lack: Lack,
) -> Result<(), Error> {
    let start = instance::start(bare, repo, instance)?.ok_or_else(|| {
        Error::Instance(InstanceError::BaseMissing {
            repo: repo.name().as_str().to_owned(),
            branch: repo.default_branch().to_owned(),
            retry: None,
        })
    })?;
    if lack != Lack::Unfinished {
        check_free(root, repo.name(), &bare.worktrees()?, path)?;
        remove_empty(path)?;
    }
    // An unfinished one is discarded here too: the run that was making it has ended, since this one has the lock.
    match bare.forget_stale_at(lock, path, start.sha.as_str())? {
        Listed::Free => {}
        Listed::StaleDetached(head) => {
            return Err(Error::Bare(BareError::stale_detached(
                repo.name().as_str(),
                path,
                head.as_str(),
                &start.origin_ref,
                RETRY,
            )));
        }
        Listed::Live => {
            return Err(Error::Bare(BareError::WorktreeInTheWay {
                repo: repo.name().as_str().to_owned(),
                path: path.to_owned(),
                reason: "git lists a worktree there, but its directory is missing, and git keeps the entry, for example because it is locked".to_owned(),
                retry: RETRY,
            }));
        }
    }
    let branch = instance::branch(instance);
    let local = bare.local_branch(&branch, start.sha.as_str())?;
    bare.add_worktree(lock, path, &branch, &start.sha, &local)
}

/// Step 11: the worktrees of the removed repos are taken out of every instance, then the bare is removed. What step 8 checked is checked again before anything of the repo is removed and again before its bare is, since fetching and the other repos take time.
fn remove_repos(
    lock: &Lock,
    root: &Path,
    removed: &[Name],
    instances: &[Name],
) -> Result<(), Error> {
    for repo in removed {
        let bare = Bare::new(root, repo, RETRY);
        let mut found = Unsaved::default();
        look_for_unsaved(root, repo, instances, &mut found)?;
        found.stop(false)?;
        let mut worktrees_removed = false;
        let listed = bare.worktrees()?;
        for instance in instances {
            let worktree = instance::worktree(root, instance, repo);
            match bare::lack_at(&listed, &worktree) {
                None => {
                    if !bare.remove_worktree(lock, &worktree)? {
                        return Err(Error::VerbUp(InternalUpError::UnsavedWork {
                            dirty: vec![(repo.as_str().to_owned(), instance.as_str().to_owned())],
                            unpushed: Vec::new(),
                            worktrees: Vec::new(),
                            worktrees_removed,
                        }));
                    }
                    worktrees_removed = true;
                }
                Some(Lack::Unfinished) => bare.discard_unfinished(lock, &worktree)?,
                Some(Lack::Absent | Lack::Gone) => {
                    check_free(root, repo, &listed, &worktree)?;
                    remove_empty(&worktree)?;
                }
            }
        }
        bare.prune_worktrees(lock)?;
        let mut found = Unsaved::default();
        if bare.has_unpushed()? {
            found.unpushed.push(repo.as_str().to_owned());
        }
        for worktree in bare.worktrees()? {
            found
                .worktrees
                .push((repo.as_str().to_owned(), worktree.path));
        }
        found.stop(worktrees_removed)?;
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

/// Step 2: `git` and `gh`, and `tmux` when wd starts the session of an agent, are in PATH, all of the missing named at once. `gh` is looked for outside the shims, since the shim is not the real one.
fn check_tools(path: &OsStr, agent: Agent) -> Result<(), Error> {
    let missing: Vec<&'static str> = TOOLS
        .into_iter()
        .chain((agent == Agent::Claude).then_some("tmux"))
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
    let out = process::container_git(Path::new("/"), &[OsStr::new("--version")], Stdio::null())
        .map_err(|err| Error::GitSpawn {
            reason: err.to_string(),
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
