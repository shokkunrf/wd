//! The containers of the project of a workspace, which belong to this root or to a workspace of the same name in another place.

use crate::docker::{self, Container};
use crate::error::{Error, Recreate};
use crate::name::Name;
use crate::record::Record;
use crate::root::Root;

/// A container of this root whose labels passed as a record.
pub(super) struct Own {
    container: Container,
    record: Record,
}

/// The containers of the project `wd-<name>` whose working directory is `.devcontainer/` of this root's workspace. A container of another place stops `up`; `new` says that the workspace is new, so that another name can be given.
pub(super) fn of_this_root(root: &Root, name: &Name, new: bool) -> Result<Vec<Own>, Error> {
    let expected = root.workdir(name).to_string_lossy().into_owned();
    let (own, other): (Vec<Container>, Vec<Container>) =
        docker::project_containers(&format!("wd-{}", name.as_str()))?
            .into_iter()
            .partition(|container| container.working_dir.is(&expected));
    if other.is_empty() {
        return checked(name, own);
    }
    Err(Error::OtherPlace {
        name: name.as_str().to_owned(),
        expected,
        containers: other
            .into_iter()
            .map(|container| (container.id, container.working_dir))
            .collect(),
        new,
    })
}

/// Checks the labels of each container as a record, as every read of a record does, and stops at the ones that fail.
fn checked(name: &Name, containers: Vec<Container>) -> Result<Vec<Own>, Error> {
    let mut checked = Vec::new();
    let mut broken = Vec::new();
    for container in containers {
        match container.record() {
            Ok(record) => checked.push(Own { container, record }),
            Err(invalid) => broken.push((container.id, invalid.label)),
        }
    }
    if broken.is_empty() {
        return Ok(checked);
    }
    Err(Error::ContainerRecordBroken {
        name: name.as_str().to_owned(),
        containers: broken,
    })
}

/// What step 10 compares the containers of this root with.
pub(super) struct Generated<'a> {
    pub name: &'a Name,
    pub hash: &'a str,
    /// The identity of the record before this `up` rewrote it, when `--identity` gave another one.
    pub changed_from: Option<&'a Name>,
    pub identity: &'a Name,
    /// The `--workspace-folder` and `--config` of the devcontainer CLI.
    pub folder: String,
    pub config: String,
}

/// Stops when a container of this root was made from other generated files or with another identity, since only `down` and `up` recreate a container. A stopped container is judged like a running one.
pub(super) fn match_generated(own: &[Own], generated: &Generated) -> Result<(), Error> {
    if own.is_empty() {
        return Ok(());
    }
    let describe = |containers: &[&Own]| Recreate {
        name: generated.name.as_str().to_owned(),
        running: containers.iter().any(|own| own.container.is_running()),
        containers: containers
            .iter()
            .map(|own| (own.container.id.clone(), own.container.state.clone()))
            .collect(),
        folder: generated.folder.clone(),
        config: generated.config.clone(),
    };
    if let Some(recorded) = generated.changed_from {
        let other: Vec<&Own> = own
            .iter()
            .filter(|own| own.record.identity != *generated.identity)
            .collect();
        if !other.is_empty() {
            let mut made_with: Vec<String> = Vec::new();
            for own in &other {
                let identity = own.record.identity.as_str();
                if !made_with.iter().any(|seen| seen == identity) {
                    made_with.push(identity.to_owned());
                }
            }
            return Err(Error::IdentityChanged {
                recorded: recorded.as_str().to_owned(),
                given: generated.identity.as_str().to_owned(),
                made_with,
                recreate: Box::new(describe(&other)),
            });
        }
    }
    let differing: Vec<&Own> = own
        .iter()
        .filter(|own| own.record.hash != generated.hash)
        .collect();
    if differing.is_empty() {
        return Ok(());
    }
    Err(Error::Differs {
        recreate: Box::new(describe(&differing)),
    })
}
