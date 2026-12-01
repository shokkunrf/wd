//! Finding an executable file by name in PATH.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::fs;

/// The executables named `name` in the directories of `path` in order, leaving out the entries that resolve to the directory `skip` and the files that resolve into it, however the directory or the file is reached. A directory that is not an absolute path is not searched, since it would mean the working directory.
pub fn find_all(name: &str, path: &OsStr, skip: &Path) -> Vec<PathBuf> {
    let skip = fs::realpath(skip).ok();
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .filter(|dir| !is_skipped_entry(dir, skip.as_deref()))
        .map(|dir| dir.join(name))
        .filter(|candidate| fs::is_executable_file(candidate))
        .filter(|candidate| !is_in(candidate, skip.as_deref()))
        .collect()
}

/// Whether the entry of PATH, with every symlink resolved, is `skip`.
fn is_skipped_entry(entry: &Path, skip: Option<&Path>) -> bool {
    skip.is_some() && fs::realpath(entry).ok().as_deref() == skip
}

/// Whether the file, with every symlink resolved, is in `dir`. A file that cannot be resolved cannot be told from one that is.
fn is_in(file: &Path, dir: Option<&Path>) -> bool {
    match (fs::realpath(file), dir) {
        (Ok(real), Some(dir)) => real.parent() == Some(dir),
        (Ok(_), None) => false,
        (Err(_), _) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("wd-executable-{}-{test}", std::process::id()));
            fs::remove_dir_tree(&dir).unwrap();
            fs::create_dir_all(&dir, 0o755).unwrap();
            Scratch(dir)
        }

        fn file(&self, dir: &str, name: &str, mode: u32) -> PathBuf {
            let dir = self.0.join(dir);
            fs::create_dir_all(&dir, 0o755).unwrap();
            let path = dir.join(name);
            fs::write_replace(&path, b"#!/bin/sh\n", mode).unwrap();
            path
        }

        fn path(&self, dirs: &[&str]) -> std::ffi::OsString {
            std::env::join_paths(dirs.iter().map(|dir| self.0.join(dir))).unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A leftover in the temporary directory is harmless.
            #[allow(clippy::let_underscore_must_use)]
            let _ = fs::remove_dir_tree(&self.0);
        }
    }

    fn symlink(target: &Path, link: &Path) {
        fs::symlink(target, link).unwrap();
    }

    #[test]
    fn the_executables_are_listed_in_path_order() {
        let scratch = Scratch::new("order");
        let first = scratch.file("a", "gh", 0o755);
        let second = scratch.file("b", "gh", 0o755);
        let path = scratch.path(&["none", "b", "a"]);
        assert_eq!(find_all("gh", &path, Path::new("/skip")), [second, first]);
    }

    #[test]
    fn the_skipped_directory_is_not_searched_however_path_spells_it() {
        let scratch = Scratch::new("skip");
        scratch.file("shim", "gh", 0o755);
        let real = scratch.file("real", "gh", 0o755);
        let skip = scratch.0.join("shim");
        assert_eq!(
            find_all("gh", &scratch.path(&["shim", "real"]), &skip),
            [real]
        );
        let mut slashed = skip.clone().into_os_string();
        slashed.push("/");
        assert!(find_all("gh", &slashed, &skip).is_empty());
        assert!(find_all("gh", &scratch.path(&["shim"]), &skip).is_empty());
        let dotdot = scratch.path(&["real/../shim", "shim/../shim/."]);
        assert!(find_all("gh", &dotdot, &skip).is_empty());
    }

    #[test]
    fn the_skipped_directory_is_not_searched_through_a_symlink() {
        let scratch = Scratch::new("skip-link");
        let shim = scratch.file("shim", "gh", 0o755);
        let real = scratch.file("real", "gh", 0o755);
        symlink(&scratch.0.join("shim"), &scratch.0.join("alias"));
        let elsewhere = scratch.0.join("elsewhere");
        fs::create_dir_all(&elsewhere, 0o755).unwrap();
        symlink(&shim, &elsewhere.join("gh"));
        let skip = scratch.0.join("shim");
        let path = scratch.path(&["alias", "elsewhere", "real"]);
        assert_eq!(find_all("gh", &path, &skip), std::slice::from_ref(&real));
        let alias = scratch.0.join("alias");
        let path = scratch.path(&["shim", "real"]);
        assert_eq!(find_all("gh", &path, &alias), std::slice::from_ref(&real));
    }

    #[test]
    fn the_skipped_directory_is_not_searched_when_its_file_leads_elsewhere() {
        let scratch = Scratch::new("skip-out");
        let elsewhere = scratch.file("elsewhere", "other-gh", 0o755);
        let real = scratch.file("real", "gh", 0o755);
        fs::create_dir_all(&scratch.0.join("shim"), 0o755).unwrap();
        symlink(&elsewhere, &scratch.0.join("shim/gh"));
        let skip = scratch.0.join("shim");
        let path = scratch.path(&["shim", "real"]);
        assert_eq!(find_all("gh", &path, &skip), std::slice::from_ref(&real));
    }

    #[test]
    fn a_file_that_cannot_be_executed_or_is_not_a_file_is_passed_over() {
        let scratch = Scratch::new("kinds");
        scratch.file("a", "gh", 0o644);
        fs::create_dir_all(&scratch.0.join("b/gh"), 0o755).unwrap();
        let real = scratch.file("c", "gh", 0o700);
        let path = scratch.path(&["a", "b", "c"]);
        assert_eq!(find_all("gh", &path, Path::new("/skip")), [real]);
        assert!(find_all("tmux", &path, Path::new("/skip")).is_empty());
    }

    #[test]
    fn a_file_whose_owner_cannot_execute_it_is_passed_over_for_the_next() {
        let scratch = Scratch::new("owner");
        // Root may execute a file with any execute bit.
        if fs::own_uid().unwrap() == 0 {
            return;
        }
        scratch.file("a", "gh", 0o611);
        let real = scratch.file("b", "gh", 0o755);
        let path = scratch.path(&["a", "b"]);
        assert_eq!(find_all("gh", &path, Path::new("/skip")), [real]);
    }

    #[test]
    fn a_relative_or_empty_entry_is_not_searched() {
        let scratch = Scratch::new("relative");
        scratch.file("", "gh", 0o755);
        let up: PathBuf = std::env::current_dir()
            .unwrap()
            .components()
            .skip(1)
            .map(|_| "..")
            .collect();
        let relative = up.join(scratch.0.strip_prefix("/").unwrap());
        assert!(fs::is_executable_file(&relative.join("gh")));
        let path = std::env::join_paths([PathBuf::new(), relative]).unwrap();
        assert!(find_all("gh", &path, Path::new("/skip")).is_empty());
    }

    #[test]
    fn a_symlink_to_an_executable_is_found() {
        let scratch = Scratch::new("symlink");
        let target = scratch.file("t", "real-gh", 0o755);
        let dir = scratch.0.join("a");
        fs::create_dir_all(&dir, 0o755).unwrap();
        symlink(&target, &dir.join("gh"));
        let path = scratch.path(&["a"]);
        assert_eq!(find_all("gh", &path, Path::new("/skip")), [dir.join("gh")]);
    }
}
