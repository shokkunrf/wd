//! `wd init --workspace <name>`: writes the templates of the files that define a workspace, which the control holds, in the current directory.

use std::path::{Path, PathBuf};

use crate::commands::init::error::InitError;
use crate::error::Error;
use crate::fs;
use crate::location;
use crate::name::Name;
use crate::output;
use crate::root;
use crate::root::error::RootError;
use crate::yaml;

/// The umask narrows it, as for any file that a person makes.
const FILE_MODE: u32 = 0o666;

const DEVCONTAINER: &str = ".devcontainer";
const FILES: [(&str, &str); 3] = [
    (
        "workspace.yaml",
        include_str!("../../../templates/workspace.yaml"),
    ),
    (
        ".devcontainer/devcontainer.json",
        include_str!("../../../templates/devcontainer.json"),
    ),
    (
        ".devcontainer/Dockerfile",
        include_str!("../../../templates/Dockerfile"),
    ),
];

pub fn run(name: &Name) -> Result<(), Error> {
    let dir = fs::working_dir().map_err(|err| Error::Filesystem {
        action: "find",
        path: PathBuf::from("."),
        reason: err.to_string(),
    })?;
    if !location::is_container() {
        outside_root(&dir)?;
    }
    let mut there = Vec::new();
    for (file, _) in FILES {
        let path = dir.join(file);
        let exists = fs::entry_exists(&path).map_err(|err| Error::Filesystem {
            action: "check",
            path,
            reason: err.to_string(),
        })?;
        if exists {
            there.push(file);
        }
    }
    if !there.is_empty() {
        return Err(Error::Init(InitError::TemplatesExist { files: there }));
    }
    let devcontainer = dir.join(DEVCONTAINER);
    fs::ensure_dir(&devcontainer).map_err(|err| Error::dir("create", &devcontainer, err))?;
    let mut made = Vec::new();
    if let Err(err) = write(&dir, name, &mut made) {
        // What is left would stop the next run.
        for path in made {
            fs::remove_file(&path).map_err(|err| Error::Filesystem {
                action: "remove",
                path,
                reason: err.to_string(),
            })?;
        }
        return Err(err);
    }
    for (file, _) in FILES {
        output::notice(&format!("created {file}"));
    }
    output::notice(
        "replace every CHANGE_ME in workspace.yaml, check it with wd validate, and merge the files into the default branch of the control, from which wd up reads them",
    );
    Ok(())
}

/// Adds each file to `made` once it is there.
fn write(dir: &Path, name: &Name, made: &mut Vec<PathBuf>) -> Result<(), Error> {
    for (file, template) in FILES {
        let path = dir.join(file);
        // In YAML a name like `true` is a string only in quotes.
        let value = if file.ends_with(".yaml") {
            yaml::write_scalar(name.as_str())
        } else {
            name.as_str().to_owned()
        };
        let text = template.replace("{{name}}", &value);
        let created = fs::write_new(&path, text.as_bytes(), FILE_MODE)
            .map_err(|err| Error::write(&path, err))?;
        if !created {
            return Err(Error::Init(InitError::TemplatesExist { files: vec![file] }));
        }
        made.push(path);
    }
    Ok(())
}

/// Stops in the root, which only wd writes to. A host without a root has none to stop in.
fn outside_root(dir: &Path) -> Result<(), Error> {
    let root = match root::resolve() {
        Ok(root) => root,
        Err(Error::Root(RootError::Undecided { .. })) => return Ok(()),
        Err(err) => return Err(err),
    };
    // The working directory is a realpath already.
    let real = fs::realpath(root.path()).map_err(|err| Error::Filesystem {
        action: "resolve",
        path: root.path().to_owned(),
        reason: err.to_string(),
    })?;
    if dir.starts_with(&real) {
        return Err(Error::Init(InitError::InRoot {
            dir: dir.to_owned(),
            root: real,
        }));
    }
    Ok(())
}
