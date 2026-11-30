//! The only place that runs external commands.

use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const GIT_PREFIX: &[u8] = b"GIT_";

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

fn remove_git_variables(command: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(GIT_PREFIX) {
            command.env_remove(key);
        }
    }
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
    fn path_keeps_the_absolute_entries() {
        assert_eq!(
            kept_path(OsStr::new(".:/usr/bin::/bin")),
            Some(OsString::from("/usr/bin:/bin"))
        );
    }
}
