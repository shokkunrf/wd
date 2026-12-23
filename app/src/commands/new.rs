//! `wd new <name> <instance>`: makes an instance that has only the worktrees, in the container of a brought-up workspace.

use crate::args;
use crate::containers;
use crate::error::Error;
use crate::exec::{self, Place};
use crate::location::Runs;
use crate::output;
use crate::root;
use crate::scan;

pub const RUNS: Runs = Runs::Host;

const COMMAND: &str = "new";

/// `parser` has consumed the command name. The checks come in the order of those of wd open.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let values = args::values(COMMAND, parser)?;
    let (workspace, instance) = args::instance(COMMAND, values)?;
    let root = root::resolve()?;
    let found = scan::one(&root, &workspace)?;
    containers::running(&root, &workspace)?;
    let place = Place::of(&root, &workspace);
    exec::make(
        &workspace,
        &place,
        found.record().repos(),
        COMMAND,
        &instance,
        &[instance.as_str()],
    )?;
    output::line(instance.as_str())
}
