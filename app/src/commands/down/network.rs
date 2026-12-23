//! Step 5: the network `wd-<name>_default` is removed by its ID when its labels are this root's and no container is connected to it. One of another place stays, and one of this root that differs from the record stops down.

use super::remove::id_argument;
use crate::commands::down::error::DownError;
use crate::commands::down::error::LabelDiff;
use crate::docker::error::DockerError;
use crate::docker::unquote;
use crate::error::Error;
use crate::name::Name;
use crate::output::{self, Untrusted};
use crate::process;
use crate::record::Record;
use crate::root::Root;

/// The ID and the name of the network, which are checked against the listing, then the labels of the network and the names of the containers that are connected to it, urlquoted and separated by spaces.
const INSPECT_FORMAT: &str = "{{.Id}} {{urlquery .Name}} {{urlquery (index .Labels \"wd.workdir\")}} {{urlquery (index .Labels \"wd.control\")}} {{urlquery (index .Labels \"wd.name\")}}{{range .Containers}} {{urlquery .Name}}{{end}}";

/// A network of the name that down looks for, with what it carries. Every text is the daemon's.
struct Network {
    id: Untrusted,
    workdir: Untrusted,
    control: Untrusted,
    name: Untrusted,
    connected: Vec<Untrusted>,
}

/// Removes the network of the workspace if there is one that is this root's. One whose `wd.workdir` is another place's is named and stays, without stopping down. One that is this root's but whose `wd.control` or `wd.name` differs from the record, or that has a container connected, stops down. Without a record only `wd.workdir` is compared.
pub(super) fn run(root: &Root, name: &Name, record: Option<&Record>) -> Result<(), Error> {
    let network_name = format!("{}_default", name.project());
    let workdir = root.workdir(name).to_string_lossy().into_owned();
    let (here, elsewhere): (Vec<Network>, Vec<Network>) = find(&network_name)?
        .into_iter()
        .partition(|network| network.workdir.is(&workdir));
    if !elsewhere.is_empty() {
        let lines: Vec<String> = elsewhere
            .iter()
            .map(|network| {
                if network.workdir.is("") {
                    format!("{} (no wd.workdir label)", network.id.sanitized())
                } else {
                    format!("{} {}", network.id.sanitized(), network.workdir.sanitized())
                }
            })
            .collect();
        output::notice(&format!(
            "a network of a workspace in another place stays as it is; its ID and wd.workdir:\n{}",
            output::quote_block(&lines).trim_end()
        ));
    }
    let differing = record.map_or_else(Vec::new, |record| differences(&here, record));
    if !differing.is_empty() {
        return Err(Error::Down(DownError::NetworkDiffers {
            name: network_name,
            workspace: name.as_str().to_owned(),
            labels: differing,
        }));
    }
    let connected: Vec<Untrusted> = here
        .iter()
        .flat_map(|network| network.connected.iter().cloned())
        .collect();
    if !connected.is_empty() {
        return Err(Error::Down(DownError::NetworkInUse {
            name: network_name,
            containers: connected,
        }));
    }
    for network in &here {
        let id = id_argument("network ls", &network.id)?;
        call("network rm", &["network", "rm", &id])?;
        output::notice(&format!("removed the network {}", network.id.sanitized()));
    }
    Ok(())
}

/// The labels `wd.control` and `wd.name` of the networks that are not the record's.
fn differences(networks: &[Network], record: &Record) -> Vec<LabelDiff> {
    let mut found = Vec::new();
    for network in networks {
        for (label, value, recorded) in [
            ("wd.control", &network.control, record.control()),
            ("wd.name", &network.name, record.name().as_str()),
        ] {
            if !value.is(recorded) {
                found.push(LabelDiff {
                    id: network.id.clone(),
                    label,
                    network: value.clone(),
                    record: recorded.to_owned(),
                });
            }
        }
    }
    found
}

/// The networks whose name is `network_name`, which docker allows to be several.
fn find(network_name: &str) -> Result<Vec<Network>, Error> {
    let filter = format!("name=^{network_name}$");
    let listed = call(
        "network ls",
        &[
            "network",
            "ls",
            "--no-trunc",
            "--filter",
            &filter,
            "--format",
            "{{.ID}} {{urlquery .Name}}",
        ],
    )?;
    let mut networks = Vec::new();
    for line in listed.lines().filter(|line| !line.is_empty()) {
        let Some((id, listed_name)) = line.split_once(' ') else {
            return Err(unreadable("network ls", line));
        };
        // The filter is a pattern, so the name is compared again.
        if unquote(listed_name).as_deref() != Some(network_name) {
            continue;
        }
        let arg = id_argument("network ls", &Untrusted::new(id.to_owned()))?;
        let inspected = call(
            "network inspect",
            &["network", "inspect", "--format", INSPECT_FORMAT, &arg],
        )?;
        networks.push(parse(&arg, network_name, inspected.trim_end_matches('\n'))?);
    }
    Ok(networks)
}

/// `<ID> <name> <wd.workdir> <wd.control> <wd.name> <container name>…`, each but the ID urlquoted. The ID and the name must be the listed network's, so that what is removed is what was judged.
fn parse(listed_id: &str, listed_name: &str, line: &str) -> Result<Network, Error> {
    let mut fields = line.split(' ');
    let inspected_id = fields.next().unwrap_or_default();
    let mut next = || {
        fields
            .next()
            .and_then(unquote)
            .map(Untrusted::new)
            .ok_or_else(|| unreadable("network inspect", line))
    };
    let inspected_name = next()?;
    if inspected_id != listed_id || !inspected_name.is(listed_name) {
        return Err(unreadable(
            "network inspect",
            &format!(
                "the network {inspected_id} named {} was inspected for the listed network {listed_id} named {listed_name}",
                inspected_name.sanitized()
            ),
        ));
    }
    let workdir = next()?;
    let control = next()?;
    let name = next()?;
    let mut connected = Vec::new();
    for field in fields {
        connected.push(Untrusted::new(
            unquote(field).ok_or_else(|| unreadable("network inspect", line))?,
        ));
    }
    Ok(Network {
        id: Untrusted::new(listed_id.to_owned()),
        workdir,
        control,
        name,
        connected,
    })
}

fn unreadable(command: &'static str, line: &str) -> Error {
    Error::Docker(DockerError::DockerOutput {
        command,
        lines: vec![Untrusted::new(line.to_owned())],
    })
}

/// Runs docker and returns its standard output.
fn call(command: &'static str, args: &[&str]) -> Result<String, Error> {
    let out = process::capture("docker", args).map_err(|err| {
        Error::Down(DownError::DockerNetwork {
            command,
            reason: format!("cannot run docker: {err}"),
            stderr: Vec::new(),
        })
    })?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(Error::Down(DownError::DockerNetwork {
        command,
        reason: format!("docker ended with {}", out.status),
        stderr: String::from_utf8_lossy(&out.stderr)
            .lines()
            .map(|line| Untrusted::new(line.to_owned()))
            .collect(),
    }))
}
