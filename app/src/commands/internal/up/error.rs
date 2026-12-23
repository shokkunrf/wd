//! The errors of `wd internal up`.

use std::fmt;
use std::path::PathBuf;

use crate::error::{DETAIL_LINES, REASON_CLIP, more_lines, quote_path};
use crate::output::{CLIP, clip, escape, fit, quote};
use crate::yaml;

#[derive(Debug)]
pub enum InternalUpError {
    /// An argument of `wd internal up` is missing.
    MissingArgument { what: &'static str },
    /// An argument of `wd internal up` is not in its format.
    BadArgument {
        what: &'static str,
        /// Names the value and says what is wrong with it.
        reason: String,
    },
    /// The name that the host gave is not the workspace of the container.
    NameDiffers { given: String, workspace: String },
    /// Tools that the image must have are not in PATH.
    ToolsMissing { names: Vec<&'static str> },
    /// The git of the container is older than the oldest that wd runs.
    GitTooOld {
        /// The first line that `git --version` printed.
        printed: String,
        minimum: (u32, u32),
    },
    /// What `git --version` of the container gave cannot be read as a version.
    GitVersionUnreadable { reason: String, minimum: (u32, u32) },
    /// The `remote.origin.url` of the bare of the control gives another identifier than the URL of the host.
    ControlOriginDiffers {
        /// The repo of the control, whose bare it is.
        repo: String,
        expected: String,
        found: String,
    },
    /// The bare of a repo that is not the control gives another identifier than workspace.yaml.
    RepoOriginDiffers {
        repo: String,
        expected: String,
        found: String,
    },
    /// The repos that workspace.yaml no longer has hold work that is not saved.
    UnsavedWork {
        /// A repo and an instance whose worktree has a change.
        dirty: Vec<(String, String)>,
        /// The repos whose bare has a commit that is nowhere else.
        unpushed: Vec<String>,
        /// A repo and a worktree of its bare that wd does not remove, which holds the bare.
        worktrees: Vec<(String, PathBuf)>,
        /// This run has taken worktrees of these repos out of the instances before it stopped.
        worktrees_removed: bool,
    },
    /// The commit that the host read is not in the bare of the control after the fetch.
    CommitMissing { sha: String },
    /// workspace.yaml of the commit does not pass validate. One line per problem.
    WorkspaceInvalid {
        sha: String,
        problems: Vec<yaml::Error>,
    },
    /// workspace.yaml of the commit is not the one that the arguments of wd internal up describe.
    WorkspaceDiffers { sha: String, reason: String },
    /// The token socket cannot be connected to from the container.
    SocketGone { socket: PathBuf, reason: String },
}

impl fmt::Display for InternalUpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InternalUpError::MissingArgument { what } => write!(
                f,
                "wd internal up is missing {what}\nit takes <name> <SHA> <control repo> <control URL>, which wd up on the host gives; run wd up on the host"
            ),
            InternalUpError::BadArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal up is invalid\n{}\nwd up on the host gives it from workspace.yaml and the control, so run wd up again",
                clip(reason, REASON_CLIP)
            ),
            InternalUpError::NameDiffers { given, workspace } => write!(
                f,
                "wd internal up was given the name {}, but this container is of the workspace {}\nrun wd down and then wd up for this workspace on the host",
                quote(given),
                quote(workspace)
            ),
            InternalUpError::ToolsMissing { names } => {
                let names: Vec<&str> = names.to_vec();
                write!(
                    f,
                    "the tools that the image needs are missing: {}\nno executable of each name is in PATH, and for gh none outside /usr/local/wd\ninstall them in the Dockerfile or the image of the control, then run wd down and then wd up for this workspace on the host",
                    names.join(", ")
                )
            }
            InternalUpError::GitTooOld { printed, minimum } => write!(
                f,
                "the container's git is too old: git --version printed {}\nwd needs git {}.{} or newer, since git worktree list --porcelain -z needs it\ninstall a newer git in the Dockerfile or the image of the control, then run wd down and then wd up for this workspace on the host",
                quote(&clip(printed, CLIP)),
                minimum.0,
                minimum.1
            ),
            InternalUpError::GitVersionUnreadable { reason, minimum } => write!(
                f,
                "cannot read the version of the container's git: git --version {reason}\nwd needs git {}.{} or newer\ncheck the git in the Dockerfile or the image of the control, then run wd down and then wd up for this workspace on the host",
                minimum.0, minimum.1
            ),
            InternalUpError::ControlOriginDiffers {
                repo,
                expected,
                found,
            } => write!(
                f,
                "the bare of the control repo {} has another origin than the URL that the host gave\nthe bare has the origin:\n{}\nthe URL that the host gave has the identifier:\n{}\nsave the work of the worktrees of repos/{}.git in this container, remove the bare, and run wd up on the host\nrunning wd up alone stops here again",
                quote(repo),
                fit("  ", found),
                fit("  ", &quote(expected)),
                escape(repo)
            ),
            InternalUpError::RepoOriginDiffers {
                repo,
                expected,
                found,
            } => write!(
                f,
                "the bare of the repo {} has another origin than workspace.yaml gives the repo\nthe bare has the origin:\n{}\nthe url of the repo in workspace.yaml has the identifier:\n{}\nsave the work of the worktrees of repos/{}.git in this container, remove the bare, and run wd up on the host\nrunning wd up alone stops here again",
                quote(repo),
                fit("  ", found),
                fit("  ", &quote(expected)),
                escape(repo)
            ),
            InternalUpError::UnsavedWork {
                dirty,
                unpushed,
                worktrees,
                worktrees_removed,
            } => {
                let outcome = if *worktrees_removed {
                    "the bares of them are not removed, although the worktrees of the instances that had no change are removed already"
                } else {
                    "they are not removed"
                };
                write!(
                    f,
                    "there is work that is not saved, or a worktree that wd does not remove, in repos that workspace.yaml does not have any more\n{outcome}\nsave the work or push it, remove the worktrees, and run wd up again"
                )?;
                let lines = dirty
                    .iter()
                    .map(|(repo, instance)| {
                        format!(
                            "the worktree of the repo {} in the instance {} has changes",
                            quote(repo),
                            quote(instance)
                        )
                    })
                    .chain(unpushed.iter().map(|repo| {
                        format!(
                            "the repo {} has commits that origin does not have",
                            quote(repo)
                        )
                    }))
                    .chain(worktrees.iter().map(|(repo, path)| {
                        format!(
                            "the repo {} has the worktree {}",
                            quote(repo),
                            quote_path(path)
                        )
                    }));
                let room = DETAIL_LINES - 2;
                for line in lines.clone().take(room) {
                    write!(f, "\n{line}")?;
                }
                let hidden = lines.count().saturating_sub(room);
                if hidden > 0 {
                    write!(f, "\n{}", more_lines(hidden))?;
                }
                Ok(())
            }
            InternalUpError::CommitMissing { sha } => write!(
                f,
                "origin and the control copy on the host differ\nthe commit {} is not in the bare of the control after the fetch\nrun wd up on the host again",
                quote(sha)
            ),
            InternalUpError::WorkspaceInvalid { sha, problems } => {
                write!(
                    f,
                    "workspace.yaml at the commit {} of the control is invalid\nfix workspace.yaml in the control, merge it, and run wd up on the host",
                    quote(sha)
                )?;
                for problem in problems.iter().take(DETAIL_LINES - 1) {
                    write!(f, "\n{problem}")?;
                }
                if problems.len() > DETAIL_LINES - 1 {
                    write!(f, "\n{}", more_lines(problems.len() - (DETAIL_LINES - 1)))?;
                }
                Ok(())
            }
            InternalUpError::WorkspaceDiffers { sha, reason } => write!(
                f,
                "workspace.yaml at the commit {} of the control is not the one that wd internal up was given\n{}\nrun wd up on the host again",
                quote(sha),
                clip(reason, REASON_CLIP)
            ),
            InternalUpError::SocketGone { socket, reason } => write!(
                f,
                "the token socket is no longer valid\nit is {}: {}\nrun wd down and then wd up for this workspace on the host",
                quote_path(socket),
                clip(reason, REASON_CLIP)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_identifier, long_name, long_path};

    #[test]
    fn the_error_of_a_bare_with_another_origin_than_workspace_yaml_fits_in_lines_that_the_host_shows_whole()
     {
        assert_shows_whole(&InternalUpError::RepoOriginDiffers {
            repo: long_name(),
            expected: long_identifier(),
            found: quote(&long_identifier()),
        });
    }

    #[test]
    fn the_error_of_work_that_is_not_saved_fits_in_lines_that_the_host_shows_whole() {
        for worktrees_removed in [false, true] {
            let err = InternalUpError::UnsavedWork {
                dirty: (0..9)
                    .map(|n| (long_name(), format!("{n}{}", long_name())))
                    .collect(),
                unpushed: vec![long_name(), long_name()],
                worktrees: (0..9).map(|_| (long_name(), long_path())).collect(),
                worktrees_removed,
            };
            assert_shows_whole(&err);
            let text = err.to_string();
            assert!(
                text.lines()
                    .nth(2)
                    .is_some_and(|line| line.contains("run wd up again")),
                "{text}"
            );
            assert!(
                text.lines()
                    .last()
                    .is_some_and(|line| line.starts_with("and ")),
                "{text}"
            );
        }
    }

    #[test]
    fn the_errors_of_internal_up_that_ask_for_a_new_container_leave_the_call_name_to_the_host() {
        let errors = [
            InternalUpError::NameDiffers {
                given: "one".to_owned(),
                workspace: "two".to_owned(),
            },
            InternalUpError::ToolsMissing {
                names: vec!["tmux"],
            },
            InternalUpError::GitTooOld {
                printed: "git version 2.35.0".to_owned(),
                minimum: (2, 36),
            },
            InternalUpError::GitVersionUnreadable {
                reason: "failed with exit status: 1".to_owned(),
                minimum: (2, 36),
            },
            InternalUpError::SocketGone {
                socket: PathBuf::from("/wd/token.sock"),
                reason: "cannot connect".to_owned(),
            },
        ];
        for err in &errors {
            let text = err.to_string();
            let last = text.lines().last().unwrap_or_default();
            assert_eq!(
                last.rsplit(", then ")
                    .next()
                    .unwrap_or(last)
                    .trim_start_matches("run "),
                "wd down and then wd up for this workspace on the host",
                "{text}"
            );
            assert!(
                !text.contains("wd down one") && !text.contains("wd down two"),
                "{text}"
            );
        }
    }

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            InternalUpError::MissingArgument {
                what: "<control URL>",
            },
            InternalUpError::BadArgument {
                what: "<control URL>",
                reason: "x".repeat(400),
            },
            InternalUpError::NameDiffers {
                given: long_name(),
                workspace: long_name(),
            },
            InternalUpError::ToolsMissing {
                names: vec!["git", "gh", "tmux"],
            },
            InternalUpError::GitTooOld {
                printed: "git version 2.35.0 ".repeat(20),
                minimum: (2, 36),
            },
            InternalUpError::GitVersionUnreadable {
                reason: format!("printed {}", quote(&clip(&"y".repeat(300), CLIP))),
                minimum: (2, 36),
            },
            InternalUpError::ControlOriginDiffers {
                repo: long_name(),
                expected: long_identifier(),
                found: quote(&long_identifier()),
            },
            InternalUpError::CommitMissing {
                sha: "a".repeat(40),
            },
            InternalUpError::WorkspaceInvalid {
                sha: "a".repeat(40),
                problems: Vec::new(),
            },
            InternalUpError::WorkspaceDiffers {
                sha: "a".repeat(40),
                reason: format!(
                    "its name is {}, not {}",
                    quote(&long_name()),
                    quote(&long_name())
                ),
            },
            InternalUpError::SocketGone {
                socket: PathBuf::from("/wd/token.sock"),
                reason: "cannot connect: Connection refused (os error 111)".to_owned(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
