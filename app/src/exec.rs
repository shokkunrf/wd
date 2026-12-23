//! The paths that the devcontainer CLI is pointed to for a workspace, and `devcontainer exec` in its container, also to run the wd that is there.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::exec::error::ExecError;
use crate::instance;
use crate::lock;
use crate::name::Name;
use crate::output::{Untrusted, shell_word};
use crate::process::{self, Logged};
use crate::root::Root;

pub mod error;

/// Where the container has the executable of wd, which the host calls by this path and not through PATH.
pub const CONTAINER_WD: &str = "/usr/local/wd/wd";

/// The argument with which `wd internal exec` is the watch of a command.
pub const WATCH: &str = "--watch";
/// The option, without its dashes, that gives `wd internal exec` the socket of the watch, and with which the instance and every argument of the command have `GIVEN` before them.
pub const WATCHED: &str = "watched";
/// What keeps the devcontainer CLI from reading an argument as a number and writing it in another form.
const GIVEN: &str = "=";
const SOCKET_PREFIX: &str = "wd-exec-";

/// The name of the socket of the watch that is the process `pid` and began at `nanos`.
pub fn socket(pid: u32, nanos: u128) -> String {
    format!("{SOCKET_PREFIX}{pid}-{nanos}")
}

/// What the host gave as `arg`, which has `GIVEN` before it.
pub fn given(arg: &OsStr) -> Option<OsString> {
    Some(arg.to_str()?.strip_prefix(GIVEN)?.into())
}

/// The `--workspace-folder` and the `--config` of the devcontainer CLI, which are the paths that wd shows a person for `devcontainer exec`.
#[derive(Debug, Clone)]
pub struct Place {
    pub folder: PathBuf,
    pub config: PathBuf,
}

impl Place {
    pub fn of(root: &Root, name: &Name) -> Place {
        let workdir = root.workdir(name);
        let folder = workdir
            .parent()
            .map_or_else(|| root.workspaces().join(name.as_str()), Path::to_owned);
        Place {
            folder,
            config: workdir.join("devcontainer.json"),
        }
    }

    /// The directory that wd wrote the generated files to, in which the CLI runs.
    pub fn cwd(&self) -> &Path {
        self.config.parent().unwrap_or(&self.folder)
    }

    /// The command line that a person types to run `command` in the container.
    pub fn command_line(&self, command: &[&str]) -> String {
        let mut line = format!(
            "devcontainer exec --workspace-folder {} --config {} --",
            shell_word(&self.folder.to_string_lossy()),
            shell_word(&self.config.to_string_lossy())
        );
        for word in command {
            line.push(' ');
            line.push_str(&shell_word(word));
        }
        line
    }
}

/// Runs `command` as separate arguments in the container of the workspace `name`, without a shell of the host. What it wrote is kept as `process::devcontainer` keeps it, and a notice of wd in the container is shown at once when it waits for the lock or is one of `notices`.
pub fn run(
    name: &Name,
    place: &Place,
    command: &[&OsStr],
    notices: &[String],
) -> Result<Logged, Error> {
    let mut live = vec![lock::WAITING.to_owned()];
    live.extend_from_slice(notices);
    let mut args = vec![
        OsStr::new("exec"),
        OsStr::new("--workspace-folder"),
        place.folder.as_os_str(),
        OsStr::new("--config"),
        place.config.as_os_str(),
        OsStr::new("--"),
    ];
    args.extend_from_slice(command);
    process::devcontainer(&name.project(), &args, place.cwd(), &live).map_err(|err| {
        Error::DevcontainerExec(ExecError::DevcontainerSpawn {
            command: "devcontainer exec",
            reason: err.to_string(),
        })
    })
}

/// Runs `wd internal <verb>` with `args`, which makes `instance` when it is not there, and shows which of `repos` go on from the branch that origin has, or what it stops with.
pub fn make(
    workspace: &Name,
    place: &Place,
    repos: &[Name],
    verb: &'static str,
    instance: &Name,
    args: &[&str],
) -> Result<(), Error> {
    let mut command = vec![
        OsStr::new(CONTAINER_WD),
        OsStr::new("internal"),
        OsStr::new(verb),
    ];
    command.extend(args.iter().map(OsStr::new));
    let notices: Vec<String> = repos
        .iter()
        .map(|repo| instance::continued(repo, instance))
        .collect();
    let logged = run(workspace, place, &command, &notices)?;
    if logged.status.success() {
        return Ok(());
    }
    Err(Error::DevcontainerExec(ExecError::InternalFailed {
        verb,
        workspace: workspace.as_str().into(),
        instance: instance.as_str().into(),
        status: logged.status.to_string().into(),
        stderr: logged.stderr.into_iter().map(Untrusted::new).collect(),
        stderr_cut: logged.stderr_cut,
        stdout: String::from_utf8_lossy(&logged.stdout)
            .lines()
            .map(|line| Untrusted::new(line.to_owned()))
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_argument_that_the_host_did_not_mark_is_not_one_of_the_command() {
        assert_eq!(given(OsStr::new("==a")), Some("=a".into()));
        assert_eq!(given(OsStr::new("=")), Some("".into()));
        assert_eq!(given(OsStr::new("1e5")), None);
    }
}
