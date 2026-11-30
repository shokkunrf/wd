//! The only place that runs external commands.

use std::ffi::OsStr;
use std::io::{self, ErrorKind, Write};
use std::path::Path;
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

/// Runs `program` with nothing on its standard input and its output captured, in the environment of wd without its GIT_ variables.
#[allow(clippy::disallowed_methods)]
pub fn capture(program: &str, args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    remove_git_variables(&mut command);
    command.output()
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
