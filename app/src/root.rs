//! The root, from WD_ROOT or else from config.yaml, checked to be absolute and outside any git working tree.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use crate::config;
use crate::error::Error;
use crate::fs;
use crate::name::Name;
use crate::output::quote;
use crate::root::error::RootError;
use crate::unwritable;

pub mod error;

const ROOT_VAR: &str = "WD_ROOT";

/// Where the value of the root came from, as messages name it.
#[derive(Debug, Clone)]
pub enum Source {
    Flag,
    Env,
    Config(PathBuf),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Flag => write!(f, "--root"),
            Source::Env => write!(f, "{ROOT_VAR}"),
            Source::Config(path) => write!(f, "`root` in {}", quote(&path.to_string_lossy())),
        }
    }
}

#[derive(Debug)]
pub struct Root(PathBuf);

impl Root {
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn controls(&self) -> PathBuf {
        self.0.join("controls")
    }

    pub fn workspaces(&self) -> PathBuf {
        self.0.join("workspaces")
    }

    /// `.devcontainer/` of the workspace `name`, without repeated or trailing slashes and with `.` dropped, which is how compose labels the working directory of a project and how wd writes `wd.workdir`.
    pub fn workdir(&self, name: &Name) -> PathBuf {
        lexically(
            PathBuf::from("/"),
            &self.workspaces().join(name.as_str()).join(".devcontainer"),
        )
    }
}

/// The root from WD_ROOT, or else from config.yaml, which must exist as a directory.
pub fn resolve() -> Result<Root, Error> {
    let (value, from) = match std::env::var_os(ROOT_VAR) {
        Some(value) => {
            let value = value.into_string().map_err(|value| Error::NotUtf8 {
                what: ROOT_VAR,
                value,
            })?;
            (value, Source::Env)
        }
        None => {
            let config_yaml = config::dir()?.join(config::CONFIG_YAML);
            match config::read_root(&config_yaml)? {
                Some(value) => (value, Source::Config(config_yaml)),
                None => {
                    return Err(Error::Root(RootError::Undecided {
                        config: config_yaml,
                    }));
                }
            }
        }
    };
    let root = check(&value, &from)?;
    match fs::is_dir(root.path()) {
        Ok(true) => Ok(root),
        Ok(false) => match fs::entry_exists(root.path()) {
            Ok(true) => Err(Error::NotDir { path: root.0 }),
            Ok(false) => Err(Error::Root(RootError::Missing { root: root.0, from })),
            Err(err) => Err(Error::Filesystem {
                action: "check",
                path: root.0,
                reason: err.to_string(),
            }),
        },
        Err(err) => Err(Error::Filesystem {
            action: "check",
            path: root.0,
            reason: err.to_string(),
        }),
    }
}

/// Checks the root of `up`, which may not exist yet, without calling git. A `..` component is refused, since only the kernel knows what it resolves to through a symlink.
pub fn check(value: &str, from: &Source) -> Result<Root, Error> {
    let path = absolute(value, from)?;
    if has_parent_dir(&path) {
        return Err(Error::Root(RootError::DotDot {
            from: from.clone(),
            value: value.to_owned(),
            resolved: nearest_realpath(&path)?,
        }));
    }
    no_git_above(&path, &path)?;
    let real = nearest_realpath(&path)?;
    no_git_above(&path, &real)?;
    Ok(Root(path))
}

/// Checks the root that `wd init` is given, which may have `..` components, and returns it with the value to write to config.yaml. A root with `..` is replaced by the path it resolves to, so that `up` accepts what `init` wrote.
pub fn check_for_init(value: &str, from: &Source) -> Result<(Root, String), Error> {
    let path = absolute(value, from)?;
    no_git_above(&path, &path)?;
    let real = nearest_realpath(&path)?;
    no_git_above(&path, &real)?;
    if !has_parent_dir(&path) {
        return Ok((Root(path), value.to_owned()));
    }
    let written = real
        .to_str()
        .ok_or_else(|| Error::NotUtf8 {
            what: "the resolved root",
            value: real.clone().into_os_string(),
        })?
        .to_owned();
    Ok((Root(real), written))
}

fn absolute(value: &str, from: &Source) -> Result<PathBuf, Error> {
    if !value.starts_with('/') {
        return Err(Error::Root(RootError::NotAbsolute {
            from: from.clone(),
            value: value.to_owned(),
        }));
    }
    if let Some(found) = value.chars().find(|c| unwritable::is_unwritable(*c)) {
        return Err(Error::Root(RootError::UnwritableChar {
            from: from.clone(),
            value: value.to_owned(),
            found,
        }));
    }
    Ok(PathBuf::from(value))
}

fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|component| component == Component::ParentDir)
}

/// Probes `.git` in `start` and each of its ancestors up to `/`.
fn no_git_above(root: &Path, start: &Path) -> Result<(), Error> {
    for dir in start.ancestors() {
        let git = dir.join(".git");
        match fs::entry_exists(&git) {
            Ok(false) => {}
            Ok(true) => {
                return Err(Error::Root(RootError::InGit {
                    root: root.to_owned(),
                    found: git,
                }));
            }
            Err(err) => {
                return Err(Error::Filesystem {
                    action: "check",
                    path: git,
                    reason: err.to_string(),
                });
            }
        }
    }
    Ok(())
}

/// The path the root resolves to once it exists: the realpath of its nearest existing ancestor with the rest applied lexically, since a component that does not exist yet cannot be a symlink.
fn nearest_realpath(root: &Path) -> Result<PathBuf, Error> {
    for dir in root.ancestors() {
        match fs::realpath(dir) {
            Ok(real) => {
                let rest = root.strip_prefix(dir).unwrap_or(root);
                return Ok(lexically(real, rest));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(Error::Filesystem {
                    action: "resolve",
                    path: dir.to_owned(),
                    reason: err.to_string(),
                });
            }
        }
    }
    Ok(lexically(PathBuf::from("/"), root))
}

/// `base` with `rest` applied as the kernel would, `..` going up and `.` staying.
fn lexically(mut base: PathBuf, rest: &Path) -> PathBuf {
    for component in rest.components() {
        match component {
            Component::Normal(name) => base.push(name),
            Component::ParentDir => {
                base.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workdir_has_no_repeated_or_trailing_slash() {
        let root = Root(PathBuf::from("/home//me/./wd//"));
        let name = Name::parse("autopilot").unwrap();
        assert_eq!(
            root.workdir(&name),
            PathBuf::from("/home/me/wd/workspaces/autopilot/.devcontainer")
        );
    }

    #[test]
    fn missing_components_are_applied_lexically() {
        for (base, rest, expected) in [
            ("/s", "nonexist/../g", "/s/g"),
            ("/s", "a/./b", "/s/a/b"),
            ("/s", "../../..", "/"),
            ("/s", "", "/s"),
        ] {
            assert_eq!(
                lexically(PathBuf::from(base), Path::new(rest)),
                PathBuf::from(expected),
                "{rest}"
            );
        }
    }
}
