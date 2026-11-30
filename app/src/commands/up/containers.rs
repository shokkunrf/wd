//! The containers of the project of a workspace, which belong to this root or to a workspace of the same name in another place.

use crate::containers;
use crate::docker::Container;
use crate::error::Error;
use crate::name::Name;
use crate::root::Root;

/// The containers of the project `wd-<name>` whose working directory is `.devcontainer/` of this root's workspace. A container of another place stops `up`; `new` says that the workspace is new, so that another name can be given.
pub(super) fn of_this_root(root: &Root, name: &Name, new: bool) -> Result<Vec<Container>, Error> {
    let (own, other) = containers::split(root, name)?;
    if other.is_empty() {
        return Ok(own);
    }
    Err(Error::OtherPlace {
        name: name.as_str().to_owned(),
        expected: root.workdir(name).to_string_lossy().into_owned(),
        containers: other
            .into_iter()
            .map(|container| (container.id, container.working_dir))
            .collect(),
        new,
    })
}
