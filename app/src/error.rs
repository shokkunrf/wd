//! The errors that several modules use, those of modules that have only one or two, and what all of them build their text with.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fmt, io};

use crate::args::error::ArgsError;
use crate::bare::error::BareError;
use crate::commands::down::error::DownError;
use crate::commands::init::error::InitError;
use crate::commands::internal::open::error::InternalOpenError;
use crate::commands::internal::pre_push::error::PrePushError;
use crate::commands::internal::up::error::InternalUpError;
use crate::commands::open::error::OpenError;
use crate::commands::up::error::UpError;
use crate::control::error::{Closing, ControlError};
use crate::docker::error::DockerError;
use crate::exec::error::ExecError;
use crate::fs::{DirError, ReadError, WriteError};
use crate::instance::error::InstanceError;
use crate::location::error::LocationError;
use crate::output::{CLIP, TAIL_CUT, Untrusted, clip, escape, fit, fit_lines, quote, quote_block};
use crate::root::error::RootError;
use crate::yaml;

#[derive(Debug)]
pub enum Error {
    // Each of these has the errors of one module, which are in its `error.rs`.
    Arguments(ArgsError),
    Bare(BareError),
    Control(ControlError),
    Docker(DockerError),
    DevcontainerExec(ExecError),
    Instance(InstanceError),
    Location(LocationError),
    Root(RootError),
    Down(DownError),
    Init(InitError),
    Open(OpenError),
    Up(UpError),
    VerbOpen(InternalOpenError),
    PrePush(PrePushError),
    VerbUp(InternalUpError),
    NoCommand,
    UnknownCommand(OsString),
    /// `wd internal` without a verb.
    NoVerb,
    UnknownVerb(OsString),
    Lexopt(lexopt::Error),
    Stdout(io::Error),
    /// A file cannot be read.
    Unreadable {
        path: PathBuf,
        reason: String,
    },
    /// A file is not in the YAML format wd accepts.
    Yaml {
        path: PathBuf,
        error: yaml::Error,
    },
    /// A file is valid YAML but has keys or values wd does not accept. One line per problem.
    Invalid {
        path: PathBuf,
        problems: Vec<yaml::Error>,
    },
    /// Standard input cannot be read.
    Stdin(io::Error),
    /// An environment variable that the generated compose.yaml gives the container is missing or has a value that cannot be used.
    ContainerEnv {
        name: &'static str,
        reason: String,
    },
    /// The token socket in the container did not issue a token.
    TokenSocket {
        socket: PathBuf,
        reason: String,
    },
    /// No executable of this name is in PATH outside the directory of the shims of wd.
    NoExecutable {
        name: &'static str,
        skipped: &'static str,
    },
    /// The executable that wd replaces itself with cannot be run.
    ReplaceFailed {
        program: PathBuf,
        reason: String,
    },
    /// The operation of the credential helper is missing.
    NoOperation,
    Repeated {
        option: &'static str,
    },
    NotUtf8 {
        what: &'static str,
        value: OsString,
    },
    Filesystem {
        /// A verb such as "create" that reads "cannot create <path>".
        action: &'static str,
        path: PathBuf,
        reason: String,
    },
    Symlink {
        path: PathBuf,
    },
    NotDir {
        path: PathBuf,
    },
    HomeUnset,
    GitSpawn {
        reason: String,
    },
    /// `workspaces/` has entries that are not usable workspaces.
    WorkspaceScan {
        /// Directories without a record that passes, with why.
        broken: Vec<(String, String)>,
        /// Entries that are not named as a workspace.
        bad_names: Vec<String>,
    },
    /// `wd up <name>` found no workspace directory of that name.
    NotMaterialized {
        name: String,
    },
    /// The directory of the workspace has no record that passes.
    NoRecord {
        name: String,
        reason: String,
    },
}

impl Error {
    pub fn read(path: &Path, err: ReadError) -> Error {
        let path = path.to_owned();
        match err {
            ReadError::Symlink => Error::Symlink { path },
            ReadError::TooLarge(size) => Error::Yaml {
                path,
                error: yaml::Error::too_large(size),
            },
            err => Error::Unreadable {
                path,
                reason: err.to_string(),
            },
        }
    }

    pub fn write(path: &Path, err: WriteError) -> Error {
        let path = path.to_owned();
        match err {
            WriteError::Io(err) => Error::Filesystem {
                action: "write",
                path,
                reason: err.to_string(),
            },
            WriteError::Symlink => Error::Symlink { path },
            WriteError::NotRegular => Error::Filesystem {
                action: "write",
                path,
                reason: "something other than a regular file is there".to_owned(),
            },
        }
    }

    /// Names the workspace that was brought up from the control when workspace.yaml is not at origin/HEAD.
    pub fn brought_up_as(self, workspace: Closing) -> Error {
        match self {
            Error::Control(ControlError::NoWorkspaceYaml {
                url,
                head_resolved,
                branches,
                ..
            }) => Error::Control(ControlError::NoWorkspaceYaml {
                url,
                head_resolved,
                branches,
                brought_up_as: Some(Box::new(workspace)),
            }),
            err => err,
        }
    }

    /// `action` is the verb of the operation that met `err` at `path`.
    pub fn dir(action: &'static str, path: &Path, err: DirError) -> Error {
        let path = path.to_owned();
        match err {
            DirError::Io(err) => Error::Filesystem {
                action,
                path,
                reason: err.to_string(),
            },
            DirError::Symlink => Error::Symlink { path },
            DirError::NotDir => Error::NotDir { path },
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Arguments(err) => write!(f, "{err}"),
            Error::Bare(err) => write!(f, "{err}"),
            Error::Control(err) => write!(f, "{err}"),
            Error::Docker(err) => write!(f, "{err}"),
            Error::DevcontainerExec(err) => write!(f, "{err}"),
            Error::Instance(err) => write!(f, "{err}"),
            Error::Location(err) => write!(f, "{err}"),
            Error::Root(err) => write!(f, "{err}"),
            Error::Down(err) => write!(f, "{err}"),
            Error::Init(err) => write!(f, "{err}"),
            Error::Open(err) => write!(f, "{err}"),
            Error::Up(err) => write!(f, "{err}"),
            Error::VerbOpen(err) => write!(f, "{err}"),
            Error::PrePush(err) => write!(f, "{err}"),
            Error::VerbUp(err) => write!(f, "{err}"),
            Error::NoCommand => write!(f, "missing command"),
            Error::UnknownCommand(command) => write!(f, "unknown command {command:?}"),
            Error::NoVerb => write!(f, "missing verb of wd internal"),
            Error::UnknownVerb(verb) => write!(f, "unknown verb {verb:?} of wd internal"),
            Error::Lexopt(err) => write!(f, "{err}"),
            Error::Stdout(err) => write!(f, "cannot write to stdout: {err}"),
            Error::Unreadable { path, reason } => {
                write!(f, "cannot read {}: {reason}", show(path))
            }
            Error::Yaml { path, error } => write!(f, "{}: {error}", show(path)),
            Error::Invalid { path, problems } => {
                for (index, problem) in problems.iter().enumerate() {
                    if index > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "{}: {problem}", show(path))?;
                }
                Ok(())
            }
            Error::ContainerEnv { name, reason } => write!(
                f,
                "{}\nthe container was not made by wd up or its environment was changed\nrun wd down and then wd up on the host",
                fit_lines(&format!("{name} "), reason)
            ),
            Error::TokenSocket { socket, reason } => write!(
                f,
                "{}\nif the socket is gone, run wd down and then wd up on the host, otherwise check the issuer on the host",
                fit(
                    &format!(
                        "the token socket {} did not issue a token: ",
                        quote(&clip(&socket.to_string_lossy(), CLIP))
                    ),
                    reason
                )
            ),
            Error::NoExecutable { name, skipped } => write!(
                f,
                "no executable {name} is in PATH outside {skipped}; install it in the image of the control"
            ),
            Error::ReplaceFailed { program, reason } => {
                write!(
                    f,
                    "cannot run {}: {reason}; check that it is installed in the image of the control and that this user may run it",
                    quote_path(program)
                )
            }
            Error::NoOperation => write!(
                f,
                "missing operation of the credential helper; git gives get, store or erase"
            ),
            Error::Stdin(err) => write!(f, "cannot read standard input: {err}"),
            Error::Repeated { option } => {
                write!(f, "{option} is given more than once; give it once")
            }
            Error::NotUtf8 { what, value } => write!(
                f,
                "{what} {} is not valid UTF-8",
                quote(&value.to_string_lossy())
            ),
            Error::Filesystem {
                action,
                path,
                reason,
            } => write!(f, "cannot {action} {}: {reason}", quote_path(path)),
            Error::Symlink { path } => write!(
                f,
                "{} is a symlink, which wd does not follow; check where it points and remove it by hand",
                quote_path(path)
            ),
            Error::NotDir { path } => write!(
                f,
                "{} is not a directory; check what it is and remove it by hand",
                quote_path(path)
            ),
            Error::HomeUnset => write!(
                f,
                "HOME is not set to an absolute path, so wd cannot find ~/.config/wd; set HOME"
            ),
            Error::GitSpawn { reason } => {
                write!(f, "cannot run git: {reason}; install git 2.32 or newer")
            }
            Error::WorkspaceScan { broken, bad_names } => {
                for (name, reason) in broken {
                    writeln!(f, "{}", no_record(name, reason))?;
                }
                for name in bad_names {
                    writeln!(
                        f,
                        "{} in workspaces/ is not named as a workspace; remove it by hand",
                        quote(name)
                    )?;
                }
                write!(
                    f,
                    "wd up with a URL stops until these are fixed, since it must read every workspace to know whether the control is already brought up"
                )
            }
            Error::NotMaterialized { name } => write!(
                f,
                "the workspace {} is not brought up on this host; run wd up <URL> --identity <key> first",
                quote(name)
            ),
            Error::NoRecord { name, reason } => write!(f, "{}", no_record(name, reason)),
        }
    }
}

pub fn show(path: &Path) -> String {
    escape(&path.to_string_lossy())
}

pub fn quote_path(path: &Path) -> String {
    quote(&path.to_string_lossy())
}

/// What a command in the container wrote, as the quote blocks of its standard error and its standard output, each only when it wrote something.
pub fn write_output(
    f: &mut fmt::Formatter<'_>,
    stderr: &[Untrusted],
    stderr_cut: bool,
    stdout: &[Untrusted],
) -> fmt::Result {
    if !stderr.is_empty() {
        write!(f, "\nits standard error:\n{}", block(stderr))?;
        if stderr_cut {
            write!(f, "\n{TAIL_CUT}")?;
        }
    }
    if !stdout.is_empty() {
        write!(f, "\nits standard output:\n{}", block(stdout))?;
    }
    Ok(())
}

/// Lines that came from docker as a quote block, which ends with a newline.
pub fn block(lines: &[Untrusted]) -> String {
    let lines: Vec<String> = lines.iter().map(Untrusted::sanitized).collect();
    quote_block(&lines).trim_end().to_owned()
}

/// The line for a workspace directory that has no record that passes.
pub fn no_record(name: &str, reason: &str) -> String {
    format!(
        "the workspace directory {} has no usable record: {reason}; run wd down {}, remove the directory by hand, and run wd up <URL> --identity <key> again",
        quote(name),
        escape(name)
    )
}

/// The lines of git's stderr with control characters escaped, since a remote can put any byte in them.
pub fn git_lines(f: &mut fmt::Formatter<'_>, stderr: &[u8]) -> fmt::Result {
    git_lines_up_to(f, stderr, usize::MAX)
}

/// The most detail lines that an error of `wd internal` has after its first line. The host shows the last 20 lines of what the container wrote, so the first line stays within them.
pub const DETAIL_LINES: usize = 15;

/// The most characters of a URL that a line of an error of `wd internal` holds.
pub const URL_CLIP: usize = 100;

/// The most characters of a reason that a line of an error of `wd internal` holds.
pub const REASON_CLIP: usize = 150;

/// The line that says how many detail lines were left out.
pub fn more_lines(hidden: usize) -> String {
    format!("and {hidden} more")
}

/// Like `git_lines`, with at most `limit` lines and a line after them for the rest.
pub fn git_lines_up_to(f: &mut fmt::Formatter<'_>, stderr: &[u8], limit: usize) -> fmt::Result {
    let mut shown = 0;
    let mut hidden = 0;
    for line in String::from_utf8_lossy(stderr).lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if shown == limit {
            hidden += 1;
            continue;
        }
        shown += 1;
        writeln!(f)?;
        for c in line.chars() {
            if c.is_control() {
                write!(f, "{}", c.escape_debug())?;
            } else {
                write!(f, "{c}")?;
            }
        }
    }
    if hidden > 0 {
        write!(f, "\n{}", more_lines(hidden))?;
    }
    Ok(())
}

impl From<lexopt::Error> for Error {
    fn from(err: lexopt::Error) -> Self {
        Error::Lexopt(err)
    }
}

/// What the tests of the messages share.
#[cfg(test)]
pub mod shown {
    use super::DETAIL_LINES;
    use std::fmt;
    use std::path::PathBuf;

    /// Checks that every line of the error with the prefix that wd writes before it is within 190 characters, since the host cuts a line at 200.
    pub fn assert_lines_shown(err: &dyn fmt::Display) -> String {
        let text = err.to_string();
        for line in text.lines() {
            assert!("wd: error: ".len() + line.chars().count() <= 190, "{line}");
        }
        text
    }

    /// The most characters of a line with the prefix that wd writes before it. The host cuts a line at 200, so this leaves a margin.
    pub const MOST_LINE: usize = 190;

    /// Checks that every line of the error of `wd internal up` fits within what the host shows, that the detail stays within its cap, and that the container names no workspace in its guidance.
    pub fn assert_shows_whole(err: &dyn fmt::Display) {
        let text = err.to_string();
        assert!(text.lines().count() <= DETAIL_LINES + 2, "{text}");
        for line in text.lines() {
            assert!(
                "wd: error: ".len() + line.chars().count() <= MOST_LINE,
                "{line}"
            );
        }
        assert!(!text.contains("WD_WORKSPACE"), "{text}");
    }

    pub fn long_name() -> String {
        "n".repeat(30)
    }

    pub fn long_identifier() -> String {
        format!("github.com/{}/{}", "o".repeat(39), "r".repeat(100))
    }

    pub fn long_path() -> PathBuf {
        PathBuf::from(format!(
            "/workspaces/{0}/instances/{0}/repos/{0}",
            "w".repeat(20)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::shown::{assert_lines_shown, assert_shows_whole, long_name, long_path};
    use super::*;

    #[test]
    fn the_errors_of_the_container_environment_and_the_token_socket_give_lines_that_the_host_shows_whole()
     {
        let rule = format!(
            "\"{}\" is not a canonical name; use 2 to 30 lowercase letters, digits and hyphens, starting with a letter, with no trailing or doubled hyphen",
            "x".repeat(60)
        );
        let repo = format!(
            "has \"{}\", which is not a repo name of letters, digits, \".\", \"_\" and \"-\"",
            "r".repeat(60)
        );
        for reason in [rule, repo, "is not set".to_owned()] {
            let text = assert_lines_shown(&Error::ContainerEnv {
                name: "WD_REPOS",
                reason,
            });
            assert!(text.starts_with("WD_REPOS "), "{text}");
            assert!(
                text.ends_with("\nrun wd down and then wd up on the host"),
                "{text}"
            );
        }
        let socket = PathBuf::from(format!("/{}/token.sock", "s".repeat(300)));
        for reason in [
            "cannot connect: No such file or directory (os error 2)".to_owned(),
            format!("the issuer answered: {}", "e".repeat(8000)),
        ] {
            let text = assert_lines_shown(&Error::TokenSocket {
                socket: socket.clone(),
                reason,
            });
            assert!(text.contains("did not issue a token: "), "{text}");
            assert!(
                text.ends_with("otherwise check the issuer on the host"),
                "{text}"
            );
            assert_eq!(text.lines().count(), 2, "{text}");
        }
    }

    #[test]
    fn the_errors_of_internal_open_about_a_branch_fit_in_lines_that_the_host_shows_whole() {
        let moved = Error::Bare(BareError::BranchMoved {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            stderr: "fatal: no\n".repeat(40).into_bytes(),
            retry: "wd open",
        });
        let checked_out = Error::Bare(BareError::BranchCheckedOut {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            path: long_path(),
            retry: "wd open",
        });
        let kept = Error::Instance(InstanceError::BranchKept {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            base: format!("origin/{}", "b".repeat(100)),
            retry: "wd open",
        });
        for err in [moved, checked_out, kept] {
            assert_shows_whole(&err);
            assert!(err.to_string().contains("run wd open again"), "{err}");
        }
    }

    #[test]
    fn several_repos_that_stop_an_open_are_named_one_per_line_and_counted_after_fifteen() {
        let problem = |n: usize| {
            Error::Instance(InstanceError::BaseMissing {
                repo: format!("r{n}"),
                branch: "gone".to_owned(),
                open: true,
            })
        };
        let err = Error::VerbOpen(InternalOpenError::OpenBlocked {
            instance: "work".to_owned(),
            problems: (0..20).map(problem).collect(),
        });
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 17, "{text}");
        assert!(lines[0].starts_with("20 repos stop opening the instance \"work\""));
        assert!(lines[1].contains("\"r0\""));
        assert!(lines[2].starts_with("  fix default_ref"), "{text}");
        assert_eq!(lines[16], "and 25 more");
    }

    #[test]
    fn the_two_messages_that_say_how_to_close_a_workspace_give_the_same_steps() {
        let closing = || Closing {
            name: "demo".to_owned(),
            workdir: "/root/workspaces/demo/.devcontainer".to_owned(),
            enter: "enter demo".to_owned(),
        };
        let steps = closing().steps();
        let renamed = Error::Up(UpError::NameChanged {
            recorded: "other-name".to_owned(),
            current: "other".to_owned(),
            closing: Box::new(closing()),
        });
        let no_yaml = Error::Control(ControlError::NoWorkspaceYaml {
            url: "https://github.com/o/r".to_owned(),
            head_resolved: true,
            branches: Vec::new(),
            brought_up_as: Some(Box::new(closing())),
        });
        for err in [renamed, no_yaml] {
            assert!(err.to_string().contains(&steps), "{err}");
        }
    }
}
