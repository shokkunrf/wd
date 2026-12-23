//! The errors of `wd open`.

use std::fmt;

use crate::error::{block, write_output};
use crate::output::{TAIL_CUT, Untrusted, escape, quote};

/// What a stop of a tmux command in the container says to do next.
#[derive(Debug)]
pub struct TmuxNext {
    pub workspace: String,
    pub instance: String,
    /// The command lines that attach to the session and that end it, when the session may still run.
    pub running: Option<(String, String)>,
}

#[derive(Debug)]
pub enum OpenError {
    /// `wd open` was given a `<repo>#<N>` reference.
    OpenReference { arg: String },
    /// `wd open` was given several names.
    OpenManyNames { names: Vec<String> },
    /// `claude auth status` in the container ended without success, and nothing in its output says that the command could not run.
    NotLoggedIn {
        name: String,
        status: Box<str>,
        /// The command line that logs in.
        login: String,
        /// The last lines that `devcontainer exec` wrote to its standard error.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
    /// `claude auth status` could not run in the container, so whether Claude is logged in is unknown.
    ClaudeCheckFailed {
        name: String,
        status: String,
        stderr: Vec<Untrusted>,
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
    /// `wd internal open` in the container ended without success.
    InternalOpen {
        workspace: String,
        instance: String,
        status: Box<str>,
        /// The last lines that `devcontainer exec` wrote to its standard error, which hold what `wd internal open` wrote.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
    /// A tmux command in the container ended without success.
    TmuxFailed {
        what: &'static str,
        session: String,
        status: String,
        stderr: Vec<Untrusted>,
        stderr_cut: bool,
        next: Box<TmuxNext>,
    },
    /// The session ended while the host waited for Claude Code to start.
    ClaudeExited {
        session: String,
        /// The end of the last screen that was seen.
        tail: Vec<Untrusted>,
        cut: bool,
        /// Whether Claude Code also ended when it was started again without `--continue`.
        without_continue: bool,
    },
    /// Claude Code asks whether to trust the folder, and the host could not answer.
    TrustNotApproved { session: String, attach: String },
    /// A screen that the host does not answer or cannot get past, so that the session is not connected when the polls run out.
    FirstRunStuck {
        session: String,
        tail: Vec<Untrusted>,
        cut: bool,
        attach: String,
    },
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::OpenReference { arg } => write!(
                f,
                "{} is a reference to an issue or a pull request, which wd open does not support yet; give the name of the instance instead: wd open <name> <instance>",
                quote(arg)
            ),
            OpenError::OpenManyNames { names } => {
                let names: Vec<String> = names.iter().map(|name| quote(name)).collect();
                write!(
                    f,
                    "wd open takes one instance name, but it was given {}; give one: wd open <name> <instance>",
                    names.join(", ")
                )
            }
            OpenError::NotLoggedIn {
                name,
                status,
                login,
                stderr,
                stderr_cut,
                stdout,
            } => {
                write!(
                    f,
                    "Claude is not logged in in the container of the workspace {}: claude auth status ended with {status}; log in by hand with: {login}",
                    quote(name)
                )?;
                write_output(f, stderr, *stderr_cut, stdout)
            }
            OpenError::ClaudeCheckFailed {
                name,
                status,
                stderr,
                stderr_cut,
                stdout,
            } => {
                write!(
                    f,
                    "claude auth status could not run in the container of the workspace {} and ended with {status}, so it is unknown whether Claude is logged in; fix the cause that its output shows and run wd open again",
                    quote(name)
                )?;
                write_output(f, stderr, *stderr_cut, stdout)
            }
            OpenError::InternalOpen {
                workspace,
                instance,
                status,
                stderr,
                stderr_cut,
                stdout,
            } => {
                let shows = if stderr.is_empty() && stdout.is_empty() {
                    ""
                } else {
                    " that its output below shows"
                };
                write!(
                    f,
                    "wd internal open failed with {status} in the container of the workspace {}, so the instance {} is not opened; fix the cause{shows} and run wd open {} {} again",
                    quote(workspace),
                    quote(instance),
                    escape(workspace),
                    escape(instance)
                )?;
                write_output(f, stderr, *stderr_cut, stdout)
            }
            OpenError::TmuxFailed {
                what,
                session,
                status,
                stderr,
                stderr_cut,
                next,
            } => {
                write!(
                    f,
                    "tmux {what} for the session {} failed with {status} in the container",
                    quote(session)
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits standard error:\n{}", block(stderr))?;
                    if *stderr_cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                let again = format!(
                    "wd open {} {} again",
                    escape(&next.workspace),
                    escape(&next.instance)
                );
                match &next.running {
                    Some((attach, kill)) => write!(
                        f,
                        "\nthe session may still run; to look at it, run: {attach}\nto end it, run: {kill}\nthen fix the cause and run {again}"
                    ),
                    None => write!(
                        f,
                        "\ncheck that tmux is in the image of the container and works there, then run {again}"
                    ),
                }
            }
            OpenError::ClaudeExited {
                session,
                tail,
                cut,
                without_continue,
            } => {
                let again = if *without_continue {
                    " and again without --continue"
                } else {
                    ""
                };
                write!(
                    f,
                    "claude exited right after starting{again}, so the session {} is gone; run wd open again",
                    quote(session)
                )?;
                if !tail.is_empty() {
                    write!(f, "\nthe end of the last screen:\n{}", block(tail))?;
                    if *cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                Ok(())
            }
            OpenError::TrustNotApproved { session, attach } => write!(
                f,
                "Claude Code asks whether to trust the folder in the session {} and wd could not approve it; approve it by hand in the session: {attach}",
                quote(session)
            ),
            OpenError::FirstRunStuck {
                session,
                tail,
                cut,
                attach,
            } => {
                write!(
                    f,
                    "Claude Code shows a screen in the session {} that wd cannot get past; go through it by hand in the session: {attach}",
                    quote(session)
                )?;
                write!(f, "\nthe end of the screen:\n{}", block(tail))?;
                if *cut {
                    write!(f, "\n{TAIL_CUT}")?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::assert_lines_shown;

    #[test]
    fn the_stop_for_a_claude_that_exited_says_when_it_also_exited_without_continue() {
        for (without_continue, said) in [(false, ""), (true, " and again without --continue")] {
            let text = assert_lines_shown(&OpenError::ClaudeExited {
                session: format!("wd-{}", "n".repeat(30)),
                tail: Vec::new(),
                cut: false,
                without_continue,
            });
            assert!(
                text.starts_with(&format!("claude exited right after starting{said}, so ")),
                "{text}"
            );
        }
    }
}
