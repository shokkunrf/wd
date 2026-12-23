//! The errors of `wd down`.

use std::fmt;

use crate::error::block;
use crate::output::{Untrusted, escape, quote, quote_block};

/// A label of a network that is not the record's, with the network's value and the record's.
#[derive(Debug)]
pub struct LabelDiff {
    pub id: Untrusted,
    pub label: &'static str,
    pub network: Untrusted,
    pub record: String,
}

#[derive(Debug)]
pub enum DownError {
    /// `docker stop` or `docker rm` of a container did not succeed.
    DockerRemove {
        command: &'static str,
        id: Untrusted,
        reason: String,
        stderr: Vec<Untrusted>,
    },
    /// `wd down` found a container that is not stopped and was made from other generated files than the current ones.
    DownChanged {
        name: String,
        containers: Vec<Untrusted>,
        /// The command line that enters a container, when one of them is in the state `running`, which a paused or restarting one is not.
        enter: Option<String>,
    },
    /// A docker call for the network of the workspace did not succeed.
    DockerNetwork {
        command: &'static str,
        reason: String,
        stderr: Vec<Untrusted>,
    },
    /// The network of the workspace is this root's by its `wd.workdir`, but its `wd.control` or `wd.name` is not the record's.
    NetworkDiffers {
        name: String,
        workspace: String,
        labels: Vec<LabelDiff>,
    },
    /// Containers are connected to the network of the workspace.
    NetworkInUse {
        name: String,
        containers: Vec<Untrusted>,
    },
}

impl fmt::Display for DownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DownError::DockerRemove {
                command,
                id,
                reason,
                stderr,
            } => {
                write!(
                    f,
                    "docker {command} of the container {} failed: {reason}; the containers before it are removed, so fix the cause and run wd down again",
                    id.sanitized()
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits message:\n{}", block(stderr))?;
                }
                Ok(())
            }
            DownError::DownChanged {
                name,
                containers,
                enter,
            } => {
                writeln!(
                    f,
                    "the containers of the workspace {} that are not stopped were made from other generated files than the current ones\nwd cannot tell whether the repos that the new files drop hold work that is not saved, since it does not ask the container",
                    quote(name)
                )?;
                match enter {
                    Some(enter) => writeln!(
                        f,
                        "check inside a container that the work is saved, with: {enter}"
                    )?,
                    None => writeln!(
                        f,
                        "the containers are paused or restarting, so they cannot be entered; make one run with docker and check inside it that the work is saved"
                    )?,
                }
                write!(
                    f,
                    "then run wd down {} --force, since running it again stops the same way\nthe containers:\n{}",
                    escape(name),
                    block(containers)
                )
            }
            DownError::DockerNetwork {
                command,
                reason,
                stderr,
            } => {
                write!(
                    f,
                    "docker {command} failed: {reason}; what wd down removed before stays removed, so fix the cause and run wd down again"
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits message:\n{}", block(stderr))?;
                }
                Ok(())
            }
            DownError::NetworkDiffers {
                name,
                workspace,
                labels,
            } => {
                let lines: Vec<String> = labels
                    .iter()
                    .map(|diff| {
                        format!(
                            "{} {}: the network has {}, the record has {}",
                            diff.id.sanitized(),
                            diff.label,
                            quote(&diff.network.sanitized()),
                            quote(&diff.record)
                        )
                    })
                    .collect();
                write!(
                    f,
                    "the network {} differs from the record, so down stops and leaves it; make sure that no container is connected to it, remove it by hand with docker network rm, and run wd up {} again; the labels that differ:\n{}",
                    quote(name),
                    escape(workspace),
                    quote_block(&lines).trim_end()
                )
            }
            DownError::NetworkInUse { name, containers } => write!(
                f,
                "containers are connected to the network {}, so it stays; stop and remove them, and run wd down again; the containers:\n{}",
                quote(name),
                block(containers)
            ),
        }
    }
}
