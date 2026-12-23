//! `wd delete <name> <instance> [--force]`: deletes an instance in the container of a brought-up workspace.

use crate::args;
use crate::containers;
use crate::error::Error;
use crate::exec::{self, Place};
use crate::location::Runs;
use crate::root;
use crate::scan;

pub const RUNS: Runs = Runs::Host;

const COMMAND: &str = "delete";

/// `parser` has consumed the command name. The checks come in the order of those of wd open.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let (values, force) = args::values_and_force(COMMAND, parser)?;
    let (workspace, instance) = args::instance(COMMAND, values)?;
    let root = root::resolve()?;
    scan::one(&root, &workspace)?;
    containers::running(&root, &workspace)?;
    let mut given = vec![instance.as_str()];
    if force {
        given.push("--force");
    }
    let place = Place::of(&root, &workspace);
    exec::told(&workspace, &place, COMMAND, &instance, &given)
}
