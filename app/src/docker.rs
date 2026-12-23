//! The containers that docker lists for a compose project.

use crate::docker::error::DockerError;
use crate::error::Error;
use crate::output::Untrusted;
use crate::process;
use crate::record::{self, Invalid, Labels, Record};

pub mod error;

const PROJECT_LABEL: &str = "com.docker.compose.project";
const WORKING_DIR_LABEL: &str = "com.docker.compose.project.working_dir";
/// The order of `Container::labels`, which `wd.agent` follows.
const RECORD_LABELS: [&str; 5] = [
    record::CONTROL,
    record::NAME,
    record::IDENTITY,
    record::REPOS,
    record::HASH,
];

/// A container of a compose project. Every text is the daemon's.
#[derive(Debug, Clone)]
pub struct Container {
    pub id: Untrusted,
    /// `running`, `exited`, `created` and the like.
    pub state: Untrusted,
    /// The label `com.docker.compose.project.working_dir`, which is empty when the container has none.
    pub working_dir: Untrusted,
    /// The labels `wd.control`, `wd.name`, `wd.identity`, `wd.repos` and `wd.hash`, in this order, each empty when the container has none.
    pub labels: [Untrusted; 5],
    /// The label `wd.agent`, which is empty when the container has none.
    pub agent: Untrusted,
}

impl Container {
    /// Whether the container is in the state `running`, which `devcontainer exec` can enter, as it cannot a `paused` or `restarting` one.
    pub fn is_running(&self) -> bool {
        self.state.is("running")
    }

    /// Whether the container holds no process. `exited`, `created` and `dead` do not, and every other state, `paused` and `restarting` among them, may.
    pub fn is_stopped(&self) -> bool {
        ["exited", "created", "dead"]
            .iter()
            .any(|state| self.state.is(state))
    }

    /// The labels as a record, which a label that is missing or malformed fails.
    pub fn record(&self) -> Result<Record, Invalid> {
        let [control, name, identity, repos, hash] = &self.labels;
        record::check(&Labels {
            control: control.to_check().to_owned(),
            name: name.to_check().to_owned(),
            identity: identity.to_check().to_owned(),
            repos: repos.to_check().to_owned(),
            hash: hash.to_check().to_owned(),
            agent: self.agent.to_check().to_owned(),
        })
    }
}

/// The containers of the compose project `project`, stopped ones included.
pub fn project_containers(project: &str) -> Result<Vec<Container>, Error> {
    // Space separates the fields, and a label goes through urlquery so that no value can hold a space or a newline.
    let mut format =
        format!("{{{{.ID}}}} {{{{.State}}}} {{{{urlquery (.Label \"{WORKING_DIR_LABEL}\")}}}}");
    for label in RECORD_LABELS.into_iter().chain([record::AGENT]) {
        format.push_str(&format!(" {{{{urlquery (.Label \"{label}\")}}}}"));
    }
    let filter = format!("label={PROJECT_LABEL}={project}");
    // The IDs are not cut, since down hands them to docker, which looks a name up before it looks an ID prefix up.
    let args = [
        "ps",
        "-a",
        "--no-trunc",
        "--filter",
        &filter,
        "--format",
        &format,
    ];
    let out = process::capture("docker", &args).map_err(|err| {
        Error::Docker(DockerError::DockerSpawn {
            reason: err.to_string(),
        })
    })?;
    if !out.status.success() {
        return Err(Error::Docker(DockerError::DockerFailed {
            status: out.status.to_string(),
            stderr: lines(&out.stderr),
        }));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut containers = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        match parse(line) {
            Some(container) => containers.push(container),
            None => {
                return Err(Error::Docker(DockerError::DockerOutput {
                    command: "ps",
                    lines: lines(&out.stdout),
                }));
            }
        }
    }
    Ok(containers)
}

fn lines(bytes: &[u8]) -> Vec<Untrusted> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(|line| Untrusted::new(line.to_owned()))
        .collect()
}

/// `<id> <state> <working dir, urlquoted> <the five labels and wd.agent, urlquoted>`.
fn parse(line: &str) -> Option<Container> {
    let mut fields = line.split(' ');
    let id = fields.next()?;
    let state = fields.next()?;
    let working_dir = unquote(fields.next()?)?;
    let mut labels = Vec::with_capacity(RECORD_LABELS.len());
    for _ in RECORD_LABELS {
        labels.push(Untrusted::new(unquote(fields.next()?)?));
    }
    let agent = Untrusted::new(unquote(fields.next()?)?);
    if fields.next().is_some() || id.is_empty() || state.is_empty() {
        return None;
    }
    Some(Container {
        id: Untrusted::new(id.to_owned()),
        state: Untrusted::new(state.to_owned()),
        working_dir: Untrusted::new(working_dir),
        labels: labels.try_into().ok()?,
        agent,
    })
}

/// Undoes Go's `url.QueryEscape`: `+` is a space and `%XX` is a byte.
pub fn unquote(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        match byte {
            b'+' => bytes.push(b' '),
            b'%' => {
                let high = hex(rest.next()?)?;
                let low = hex(rest.next()?)?;
                bytes.push(high << 4 | low);
            }
            byte => bytes.push(byte),
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn hex(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_escaping_is_undone() {
        assert_eq!(unquote("%2Fa+b%2fc%0A").as_deref(), Some("/a b/c\n"));
        assert_eq!(unquote("").as_deref(), Some(""));
        assert_eq!(unquote("a-b_c.d~e").as_deref(), Some("a-b_c.d~e"));
        assert_eq!(unquote("%"), None);
        assert_eq!(unquote("%2"), None);
        assert_eq!(unquote("%zz"), None);
    }

    #[test]
    fn a_line_is_an_id_a_state_a_working_dir_the_five_labels_and_the_agent() {
        let container = parse("0a1b running %2Fw%2F.devcontainer c n i r+x h none").unwrap();
        assert!(container.id.is("0a1b"));
        assert!(container.is_running());
        assert!(container.working_dir.is("/w/.devcontainer"));
        let [control, name, identity, repos, hash] = &container.labels;
        assert!(control.is("c") && name.is("n") && identity.is("i"));
        assert!(repos.is("r x") && hash.is("h") && container.agent.is("none"));
        let bare = parse("0a1b exited       ").unwrap();
        assert!(!bare.is_running());
        assert!(bare.working_dir.is("") && bare.labels.iter().all(|label| label.is("")));
        assert!(bare.agent.is(""));
        for line in [
            "",
            "0a1b",
            "0a1b running",
            "0a1b running x",
            "0a1b running x c n i r h",
            " running x c n i r h ",
            "0a1b  x c n i r h ",
            "0a1b running x c n i r h none z",
            "0a1b running % c n i r h ",
            "0a1b running x c n i r % ",
        ] {
            assert!(parse(line).is_none(), "{line:?}");
        }
    }

    #[test]
    fn only_exited_created_and_dead_containers_are_stopped() {
        for (state, stopped) in [
            ("exited", true),
            ("created", true),
            ("dead", true),
            ("running", false),
            ("paused", false),
            ("restarting", false),
            ("removing", false),
            ("anything-else", false),
        ] {
            let container = parse(&format!("0a1b {state}       ")).unwrap();
            assert_eq!(container.is_stopped(), stopped, "{state}");
        }
    }

    #[test]
    fn the_labels_are_checked_as_a_record_and_a_missing_one_names_itself() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let good = format!("0a1b running x github.com%2Fme%2Fcontrol demo me control%2Cwd {hash} ");
        let record = parse(&good).unwrap().record().unwrap();
        assert_eq!(record.identity().as_str(), "me");
        assert_eq!(record.hash(), hash);
        assert!(parse(&format!("{good}none")).unwrap().record().is_ok());
        for (line, label) in [
            (format!("0a1b running x   me control {hash} "), "wd.control"),
            (
                format!("0a1b running x github.com%2Fme%2Fcontrol Demo me control {hash} "),
                "wd.name",
            ),
            (
                format!("0a1b running x github.com%2Fme%2Fcontrol demo  control {hash} "),
                "wd.identity",
            ),
            (
                format!("0a1b running x github.com%2Fme%2Fcontrol demo me  {hash} "),
                "wd.repos",
            ),
            (
                "0a1b running x github.com%2Fme%2Fcontrol demo me control  ".to_owned(),
                "wd.hash",
            ),
            (format!("{good}claude"), "wd.agent"),
        ] {
            let found = parse(&line).unwrap().record().unwrap_err();
            assert_eq!(found.label, label, "{line}");
        }
    }
}
