//! The errors of `wd internal delete`.

use std::fmt;

use crate::error::{DETAIL_LINES, more_lines};
use crate::output::{clip, fit, quote};

#[derive(Debug)]
pub enum InternalDeleteError {
    /// There is no instance to delete.
    NothingToDelete { instance: String },
    /// An instance has what would be lost with it, one line each.
    InstanceUnsaved {
        instance: String,
        found: Vec<String>,
        /// This run has removed some of its worktrees already.
        worktrees_removed: bool,
    },
    /// GitHub did not tell whether it has a commit.
    CommitUnknown {
        repo: String,
        commit: String,
        reason: String,
    },
    /// The tmux session of an instance is still there.
    SessionNotEnded { session: String, reason: String },
    /// The command that brings a branch back has no reader, so the branch is not deleted.
    RestoreNotWritten { reason: String },
    /// wd runs in the session that it would end.
    InSession { session: String },
}

impl fmt::Display for InternalDeleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InternalDeleteError::NothingToDelete { instance } => write!(
                f,
                "there is no instance {}, so nothing was deleted",
                quote(instance)
            ),
            InternalDeleteError::InstanceUnsaved {
                instance,
                found,
                worktrees_removed,
            } => {
                let outcome = if *worktrees_removed {
                    "only some of its worktrees, which had no change, are removed"
                } else {
                    "nothing was deleted"
                };
                write!(
                    f,
                    "the instance {} has something that would be lost with it, so {outcome}\nsave what you need elsewhere, push the commits and run wd delete again, or give --force to delete it all",
                    quote(instance)
                )?;
                let room = DETAIL_LINES - 2;
                for line in found.iter().take(room) {
                    write!(f, "\n{}", fit("", line))?;
                }
                if found.len() > room {
                    write!(f, "\n{}", more_lines(found.len() - room))?;
                }
                Ok(())
            }
            InternalDeleteError::CommitUnknown {
                repo,
                commit,
                reason,
            } => write!(
                f,
                "cannot tell whether GitHub has the commit {} of the repo {}, so nothing was deleted\n{}\nrun wd delete again when GitHub can be asked, or give --force to delete the instance with its commits",
                clip(commit, 12),
                quote(repo),
                fit("", reason)
            ),
            InternalDeleteError::RestoreNotWritten { reason } => write!(
                f,
                "the delete stopped in the middle, since the command that brings a branch back cannot be written to the standard output: {reason}\nrun it again, without a pipe that is closed early"
            ),
            InternalDeleteError::InSession { session } => write!(
                f,
                "wd runs in the tmux session {}, which it would end, so nothing was deleted\nrun it outside the session, or run wd delete on the host",
                quote(session)
            ),
            InternalDeleteError::SessionNotEnded { session, reason } => write!(
                f,
                "the tmux session {} cannot be ended, so nothing was deleted\n{}",
                quote(session),
                fit("tmux: ", reason)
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
            InternalDeleteError::NothingToDelete {
                instance: long_name(),
            },
            InternalDeleteError::InstanceUnsaved {
                instance: long_name(),
                found: (0..20).map(|_| long_path().display().to_string()).collect(),
                worktrees_removed: true,
            },
            InternalDeleteError::CommitUnknown {
                repo: long_name(),
                commit: "0".repeat(40),
                reason: long_path().display().to_string(),
            },
            InternalDeleteError::RestoreNotWritten {
                reason: "Broken pipe (os error 32)".to_owned(),
            },
            InternalDeleteError::InSession {
                session: long_name(),
            },
            InternalDeleteError::SessionNotEnded {
                session: long_name(),
                reason: long_path().display().to_string(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
