//! The errors of docker and of the containers that it lists.

use std::fmt;

use crate::error::block;
use crate::output::{Untrusted, escape, quote};

#[derive(Debug)]
pub enum DockerError {
    /// The labels of a container of the workspace do not form a record.
    ContainerRecordBroken {
        name: String,
        /// The ID of each container and the first label that fails.
        containers: Vec<(Untrusted, &'static str)>,
    },
    /// docker cannot be run to list the containers of a project.
    DockerSpawn { reason: String },
    DockerFailed {
        status: String,
        stderr: Vec<Untrusted>,
    },
    /// docker listed containers in a form that wd cannot read.
    DockerOutput {
        /// The docker command that printed the lines, such as `ps`.
        command: &'static str,
        lines: Vec<Untrusted>,
    },
    /// The project of the workspace has no running container of this root.
    NoRunningContainer { name: String },
}

impl fmt::Display for DockerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DockerError::ContainerRecordBroken { name, containers } => {
                let mut labels: Vec<&str> = Vec::new();
                for (_, label) in containers {
                    if !labels.contains(label) {
                        labels.push(label);
                    }
                }
                write!(
                    f,
                    "the record on these containers of the workspace {} is broken; for each, the first label that fails:",
                    quote(name)
                )?;
                for label in labels {
                    let ids: Vec<Untrusted> = containers
                        .iter()
                        .filter(|(_, own)| *own == label)
                        .map(|(id, _)| id.clone())
                        .collect();
                    write!(f, "\n{label} is missing or malformed in:\n{}", block(&ids))?;
                }
                write!(
                    f,
                    "\nrun wd down {} --force, and then wd up {}",
                    escape(name),
                    escape(name)
                )
            }
            DockerError::DockerSpawn { reason } => write!(
                f,
                "cannot run docker to list the containers: {reason}; install docker"
            ),
            DockerError::DockerFailed { status, stderr } => {
                write!(
                    f,
                    "docker ps failed with {status}; check that docker is running and that this user can use it"
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits message:\n{}", block(stderr))?;
                }
                Ok(())
            }
            DockerError::DockerOutput { command, lines } => write!(
                f,
                "docker {command} printed lines that wd cannot read; its output:\n{}",
                block(lines)
            ),
            DockerError::NoRunningContainer { name } => write!(
                f,
                "the workspace {} has no running container of this root; run wd up {} first, which wd open does not do for you",
                quote(name),
                escape(name)
            ),
        }
    }
}
