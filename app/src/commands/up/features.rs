//! The features that wd adds to devcontainer.json: the wd feature and the coding agent.

use crate::workspace::Agent;

/// The id of the wd feature, and the exact version of the feature that this wd uses. The feature is shared and lives in another repo, so its version moves apart from the version of wd.
const WD_FEATURE: (&str, &str) = ("ghcr.io/shokkunrf/devcontainer-features/wd", "2.0.0");

/// The reference of the wd feature.
#[cfg_attr(not(test), expect(dead_code))]
pub(super) fn wd() -> String {
    let (id, version) = WD_FEATURE;
    format!("{id}:{version}")
}

/// The `version` option of the wd feature: the tag of the Release of this wd.
#[cfg_attr(not(test), expect(dead_code))]
pub(super) fn wd_version_option() -> String {
    format!("v{}", crate::VERSION)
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

#[cfg_attr(not(test), expect(dead_code))]
pub(super) fn agent(agent: Agent) -> String {
    let (id, version) = agent_feature(agent);
    format!("{id}:{version}")
}

/// The ids of the wd feature and of the feature of every agent in the table, whatever version.
fn reserved() -> Vec<&'static str> {
    let mut ids = vec![WD_FEATURE.0];
    ids.extend(Agent::ALL.into_iter().map(|a| agent_feature(a).0));
    ids
}

/// Whether `reference` names a feature that wd adds, whatever digest, tag or case it has, since the devcontainer CLI lowercases a reference.
pub(super) fn is_reserved(reference: &str) -> bool {
    let id = strip(reference).to_ascii_lowercase();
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
    fn the_wd_feature_and_the_agent_have_the_version_of_their_table_and_the_option_the_version_of_wd()
     {
        assert_eq!(wd(), "ghcr.io/shokkunrf/devcontainer-features/wd:2.0.0");
        assert_eq!(wd_version_option(), format!("v{}", crate::VERSION));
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
            "ghcr.io/shokkunrf/devcontainer-features/wd",
            "ghcr.io/shokkunrf/devcontainer-features/wd:1",
            "ghcr.io/shokkunrf/devcontainer-features/wd:2.0.0",
            "ghcr.io/shokkunrf/devcontainer-features/wd:latest",
            "ghcr.io/shokkunrf/devcontainer-features/wd@sha256:0123",
            "ghcr.io/shokkunrf/devcontainer-features/claude-code:9.9.9",
            "ghcr.io/shokkunrf/devcontainer-features/claude-code",
            "GHCR.io/ShokkunRF/Devcontainer-Features/Wd:1",
            "ghcr.io/shokkunrf/devcontainer-features/Claude-Code@sha256:0123",
        ] {
            assert!(is_reserved(reference), "{reference}");
        }
        for reference in [
            "ghcr.io/shokkunrf/devcontainer-features/wd2:1",
            "ghcr.io/shokkunrf/devcontainer-features/wd2",
            "ghcr.io/shokkunrf/devcontainer-features:1",
            "ghcr.io/shokkunrf/wd/wd:1",
            "ghcr.io/devcontainers/features/node:1",
            "./wd",
        ] {
            assert!(!is_reserved(reference), "{reference}");
        }
    }
}
