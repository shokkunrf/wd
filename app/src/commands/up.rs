//! `wd up <URL | name>`: brings a workspace up on the host.

mod containers;
pub mod error;
mod features;
mod generate;
mod inspect;
mod internal_up;
mod jsonc;
mod materialize;
mod precheck;
mod sha256;
mod start;

use crate::args::{self, Target, utf8};
use crate::commands::up::error::UpError;
use crate::control::ControlCopy;
use crate::control::error::Closing;
use crate::control::error::ControlError;
use crate::error::Error;
use crate::exec::Place;
use crate::location::Runs;
use crate::name::Name;
use crate::repo_url::RepoUrl;
use crate::root::{self, Root};
use crate::scan;
use crate::token;
use crate::workspace::{self, Workspace};

pub const RUNS: Runs = Runs::Host;

#[derive(Debug)]
struct Args {
    target: String,
    identity: Option<Name>,
    name: Option<Name>,
}

/// How `wd up` found out whether the workspace is brought up, which decides how its name is chosen.
enum Existing {
    /// The record of the workspace that the control already has.
    Found(scan::Found),
    /// A first bring-up, with the name that `--name` asked for and every workspace there is.
    No {
        asked: Option<Name>,
        all: Vec<scan::Found>,
    },
}

/// What step 1 decided: the control, the workspace and the identity.
struct Entry {
    url: RepoUrl,
    existing: Existing,
    identity: Name,
}

/// `parser` has consumed the command name.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args = parse(parser)?;
    let target = args::target(&args.target)?;
    if matches!(target, Target::Name(_)) && args.name.is_some() {
        return Err(Error::Up(UpError::NameWithName));
    }
    let root = root::resolve()?;
    let entry = match target {
        Target::Url(url) => by_url(&root, url, args.name, args.identity)?,
        Target::Name(name) => by_name(&root, &name, args.identity)?,
    };
    bring_up(&root, entry)
}

/// Finds out from the records of every workspace whether the control of `url` is brought up.
fn by_url(
    root: &Root,
    url: RepoUrl,
    asked: Option<Name>,
    identity: Option<Name>,
) -> Result<Entry, Error> {
    let all = scan::run(root)?;
    let found = all
        .iter()
        .find(|found| found.record().control() == url.identifier())
        .cloned();
    if let (Some(given), Some(found)) = (&asked, &found)
        && given != found.name()
    {
        return Err(Error::Up(UpError::AlreadyMaterialized {
            name: found.name().as_str().to_owned(),
        }));
    }
    let identity = match (identity, &found) {
        (Some(identity), _) => identity,
        (None, Some(found)) => found.record().identity().clone(),
        (None, None) => {
            return Err(Error::Up(UpError::IdentityRequired {
                url: url.as_str().to_owned(),
            }));
        }
    };
    let existing = match found {
        Some(found) => Existing::Found(found),
        None => Existing::No { asked, all },
    };
    Ok(Entry {
        url,
        existing,
        identity,
    })
}

/// Reads the record of the workspace `name` alone, so that other workspaces may be broken.
fn by_name(root: &Root, name: &Name, identity: Option<Name>) -> Result<Entry, Error> {
    let found = scan::one(root, name)?;
    let control = found.record().control().to_owned();
    let place =
        RepoUrl::parse(&format!("https://{control}")).map_err(|reason| Error::NoRecord {
            name: name.as_str().to_owned(),
            reason,
        })?;
    let Some(url) = ControlCopy::origin_url(root, &place)? else {
        return Err(Error::Up(UpError::ControlCopyMissing {
            name: name.as_str().to_owned(),
            control,
        }));
    };
    let identity = identity.unwrap_or_else(|| found.record().identity().clone());
    Ok(Entry {
        url,
        existing: Existing::Found(found),
        identity,
    })
}

fn bring_up(root: &Root, entry: Entry) -> Result<(), Error> {
    let Entry {
        url,
        existing,
        identity,
    } = entry;
    let (auth, entry) = precheck::run(&identity, &url)?;
    let new = matches!(existing, Existing::No { .. });
    let changed_from = match &existing {
        Existing::Found(found) if *found.record().identity() != identity => {
            Some(found.record().identity().clone())
        }
        _ => None,
    };
    let copy = if !new && ControlCopy::is_made(root, &url)? {
        ControlCopy::open(root, url, auth)?
    } else {
        ControlCopy::create(root, url, auth)?
    };
    copy.fetch()?;
    let head = copy.workspace_yaml().map_err(|err| match &existing {
        Existing::Found(found) => err.brought_up_as(closing(root, found.name())),
        Existing::No { .. } => err,
    })?;
    let devcontainer = copy.devcontainer(&head.sha)?;
    let workspace = read_workspace(copy.url(), &head.workspace_yaml)?;
    let checked = inspect::check(&devcontainer.json).map_err(|problems| {
        Error::Up(UpError::ControlDevcontainerJson {
            url: copy.url().as_str().to_owned(),
            problems,
        })
    })?;
    same_control(copy.url(), &workspace)?;
    let call_name = match existing {
        Existing::Found(found) => {
            if found.record().name() != workspace.name() {
                return Err(Error::Up(UpError::NameChanged {
                    recorded: found.record().name().as_str().to_owned(),
                    current: workspace.name().as_str().to_owned(),
                    closing: Box::new(closing(root, found.name())),
                }));
            }
            found.name().clone()
        }
        Existing::No { asked, all } => {
            let name = asked.unwrap_or_else(|| workspace.name().clone());
            unused_name(&name, &all)?;
            name
        }
    };
    let own = containers::of_this_root(root, &call_name, new)?;
    let workspace_dir = root.workspaces().join(call_name.as_str());
    let workdir = root.workdir(&call_name);
    let place = Place::of(root, &call_name);
    let socket = token::socket_path().map_err(|reason| Error::Filesystem {
        action: "find",
        path: "$XDG_RUNTIME_DIR/wd/token.sock".into(),
        reason,
    })?;
    let resolved = generate::Resolved {
        call_name: call_name.clone(),
        control: copy.url().identifier().to_owned(),
        identity: identity.clone(),
        login: entry.login().to_owned(),
        email: entry.email().to_owned(),
        socket,
        workdir,
    };
    let generated = generate::run(
        &workspace,
        &resolved,
        &checked,
        &devcontainer.files,
        devcontainer.lock.as_ref(),
    )?;
    materialize::run(&workspace_dir, &generated, own.is_empty())?;
    containers::match_generated(
        &own,
        &containers::Generated {
            name: call_name.clone(),
            hash: generated.hash.clone(),
            changed_from: changed_from.clone(),
            identity: identity.clone(),
            folder: place.folder.to_string_lossy().into_owned(),
            config: place.config.to_string_lossy().into_owned(),
        },
    )?;
    start::run(&call_name, &place)?;
    internal_up::run(
        &call_name,
        &place,
        &internal_up::Call {
            name: workspace.name().clone(),
            sha: head.sha.clone(),
            control: workspace.control().clone(),
            control_url: workspace.control_url().clone(),
        },
    )
}

/// How the messages that stop up tell to close the workspace `name` by hand.
fn closing(root: &Root, name: &Name) -> Closing {
    Closing {
        name: name.as_str().to_owned(),
        workdir: root.workdir(name).to_string_lossy().into_owned(),
        enter: Place::of(root, name).command_line(&["sh"]),
    }
}

/// Checks that no workspace has `name`. The scan made every entry of `workspaces/` a workspace of some control.
fn unused_name(name: &Name, all: &[scan::Found]) -> Result<(), Error> {
    match all.iter().find(|found| found.name() == name) {
        Some(found) => Err(Error::Up(UpError::NameTaken {
            name: name.as_str().to_owned(),
            control: found.record().control().to_owned(),
        })),
        None => Ok(()),
    }
}

/// Checks workspace.yaml of the control as validate does.
fn read_workspace(url: &RepoUrl, bytes: &[u8]) -> Result<Workspace, Error> {
    workspace::read(bytes).map_err(|problems| {
        Error::Control(ControlError::ControlWorkspace {
            url: url.as_str().to_owned(),
            problems,
        })
    })
}

/// Checks that `control` of workspace.yaml names the control that `url` gives.
fn same_control(url: &RepoUrl, workspace: &Workspace) -> Result<(), Error> {
    let control_url = workspace.control_url();
    if control_url.identifier() == url.identifier() {
        return Ok(());
    }
    Err(Error::Up(UpError::ControlMismatch {
        url: url.as_str().to_owned(),
        url_id: url.identifier().to_owned(),
        control: workspace.control().as_str().to_owned(),
        control_url: control_url.as_str().to_owned(),
        control_id: control_url.identifier().to_owned(),
    }))
}

fn parse(parser: &mut lexopt::Parser) -> Result<Args, Error> {
    use lexopt::prelude::*;

    let mut target = None;
    let mut identity = None;
    let mut name = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Long("identity") if identity.is_some() => {
                return Err(Error::Repeated {
                    option: "--identity",
                });
            }
            Long("identity") => {
                let value = utf8(parser.value()?, "the value of --identity")?;
                identity = Some(
                    Name::parse(&value)
                        .map_err(|reason| Error::Up(UpError::BadIdentity { reason }))?,
                );
            }
            Long("name") if name.is_some() => {
                return Err(Error::Repeated { option: "--name" });
            }
            Long("name") => {
                let value = utf8(parser.value()?, "the value of --name")?;
                name = Some(
                    Name::parse(&value).map_err(|reason| Error::Up(UpError::BadName { reason }))?,
                );
            }
            Value(value) if target.is_none() => {
                target = Some(utf8(value, "the argument of wd up")?);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    Ok(Args {
        target: target.ok_or(Error::Up(UpError::MissingTarget))?,
        identity,
        name,
    })
}
