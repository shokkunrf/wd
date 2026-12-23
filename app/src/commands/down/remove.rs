//! Step 4: each container of the workspace is stopped and removed by its ID, never through the compose project, with the anonymous volumes that it has.

use crate::commands::down::error::DownError;
use crate::docker::Container;
use crate::docker::error::DockerError;
use crate::error::Error;
use crate::output::{self, Untrusted};
use crate::process;

const ID_LENGTH: usize = 64;

/// Stops and removes the containers one after the other, and stops at the first docker call that fails, which leaves the ones before it removed. Every ID is checked before the first call, so that a bad one does not stop down after a container is gone.
pub(super) fn run(targets: &[Container]) -> Result<(), Error> {
    let mut named = Vec::with_capacity(targets.len());
    for target in targets {
        named.push((&target.id, id_argument("ps", &target.id)?));
    }
    for (id, arg) in named {
        call(id, "stop", &["stop", &arg])?;
        call(id, "rm", &["rm", "-v", &arg])?;
        output::notice(&format!("removed the container {}", id.sanitized()));
    }
    Ok(())
}

/// The ID as an argument of docker, which takes only a full ID, 64 lowercase hexadecimal digits, since docker looks a name up before an ID prefix and a shorter text could name another container.
pub(super) fn id_argument(command: &'static str, id: &Untrusted) -> Result<String, Error> {
    let text = id.to_check();
    if text.len() == ID_LENGTH && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Ok(text.to_owned());
    }
    Err(Error::Docker(DockerError::DockerOutput {
        command,
        lines: vec![Untrusted::new(format!(
            "an ID that is not 64 lowercase hexadecimal digits: {text}"
        ))],
    }))
}

fn call(id: &Untrusted, command: &'static str, args: &[&str]) -> Result<(), Error> {
    let out = process::capture("docker", args).map_err(|err| {
        Error::Down(DownError::DockerRemove {
            command,
            id: id.clone(),
            reason: format!("cannot run docker: {err}"),
            stderr: Vec::new(),
        })
    })?;
    if out.status.success() {
        return Ok(());
    }
    Err(Error::Down(DownError::DockerRemove {
        command,
        id: id.clone(),
        reason: format!("docker ended with {}", out.status),
        stderr: String::from_utf8_lossy(&out.stderr)
            .lines()
            .map(|line| Untrusted::new(line.to_owned()))
            .collect(),
    }))
}
