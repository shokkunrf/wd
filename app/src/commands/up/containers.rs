//! The containers of the project of a workspace, which belong to this root or to a workspace of the same name in another place.

use crate::docker::{self, Container};
use crate::error::Error;
use crate::name::Name;
use crate::root::Root;

/// The containers of the project `wd-<name>` whose working directory is `.devcontainer/` of this root's workspace. A container of another place stops `up`; `new` says that the workspace is new, so that another name can be given.
pub(super) fn of_this_root(root: &Root, name: &Name, new: bool) -> Result<Vec<Container>, Error> {
    let expected = root.workdir(name).to_string_lossy().into_owned();
    let (own, other): (Vec<Container>, Vec<Container>) =
        docker::project_containers(&format!("wd-{}", name.as_str()))?
            .into_iter()
            .partition(|container| container.working_dir.is(&expected));
    if other.is_empty() {
        return Ok(own);
    }
    Err(Error::OtherPlace {
        name: name.as_str().to_owned(),
        expected,
        containers: other
            .into_iter()
            .map(|container| (container.id, container.working_dir))
            .collect(),
        new,
    })
}
