//! `wd internal up <name> <SHA> <control repo> <control URL>`: sets up the shared bares and the instances of the workspace in the container.

use std::ffi::OsStr;
use std::path::Path;

use crate::bare::{Bare, Origin};
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::executable;
use crate::fs;
use crate::git_version;
use crate::location::{self, Runs};
use crate::name::Name;
use crate::output::quote;
use crate::process;
use crate::repo_url::RepoUrl;
use crate::token;
use crate::workspace::{self, Workspace};

pub const RUNS: Runs = Runs::Container;

/// The directory of the `gh` shim, which the real gh is looked for without.
const SHIMS: &str = "/usr/local/wd";
/// Where the container has the pre-push hook, which every bare uses as its hooks directory.
const HOOKS: &str = "/usr/local/wd/hooks";
const TOOLS: [&str; 3] = ["git", "gh", "tmux"];
/// The oldest git that has `git worktree list --porcelain -z`, as (major, minor).
const MIN_GIT: (u32, u32) = (2, 36);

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
        return Err(Error::NameDiffers {
            given: args.name.as_str().to_owned(),
            workspace: workspace.as_str().to_owned(),
        });
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    check_tools(&workspace, &path)?;
    check_git_version(&workspace)?;
    check_socket(&workspace)?;
    let root = location::container_root(&workspace);
    let control = control_bare(&root, &workspace, &args)?;
    let declared = read_workspace(&control, &args)?;
    set_up_bares(&root, &declared, &control)?;
    Ok(())
}

/// Steps 4 to 6: the bare of the control is there with the origin that the host gave, is fetched, and has the commit that the host read.
fn control_bare(root: &Path, workspace: &Name, args: &Args) -> Result<Bare, Error> {
    let bare = Bare::new(root, &args.control);
    if let Origin::Differs(found) = bare.ensure(&args.control_url)? {
        return Err(Error::ControlOriginDiffers {
            workspace: workspace.as_str().to_owned(),
            expected: args.control_url.identifier().to_owned(),
            found,
        });
    }
    bare.fetch(&args.control_url)?;
    if !bare.has_commit(&args.sha)? {
        return Err(Error::CommitMissing {
            workspace: workspace.as_str().to_owned(),
            sha: args.sha.as_str().to_owned(),
        });
    }
    Ok(bare)
}

/// Step 9: each repo of workspace.yaml has its bare with the origin that workspace.yaml gives, fetched, and with the hooks. The bare of the control has been made and fetched by steps 4 and 5, so only its hooks remain.
fn set_up_bares(root: &Path, declared: &Workspace, control: &Bare) -> Result<(), Error> {
    for repo in declared.repos() {
        if repo.name() == declared.control() {
            control.set_hooks_path(HOOKS)?;
            continue;
        }
        let bare = Bare::new(root, repo.name());
        if let Origin::Differs(found) = bare.ensure(repo.url())? {
            return Err(Error::RepoOriginDiffers {
                repo: repo.name().as_str().to_owned(),
                expected: repo.url().identifier().to_owned(),
                found,
            });
        }
        bare.fetch(repo.url())?;
        bare.set_hooks_path(HOOKS)?;
    }
    Ok(())
}

/// Step 7: workspace.yaml of the commit passes validate and is the workspace that the arguments name.
fn read_workspace(control: &Bare, args: &Args) -> Result<Workspace, Error> {
    let bytes = control.workspace_yaml(&args.sha)?;
    let workspace = workspace::read(&bytes).map_err(|problems| Error::WorkspaceInvalid {
        sha: args.sha.as_str().to_owned(),
        problems,
    })?;
    let differs = |reason: String| Error::WorkspaceDiffers {
        sha: args.sha.as_str().to_owned(),
        reason,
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
    Ok(workspace)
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
    Error::BadArgument { what, reason }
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
        None => Err(Error::MissingArgument { what }),
    }
}

/// Step 2: `git`, `gh` and `tmux` are in PATH, all of the missing named at once. `gh` is looked for outside the shims, since the shim is not the real one.
fn check_tools(workspace: &Name, path: &OsStr) -> Result<(), Error> {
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
        Err(Error::ToolsMissing {
            workspace: workspace.as_str().to_owned(),
            names: missing,
        })
    }
}

/// Step 2, the second part: the git of the container is at least `MIN_GIT`.
fn check_git_version(workspace: &Name) -> Result<(), Error> {
    let unreadable = |reason: String| Error::GitVersionUnreadable {
        workspace: workspace.as_str().to_owned(),
        reason,
        minimum: MIN_GIT,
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
        Some(_) => Err(Error::GitTooOld {
            workspace: workspace.as_str().to_owned(),
            printed: line.to_owned(),
            minimum: MIN_GIT,
        }),
        None => Err(unreadable(format!("printed {}", quote(line)))),
    }
}

/// Step 3: something answers at the token socket, which is gone when the issuer on the host was restarted.
fn check_socket(workspace: &Name) -> Result<(), Error> {
    let socket = token::container_socket();
    fs::connect(&socket)
        .map(drop)
        .map_err(|err| Error::SocketGone {
            workspace: workspace.as_str().to_owned(),
            socket,
            reason: format!("cannot connect: {err}"),
        })
}
