//! The errors of `wd up`.

use std::fmt;
use std::path::PathBuf;

use crate::control::error::Closing;
use crate::error::{block, quote_path};
use crate::output::{TAIL_CUT, Untrusted, escape, quote, shell_word};
use crate::yaml;

/// The containers that must be recreated, and how to look inside the running ones first.
#[derive(Debug)]
pub struct Recreate {
    pub name: String,
    /// Whether a container is not stopped, which `paused` and `restarting` are not either.
    pub running: bool,
    /// Whether a container is in the state `running`, so that `devcontainer exec` can enter it.
    pub enter: bool,
    /// The ID and the state of each container.
    pub containers: Vec<(Untrusted, Untrusted)>,
    /// The `--workspace-folder` and the `--config` of the devcontainer CLI for the workspace.
    pub folder: String,
    pub config: String,
}

#[derive(Debug)]
pub enum UpError {
    MissingTarget,
    IdentityRequired {
        url: String,
    },
    BadIdentity {
        reason: String,
    },
    /// The missing items of the prechecks, one line each.
    Precheck(Vec<String>),
    BadName {
        reason: String,
    },
    /// `--name` was given with a workspace name instead of a URL.
    NameWithName,
    /// `--identity` differs from the record, which was rewritten, and a container was made with the recorded one.
    IdentityChanged {
        recorded: String,
        given: String,
        /// The `wd.identity` of the containers, each once.
        made_with: Vec<String>,
        recreate: Box<Recreate>,
    },
    /// A container of the workspace does not carry the hash of the generated files.
    Differs {
        recreate: Box<Recreate>,
    },
    /// `devcontainer up` ended without success.
    DevcontainerUp {
        name: String,
        status: String,
        /// The last lines that it wrote to its standard error.
        stderr: Vec<Untrusted>,
        /// Whether it wrote lines before those.
        stderr_cut: bool,
        /// The fields of its result, which it wrote to its standard output as one line of JSON.
        result: Vec<Untrusted>,
    },
    /// `wd internal up` in the container ended without success.
    InternalUp {
        name: String,
        status: String,
        /// The last lines that `devcontainer exec` wrote to its standard error, which hold what `wd internal up` wrote.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        /// The start of what it wrote to its standard output.
        stdout: Vec<Untrusted>,
    },
    /// Containers of the compose project of the workspace belong to a workspace in another place.
    OtherPlace {
        name: String,
        /// `.devcontainer/` of the workspace in this root, which is what their working directory should be.
        expected: String,
        /// The ID and the working directory of each container that is not of this root.
        containers: Vec<(Untrusted, Untrusted)>,
        /// Whether the workspace is new, so that `--name` can give it another name.
        new: bool,
    },
    /// `wd up <name>` found that the control copy of the record is not there.
    ControlCopyMissing {
        name: String,
        /// `<host>/<owner>/<repo>` of the control.
        control: String,
    },
    /// `--name` differs from the name that the workspace already has.
    AlreadyMaterialized {
        name: String,
    },
    /// The name of workspace.yaml differs from the one in the record.
    NameChanged {
        recorded: String,
        current: String,
        closing: Box<Closing>,
    },
    /// The name for the new workspace directory is used by the workspace of another control.
    NameTaken {
        name: String,
        control: String,
    },
    /// `.devcontainer/` of a workspace directory, or something under it, is not a real directory or a regular file.
    DevcontainerEntry {
        /// The name of the workspace directory.
        workspace: String,
        path: PathBuf,
        what: String,
    },
    /// The path of the token socket cannot be written to compose.yaml.
    SocketPath {
        path: String,
        /// The first character that compose.yaml cannot hold, or none when the path is not UTF-8.
        found: Option<char>,
    },
    /// devcontainer.json of the control breaks the rules for the items that wd decides. One line per problem.
    ControlDevcontainerJson {
        url: String,
        problems: Vec<yaml::Error>,
    },
    /// The `url` that `control` names is not the control that wd up was given.
    ControlMismatch {
        url: String,
        url_id: String,
        control: String,
        control_url: String,
        control_id: String,
    },
}

impl Recreate {
    /// What to do to recreate the containers. Work in a container that is not stopped is not known to be saved, since wd does not ask the container, so the person checks first and `down` is told to go on.
    pub fn steps(&self) -> String {
        let name = escape(&self.name);
        if !self.running {
            format!("run wd down {name} and then wd up {name}")
        } else if self.enter {
            format!(
                "check inside the container that the work is saved, then run wd down {name} --force and then wd up {name}"
            )
        } else {
            format!(
                "the container is paused or restarting, so it cannot be entered; make it run with docker and check inside that the work is saved, then run wd down {name} --force and then wd up {name}"
            )
        }
    }

    /// The containers, and the command line that enters a running one, which comes before they are removed.
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<Untrusted> = self
            .containers
            .iter()
            .map(|(id, state)| Untrusted::new(format!("{} {}", id.sanitized(), state.sanitized())))
            .collect();
        write!(f, "\nthe containers and their states:\n{}", block(&lines))?;
        if self.enter {
            write!(
                f,
                "\nto look inside a running container first, for example to save work, run: devcontainer exec --workspace-folder {} --config {} -- bash",
                shell_word(&self.folder),
                shell_word(&self.config)
            )?;
        }
        Ok(())
    }
}

impl fmt::Display for UpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpError::MissingTarget => write!(
                f,
                "wd up needs the URL of a control or the name of a workspace: wd up <URL> --identity <key>"
            ),
            UpError::IdentityRequired { url } => write!(
                f,
                "wd up {} brings up a new workspace, so it needs --identity <key>; choose a key under `identities` in ~/.config/wd/identities.yaml",
                quote(url)
            ),
            UpError::BadIdentity { reason } => write!(f, "--identity is invalid: {reason}"),
            UpError::Precheck(lines) => write!(f, "{}", lines.join("\n")),
            UpError::BadName { reason } => write!(f, "--name is invalid: {reason}"),
            UpError::NameWithName => write!(
                f,
                "--name is only for wd up with a URL, since a workspace that wd up names already has its name; remove --name"
            ),
            UpError::IdentityChanged {
                recorded,
                given,
                made_with,
                recreate,
            } => {
                let made_with: Vec<String> = made_with.iter().map(|name| quote(name)).collect();
                write!(
                    f,
                    "the identity of the workspace {} is now {} instead of {}, and the record is rewritten, but its container was made with {}; it must be recreated: {}",
                    quote(&recreate.name),
                    quote(given),
                    quote(recorded),
                    made_with.join(" and "),
                    recreate.steps()
                )?;
                recreate.show(f)
            }
            UpError::Differs { recreate } => {
                if recreate.running {
                    let name = quote(&recreate.name);
                    let which = if recreate.enter {
                        format!("the running container of the workspace {name}")
                    } else {
                        format!("a container of the workspace {name} that is not stopped")
                    };
                    write!(
                        f,
                        "{which} differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {}",
                        recreate.steps()
                    )?;
                } else {
                    write!(
                        f,
                        "the workspace {} has a stopped container that differs from the generated files, so it must be recreated: {}",
                        quote(&recreate.name),
                        recreate.steps()
                    )?;
                }
                recreate.show(f)
            }
            UpError::DevcontainerUp {
                name,
                status,
                stderr,
                stderr_cut,
                result,
            } => {
                let shows = if stderr.is_empty() && result.is_empty() {
                    ""
                } else {
                    " that its output below shows"
                };
                write!(
                    f,
                    "devcontainer up failed with {status}, so the container of the workspace {} may not run; the generated files stay, so fix the cause{shows} and run wd up {} again",
                    quote(name),
                    escape(name)
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits standard error:\n{}", block(stderr))?;
                    if *stderr_cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                if !result.is_empty() {
                    write!(f, "\nits result:\n{}", block(result))?;
                }
                Ok(())
            }
            UpError::InternalUp {
                name,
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
                    "wd internal up failed with {status} in the container of the workspace {}, so the repos in it are not set up; the container keeps running, so fix the cause{shows} and run wd up {} again",
                    quote(name),
                    escape(name)
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits standard error:\n{}", block(stderr))?;
                    if *stderr_cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                if !stdout.is_empty() {
                    write!(f, "\nits standard output:\n{}", block(stdout))?;
                }
                Ok(())
            }
            UpError::OtherPlace {
                name,
                expected,
                containers,
                new,
            } => {
                let (with_dir, without_dir): (Vec<_>, Vec<_>) =
                    containers.iter().partition(|(_, dir)| !dir.is(""));
                let with_dir: Vec<Untrusted> = with_dir
                    .into_iter()
                    .map(|(id, dir)| {
                        Untrusted::new(format!("{} {}", id.sanitized(), dir.sanitized()))
                    })
                    .collect();
                let without_dir: Vec<Untrusted> =
                    without_dir.into_iter().map(|(id, _)| id.clone()).collect();
                let mut sections = Vec::new();
                if !with_dir.is_empty() {
                    sections.push(format!(
                        "the containers and their working directories:\n{}",
                        block(&with_dir)
                    ));
                }
                if !without_dir.is_empty() {
                    sections.push(format!(
                        "the containers without the working directory label:\n{}",
                        block(&without_dir)
                    ));
                }
                writeln!(
                    f,
                    "a workspace in another place exists with the same name: the compose project wd-{} has containers whose working directory is not {}; {}",
                    escape(name),
                    quote(expected),
                    sections.join("\n")
                )?;
                if *new {
                    write!(
                        f,
                        "choose another name for the new workspace with --name <name>"
                    )
                } else {
                    write!(
                        f,
                        "check inside those containers that the work is saved, and remove them by their IDs with docker rm -f -v; if the network wd-{}_default does not have the label wd.workdir {} either, remove it with docker network rm once no container is connected to it; then run wd up again",
                        escape(name),
                        quote(expected)
                    )
                }
            }
            UpError::ControlCopyMissing { name, control } => write!(
                f,
                "the control copy of the workspace {} is missing, so wd up cannot fetch the control {}; give the control's URL again: wd up <URL>",
                quote(name),
                quote(control)
            ),
            UpError::AlreadyMaterialized { name } => write!(
                f,
                "the control is already brought up as {}; run wd up without --name, or with --name {}",
                quote(name),
                escape(name)
            ),
            UpError::NameChanged {
                recorded,
                current,
                closing,
            } => write!(
                f,
                "`name` of workspace.yaml is now {} but the workspace {} was brought up as {}; restore the name with a pull request to the control, or bring it up again with wd up <URL> --identity <key> once the workspace is closed: {}",
                quote(current),
                quote(&closing.name),
                quote(recorded),
                closing.steps()
            ),
            UpError::NameTaken { name, control } => write!(
                f,
                "the workspace name {} is used by the workspace of the control {}; choose another name with --name <name>",
                quote(name),
                quote(control)
            ),
            UpError::DevcontainerEntry {
                workspace,
                path,
                what,
            } => write!(
                f,
                "{} is {what}, so wd neither reads nor writes under .devcontainer/ of the workspace {}; check what is in it, run wd down {}, remove the workspace directory by hand and run wd up <URL> --identity <key> again",
                quote_path(path),
                quote(workspace),
                escape(workspace)
            ),
            UpError::SocketPath { path, found } => {
                write!(f, "the token socket path {} ", quote(path))?;
                match found {
                    Some(':') => write!(
                        f,
                        "has a colon, which compose.yaml cannot hold in the source of a volume"
                    )?,
                    Some(c) => write!(
                        f,
                        "has the character U+{:04X}, which compose.yaml cannot hold",
                        u32::from(*c)
                    )?,
                    None => write!(f, "is not valid UTF-8, which compose.yaml cannot hold")?,
                }
                write!(
                    f,
                    "; set XDG_RUNTIME_DIR to a directory whose path has no such character"
                )
            }
            UpError::ControlDevcontainerJson { url, problems } => {
                for problem in problems {
                    writeln!(
                        f,
                        ".devcontainer/devcontainer.json at origin/HEAD of the control {}: {problem}",
                        quote(url)
                    )?;
                }
                write!(
                    f,
                    "fix .devcontainer/devcontainer.json in the default branch of the control, with a pull request"
                )
            }
            UpError::ControlMismatch {
                url,
                url_id,
                control,
                control_url,
                control_id,
            } => write!(
                f,
                "`control` of workspace.yaml at origin/HEAD of {} names {}, whose url {} gives the identifier {}, but the URL given to wd up gives {}; fix `control` or that url in your clone of the control, or give wd up the URL of the control",
                quote(url),
                quote(control),
                quote(control_url),
                quote(control_id),
                quote(url_id)
            ),
        }
    }
}
