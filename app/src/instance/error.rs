//! The errors of making an instance and of finding one.

use std::fmt;
use std::path::PathBuf;

use crate::error::{DETAIL_LINES, more_lines, quote_path};
use crate::output::{CLIP, clip, escape, fit, quote};
use crate::yaml;

#[derive(Debug)]
pub enum InstanceError {
    /// A local branch of an instance has commits that the default branch of origin does not have.
    BranchKept {
        repo: String,
        branch: String,
        /// The base as `origin/<branch>`.
        base: String,
        /// Whether pushing the branch to origin makes it the base, which is so when the base is the instance's own branch of origin and not the default branch.
        push_makes_base: bool,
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
    /// `instances/<instance>/` is there, but its instance.lock cannot be had.
    InstanceUnreadable {
        instance: String,
        path: PathBuf,
        reason: String,
    },
    /// The bare of a repo of workspace.yaml is not there.
    BareMissing { repo: String, path: PathBuf },
    /// The system clock gives no time that instance.lock can hold.
    ClockUnusable,
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstanceError::BranchKept {
                repo,
                branch,
                base,
                push_makes_base,
                retry,
            } => {
                write!(
                    f,
                    "the branch {} of the repo {} has commits that its base lacks\nthose commits are not in {}, so the branch cannot be moved to the base of the new worktree\n",
                    quote(&clip(branch, CLIP)),
                    quote(repo),
                    quote(&clip(base, CLIP))
                )?;
                if *push_makes_base {
                    write!(
                        f,
                        "push the branch to origin, where it becomes the base, or rename it in repos/{}.git",
                        escape(repo)
                    )?;
                } else {
                    write!(
                        f,
                        "merge them into the base through a pull request, or rename the branch with git branch -m in repos/{}.git",
                        escape(repo)
                    )?;
                }
                write!(
                    f,
                    ", and run {retry} again\ndo not remove the branch while its commits are needed, since they are not on origin, the bare keeps no reflog, and they are lost for good"
                )
            }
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
            InstanceError::InstanceUnreadable {
                instance,
                path,
                reason,
            } => write!(
                f,
                "the instance {} is there, but its instance.lock cannot be used\n{}\n{}\nnothing was changed, so check the instance by hand: a wd open of it may still be running\na stopped one leaves worktrees, which git worktree remove takes back on each repos/<repo>.git\nthen remove instances/{} when it holds nothing that you need",
                quote(instance),
                fit("the file: ", &quote_path(path)),
                fit("the reason: ", reason),
                escape(instance)
            ),
            InstanceError::BareMissing { repo, path } => write!(
                f,
                "the bare of the repo {} is not there\n{}\nrun wd up on the host",
                quote(repo),
                fit("it does not exist: ", &quote_path(path))
            ),
            InstanceError::ClockUnusable => write!(
                f,
                "the clock of the container gives no time between 1970 and 9999 for instance.lock; set the clock"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name, long_path};

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            InstanceError::WorkspaceCopyMissing {
                path: long_path().join(".wd/workspace.yaml"),
            },
            InstanceError::InstanceUnreadable {
                instance: long_name(),
                path: long_path().join("instance.lock"),
                reason: "it has no instance.lock".to_owned(),
            },
            InstanceError::InstanceUnreadable {
                instance: long_name(),
                path: long_path().join("instance.lock"),
                reason: format!("its instance.lock cannot be read: {}", "x".repeat(300)),
            },
            InstanceError::BareMissing {
                repo: long_name(),
                path: long_path(),
            },
            InstanceError::ClockUnusable,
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
