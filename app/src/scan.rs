//! The scan of `workspaces/` that tells which workspaces exist and which control each one has, and the reading of the record of one workspace by its name.

use std::path::Path;

use crate::error::Error;
use crate::fs::{self, DirError, Kind, TreeError};
use crate::name::Name;
use crate::output::quote;
use crate::record::{self, Record};
use crate::root::Root;

const COMPOSE_YAML: &str = "compose.yaml";
/// The most bytes of compose.yaml that is read back. What wd writes stays below it: the strings of the 1 MiB devcontainer.json are written at most twice as long, the repos of the 1 MiB workspace.yaml are written in two lines, and the login and email of the 1 MiB ledger are written twice each.
const MAX_COMPOSE_BYTES: u64 = 5 << 20;

/// A workspace directory with a record that passed.
#[derive(Debug, Clone)]
pub struct Found {
    name: Name,
    record: Record,
}

impl Found {
    pub fn name(&self) -> &Name {
        &self.name
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn into_record(self) -> Record {
        self.record
    }
}

/// Reads the record of every directory of `workspaces/`, or names every entry that has none or is not named as a workspace.
pub fn run(root: &Root) -> Result<Vec<Found>, Error> {
    let workspaces = root.workspaces();
    let entries = match fs::list_dir(&workspaces) {
        Ok(entries) => entries,
        Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(Error::dir("read", &workspaces, err)),
    };
    let mut found = Vec::new();
    let mut broken = Vec::new();
    let mut bad_names = Vec::new();
    for (entry, kind) in entries {
        let shown = entry.to_string_lossy().into_owned();
        let Some(name) = entry.to_str().and_then(|text| Name::parse(text).ok()) else {
            bad_names.push(shown);
            continue;
        };
        let record = match kind {
            Kind::Dir => read_record(&workspaces.join(&entry)),
            Kind::Symlink => Err("it is a symlink".to_owned()),
            Kind::File | Kind::Other => Err("it is not a directory".to_owned()),
        };
        match record {
            Ok(record) => found.push(Found { name, record }),
            Err(reason) => broken.push((shown, reason)),
        }
    }
    if broken.is_empty() && bad_names.is_empty() {
        return Ok(found);
    }
    Err(Error::WorkspaceScan { broken, bad_names })
}

/// The record of the workspace `name` alone, which `wd up <name>` reads without looking at other workspaces.
pub fn one(root: &Root, name: &Name) -> Result<Found, Error> {
    let not_brought_up = || Error::NotMaterialized {
        name: name.as_str().to_owned(),
    };
    let workspaces = root.workspaces();
    match fs::check_dir(&workspaces) {
        Ok(()) => {}
        Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(not_brought_up());
        }
        Err(err) => return Err(Error::dir("read", &workspaces, err)),
    }
    let dir = workspaces.join(name.as_str());
    let record = match fs::check_dir(&dir) {
        Ok(()) => read_record(&dir),
        Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(not_brought_up());
        }
        Err(DirError::Io(err)) => return Err(Error::dir("read", &dir, DirError::Io(err))),
        Err(DirError::Symlink) => Err("it is a symlink".to_owned()),
        Err(DirError::NotDir) => Err("it is not a directory".to_owned()),
    };
    match record {
        Ok(record) => Ok(Found {
            name: name.clone(),
            record,
        }),
        Err(reason) => Err(Error::NoRecord {
            name: name.as_str().to_owned(),
            reason,
        }),
    }
}

/// The record in `.devcontainer/compose.yaml` of the workspace directory, or why it cannot be used.
fn read_record(workspace_dir: &Path) -> Result<Record, String> {
    let dir = workspace_dir.join(".devcontainer");
    fs::list_tree(&dir).map_err(|err| match err {
        TreeError::Io(err) | TreeError::Dir(DirError::Io(err))
            if err.kind() == std::io::ErrorKind::NotFound =>
        {
            ".devcontainer is missing".to_owned()
        }
        TreeError::Io(err) | TreeError::Dir(DirError::Io(err)) => {
            format!("cannot read .devcontainer: {err}")
        }
        TreeError::Dir(DirError::Symlink) => ".devcontainer is a symlink".to_owned(),
        TreeError::Dir(DirError::NotDir) => ".devcontainer is not a directory".to_owned(),
        TreeError::Unexpected { path, what } => {
            let inside = path.strip_prefix(&dir).unwrap_or(&path);
            format!(
                "{} under .devcontainer is {what}",
                quote(&inside.to_string_lossy())
            )
        }
    })?;
    let bytes = match fs::read_nofollow(&dir.join(COMPOSE_YAML), MAX_COMPOSE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err("compose.yaml is missing".to_owned()),
        Err(err) => return Err(format!("cannot read compose.yaml: {err}")),
    };
    record::read(&bytes)
}
