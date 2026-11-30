//! The containers of the compose project of a workspace, told apart by whether they belong to this root.

use crate::docker::{self, Container};
use crate::error::Error;
use crate::name::Name;
use crate::root::Root;

/// The containers of the project `wd-<name>`, stopped ones included, split into the ones whose working directory is `.devcontainer/` of this root's workspace and the others, which belong to a workspace of the same name in another place.
pub fn split(root: &Root, name: &Name) -> Result<(Vec<Container>, Vec<Container>), Error> {
    let expected = root.workdir(name).to_string_lossy().into_owned();
    Ok(
        docker::project_containers(&format!("wd-{}", name.as_str()))?
            .into_iter()
            .partition(|container| container.working_dir.is(&expected)),
    )
}
