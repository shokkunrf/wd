//! `wd up <URL> --identity <key>`: brings a workspace up on the host.

mod features;
mod generate;
mod inspect;
mod jsonc;
mod materialize;
mod precheck;
mod sha256;

use std::ffi::OsString;

use crate::control::ControlCopy;
use crate::error::Error;
use crate::location::Runs;
use crate::name::Name;
use crate::repo_url::RepoUrl;
use crate::root;
use crate::scan;
use crate::token;
use crate::workspace::{self, Failure, Workspace};
use crate::yaml;

pub const RUNS: Runs = Runs::Host;

#[derive(Debug)]
struct Args {
    target: String,
    identity: Option<Name>,
    name: Option<Name>,
}

/// `parser` has consumed the command name.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args = parse(parser)?;
    let url = target(&args.target)?;
    let root = root::resolve()?;
    let all = scan::run(&root)?;
    let existing = all
        .iter()
        .find(|found| found.record().control() == url.identifier())
        .cloned();
    if let (Some(given), Some(found)) = (&args.name, &existing)
        && given != found.name()
    {
        return Err(Error::AlreadyMaterialized {
            name: found.name().as_str().to_owned(),
        });
    }
    let identity = match (args.identity, &existing) {
        (Some(identity), _) => identity,
        (None, Some(found)) => found.record().identity().clone(),
        (None, None) => {
            return Err(Error::IdentityRequired {
                url: url.as_str().to_owned(),
            });
        }
    };
    let (auth, entry) = precheck::run(&identity, &url)?;
    let copy = if existing.is_some() && ControlCopy::is_made(&root, &url)? {
        ControlCopy::open(&root, url, auth)?
    } else {
        ControlCopy::create(&root, url, auth)?
    };
    copy.fetch()?;
    let head = copy.workspace_yaml().map_err(|err| match &existing {
        Some(found) => err.brought_up_as(found.name().as_str()),
        None => err,
    })?;
    let devcontainer = copy.devcontainer(&head.sha)?;
    let workspace = read_workspace(copy.url(), &head.workspace_yaml)?;
    let checked =
        inspect::check(&devcontainer.json).map_err(|problems| Error::ControlDevcontainerJson {
            url: copy.url().as_str().to_owned(),
            problems,
        })?;
    same_control(copy.url(), &workspace)?;
    let call_name = match &existing {
        Some(found) => {
            if found.record().name() != workspace.name() {
                return Err(Error::NameChanged {
                    name: found.name().as_str().to_owned(),
                    recorded: found.record().name().as_str().to_owned(),
                    current: workspace.name().as_str().to_owned(),
                });
            }
            found.name().clone()
        }
        None => {
            let name = args.name.unwrap_or_else(|| workspace.name().clone());
            unused_name(&name, &all)?;
            name
        }
    };
    let workspace_dir = root.workspaces().join(call_name.as_str());
    let workdir = workspace_dir.join(".devcontainer");
    let socket = token::socket_path().map_err(|reason| Error::Filesystem {
        action: "find",
        path: "$XDG_RUNTIME_DIR/wd/token.sock".into(),
        reason,
    })?;
    let resolved = generate::Resolved {
        call_name,
        control: copy.url().identifier().to_owned(),
        identity,
        login: entry.login().to_owned(),
        email: entry.email().to_owned(),
        socket,
        workdir,
    };
    let generated = generate::run(&workspace, &resolved, &checked, &devcontainer.files)?;
    materialize::run(&workspace_dir, &generated)?;
    Ok(())
}

/// Checks that no workspace has `name`. The scan made every entry of `workspaces/` a workspace of some control.
fn unused_name(name: &Name, all: &[scan::Found]) -> Result<(), Error> {
    match all.iter().find(|found| found.name() == name) {
        Some(found) => Err(Error::NameTaken {
            name: name.as_str().to_owned(),
            control: found.record().control().to_owned(),
        }),
        None => Ok(()),
    }
}

/// Checks workspace.yaml of the control as validate does.
fn read_workspace(url: &RepoUrl, bytes: &[u8]) -> Result<Workspace, Error> {
    let failure = match yaml::parse(bytes) {
        Ok(root) => match workspace::check(&root) {
            Ok(workspace) => return Ok(workspace),
            Err(failure) => failure,
        },
        Err(error) => Failure::Yaml(error),
    };
    let problems = match failure {
        Failure::Yaml(error) => vec![error],
        Failure::Problems(problems) => problems,
    };
    Err(Error::ControlWorkspace {
        url: url.as_str().to_owned(),
        problems,
    })
}

/// Checks that `control` of workspace.yaml names the control that `url` gives.
fn same_control(url: &RepoUrl, workspace: &Workspace) -> Result<(), Error> {
    let control_url = workspace.control_url();
    if control_url.identifier() == url.identifier() {
        return Ok(());
    }
    Err(Error::ControlMismatch {
        url: url.as_str().to_owned(),
        url_id: url.identifier().to_owned(),
        control: workspace.control().as_str().to_owned(),
        control_url: control_url.as_str().to_owned(),
        control_id: control_url.identifier().to_owned(),
    })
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
                identity =
                    Some(Name::parse(&value).map_err(|reason| Error::BadIdentity { reason })?);
            }
            Long("name") if name.is_some() => {
                return Err(Error::Repeated { option: "--name" });
            }
            Long("name") => {
                let value = utf8(parser.value()?, "the value of --name")?;
                name = Some(Name::parse(&value).map_err(|reason| Error::BadName { reason })?);
            }
            Value(value) if target.is_none() => {
                target = Some(utf8(value, "the argument of wd up")?);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    Ok(Args {
        target: target.ok_or(Error::MissingTarget)?,
        identity,
        name,
    })
}

fn utf8(value: OsString, what: &'static str) -> Result<String, Error> {
    value
        .into_string()
        .map_err(|value| Error::NotUtf8 { what, value })
}

/// The control's URL; a workspace name is recognized only to say that it is not supported yet.
fn target(arg: &str) -> Result<RepoUrl, Error> {
    let url_reason = match RepoUrl::parse(arg) {
        Ok(url) => return Ok(url),
        Err(reason) => reason,
    };
    match Name::parse(arg) {
        Ok(_) => Err(Error::UpByName {
            name: arg.to_owned(),
        }),
        Err(name_reason) => Err(Error::NeitherUrlNorName {
            arg: arg.to_owned(),
            url_reason,
            name_reason,
        }),
    }
}
