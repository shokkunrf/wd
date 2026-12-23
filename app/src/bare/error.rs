//! The errors of the bare repos in the container and of their worktrees.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{DETAIL_LINES, REASON_CLIP, URL_CLIP, git_lines_up_to, quote_path};
use crate::output::{CLIP, clip, escape, quote};

#[derive(Debug)]
pub enum BareError {
    /// The local branch of an instance could not be moved to the base, since it is not at the commit that was checked.
    BranchMoved {
        repo: String,
        branch: String,
        /// What git said, which tells it apart from another failure.
        stderr: Vec<u8>,
        retry: &'static str,
    },
    /// The local branch of an instance is checked out in a worktree somewhere else.
    BranchCheckedOut {
        repo: String,
        branch: String,
        path: PathBuf,
        retry: &'static str,
    },
    /// The path for the worktree of a repo in an instance is taken by something that wd cannot take over.
    WorktreeInTheWay {
        repo: String,
        path: PathBuf,
        reason: String,
        /// The command that the user runs again once the path is clear.
        retry: &'static str,
    },
    /// origin of a bare cannot be fetched from.
    FetchFailed {
        repo: String,
        url: String,
        stderr: Vec<u8>,
    },
    /// git failed on a bare.
    BareGit {
        command: &'static str,
        path: PathBuf,
        status: String,
        stderr: Vec<u8>,
        /// The command that the user runs again, which is the one that ran git.
        retry: &'static str,
    },
    /// workspace.yaml of the commit cannot be read.
    WorkspaceYamlUnreadable { sha: String, reason: String },
}

impl BareError {
    /// The stop for a stale entry of a worktree at `path` that is detached at `head`, which `base` does not have.
    pub fn stale_detached(
        repo: &str,
        path: &Path,
        head: &str,
        base: &str,
        retry: &'static str,
    ) -> BareError {
        BareError::WorktreeInTheWay {
            repo: repo.to_owned(),
            path: path.to_owned(),
            reason: format!(
                "a stale entry there is detached at the commit {}\nthe base {} does not have it, so forgetting the entry would lose the commit",
                quote(head),
                quote(&clip(base, CLIP))
            ),
            retry,
        }
    }
}

impl fmt::Display for BareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BareError::BranchMoved {
                repo,
                branch,
                stderr,
                retry,
            } => {
                write!(
                    f,
                    "the branch {} of the repo {} moved while {retry} ran, so it was not moved to the base\nrun {retry} again",
                    quote(&clip(branch, CLIP)),
                    quote(repo)
                )?;
                git_lines_up_to(f, stderr, DETAIL_LINES - 1)
            }
            BareError::BranchCheckedOut {
                repo,
                branch,
                path,
                retry,
            } => write!(
                f,
                "the branch {} of the repo {} is checked out in another worktree, so the new worktree cannot take it\nthe other worktree is {}\nremove or move it with git worktree remove or git worktree move on repos/{}.git, and run {retry} again",
                quote(&clip(branch, CLIP)),
                quote(repo),
                quote_path(path),
                escape(repo)
            ),
            BareError::WorktreeInTheWay {
                repo,
                path,
                reason,
                retry,
            } => write!(
                f,
                "the worktree of the repo {} cannot be made at its path\nthe path is {}\n{reason}\nmove what is there with git worktree move, or remove it with git worktree remove, on repos/{}.git\nunlock it first with git worktree unlock if it is locked, push or merge the commits that stay on its branch, and run {retry} again",
                quote(repo),
                quote_path(path),
                escape(repo)
            ),
            BareError::FetchFailed { repo, url, stderr } => {
                write!(
                    f,
                    "cannot reach origin of the repo {}\ncheck the network and the credentials; the URL is {}",
                    quote(repo),
                    quote(&clip(url, URL_CLIP))
                )?;
                git_lines_up_to(f, stderr, DETAIL_LINES - 1)
            }
            BareError::BareGit {
                command,
                path,
                status,
                stderr,
                retry,
            } => {
                write!(
                    f,
                    "git {command} failed with {status}\ncheck the repo and run {retry} again\nit ran for {}",
                    quote_path(path)
                )?;
                git_lines_up_to(f, stderr, DETAIL_LINES - 2)
            }
            BareError::WorkspaceYamlUnreadable { sha, reason } => write!(
                f,
                "workspace.yaml at the commit {} of the control cannot be used\n{}\nfix it in the control, merge it, and run wd up on the host",
                quote(sha),
                clip(reason, REASON_CLIP)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name, long_path};

    #[test]
    fn the_detail_lines_of_an_error_of_internal_up_are_cut_to_fifteen_with_the_git_lines_after_its_own()
     {
        let many: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let fetch = |stderr: &str| BareError::FetchFailed {
            repo: "app".to_owned(),
            url: "https://github.com/o/r".to_owned(),
            stderr: stderr.as_bytes().to_vec(),
        };
        let git = |stderr: &str| BareError::BareGit {
            command: "fetch",
            path: PathBuf::from("/r"),
            status: "exit status: 1".to_owned(),
            stderr: stderr.as_bytes().to_vec(),
            retry: "wd up",
        };
        // Each has its own detail lines, which the git lines follow.
        for own in [1, 2] {
            let make = |stderr: &str| if own == 1 { fetch(stderr) } else { git(stderr) };
            let room = DETAIL_LINES - own;
            let text = make(&many).to_string();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 1 + DETAIL_LINES + 1, "{text}");
            assert_eq!(&lines[1 + own..3 + own], ["line 0", "line 1"]);
            assert_eq!(
                &lines[lines.len() - 2..],
                [
                    format!("line {}", room - 1),
                    format!("and {} more", 40 - room)
                ]
            );
            let fits: String = (0..room).map(|n| format!("line {n}\n")).collect();
            let text = make(&fits).to_string();
            assert_eq!(text.lines().count(), 1 + DETAIL_LINES, "{text}");
            assert!(!text.contains("more"), "{text}");
        }
    }

    #[test]
    fn the_errors_of_internal_open_about_a_branch_fit_in_lines_that_the_host_shows_whole() {
        let moved = BareError::BranchMoved {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            stderr: "fatal: no\n".repeat(40).into_bytes(),
            retry: "wd open",
        };
        let checked_out = BareError::BranchCheckedOut {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            path: long_path(),
            retry: "wd open",
        };
        for err in [moved, checked_out] {
            assert_shows_whole(&err);
            assert!(err.to_string().contains("run wd open again"), "{err}");
        }
    }

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            BareError::FetchFailed {
                repo: "app".to_owned(),
                url: "https://github.com/o/r".to_owned(),
                stderr: "fatal: no\n".repeat(40).into_bytes(),
            },
            BareError::BareGit {
                command: "worktree list",
                path: PathBuf::from(format!("/workspaces/{0}/repos/{0}.git", long_name())),
                status: "exit status: 128".to_owned(),
                stderr: "fatal: no\n".repeat(40).into_bytes(),
                retry: "wd up",
            },
            BareError::WorkspaceYamlUnreadable {
                sha: "a".repeat(40),
                reason: "it has no workspace.yaml".to_owned(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
