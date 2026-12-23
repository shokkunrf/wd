//! The lock of a workspace in the container, which one run that makes or removes worktrees holds at a time.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use std::process::Stdio;

use crate::error::Error;
use crate::fs;
use crate::output;

/// What a run writes when it waits, which the host shows when it reads it and not after the run.
pub const WAITING: &str =
    "another operation of wd is running in this workspace; waiting for it to end";

/// The lock is released when the process and every git that got it have ended, however they end.
pub struct Lock {
    file: File,
}

impl Lock {
    /// Takes the lock of the workspace at `root`, and waits while another run holds it.
    pub fn take(root: &Path) -> Result<Lock, Error> {
        let dir = root.join(".wd");
        fs::ensure_dir(&dir).map_err(|err| Error::dir("create", &dir, err))?;
        let path = dir.join("lock");
        let failed = |err: io::Error| Error::Filesystem {
            action: "lock",
            path: path.clone(),
            reason: err.to_string(),
        };
        let file = fs::open_or_create(&path).map_err(|err| Error::read(&path, err))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                output::notice(WAITING);
                file.lock().map_err(failed)?;
            }
            Err(TryLockError::Error(err)) => return Err(failed(err)),
        }
        Ok(Lock { file })
    }

    /// The standard input for a git that adds or removes a worktree. It is empty, and it keeps the lock until that git ends even when wd is killed.
    pub fn stdin(&self) -> io::Result<Stdio> {
        self.file.try_clone().map(Stdio::from)
    }
}
