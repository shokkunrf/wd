//! The containers of the compose project of a workspace, told apart by whether they belong to this root.

use crate::docker::error::DockerError;
use crate::docker::{self, Container};
use crate::error::Error;
use crate::name::Name;
use crate::record::Record;
use crate::root::Root;

/// A container of this root whose labels passed as a record.
pub struct Own {
    container: Container,
    record: Record,
}

impl Own {
    pub fn container(&self) -> &Container {
        &self.container
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn into_parts(self) -> (Container, Record) {
        (self.container, self.record)
    }
}

/// The containers of the project `wd-<name>`, stopped ones included, split into the ones whose working directory is `.devcontainer/` of this root's workspace and the others, which belong to a workspace of the same name in another place.
pub fn split(root: &Root, name: &Name) -> Result<(Vec<Container>, Vec<Container>), Error> {
    let expected = root.workdir(name).to_string_lossy().into_owned();
    Ok(docker::project_containers(&name.project())?
        .into_iter()
        .partition(|container| container.working_dir.is(&expected)))
}

/// The running container of this root, or a stop when there is none, since the commands that need one never start it. Only the state and the working directory are used, so a label of a record that is broken does not stop it.
pub fn running(root: &Root, name: &Name) -> Result<Container, Error> {
    let (own, _other) = split(root, name)?;
    own.into_iter().find(Container::is_running).ok_or_else(|| {
        Error::Docker(DockerError::NoRunningContainer {
            name: name.as_str().to_owned(),
        })
    })
}

/// Reads the labels of each container as a record, as every read of a record does. A container whose labels fail is returned with the first label that fails.
pub fn read_records(containers: Vec<Container>) -> (Vec<Own>, Vec<(Container, &'static str)>) {
    let mut checked = Vec::new();
    let mut broken = Vec::new();
    for container in containers {
        match container.record() {
            Ok(record) => checked.push(Own { container, record }),
            Err(invalid) => broken.push((container, invalid.label)),
        }
    }
    (checked, broken)
}

/// Like `read_records`, and stops at the containers that fail.
pub fn checked(name: &Name, containers: Vec<Container>) -> Result<Vec<Own>, Error> {
    let (checked, broken) = read_records(containers);
    if broken.is_empty() {
        return Ok(checked);
    }
    Err(Error::Docker(DockerError::ContainerRecordBroken {
        name: name.as_str().to_owned(),
        containers: broken
            .into_iter()
            .map(|(container, label)| (container.id, label))
            .collect(),
    }))
}
