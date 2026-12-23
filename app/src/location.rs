//! Where a command may run, decided only by whether WD_WORKSPACE is set, and what a command in the container knows of its workspace, such as its root.

use std::ffi::OsStr;
use std::path::PathBuf;

use crate::error::Error;
use crate::location::error::LocationError;
use crate::name::Name;
use crate::output::{CLIP, clip, quote};
use crate::workspace::Agent;

pub mod error;

const WORKSPACE_VAR: &str = "WD_WORKSPACE";
const AGENT_VAR: &str = "WD_AGENT";
const WORKSPACES: &str = "/workspaces";

#[derive(Debug, Clone, Copy)]
pub enum Runs {
    Host,
    Anywhere,
    Container,
}

/// The workspace that the container is of. Only a command that runs in the container may call this, since `check` has then found the value canonical.
pub fn workspace() -> Result<Name, Error> {
    let value =
        std::env::var_os(WORKSPACE_VAR).ok_or(Error::Location(LocationError::NotInContainer {
            command: "internal",
        }))?;
    value
        .to_str()
        .ok_or_else(|| {
            Error::Location(LocationError::BadWorkspaceVar {
                reason: not_utf8(&value),
            })
        })
        .and_then(|text| {
            parse_var(text)
                .map_err(|reason| Error::Location(LocationError::BadWorkspaceVar { reason }))
        })
}

/// The agent that the container was made for, which only a container without one names.
pub fn agent() -> Agent {
    match std::env::var_os(AGENT_VAR) {
        Some(word) if word == Agent::None.word() => Agent::None,
        _ => Agent::Claude,
    }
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

/// The name in a variable, whose error shows no more than `CLIP` characters of an invalid one. A clipped text is never a name, since it ends with `...`.
fn parse_var(text: &str) -> Result<Name, String> {
    Name::parse(&clip(text, CLIP))
}

fn not_utf8(value: &OsStr) -> String {
    format!(
        "{} is not valid UTF-8",
        quote(&clip(&value.to_string_lossy(), CLIP))
    )
}

/// Whether this is the inside of a container.
pub fn is_container() -> bool {
    std::env::var_os(WORKSPACE_VAR).is_some()
}

pub fn check(command: &'static str, runs: Runs) -> Result<(), Error> {
    decide(command, runs, std::env::var_os(WORKSPACE_VAR).as_deref())
}

fn decide(command: &'static str, runs: Runs, workspace: Option<&OsStr>) -> Result<(), Error> {
    match (runs, workspace) {
        (Runs::Host, Some(_)) => Err(Error::Location(LocationError::WrongPlace { command })),
        (Runs::Container, None) => Err(Error::Location(LocationError::NotInContainer { command })),
        (Runs::Container, Some(value)) => {
            // The value only marks the place, but a malformed one means the generated files are not what wd wrote.
            match value.to_str().map(parse_var) {
                Some(Ok(_)) => Ok(()),
                Some(Err(reason)) => {
                    Err(Error::Location(LocationError::BadWorkspaceVar { reason }))
                }
                None => Err(Error::Location(LocationError::BadWorkspaceVar {
                    reason: not_utf8(value),
                })),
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
    fn a_long_workspace_value_is_shown_cut_in_lines_that_the_host_shows_whole() {
        for value in ["x".repeat(300), format!("{}-", "x".repeat(300))] {
            let message = error_of(Runs::Container, Some(&value)).unwrap();
            assert!(message.contains("is not a canonical name"), "{message}");
            assert!(!message.contains(&"x".repeat(61)), "{message}");
            for line in message.lines() {
                assert!("wd: error: ".len() + line.chars().count() <= 190, "{line}");
            }
        }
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
