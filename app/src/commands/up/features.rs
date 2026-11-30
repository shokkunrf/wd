//! The features that wd adds to devcontainer.json: the kit and the coding agent.

use crate::workspace::Agent;

const KIT_ID: &str = "ghcr.io/shokkunrf/wd/wd";

/// The reference of the kit, which has the version of this wd.
pub(super) fn kit() -> String {
    format!("{KIT_ID}:{}", crate::VERSION)
}

/// The id of the feature of `agent`, and the exact version that this wd uses.
fn agent_feature(agent: Agent) -> (&'static str, &'static str) {
    match agent {
        Agent::Claude => (
            "ghcr.io/shokkunrf/devcontainer-features/claude-code",
            "1.1.3",
        ),
    }
}

pub(super) fn agent(agent: Agent) -> String {
    let (id, version) = agent_feature(agent);
    format!("{id}:{version}")
}

/// The ids of the kit and of the feature of every agent in the table, whatever version.
fn reserved() -> Vec<&'static str> {
    let mut ids = vec![KIT_ID];
    ids.extend(Agent::ALL.into_iter().map(|a| agent_feature(a).0));
    ids
}

/// Whether `reference` names a feature that wd adds, whatever digest, tag or case it has, since the devcontainer CLI lowercases a reference with JavaScript's toLowerCase, which is Unicode.
pub(super) fn is_reserved(reference: &str) -> bool {
    let id = strip(reference).to_lowercase();
    reserved().into_iter().any(|reserved| reserved == id)
}

/// The reference without `@<digest>` and without the `:<tag>` after the last `/`.
fn strip(reference: &str) -> &str {
    let reference = reference.split_once('@').map_or(reference, |(id, _)| id);
    let name_start = reference.rfind('/').map_or(0, |at| at + 1);
    match reference[name_start..].find(':') {
        Some(colon) => &reference[..name_start + colon],
        None => reference,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kit_has_the_version_of_wd_and_the_agent_the_version_of_the_table() {
        assert_eq!(kit(), format!("ghcr.io/shokkunrf/wd/wd:{}", crate::VERSION));
        assert_eq!(
            agent(Agent::Claude),
            "ghcr.io/shokkunrf/devcontainer-features/claude-code:1.1.3"
        );
    }

    #[test]
    fn digest_and_tag_are_stripped_but_a_registry_port_is_kept() {
        assert_eq!(strip("a/b/c:1.2"), "a/b/c");
        assert_eq!(strip("a/b/c@sha256:abc"), "a/b/c");
        assert_eq!(strip("a/b/c:1@sha256:abc"), "a/b/c");
        assert_eq!(strip("localhost:5000/b/c"), "localhost:5000/b/c");
        assert_eq!(strip("localhost:5000/b/c:2"), "localhost:5000/b/c");
        assert_eq!(strip("c:1"), "c");
        assert_eq!(strip("./local"), "./local");
    }

    #[test]
    fn features_of_wd_are_found_by_id_in_any_version() {
        for reference in [
            "ghcr.io/shokkunrf/wd/wd",
            "ghcr.io/shokkunrf/wd/wd:1",
            "ghcr.io/shokkunrf/wd/wd:latest",
            "ghcr.io/shokkunrf/wd/wd@sha256:0123",
            "ghcr.io/shokkunrf/devcontainer-features/claude-code:9.9.9",
            "ghcr.io/shokkunrf/devcontainer-features/claude-code",
            "GHCR.io/ShokkunRF/WD/Wd:1",
            "ghcr.io/shok\u{212a}unrf/wd/wd:1",
            "ghcr.io/shokkunrf/devcontainer-features/Claude-Code@sha256:0123",
        ] {
            assert!(is_reserved(reference), "{reference}");
        }
        for reference in [
            "ghcr.io/shokkunrf/wd/wd2:1",
            "ghcr.io/shokkunrf/wd:1",
            "ghcr.io/devcontainers/features/node:1",
            "./wd",
        ] {
            assert!(!is_reserved(reference), "{reference}");
        }
    }
}
