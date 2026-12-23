//! The record of a workspace, the labels in compose.yaml that the host wrote.

use std::collections::HashSet;

use crate::name::Name;
use crate::output::quote;
use crate::repo_url::RepoUrl;
use crate::workspace::Agent;

pub const CONTROL: &str = "wd.control";
pub const NAME: &str = "wd.name";
pub const IDENTITY: &str = "wd.identity";
pub const REPOS: &str = "wd.repos";
pub const HASH: &str = "wd.hash";
/// Given only when wd handles no agent in the workspace.
pub const AGENT: &str = "wd.agent";
/// A label of the network only.
pub const WORKDIR: &str = "wd.workdir";

/// The labels of `services.dev.labels`, which passed the checks that every reader makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    control: String,
    name: Name,
    identity: Name,
    repos: Vec<Name>,
    hash: String,
}

impl Record {
    /// `<host>/<owner>/<repo>` of the control.
    pub fn control(&self) -> &str {
        &self.control
    }

    pub fn name(&self) -> &Name {
        &self.name
    }

    pub fn identity(&self) -> &Name {
        &self.identity
    }

    pub fn repos(&self) -> &[Name] {
        &self.repos
    }

    pub fn hash(&self) -> &str {
        &self.hash
    }
}

const LABELS_KEY: &str = "    labels:";
const LABEL_INDENT: &str = "      ";

/// Reads the labels of the service from the bytes of compose.yaml, and only those lines.
pub fn read(compose: &[u8]) -> Result<Record, String> {
    let text = std::str::from_utf8(compose).map_err(|_| "compose.yaml is not UTF-8".to_owned())?;
    let mut lines = text.lines().skip_while(|line| *line != LABELS_KEY).skip(1);
    let mut values: Vec<(&str, &str)> = Vec::new();
    for line in lines
        .by_ref()
        .take_while(|line| line.starts_with(LABEL_INDENT))
    {
        let (key, value) = label_line(line)?;
        if values.iter().any(|(seen, _)| *seen == key) {
            return Err(format!("the label {key} is given twice"));
        }
        values.push((key, value));
    }
    let get = |key: &str| {
        values
            .iter()
            .find(|(seen, _)| *seen == key)
            .map(|(_, value)| *value)
            .ok_or_else(|| format!("the label {key} is missing"))
    };
    check(&Labels {
        control: get(CONTROL)?.to_owned(),
        name: get(NAME)?.to_owned(),
        identity: get(IDENTITY)?.to_owned(),
        repos: get(REPOS)?.to_owned(),
        hash: get(HASH)?.to_owned(),
        agent: get(AGENT).unwrap_or_default().to_owned(),
    })
    .map_err(|invalid| invalid.reason)
}

/// The values of the labels, from compose.yaml or from a container.
pub struct Labels {
    pub control: String,
    pub name: String,
    pub identity: String,
    pub repos: String,
    pub hash: String,
    /// Empty when there is no such label.
    pub agent: String,
}

/// The first label whose value is not valid, which is also the case for a label that is missing and so empty.
#[derive(Debug)]
pub struct Invalid {
    pub label: &'static str,
    pub reason: String,
}

/// Checks the values in the form of the record, in the order of the labels.
pub fn check(labels: &Labels) -> Result<Record, Invalid> {
    let invalid = |label: &'static str, reason: String| Invalid { label, reason };
    let control = labels.control.as_str();
    let valid_control =
        RepoUrl::parse(&format!("https://{control}")).is_ok_and(|url| url.identifier() == control);
    if !valid_control {
        return Err(invalid(
            CONTROL,
            format!(
                "{CONTROL} is {}, which is not <host>/<owner>/<repo> in lowercase",
                quote(control)
            ),
        ));
    }
    let named = |label: &'static str, value: &str| {
        Name::parse(value).map_err(|reason| invalid(label, format!("{label} is invalid: {reason}")))
    };
    let name = named(NAME, &labels.name)?;
    let identity = named(IDENTITY, &labels.identity)?;
    let repos = labels
        .repos
        .split(',')
        .map(|repo| named(REPOS, repo))
        .collect::<Result<Vec<Name>, Invalid>>()?;
    let mut seen = HashSet::new();
    if !repos.iter().all(|repo| seen.insert(repo.as_str())) {
        return Err(invalid(REPOS, format!("{REPOS} has a repo twice")));
    }
    let hash = labels.hash.as_str();
    let hash_ok = hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !hash_ok {
        return Err(invalid(
            HASH,
            format!("{HASH} is not 64 lowercase hexadecimal digits"),
        ));
    }
    if !["", Agent::None.word()].contains(&labels.agent.as_str()) {
        return Err(invalid(
            AGENT,
            format!(
                "{AGENT} is {}, but the only value is \"none\"",
                quote(&labels.agent)
            ),
        ));
    }
    Ok(Record {
        control: control.to_owned(),
        name,
        identity,
        repos,
        hash: hash.to_owned(),
    })
}

/// `      wd.<key>: "<value>"`, where the value has no character that the writer would escape.
fn label_line(line: &str) -> Result<(&str, &str), String> {
    let bad = || format!("the line {} is not a label of a record", quote(line.trim()));
    let rest = line.strip_prefix(LABEL_INDENT).ok_or_else(bad)?;
    let (key, value) = rest.split_once(": \"").ok_or_else(bad)?;
    let value = value.strip_suffix('"').ok_or_else(bad)?;
    let keys = [CONTROL, NAME, IDENTITY, REPOS, HASH, AGENT];
    if !keys.contains(&key) || value.contains(['"', '\\', '$']) {
        return Err(bad());
    }
    Ok((key, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH_VALUE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn compose(labels: &[(&str, &str)]) -> Vec<u8> {
        let mut text =
            String::from("name: \"wd-a\"\nservices:\n  dev:\n    init: true\n    labels:\n");
        for (key, value) in labels {
            text.push_str(&format!("      {key}: \"{value}\"\n"));
        }
        text.push_str("networks:\n  default:\n    labels:\n      wd.control: \"x\"\n      wd.name: \"y\"\n      wd.workdir: \"/w\"\n");
        text.into_bytes()
    }

    fn five() -> Vec<(&'static str, &'static str)> {
        vec![
            (CONTROL, "github.com/me/control"),
            (NAME, "demo"),
            (IDENTITY, "bot"),
            (REPOS, "control,wd"),
            (HASH, HASH_VALUE),
        ]
    }

    #[test]
    fn the_five_labels_of_the_service_are_read_and_the_network_labels_are_not() {
        let record = read(&compose(&five())).unwrap();
        assert_eq!(record.control, "github.com/me/control");
        assert_eq!(record.name.as_str(), "demo");
        assert_eq!(record.identity.as_str(), "bot");
        let repos: Vec<&str> = record.repos.iter().map(Name::as_str).collect();
        assert_eq!(repos, ["control", "wd"]);
        assert_eq!(record.hash, HASH_VALUE);
        assert!(read(&compose(&[five(), vec![(AGENT, "none")]].concat())).is_ok());
    }

    #[test]
    fn a_record_that_is_not_the_five_labels_in_form_is_refused() {
        let with = |key: &str, value: &'static str| {
            let mut labels = five();
            for label in &mut labels {
                if label.0 == key {
                    label.1 = value;
                }
            }
            labels
        };
        for (labels, reason) in [
            (
                with(CONTROL, "github.com/Me/control"),
                "is not <host>/<owner>/<repo> in lowercase",
            ),
            (
                with(CONTROL, "gitlab.com/me/control"),
                "is not <host>/<owner>/<repo> in lowercase",
            ),
            (
                with(CONTROL, "github.com/me/control.git"),
                "is not <host>/<owner>/<repo> in lowercase",
            ),
            (
                with(CONTROL, "github.com/me"),
                "is not <host>/<owner>/<repo> in lowercase",
            ),
            (with(NAME, "Demo"), "wd.name is invalid"),
            (with(IDENTITY, "a"), "wd.identity is invalid"),
            (with(REPOS, "a,b"), "wd.repos is invalid"),
            (with(REPOS, "control,control"), "wd.repos has a repo twice"),
            (with(REPOS, ""), "wd.repos is invalid"),
            (
                with(HASH, "ABC"),
                "wd.hash is not 64 lowercase hexadecimal digits",
            ),
            (
                with(
                    HASH,
                    "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef",
                ),
                "wd.hash is not 64",
            ),
            (
                [five(), vec![(AGENT, "claude")]].concat(),
                "wd.agent is \"claude\", but the only value is \"none\"",
            ),
            (five()[..4].to_vec(), "the label wd.hash is missing"),
            (
                [five(), vec![(NAME, "other")]].concat(),
                "the label wd.name is given twice",
            ),
            (
                [five(), vec![("wd.workdir", "/x")]].concat(),
                "is not a label of a record",
            ),
            (with(NAME, "a\\\\b"), "is not a label of a record"),
            (with(NAME, "a$$b"), "is not a label of a record"),
        ] {
            let found = read(&compose(&labels)).unwrap_err();
            assert!(found.contains(reason), "{found} / {reason}");
        }
        assert!(
            read(b"services:\n  dev:\n    init: true\n")
                .unwrap_err()
                .contains("missing")
        );
        assert!(read(b"\xff").unwrap_err().contains("UTF-8"));
    }
}
