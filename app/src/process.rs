//! The only place that runs external commands.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const GIT_PREFIX: &[u8] = b"GIT_";

#[derive(Debug, Clone, Copy)]
pub enum Stdin {
    Null,
    /// Lets git and ssh ask the person at the terminal.
    Inherit,
}

/// Runs `program` in `/` with nothing on its standard input and its output captured, without the empty and relative entries of PATH, so that a file in a directory the container can write is never run.
#[allow(clippy::disallowed_methods)]
pub fn capture(program: &str, args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args).current_dir("/").stdin(Stdio::null());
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
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(GIT_PREFIX) {
            command.env_remove(key);
        }
    }
    command.envs(env.iter().map(|(key, value)| (key, value)));
    let stdin = match stdin {
        Stdin::Null => Stdio::null(),
        Stdin::Inherit => Stdio::inherit(),
    };
    command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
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
