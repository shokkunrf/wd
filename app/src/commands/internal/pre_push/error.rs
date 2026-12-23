//! The errors of `wd internal pre-push`.

use std::fmt;

use crate::output::quote;

#[derive(Debug)]
pub enum PrePushError {
    /// The push is to the branch that origin/HEAD points to.
    ProtectedPush { remote: String, branch: String },
    /// The protected branch cannot be told, so no push can be judged.
    ProtectedUnknown { reason: String },
    /// A line that git gave to the pre-push hook is not `<local ref> <local SHA> <remote ref> <remote SHA>`.
    PushLine { line: String },
}

impl fmt::Display for PrePushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrePushError::ProtectedPush { remote, branch } => write!(
                f,
                "refusing to push to the branch {} of {}, which origin/HEAD points to; push a branch of your own and open a pull request",
                quote(branch),
                quote(remote)
            ),
            PrePushError::ProtectedUnknown { reason } => write!(
                f,
                "cannot tell the protected branch, so no push is allowed: {reason}"
            ),
            PrePushError::PushLine { line } => write!(
                f,
                "git gave the pre-push hook the line {}, which is not <local ref> <local SHA> <remote ref> <remote SHA>",
                quote(line)
            ),
        }
    }
}
