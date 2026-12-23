//! The only place that runs external commands.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::thread::JoinHandle;

use crate::output::{self, Untrusted};

const GIT_PREFIX: &[u8] = b"GIT_";
/// The most bytes of one read of a line, so that a line without an end cannot fill the memory.
const LINE_LIMIT: u64 = 64 << 10;
/// The most bytes of standard output that `devcontainer` keeps.
const STDOUT_LIMIT: u64 = 64 << 10;
/// The most lines of standard error that `devcontainer` keeps, the last ones.
const STDERR_LINES: usize = 20;
/// The variable that sets the compose project of the devcontainer CLI and of docker compose before any `.env` file and any `name:`.
const PROJECT_VARIABLE: &str = "COMPOSE_PROJECT_NAME";

#[derive(Debug, Clone)]
pub enum Stdin {
    Null,
    /// Lets git and ssh ask the person at the terminal.
    Inherit,
    /// What git reads from its standard input.
    Bytes(Vec<u8>),
}

/// Runs `program` in `/` with nothing on its standard input and its output captured, in the environment of wd without its GIT_ variables and without the empty and relative entries of PATH, so that a file in a directory the container can write is never run.
#[allow(clippy::disallowed_methods)]
pub fn capture(program: &str, args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args).current_dir("/").stdin(Stdio::null());
    remove_git_variables(&mut command);
    absolute_path_entries(&mut command);
    command.output()
}

/// Runs tmux on the server that wd open uses, whatever server the terminal of wd belongs to.
#[allow(clippy::disallowed_methods)]
pub fn tmux(args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new("tmux");
    command
        .args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .env_remove("TMUX");
    absolute_path_entries(&mut command);
    command.output()
}

/// Replaces wd with `program` named `name`, which keeps the environment, the working directory and the standard streams of wd and gets `env` on top. It returns only when that failed.
#[allow(clippy::disallowed_methods)]
pub fn replace_with(
    program: &Path,
    name: &str,
    args: &[OsString],
    env: &[(&str, &str)],
) -> io::Error {
    use std::os::unix::process::CommandExt;

    Command::new(program)
        .arg0(name)
        .args(args)
        .envs(env.iter().copied())
        .exec()
}

/// Replaces wd with `program` in `dir`, from which a relative path of it is taken. It returns only when that failed.
#[allow(clippy::disallowed_methods)]
pub fn replace_in(dir: &Path, program: &Path, args: &[OsString]) -> io::Error {
    use std::os::unix::process::CommandExt;

    Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("PWD", dir)
        .exec()
}

/// Sends the signal `name` to the processes, through a shell since std cannot. A process that is gone is left out.
#[allow(clippy::disallowed_methods)]
pub fn signal(name: &str, pids: &[u32]) -> io::Result<()> {
    Command::new("/bin/sh")
        .args(["-c", "kill -s \"$0\" \"$@\"", name])
        .args(pids.iter().map(u32::to_string))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|_| ())
}

/// The end of a `devcontainer` run, with what it wrote.
#[derive(Debug)]
pub struct Logged {
    pub status: ExitStatus,
    /// The start of what it wrote to its standard output.
    pub stdout: Vec<u8>,
    /// The last non-blank lines of its standard error, at most `STDERR_LINES`, where a carriage return also ends a line.
    pub stderr: Vec<String>,
    /// Whether it wrote more lines than `stderr` holds.
    pub stderr_cut: bool,
}

/// The command for a tool that reads the compose project, in `cwd`, with nothing on its standard input and with its output piped. Every such run goes through here, so that the project is `project` whatever the environment of wd or a `.env` file of the workspace says.
#[allow(clippy::disallowed_methods)]
fn compose_tool(program: &str, project: &str, args: &[&OsStr], cwd: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    remove_git_variables(&mut command);
    // A non-empty dockerComposeFile and this project name keep the CLI from reading the `.env` of the workspace, which the container can write.
    command.env(PROJECT_VARIABLE, project);
    absolute_path_entries(&mut command);
    command
}

/// Drops the empty and relative entries of PATH, which mean directories that the container can write, such as the workspace folder where the devcontainer CLI runs docker, compose and `initializeCommand`.
fn absolute_path_entries(command: &mut Command) {
    if let Some(path) = std::env::var_os("PATH") {
        match kept_path(&path) {
            Some(kept) => command.env("PATH", kept),
            None => command.env_remove("PATH"),
        };
    }
}

/// An empty PATH would mean the working directory to execvp and libuv, so there is no PATH when no absolute entry is left.
fn kept_path(path: &OsStr) -> Option<OsString> {
    match std::env::join_paths(only_absolute(path)) {
        Ok(kept) if !kept.is_empty() => Some(kept),
        _ => None,
    }
}

fn only_absolute(path: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .collect()
}

/// Runs `devcontainer` in `cwd` in the compose project `project`, in the environment of wd without its GIT_ variables, and keeps what it writes without showing it. Only a line of its standard error that is one of `live` is shown when it comes, and is not kept.
pub fn devcontainer(
    project: &str,
    args: &[&OsStr],
    cwd: &Path,
    live: &[String],
) -> io::Result<Logged> {
    let mut child = compose_tool("devcontainer", project, args, cwd).spawn()?;
    // Read from another thread, so that neither pipe filling up can block the tool.
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || -> io::Result<Vec<u8>> {
        let Some(mut pipe) = stdout else {
            return Ok(Vec::new());
        };
        let mut kept = Vec::new();
        (&mut pipe).take(STDOUT_LIMIT).read_to_end(&mut kept)?;
        io::copy(&mut pipe, &mut io::sink())?;
        Ok(kept)
    });
    let tail = match child.stderr.take() {
        Some(pipe) => last_lines(BufReader::new(pipe), live),
        None => Ok((Vec::new(), false)),
    };
    let status = child.wait()?;
    let stdout = reader
        .join()
        .map_err(|_| io::Error::other("the thread that reads the output panicked"))??;
    let (stderr, stderr_cut) = tail?;
    Ok(Logged {
        status,
        stdout,
        stderr,
        stderr_cut,
    })
}

/// Runs `devcontainer` like `devcontainer` does, with the standard streams of wd as they are.
pub fn attached(project: &str, args: &[&OsStr], cwd: &Path) -> io::Result<ExitStatus> {
    compose_tool("devcontainer", project, args, cwd)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
}

/// A `devcontainer` run that lasts until its standard input closes, which happens when wd ends, however it ends, since no other process has the other end.
pub struct Held {
    child: Child,
    stdin: ChildStdin,
}

/// How a run that is to be held began.
pub enum Begun {
    /// It runs, and this is the first line of its standard output.
    Held(Held, Untrusted),
    /// It ended before it wrote a line.
    Ended(Logged),
}

/// Runs `devcontainer` like `devcontainer` does until it has written a line to its standard output, and leaves it running.
pub fn hold(project: &str, args: &[&OsStr], cwd: &Path) -> io::Result<Begun> {
    use std::os::unix::process::CommandExt;

    let mut child = compose_tool("devcontainer", project, args, cwd)
        .stdin(Stdio::piped())
        // A signal of the terminal, such as Ctrl-C, is not for it, since it has to outlast wd.
        .process_group(0)
        .spawn()?;
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(io::Error::other("a standard stream is not a pipe"));
    };
    let tail: JoinHandle<io::Result<(Vec<String>, bool)>> =
        std::thread::spawn(move || last_lines(BufReader::new(stderr), &[]));
    let mut line = Vec::new();
    BufReader::new(stdout.take(LINE_LIMIT)).read_until(b'\n', &mut line)?;
    if line.pop_if(|last| *last == b'\n').is_some() {
        let line = Untrusted::new(String::from_utf8_lossy(&line).into_owned());
        return Ok(Begun::Held(Held { child, stdin }, line));
    }
    drop(stdin);
    let status = child.wait()?;
    let (stderr, stderr_cut) = tail
        .join()
        .map_err(|_| io::Error::other("the thread that reads the errors panicked"))??;
    Ok(Begun::Ended(Logged {
        status,
        stdout: line,
        stderr,
        stderr_cut,
    }))
}

impl Held {
    /// Closes the standard input and waits for the run to end.
    pub fn end(mut self) -> io::Result<ExitStatus> {
        drop(self.stdin);
        self.child.wait()
    }
}

/// The last `STDERR_LINES` non-blank lines of `pipe` and whether more came before them, apart from the lines that are one of `live`, which are shown.
fn last_lines(
    mut pipe: BufReader<std::process::ChildStderr>,
    live: &[String],
) -> io::Result<(Vec<String>, bool)> {
    let mut kept = VecDeque::new();
    let mut cut = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut pipe).take(LINE_LIMIT).read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok((kept.into(), cut));
        }
        for part in line.split(|byte| matches!(byte, b'\n' | b'\r')) {
            let text = String::from_utf8_lossy(part);
            if let Some(notice) = text.strip_prefix(output::NOTICE)
                && live.iter().any(|known| known == notice)
            {
                output::notice(notice);
                continue;
            }
            // What is shown is sanitized, so a line that sanitizes to nothing is blank.
            if Untrusted::new(text.to_string())
                .sanitized()
                .trim()
                .is_empty()
            {
                continue;
            }
            if kept.len() == STDERR_LINES {
                kept.pop_front();
                cut = true;
            }
            kept.push_back(text.into_owned());
        }
    }
}

fn remove_git_variables(command: &mut Command) {
    remove_git_variables_except(command, |_| false);
}

/// Removes the GIT_ variables of wd's environment that `keep` does not name.
fn remove_git_variables_except(command: &mut Command, keep: impl Fn(&str) -> bool) {
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(GIT_PREFIX) && !key.to_str().is_some_and(&keep) {
            command.env_remove(key);
        }
    }
}

/// The variables with which the generated compose.yaml gives the container the credential helper and the rewrite of `git@github.com:`.
fn is_container_git_config(key: &str) -> bool {
    key == "GIT_CONFIG_COUNT"
        || key.starts_with("GIT_CONFIG_KEY_")
        || key.starts_with("GIT_CONFIG_VALUE_")
}

/// Runs git in `cwd` in the container, where git gets its credentials from the GIT_CONFIG_ variables of the environment. They stay, and every other GIT_ variable is removed, so that no variable of the container points git to another repo. Git never asks at a terminal, and writes its words untranslated, since wd reads some of them.
#[allow(clippy::disallowed_methods)]
pub fn container_git(cwd: &Path, args: &[&OsStr], stdin: Stdio) -> io::Result<Output> {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(cwd)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    remove_git_variables_except(&mut command, is_container_git_config);
    command.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
    command.output()
}

/// Runs gh in the container with `env`. It never asks, and writes no colors, since wd reads some of its words.
#[allow(clippy::disallowed_methods)]
pub fn container_gh(program: &Path, args: &[&OsStr], env: &[(&str, &str)]) -> io::Result<Output> {
    Command::new(program)
        .args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .envs(env.iter().copied())
        .output()
}

/// Runs git in `cwd` with `env` and without any other GIT_ variable of wd's environment.
#[allow(clippy::disallowed_methods)]
pub fn git(
    cwd: &Path,
    args: &[&OsStr],
    env: &[(String, String)],
    stdin: Stdin,
) -> io::Result<Output> {
    let mut command = Command::new("git");
    command.args(args).current_dir(cwd);
    remove_git_variables(&mut command);
    command.envs(env.iter().map(|(key, value)| (key, value)));
    let input = match stdin {
        Stdin::Null => {
            command.stdin(Stdio::null());
            None
        }
        Stdin::Inherit => {
            command.stdin(Stdio::inherit());
            None
        }
        Stdin::Bytes(bytes) => {
            command.stdin(Stdio::piped());
            Some(bytes)
        }
    };
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let Some(bytes) = input else {
        return command.output();
    };
    let mut child = command.spawn()?;
    let pipe = child.stdin.take();
    // Written from another thread, so that git filling its output pipe cannot block the write.
    let writer = std::thread::spawn(move || match pipe {
        Some(mut pipe) => pipe.write_all(&bytes),
        None => Ok(()),
    });
    let output = child.wait_with_output()?;
    match writer.join() {
        // Git may stop reading when it has failed, which its status reports.
        Ok(Err(err)) if err.kind() != ErrorKind::BrokenPipe => Err(err),
        Ok(_) => Ok(output),
        Err(_) => Err(io::Error::other("the thread that writes to git panicked")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_absolute_entries_of_path_are_kept() {
        for (path, expected) in [
            ("/usr/bin:/bin", vec!["/usr/bin", "/bin"]),
            ("/usr/bin::/bin", vec!["/usr/bin", "/bin"]),
            (":/usr/bin:", vec!["/usr/bin"]),
            (".:bin:../x:/opt/bin:./y", vec!["/opt/bin"]),
            ("", vec![]),
        ] {
            let expected: Vec<PathBuf> = expected.into_iter().map(PathBuf::from).collect();
            assert_eq!(only_absolute(OsStr::new(path)), expected, "{path:?}");
        }
    }

    #[test]
    fn path_is_removed_when_no_absolute_entry_is_left() {
        for path in ["", ":", ".", "bin:./x", ":rel:"] {
            assert_eq!(kept_path(OsStr::new(path)), None, "{path:?}");
        }
    }

    #[test]
    fn only_the_configuration_variables_of_git_stay_in_the_container() {
        for key in [
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_0",
            "GIT_CONFIG_VALUE_12",
        ] {
            assert!(is_container_git_config(key), "{key}");
        }
        for key in [
            "GIT_CONFIG",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_PARAMETERS",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_SSH_COMMAND",
            "GIT_AUTHOR_NAME",
            "GIT_EXEC_PATH",
        ] {
            assert!(!is_container_git_config(key), "{key}");
        }
    }

    #[test]
    fn path_keeps_the_absolute_entries() {
        assert_eq!(
            kept_path(OsStr::new(".:/usr/bin::/bin")),
            Some(OsString::from("/usr/bin:/bin"))
        );
    }
}
