//! The errors of making an instance and of finding one.

use std::fmt;
use std::path::PathBuf;

use crate::bare::Lack;
use crate::error::{DETAIL_LINES, more_lines, quote_path};
use crate::output::{CLIP, clip, escape, fit, quote};
use crate::yaml;

#[derive(Debug)]
pub enum InstanceError {
    /// The local branch of a new instance has commits that its base does not have.
    BranchKept {
        repo: String,
        branch: String,
        /// The base as `origin/<branch>`.
        base: String,
        /// The command that the user runs again once the branch is dealt with.
        retry: &'static str,
    },
    /// The branch that `default_ref` names is not in origin.
    BaseMissing {
        repo: String,
        branch: String,
        /// Whether `wd internal open` stops, which reads the workspace.yaml that `wd up` applied.
        open: bool,
    },
    /// `.wd/workspace.yaml`, which the last `wd internal up` copies, is not there.
    WorkspaceCopyMissing { path: PathBuf },
    /// `.wd/workspace.yaml` does not pass validate. One line per problem.
    WorkspaceCopyInvalid {
        path: PathBuf,
        problems: Vec<yaml::Error>,
    },
    /// `instances/<instance>/` is there, but these repos have no worktree there that can be used.
    InstanceIncomplete {
        instance: String,
        repos: Vec<(String, Lack)>,
    },
    /// The bare of a repo of workspace.yaml is not there.
    BareMissing { repo: String, path: PathBuf },
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstanceError::BranchKept {
                repo,
                branch,
                base,
                retry,
            } => write!(
                f,
                "the branch {} of the repo {} has commits that its base lacks\nthose commits are not in {}, so the branch cannot be moved to the base of the new worktree\npush the branch to origin, where it becomes the base, or rename it in repos/{}.git, and run {retry} again\ndo not remove the branch while its commits are needed, since they are not on origin, the bare keeps no reflog, and they are lost for good",
                quote(&clip(branch, CLIP)),
                quote(repo),
                quote(&clip(base, CLIP)),
                escape(repo)
            ),
            InstanceError::BaseMissing { repo, branch, open } => write!(
                f,
                "origin of the repo {} has no branch {}, which default_ref of the repo names\n{}",
                quote(repo),
                quote(&clip(branch, CLIP)),
                if *open {
                    "fix default_ref in workspace.yaml and run wd up on the host, or push the branch, and run wd open again"
                } else {
                    "fix default_ref in workspace.yaml or push the branch"
                }
            ),
            InstanceError::WorkspaceCopyMissing { path } => write!(
                f,
                "wd up has not finished, since the copy of workspace.yaml is not there\n{}\nrun wd up on the host",
                fit("the file: ", &quote_path(path))
            ),
            InstanceError::WorkspaceCopyInvalid { path, problems } => {
                write!(
                    f,
                    "the copy of workspace.yaml does not pass validate\n{}",
                    fit("the file: ", &quote_path(path))
                )?;
                for problem in problems.iter().take(DETAIL_LINES - 3) {
                    write!(f, "\n{}", fit("", &problem.to_string()))?;
                }
                if problems.len() > DETAIL_LINES - 3 {
                    write!(f, "\n{}", more_lines(problems.len() - (DETAIL_LINES - 3)))?;
                }
                write!(f, "\nrun wd up on the host to write it again")
            }
            InstanceError::InstanceIncomplete { instance, repos } => {
                write!(
                    f,
                    "the instance {} is not complete, so it was not opened",
                    quote(instance)
                )?;
                for (repo, lack) in repos.iter().take(DETAIL_LINES - 2) {
                    let lack = match lack {
                        Lack::Absent => "it has no worktree in the instance",
                        Lack::Unfinished => "a run that was making its worktree was killed",
                        Lack::Gone => "its worktree is gone or broken",
                    };
                    write!(f, "\nthe repo {}: {lack}", quote(repo))?;
                }
                if repos.len() > DETAIL_LINES - 2 {
                    write!(f, "\n{}", more_lines(repos.len() - (DETAIL_LINES - 2)))?;
                }
                write!(
                    f,
                    "\nrun wd up on the host, which makes the worktrees, and run wd open again"
                )
            }
            InstanceError::BareMissing { repo, path } => write!(
                f,
                "the bare of the repo {} is not there\n{}\nrun wd up on the host",
                quote(repo),
                fit("it does not exist: ", &quote_path(path))
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name, long_path};

    #[test]
    fn the_errors_of_internal_open_about_the_instance_end_with_the_next_step_on_a_line_of_its_own()
    {
        let incomplete = InstanceError::InstanceIncomplete {
            instance: "work".to_owned(),
            repos: vec![
                ("app".to_owned(), Lack::Absent),
                ("tool".to_owned(), Lack::Gone),
            ],
        };
        assert_eq!(
            incomplete.to_string().lines().collect::<Vec<_>>(),
            [
                "the instance \"work\" is not complete, so it was not opened",
                "the repo \"app\": it has no worktree in the instance",
                "the repo \"tool\": its worktree is gone or broken",
                "run wd up on the host, which makes the worktrees, and run wd open again",
            ]
        );
    }

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            InstanceError::BaseMissing {
                repo: long_name(),
                branch: "b".repeat(100),
                open: true,
            },
            InstanceError::WorkspaceCopyMissing {
                path: long_path().join(".wd/workspace.yaml"),
            },
            InstanceError::InstanceIncomplete {
                instance: long_name(),
                repos: (0..20)
                    .map(|n| (format!("{n}{}", long_name()), Lack::Unfinished))
                    .collect(),
            },
            InstanceError::BareMissing {
                repo: long_name(),
                path: long_path(),
            },
            InstanceError::WorkspaceCopyInvalid {
                path: long_path().join(".wd/workspace.yaml"),
                problems: (0..20)
                    .map(|n| {
                        yaml::Error::new(
                            yaml::Pos {
                                line: n + 1,
                                column: 1,
                            },
                            "x".repeat(300),
                        )
                    })
                    .collect(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
