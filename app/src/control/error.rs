//! The errors of the copy of the control on the host.

use std::fmt;
use std::path::PathBuf;

use crate::control::devcontainer;
use crate::control::devcontainer::Problem;
use crate::error::{git_lines, quote_path};
use crate::output::{escape, quote, shell_word};
use crate::yaml;

/// A workspace whose control no longer says what it was brought up from, which a message tells how to close by hand.
#[derive(Debug)]
pub struct Closing {
    /// The call name, which `wd down` takes.
    pub name: String,
    /// The directory of the generated files, which compose records on the containers as their working directory.
    pub workdir: String,
    /// The command line that enters the container of the workspace.
    pub enter: String,
}

#[derive(Debug)]
pub enum ControlError {
    GitFailed {
        command: &'static str,
        path: PathBuf,
        status: String,
        stderr: Vec<u8>,
    },
    Unreachable {
        url: String,
        stderr: Vec<u8>,
    },
    OriginEmpty {
        url: String,
    },
    NoWorkspaceYaml {
        url: String,
        /// Whether origin/HEAD led to a commit.
        head_resolved: bool,
        /// The branches of origin that have workspace.yaml.
        branches: Vec<String>,
        /// The workspace that was brought up from the control, if there is one.
        brought_up_as: Option<Box<Closing>>,
    },
    WorkspaceYamlMode {
        url: String,
        mode: String,
    },
    /// workspace.yaml of the control does not pass validate. One line per problem.
    ControlWorkspace {
        url: String,
        problems: Vec<yaml::Error>,
    },
    /// `.devcontainer/` of the control cannot be copied.
    DevcontainerTree {
        url: String,
        problem: Problem,
    },
}

impl Closing {
    /// The steps for a running, a stopped and a removed container, then the command line that enters a running one on a line of its own.
    pub fn steps(&self) -> String {
        let name = escape(&self.name);
        let filter = shell_word(&format!(
            "label=com.docker.compose.project.working_dir={}",
            self.workdir
        ));
        format!(
            "while its container is running, check inside it that the work of each instance is pushed, then run wd down {name} and remove the workspace directory by hand; docker ps -a --filter {filter} shows the ID of a stopped container, and docker start <ID> starts it first; once the container is gone, remove the directory by hand, though the work can then no longer be checked inside the container\nto enter the running container: {}",
            self.enter
        )
    }
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ControlError::GitFailed {
                command,
                path,
                status,
                stderr,
            } => {
                write!(
                    f,
                    "git {command} failed for {} with {status}; remove {} and run wd up again",
                    quote_path(path),
                    quote_path(path)
                )?;
                git_lines(f, stderr)
            }
            ControlError::Unreachable { url, stderr } => {
                write!(
                    f,
                    "cannot reach the control {}; check the network and the credentials, and for a github-app identity that the GitHub App is installed on that repository",
                    quote(url)
                )?;
                git_lines(f, stderr)
            }
            ControlError::OriginEmpty { url } => write!(
                f,
                "origin of the control {} has no branches; in your clone of the control, write workspace.yaml and .devcontainer/devcontainer.json at its top level, check workspace.yaml with wd validate, then commit and push them",
                quote(url)
            ),
            ControlError::NoWorkspaceYaml {
                url,
                head_resolved,
                branches,
                brought_up_as,
            } => {
                if *head_resolved {
                    write!(
                        f,
                        "workspace.yaml is not at origin/HEAD of the control {}",
                        quote(url)
                    )?;
                } else {
                    write!(
                        f,
                        "origin/HEAD of the control {} does not lead to a commit, so workspace.yaml cannot be read from the default branch",
                        quote(url)
                    )?;
                }
                if branches.is_empty() {
                    write!(
                        f,
                        ", and no branch has it; in your clone of the control, write workspace.yaml at its top level and check it with wd validate, then commit and push it to the default branch"
                    )?;
                } else {
                    let names: Vec<String> = branches.iter().map(|b| quote(b)).collect();
                    write!(
                        f,
                        ", but the branches {} have it; merge the pull request that brings it to the default branch",
                        names.join(", ")
                    )?;
                }
                if let Some(workspace) = brought_up_as {
                    write!(
                        f,
                        "\nto close the workspace {} that was brought up from this control instead: {}",
                        quote(&workspace.name),
                        workspace.steps()
                    )?;
                }
                Ok(())
            }
            ControlError::WorkspaceYamlMode { url, mode } => write!(
                f,
                "workspace.yaml at origin/HEAD of the control {} does not pass validate, since it is not a regular file but has the mode {}; in your clone of the control, make it a regular file that is not executable, then commit and push it",
                quote(url),
                escape(mode)
            ),
            ControlError::ControlWorkspace { url, problems } => {
                for problem in problems {
                    writeln!(
                        f,
                        "workspace.yaml at origin/HEAD of the control {}: {problem}",
                        quote(url)
                    )?;
                }
                write!(
                    f,
                    "fix workspace.yaml in your clone of the control, then commit and push it"
                )
            }
            ControlError::DevcontainerTree { url, problem } => {
                let url = quote(url);
                match problem {
                    Problem::Missing => write!(
                        f,
                        ".devcontainer/devcontainer.json is not at origin/HEAD of the control {url}; add it to the default branch of the control with a pull request"
                    ),
                    Problem::NotDirectory { mode } => write!(
                        f,
                        ".devcontainer at origin/HEAD of the control {url} is not a directory but has the mode {}; replace it with a directory that holds devcontainer.json, with a pull request to the default branch of the control",
                        escape(mode)
                    ),
                    Problem::Mode { path, mode } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} has the mode {}, but wd copies only regular files, whose modes are 100644 and 100755 (120000 is a symlink and 160000 a submodule); make it a regular file or remove it",
                        quote(path),
                        escape(mode)
                    ),
                    Problem::Path { path, reason } => write!(
                        f,
                        "the path {} at origin/HEAD of the control {url} cannot be copied, since {reason}; a path has no empty component, no \".\" or \"..\" component, no \".git\" component in any case, only UTF-8 and no control character; rename it",
                        quote(path)
                    ),
                    Problem::TooManyFiles { path } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} is the file after the limit of {} files under .devcontainer; reduce the files",
                        quote(path),
                        devcontainer::MAX_FILES
                    ),
                    Problem::TooLarge { path, total } => write!(
                        f,
                        "the files under .devcontainer at origin/HEAD of the control {url} come to {total} bytes with {}, over the limit of {} bytes (16 MiB); reduce them",
                        quote(path),
                        devcontainer::MAX_TOTAL
                    ),
                    Problem::JsonTooLarge { size } => write!(
                        f,
                        ".devcontainer/devcontainer.json at origin/HEAD of the control {url} is {size} bytes, over the limit of {} bytes (1 MiB); reduce it",
                        devcontainer::MAX_JSON
                    ),
                    Problem::ComposeYaml { path } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} overlaps with .devcontainer/compose.yaml, the file that wd writes; remove it or rename it",
                        quote(path)
                    ),
                    Problem::LockDirectory { path } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} is under a directory named devcontainer-lock.json, but that name is for the lock file, which wd and the devcontainer CLI write; remove the directory or rename it",
                        quote(path)
                    ),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_lines_keep_quotes_and_escape_control_characters() {
        let err = ControlError::Unreachable {
            url: "https://github.com/o/r".to_owned(),
            stderr: b"fatal: 'x' \x1b[31mred\n\nremote: done  \n".to_vec(),
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(lines, ["fatal: 'x' \\u{1b}[31mred", "remote: done"]);
    }
}
