//! `wd down <name> [--force]`: stops and removes the containers of a workspace, which are told from the ones of another place by their labels.

mod remove;

use crate::args::{self, utf8};
use crate::containers;
use crate::docker::Container;
use crate::error::Error;
use crate::location::Runs;
use crate::name::Name;
use crate::output::{self, quote};
use crate::record::Record;
use crate::root::{self, Root};
use crate::scan;

pub const RUNS: Runs = Runs::Host;

const USAGE: &str = "wd down <name> [--force]";

struct Args {
    name: Name,
    force: bool,
}

/// `parser` has consumed the command name.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args = parse(parser)?;
    let root = root::resolve()?;
    let name = &args.name;
    // Only the record is read, since workspace.yaml and the control copy are not down's to look at.
    read_record(&root, name)?;
    let targets = targets(&root, name, args.force)?;
    if targets.is_empty() {
        output::notice(&format!(
            "no container of the workspace {}",
            quote(name.as_str())
        ));
        return Ok(());
    }
    if targets.iter().any(|container| !container.is_stopped()) {
        output::notice(
            "dirty and unpushed work in a container that is not stopped is unknown, since wd does not ask the container for it yet",
        );
    }
    remove::run(&targets)
}

fn parse(parser: &mut lexopt::Parser) -> Result<Args, Error> {
    use lexopt::prelude::*;

    let mut name = None;
    let mut force = false;
    while let Some(arg) = parser.next()? {
        match arg {
            Long("force") => force = true,
            Value(value) if name.is_none() => {
                name = Some(utf8(value, "the argument of wd down")?);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    let name = name.ok_or(Error::MissingName {
        command: "down",
        usage: USAGE,
    })?;
    Ok(Args {
        name: args::name_only("down", &name)?,
        force,
    })
}

/// The record of the workspace, or nothing after saying so when there is none, since down finds the containers by their labels and removes them whatever the files are.
fn read_record(root: &Root, name: &Name) -> Result<Option<Record>, Error> {
    match scan::one(root, name) {
        Ok(found) => Ok(Some(found.into_record())),
        Err(Error::NoRecord { reason, .. }) => {
            output::notice(&format!(
                "no record: the directory of the workspace {} has no usable record ({reason}); wd down goes on with the containers and the network of this root, and leaves the directory for you to remove by hand",
                quote(name.as_str())
            ));
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

/// The containers of the project of this root, stopped ones included. The ones of another place are named and left alone. A container whose labels are not a record stops down unless `force` is given.
fn targets(root: &Root, name: &Name, force: bool) -> Result<Vec<Container>, Error> {
    let (own, other) = containers::split(root, name)?;
    if !other.is_empty() {
        let lines: Vec<String> = other
            .iter()
            .map(|container| {
                if container.working_dir.is("") {
                    format!("{} (no working directory label)", container.id.sanitized())
                } else {
                    format!(
                        "{} {}",
                        container.id.sanitized(),
                        container.working_dir.sanitized()
                    )
                }
            })
            .collect();
        output::notice(&format!(
            "the containers of a workspace of another place stay as they are; their IDs and working directories:\n{}",
            output::quote_block(&lines).trim_end()
        ));
    }
    let mut targets = Vec::new();
    if force {
        let (read, broken) = containers::read_records(own);
        if !broken.is_empty() {
            let ids: Vec<String> = broken
                .iter()
                .map(|(container, _)| container.id.sanitized())
                .collect();
            output::notice(&format!(
                "the record on these containers is broken, and --force removes them anyway:\n{}",
                output::quote_block(&ids).trim_end()
            ));
        }
        targets.extend(read.into_iter().map(|own| own.into_parts().0));
        targets.extend(broken.into_iter().map(|(container, _)| container));
    } else {
        let read = containers::checked(name, own)?;
        targets.extend(read.into_iter().map(|own| own.into_parts().0));
    }
    Ok(targets)
}
