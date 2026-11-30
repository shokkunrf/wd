//! The containers that docker lists for a compose project.

use crate::error::Error;
use crate::output::Untrusted;
use crate::process;

const PROJECT_LABEL: &str = "com.docker.compose.project";
const WORKING_DIR_LABEL: &str = "com.docker.compose.project.working_dir";

/// A container of a compose project. Every text is the daemon's.
#[derive(Debug, Clone)]
pub struct Container {
    pub id: Untrusted,
    /// The label `com.docker.compose.project.working_dir`, which is empty when the container has none.
    pub working_dir: Untrusted,
}

/// The containers of the compose project `project`, stopped ones included.
pub fn project_containers(project: &str) -> Result<Vec<Container>, Error> {
    // Space separates the fields, and a label goes through urlquery so that no value can hold a space or a newline.
    let format = format!("{{{{.ID}}}} {{{{urlquery (.Label \"{WORKING_DIR_LABEL}\")}}}}");
    let filter = format!("label={PROJECT_LABEL}={project}");
    let args = ["ps", "-a", "--filter", &filter, "--format", &format];
    let out = process::capture("docker", &args).map_err(|err| Error::DockerSpawn {
        reason: err.to_string(),
    })?;
    if !out.status.success() {
        return Err(Error::DockerFailed {
            status: out.status.to_string(),
            stderr: lines(&out.stderr),
        });
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut containers = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        match parse(line) {
            Some(container) => containers.push(container),
            None => {
                return Err(Error::DockerOutput {
                    lines: lines(&out.stdout),
                });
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

/// `<id> <working dir, urlquoted>`.
fn parse(line: &str) -> Option<Container> {
    let mut fields = line.split(' ');
    let (id, working_dir) = (fields.next()?, fields.next()?);
    if fields.next().is_some() || id.is_empty() {
        return None;
    }
    Some(Container {
        id: Untrusted::new(id.to_owned()),
        working_dir: Untrusted::new(unquote(working_dir)?),
    })
}

/// Undoes Go's `url.QueryEscape`: `+` is a space and `%XX` is a byte.
fn unquote(text: &str) -> Option<String> {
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
    fn a_line_is_an_id_and_a_working_dir() {
        let container = parse("0a1b %2Fw%2F.devcontainer").unwrap();
        assert!(container.id.is("0a1b"));
        assert!(container.working_dir.is("/w/.devcontainer"));
        assert!(parse("0a1b ").unwrap().working_dir.is(""));
        for line in ["", "0a1b", " x", "0a1b x y", "0a1b %"] {
            assert!(parse(line).is_none(), "{line:?}");
        }
    }
}
