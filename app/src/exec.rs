//! The paths that the devcontainer CLI is pointed to for a workspace, and `devcontainer exec` in its container, also to run the wd that is there.

use std::ffi::{OsStr, OsString};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus};

use crate::error::Error;
use crate::exec::error::ExecError;
use crate::instance;
use crate::lock;
use crate::name::Name;
use crate::output::{self, TAIL_CUT, Untrusted, shell_word};
use crate::process::{self, Begun, Logged};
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

/// Whether the container gave the name of a socket of a watch, which goes back into the container as an argument.
fn is_socket(name: &str) -> bool {
    name.strip_prefix(SOCKET_PREFIX).is_some_and(|rest| {
        rest.len() <= 64
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-')
    })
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
    let args = cli_args(place, command);
    process::devcontainer(&name.project(), &args, place.cwd(), &live)
        .map_err(|err| not_spawned(&err))
}

fn cli_args<'a>(place: &'a Place, command: &[&'a OsStr]) -> Vec<&'a OsStr> {
    let mut args = vec![
        OsStr::new("exec"),
        OsStr::new("--workspace-folder"),
        place.folder.as_os_str(),
        OsStr::new("--config"),
        place.config.as_os_str(),
        OsStr::new("--"),
    ];
    args.extend_from_slice(command);
    args
}

fn not_spawned(err: &std::io::Error) -> Error {
    Error::DevcontainerExec(ExecError::DevcontainerSpawn {
        command: "devcontainer exec",
        reason: err.to_string(),
    })
}

/// Runs `command` in `instance` with the standard streams of wd, and gives the status that it ended with. A second run in the container watches this one, so that the command ends there when wd ends.
pub fn attach(
    workspace: &Name,
    place: &Place,
    instance: &Name,
    command: &[String],
) -> Result<ExitCode, Error> {
    let project = workspace.project();
    let begin = [CONTAINER_WD, "internal", "exec"].map(OsStr::new);
    let watch: Vec<&OsStr> = begin.into_iter().chain([OsStr::new(WATCH)]).collect();
    let begun = process::hold(&project, &cli_args(place, &watch), place.cwd());
    let (held, socket) = match begun.map_err(|err| not_spawned(&err))? {
        Begun::Held(held, socket) if is_socket(socket.to_check()) => {
            (held, socket.to_check().to_owned())
        }
        Begun::Held(..) => {
            return Err(Error::DevcontainerExec(ExecError::Watch {
                reason: "wd in the container gave no socket".to_owned(),
            }));
        }
        Begun::Ended(logged) => return Err(failed(workspace, "exec", instance, logged)),
    };
    let mut words = vec![
        format!("--{WATCHED}"),
        socket,
        format!("{GIVEN}{}", instance.as_str()),
        "--".to_owned(),
    ];
    words.extend(command.iter().map(|arg| format!("{GIVEN}{arg}")));
    let args: Vec<&OsStr> = begin
        .into_iter()
        .chain(words.iter().map(OsStr::new))
        .collect();
    let status = process::attached(&project, &cli_args(place, &args), place.cwd())
        .map_err(|err| not_spawned(&err))?;
    // The command has ended, so what the watch could not end changes nothing about its status.
    if !held.end().is_ok_and(|status| status.success()) {
        output::notice(
            "wd could not make sure that every process that the command left in the container has ended",
        );
    }
    Ok(exit_code(status))
}

/// The status of a command as a shell gives it, which is 128 and the number of the signal for one that a signal ended.
fn exit_code(status: ExitStatus) -> ExitCode {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from)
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
    Err(failed(workspace, verb, instance, logged))
}

/// Runs `wd internal <verb>` with `args`, which ends or changes `instance`, and shows what it wrote.
pub fn told(
    workspace: &Name,
    place: &Place,
    verb: &'static str,
    instance: &Name,
    args: &[&str],
) -> Result<(), Error> {
    let mut command = [CONTAINER_WD, "internal", verb].map(OsStr::new).to_vec();
    command.extend(args.iter().map(OsStr::new));
    let logged = run(workspace, place, &command, &[])?;
    if !logged.status.success() {
        return Err(failed(workspace, verb, instance, logged));
    }
    show(logged);
    Ok(())
}

/// Shows what a run in the container wrote behind `> `, all of its standard output included.
pub fn show(logged: Logged) {
    let stderr: Vec<Untrusted> = logged.stderr.into_iter().map(Untrusted::new).collect();
    let mut block = output::quote_block(&shown(&stderr));
    if !block.is_empty() {
        if logged.stderr_cut {
            block.push_str(TAIL_CUT);
        }
        show_block("what it wrote to its standard error", &block);
    }
    let block = output::quote_lines(&shown(&lines(&logged.stdout)));
    if !block.is_empty() {
        show_block("what it wrote to its standard output", &block);
    }
}

fn shown(lines: &[Untrusted]) -> Vec<String> {
    lines
        .iter()
        .map(Untrusted::sanitized)
        .filter(|line| !line.trim().is_empty())
        .collect()
}

fn show_block(heading: &str, block: &str) {
    output::notice(&format!("{heading}:\n{}", block.trim_end()));
}

pub fn lines(bytes: &[u8]) -> Vec<Untrusted> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(|line| Untrusted::new(line.to_owned()))
        .collect()
}

/// Why a run of `wd internal <verb>` for `instance` that stopped did so.
fn failed(workspace: &Name, verb: &'static str, instance: &Name, logged: Logged) -> Error {
    Error::DevcontainerExec(ExecError::InternalFailed {
        verb,
        workspace: workspace.as_str().into(),
        instance: instance.as_str().into(),
        status: logged.status.to_string().into(),
        stderr: logged.stderr.into_iter().map(Untrusted::new).collect(),
        stderr_cut: logged.stderr_cut,
        stdout: lines(&logged.stdout),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_name_of_a_socket_of_a_watch_goes_back_into_the_container() {
        assert!(is_socket(&socket(u32::MAX, u128::MAX)));
        for name in ["", "wd-exec", "x", "--watch", "wd-exec-1-2 3", "wd-exec-a"] {
            assert!(!is_socket(name), "{name:?}");
        }
        assert!(!is_socket(&format!("wd-exec-{}", "1".repeat(65))));
    }

    #[test]
    fn an_argument_that_the_host_did_not_mark_is_not_one_of_the_command() {
        assert_eq!(given(OsStr::new("==a")), Some("=a".into()));
        assert_eq!(given(OsStr::new("=")), Some("".into()));
        assert_eq!(given(OsStr::new("1e5")), None);
    }
}
