//! The real gh in the container, which runs with a token of the token socket in GH_TOKEN, or as it is when the container has no token socket.

use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::executable;
use crate::fs;
use crate::token::{self, Token};

/// The directory of the `gh` shim, which the real gh is looked for without.
const SHIMS: &str = "/usr/local/wd";

pub struct Gh {
    /// What PATH has, in its order, and at least one.
    pub programs: Vec<PathBuf>,
    token: Option<Token>,
}

impl Gh {
    pub fn find() -> Result<Gh, Error> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let programs = executable::find_all("gh", &path, Path::new(SHIMS));
        if programs.is_empty() {
            return Err(Gh::missing());
        }
        let socket = token::container_socket();
        let has_socket = fs::is_socket(&socket).map_err(|err| Error::Filesystem {
            action: "examine",
            path: socket.clone(),
            reason: err.to_string(),
        })?;
        let token = if has_socket {
            Some(token::issue_in_container(&socket)?)
        } else {
            None
        };
        Ok(Gh { programs, token })
    }

    pub fn missing() -> Error {
        Error::NoExecutable {
            name: "gh",
            skipped: SHIMS,
        }
    }

    pub fn env(&self) -> Vec<(&str, &str)> {
        self.token
            .iter()
            .map(|token| ("GH_TOKEN", token.as_str()))
            .collect()
    }
}
