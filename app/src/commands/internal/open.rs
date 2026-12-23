//! `wd internal open <instance>`: makes the worktrees and the files of an instance in the container.

use std::path::Path;

use crate::args;
use crate::commands::internal::open::error::InternalOpenError;
use crate::create;
use crate::error::Error;
use crate::instance;
use crate::instance::error::InstanceError;
use crate::instance_files;
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, quote};
use crate::workspace::{Agent, Workspace};

pub mod error;

pub const RUNS: Runs = Runs::Container;

/// The command that the user runs again after a stop.
const RETRY: &str = "wd open";

/// `parser` has consumed the verb.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let name = args::internal_instance("open", parser)?;
    let workspace = location::workspace()?;
    let root = location::container_root(&workspace);
    // The lock comes before the reads, so that what they find is not what a run in progress has made so far.
    let lock = Lock::take(&root)?;
    let declared = instance::applied(&root, RETRY)?;
    let agent = location::agent();
    if agent != declared.agent() {
        return Err(Error::VerbOpen(InternalOpenError::AgentDiffers {
            container: agent.word(),
            applied: declared.agent().word(),
        }));
    }
    if agent == Agent::None {
        return Err(Error::VerbOpen(
            InternalOpenError::InternalOpenWithoutAgent {
                instance: name.as_str().to_owned(),
            },
        ));
    }
    if instance::is_present(&root, &name)? {
        return reopen(&root, &declared, &name);
    }
    create::create(&lock, &root, &declared, &name, RETRY)?;
    // Something may use the instance from here on, so a stop leaves it, and the next run makes the files that it lacks.
    instance_files::make(&root, &declared, &name)
}

/// Checks that the instance that is there has every worktree, and makes its files when CLAUDE.md, the last of them, is not there.
fn reopen(root: &Path, declared: &Workspace, name: &Name) -> Result<(), Error> {
    let repos = instance::lacking(root, declared, name, RETRY)?;
    if !repos.is_empty() {
        return Err(Error::Instance(InstanceError::InstanceIncomplete {
            instance: name.as_str().to_owned(),
            repos,
            retry: Some(RETRY),
        }));
    }
    let outcome = if instance::exists(&instance::dir(root, name).join("CLAUDE.md"))? {
        "nothing was changed"
    } else {
        instance_files::make(root, declared, name)?;
        "only the files that it lacked were made"
    };
    output::notice(&format!(
        "the instance {} is there already, so {outcome}",
        quote(name.as_str())
    ));
    Ok(())
}
