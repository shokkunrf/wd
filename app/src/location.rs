//! Where a command may run, decided only by whether WD_WORKSPACE is set.

use std::ffi::OsStr;
use std::path::PathBuf;

use crate::error::Error;
use crate::name::Name;

const WORKSPACE_VAR: &str = "WD_WORKSPACE";
const WORKSPACES: &str = "/workspaces";
const KIT: &str = "/usr/local/wd";

#[derive(Debug, Clone, Copy)]
pub enum Runs {
    Host,
    Anywhere,
    Container,
}

/// The workspace that the container is of. Only a command that runs in the container may call this, since `check` has then found the value canonical.
pub fn workspace() -> Result<Name, Error> {
    let value = std::env::var_os(WORKSPACE_VAR).ok_or(Error::NotInContainer {
        command: "internal",
    })?;
    value
        .to_str()
        .ok_or_else(|| Error::BadWorkspaceVar {
            reason: format!("{value:?} is not valid UTF-8"),
        })
        .and_then(|text| Name::parse(text).map_err(|reason| Error::BadWorkspaceVar { reason }))
}

/// `/workspaces/<name>`, the root of the workspace in the container. Only a build with debug assertions, which the tests use, lets WD_TEST_WORKSPACES name another directory for `/workspaces`, so that a release build has the one fixed path.
pub fn container_root(name: &Name) -> PathBuf {
    workspaces_override()
        .unwrap_or_else(|| PathBuf::from(WORKSPACES))
        .join(name.as_str())
}

#[cfg(debug_assertions)]
fn workspaces_override() -> Option<PathBuf> {
    std::env::var_os("WD_TEST_WORKSPACES").map(PathBuf::from)
}

#[cfg(not(debug_assertions))]
fn workspaces_override() -> Option<PathBuf> {
    None
}

/// `/usr/local/wd`, where the feature puts the files that wd uses in the container. Only a build with debug assertions lets WD_TEST_KIT name another directory.
pub fn kit_dir() -> PathBuf {
    kit_override().unwrap_or_else(|| PathBuf::from(KIT))
}

#[cfg(debug_assertions)]
fn kit_override() -> Option<PathBuf> {
    std::env::var_os("WD_TEST_KIT").map(PathBuf::from)
}

#[cfg(not(debug_assertions))]
fn kit_override() -> Option<PathBuf> {
    None
}

pub fn check(command: &'static str, runs: Runs) -> Result<(), Error> {
    decide(command, runs, std::env::var_os(WORKSPACE_VAR).as_deref())
}

fn decide(command: &'static str, runs: Runs, workspace: Option<&OsStr>) -> Result<(), Error> {
    match (runs, workspace) {
        (Runs::Host, Some(_)) => Err(Error::WrongPlace { command }),
        (Runs::Container, None) => Err(Error::NotInContainer { command }),
        (Runs::Container, Some(value)) => {
            // The value only marks the place, but a malformed one means the generated files are not what wd wrote.
            match value.to_str().map(Name::parse) {
                Some(Ok(_)) => Ok(()),
                Some(Err(reason)) => Err(Error::BadWorkspaceVar { reason }),
                None => Err(Error::BadWorkspaceVar {
                    reason: format!("{value:?} is not valid UTF-8"),
                }),
            }
        }
        (Runs::Host, None) | (Runs::Anywhere, _) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_of(runs: Runs, workspace: Option<&str>) -> Option<String> {
        decide("x", runs, workspace.map(OsStr::new))
            .err()
            .map(|err| err.to_string())
    }

    #[test]
    fn a_host_command_stops_when_workspace_is_set_even_if_it_is_empty() {
        for value in ["demo", "", "Not Canonical"] {
            let message = error_of(Runs::Host, Some(value)).unwrap();
            assert!(
                message.starts_with("`wd x` runs only on the host"),
                "{message}"
            );
        }
        assert_eq!(error_of(Runs::Host, None), None);
    }

    #[test]
    fn a_container_command_stops_on_the_host_naming_the_command() {
        let message = error_of(Runs::Container, None).unwrap();
        assert!(
            message.starts_with("`wd x` runs only inside the container"),
            "{message}"
        );
    }

    #[test]
    fn a_container_command_needs_a_canonical_workspace_name() {
        assert_eq!(error_of(Runs::Container, Some("demo")), None);
        for value in ["", "Demo", "a", "a b", "-a", "a--b"] {
            let message = error_of(Runs::Container, Some(value)).unwrap();
            assert!(
                message.starts_with("WD_WORKSPACE is not usable: "),
                "{message}"
            );
            assert!(message.contains(&format!("{value:?}")), "{message}");
        }
    }

    #[test]
    fn a_command_for_anywhere_runs_in_both_places() {
        assert_eq!(error_of(Runs::Anywhere, None), None);
        assert_eq!(error_of(Runs::Anywhere, Some("demo")), None);
    }
}
