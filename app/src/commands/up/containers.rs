//! Steps 7 and 10: up stops when a container that is already there is of another place, or was made from other generated files or with another identity.

use crate::commands::up::error::Recreate;
use crate::commands::up::error::UpError;
use crate::containers::{self, Own};
use crate::error::Error;
use crate::name::Name;
use crate::root::Root;

/// The containers of the project `wd-<name>` whose working directory is `.devcontainer/` of this root's workspace. A container of another place stops `up`; `new` says that the workspace is new, so that another name can be given.
pub(super) fn of_this_root(root: &Root, name: &Name, new: bool) -> Result<Vec<Own>, Error> {
    let (own, other) = containers::split(root, name)?;
    if other.is_empty() {
        return containers::checked(name, own);
    }
    Err(Error::Up(UpError::OtherPlace {
        name: name.as_str().to_owned(),
        expected: root.workdir(name).to_string_lossy().into_owned(),
        containers: other
            .into_iter()
            .map(|container| (container.id, container.working_dir))
            .collect(),
        new,
    }))
}

/// What step 10 compares the containers of this root with.
pub(super) struct Generated {
    pub name: Name,
    pub hash: String,
    /// The identity of the record before this `up` rewrote it, when `--identity` gave another one.
    pub changed_from: Option<Name>,
    pub identity: Name,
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
        running: containers.iter().any(|own| !own.container().is_stopped()),
        enter: containers.iter().any(|own| own.container().is_running()),
        containers: containers
            .iter()
            .map(|own| (own.container().id.clone(), own.container().state.clone()))
            .collect(),
        folder: generated.folder.clone(),
        config: generated.config.clone(),
    };
    if let Some(recorded) = &generated.changed_from {
        let other: Vec<&Own> = own
            .iter()
            .filter(|own| *own.record().identity() != generated.identity)
            .collect();
        if !other.is_empty() {
            let mut made_with: Vec<String> = Vec::new();
            for own in &other {
                let identity = own.record().identity().as_str();
                if !made_with.iter().any(|seen| seen == identity) {
                    made_with.push(identity.to_owned());
                }
            }
            return Err(Error::Up(UpError::IdentityChanged {
                recorded: recorded.as_str().to_owned(),
                given: generated.identity.as_str().to_owned(),
                made_with,
                recreate: Box::new(describe(&other)),
            }));
        }
    }
    let differing: Vec<&Own> = own
        .iter()
        .filter(|own| own.record().hash() != generated.hash)
        .collect();
    if differing.is_empty() {
        return Ok(());
    }
    Err(Error::Up(UpError::Differs {
        recreate: Box::new(describe(&differing)),
    }))
}
