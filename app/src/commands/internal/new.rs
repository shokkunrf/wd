//! `wd internal new <instance>`: makes an instance that has only the worktrees, in the container.

use crate::args::error::ArgsError;
use crate::args::utf8;
use crate::create;
use crate::error::Error;
use crate::instance;
use crate::instance::error::InstanceError;
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output;

pub const RUNS: Runs = Runs::Container;

/// The command that the user runs again after a stop.
const RETRY: &str = "wd new";
const WHAT: &str = "<instance>";

/// `parser` has consumed the verb.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let name = parse(parser)?;
    let root = location::container_root(&location::workspace()?);
    // The lock comes before the reads, so that what they find is not what a run in progress has made so far.
    let lock = Lock::take(&root)?;
    let declared = instance::applied(&root, RETRY)?;
    if instance::is_present(&root, &name)? {
        let repos = instance::lacking(&root, &declared, &name, RETRY)?;
        let instance = name.as_str().to_owned();
        return Err(if repos.is_empty() {
            Error::Instance(InstanceError::InstanceExists {
                instance,
                agent: location::agent(),
            })
        } else {
            Error::Instance(InstanceError::InstanceIncomplete {
                instance,
                repos,
                retry: None,
            })
        });
    }
    create::create(&lock, &root, &declared, &name, RETRY)?;
    output::line(name.as_str())
}

fn parse(parser: &mut lexopt::Parser) -> Result<Name, Error> {
    use lexopt::prelude::*;

    let mut name = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Value(value) if name.is_none() => {
                name = Some(utf8(value, "the argument of wd internal new")?);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    let name = name.ok_or(Error::Arguments(ArgsError::MissingInternalArgument {
        verb: "new",
        what: WHAT,
        takes: WHAT,
    }))?;
    Name::parse(&output::clip(&name, output::CLIP)).map_err(|reason| {
        Error::Arguments(ArgsError::BadInternalArgument {
            verb: "new",
            what: WHAT,
            reason,
        })
    })
}
