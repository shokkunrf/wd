//! Writes the generated files under `.devcontainer/` of the workspace directory, changing only what differs.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::generate::{Generated, Output};
use crate::error::Error;
use crate::fs::{self, DirError, TreeError};
use crate::output::{notice, quote, quote_block};

const DEVCONTAINER: &str = ".devcontainer";
/// The entries that the workspace directory is expected to have.
const EXPECTED: [&str; 4] = [DEVCONTAINER, "repos", "instances", ".wd"];
/// Written by wd only when no container of this root is there, and by the devcontainer CLI when it makes a container, so it is not one of the generated files and is never read.
const LOCK: &str = "devcontainer-lock.json";

/// Brings `.devcontainer/` of `workspace_dir` to `generated`, creating the directories that are missing. The lock file is written from the control's, without reading the one that is there, or removed when the control has none, only when `reset_lock` says that no container of this root is there; otherwise it is left as it is.
pub(super) fn run(
    workspace_dir: &Path,
    generated: &Generated,
    reset_lock: bool,
) -> Result<(), Error> {
    if let Some(workspaces) = workspace_dir.parent() {
        fs::ensure_dir(workspaces).map_err(|err| Error::dir("create", workspaces, err))?;
    }
    fs::ensure_dir(workspace_dir).map_err(|err| Error::dir("create", workspace_dir, err))?;
    unexpected_entries(workspace_dir)?;
    let dir = workspace_dir.join(DEVCONTAINER);
    fs::ensure_dir(&dir).map_err(|err| not_usable(&dir, err))?;
    let existing = fs::list_tree(&dir).map_err(|err| match err {
        TreeError::Io(err) => Error::Filesystem {
            action: "read",
            path: dir.clone(),
            reason: err.to_string(),
        },
        TreeError::Dir(err) => not_usable(&dir, err),
        TreeError::Unexpected { path, what } => Error::DevcontainerEntry {
            workspace: workspace_name(&dir),
            path,
            what: what.to_owned(),
        },
    })?;
    let lock = generated.lock.iter().filter(|_| reset_lock);
    let wanted: HashSet<PathBuf> = lock
        .clone()
        .chain(&generated.files)
        .map(|file| PathBuf::from(&file.path))
        .collect();
    let is_lock = |path: &Path| !reset_lock && path.starts_with(LOCK);
    let io = |action: &'static str, path: &Path, err: std::io::Error| Error::Filesystem {
        action,
        path: path.to_owned(),
        reason: err.to_string(),
    };

    // Files first and then the directories, deepest first, so that a directory emptied by the first step goes too.
    for entry in existing.iter().filter(|entry| !entry.is_dir) {
        if !wanted.contains(&entry.path) && !is_lock(&entry.path) {
            let path = dir.join(&entry.path);
            fs::remove_file(&path).map_err(|err| io("remove", &path, err))?;
        }
    }
    for entry in existing.iter().rev().filter(|entry| entry.is_dir) {
        let holds_generated = wanted
            .iter()
            .any(|path| *path != entry.path && path.starts_with(&entry.path));
        if holds_generated || is_lock(&entry.path) {
            continue;
        }
        let path = dir.join(&entry.path);
        let empty = fs::list_dir(&path)
            .map_err(|err| Error::dir("read", &path, err))?
            .is_empty();
        if empty {
            fs::remove_empty_dir(&path).map_err(|err| io("remove", &path, err))?;
        }
    }

    for file in lock {
        let path = dir.join(&file.path);
        fs::write_replace(&path, &file.content, file.mode)
            .map_err(|err| Error::write(&path, err))?;
    }
    for file in &generated.files {
        write_if_different(&dir, file)?;
    }
    Ok(())
}

/// The name of the workspace directory that holds `.devcontainer/`.
fn workspace_name(dir: &Path) -> String {
    dir.parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn not_usable(dir: &Path, err: DirError) -> Error {
    match err {
        DirError::Io(err) => Error::Filesystem {
            action: "create",
            path: dir.to_owned(),
            reason: err.to_string(),
        },
        DirError::Symlink => Error::DevcontainerEntry {
            workspace: workspace_name(dir),
            path: dir.to_owned(),
            what: "a symlink".to_owned(),
        },
        DirError::NotDir => Error::DevcontainerEntry {
            workspace: workspace_name(dir),
            path: dir.to_owned(),
            what: "not a directory".to_owned(),
        },
    }
}

/// Names the entries of the workspace directory that wd does not manage. Nothing is removed.
fn unexpected_entries(workspace_dir: &Path) -> Result<(), Error> {
    let entries =
        fs::list_dir(workspace_dir).map_err(|err| Error::dir("read", workspace_dir, err))?;
    let names: Vec<String> = entries
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| {
            !EXPECTED
                .iter()
                .any(|expected| name.as_encoded_bytes() == expected.as_bytes())
        })
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    if !names.is_empty() {
        notice(&format!(
            "the workspace directory {} has entries that wd does not manage and leaves as they are:\n{}",
            quote(&workspace_dir.to_string_lossy()),
            quote_block(&names)
        ));
    }
    Ok(())
}

/// Writes `file` unless a regular file with the same content and mode is there.
fn write_if_different(dir: &Path, file: &Output) -> Result<(), Error> {
    let path = dir.join(&file.path);
    if let Some(parent) = Path::new(&file.path).parent() {
        let mut at = dir.to_owned();
        for part in parent.components() {
            at.push(part);
            fs::ensure_dir(&at).map_err(|err| Error::dir("create", &at, err))?;
        }
    }
    let mode = fs::regular_mode(&path).map_err(|err| Error::write(&path, err))?;
    if mode == Some(file.mode) {
        // A file longer than the content is read as too large, and so differs.
        let same = matches!(
            fs::read_nofollow(&path, file.content.len() as u64),
            Ok(Some(bytes)) if bytes == file.content
        );
        if same {
            return Ok(());
        }
    }
    fs::write_replace(&path, &file.content, file.mode).map_err(|err| Error::write(&path, err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::Kind;
    use std::os::unix::fs::MetadataExt;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("wd-materialize-{}-{test}", std::process::id()));
            fs::remove_dir_tree(&dir).unwrap();
            fs::create_dir_all(&dir, 0o755).unwrap();
            Scratch(dir)
        }

        fn workspace(&self) -> PathBuf {
            self.0.join("ws")
        }

        fn devcontainer(&self) -> PathBuf {
            self.workspace().join(DEVCONTAINER)
        }

        fn put(&self, relative: &str, content: &str) {
            let path = self.devcontainer().join(relative);
            fs::create_dir_all(path.parent().unwrap(), 0o755).unwrap();
            fs::write_replace(&path, content.as_bytes(), 0o644).unwrap();
        }

        /// What changes when the file is written again: its inode, since a write replaces the file, and its times.
        #[allow(clippy::disallowed_methods)]
        fn stamp(&self, relative: &str) -> (u64, i64, i64) {
            let meta = std::fs::symlink_metadata(self.devcontainer().join(relative)).unwrap();
            (meta.ino(), meta.mtime(), meta.mtime_nsec())
        }

        fn names(&self, relative: &str) -> Vec<String> {
            fs::list_dir(&self.devcontainer().join(relative))
                .unwrap()
                .into_iter()
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A leftover in the temporary directory is harmless.
            #[allow(clippy::let_underscore_must_use)]
            let _ = fs::remove_dir_tree(&self.0);
        }
    }

    #[allow(clippy::disallowed_methods)]
    fn link(target: &Path, at: &Path) {
        std::os::unix::fs::symlink(target, at).unwrap();
    }

    fn generated(files: &[(&str, &str, u32)]) -> Generated {
        Generated {
            files: files
                .iter()
                .map(|(path, content, mode)| Output {
                    path: (*path).to_owned(),
                    content: content.as_bytes().to_vec(),
                    mode: *mode,
                })
                .collect(),
            lock: None,
            hash: String::new(),
        }
    }

    #[test]
    fn the_first_run_creates_the_directories_and_the_files_with_their_modes() {
        let scratch = Scratch::new("first");
        let files = generated(&[
            ("compose.yaml", "c\n", 0o644),
            ("bin/run.sh", "#!/bin/sh\n", 0o755),
        ]);
        run(&scratch.workspace(), &files, false).unwrap();
        for (path, mode) in [("compose.yaml", 0o644), ("bin/run.sh", 0o755)] {
            let found = fs::regular_mode(&scratch.devcontainer().join(path)).unwrap();
            assert_eq!(found, Some(mode), "{path}");
        }
    }

    #[test]
    fn a_second_run_writes_nothing_and_a_change_writes_only_that_file() {
        let scratch = Scratch::new("second");
        let files = generated(&[("a", "1", 0o644), ("b", "2", 0o755)]);
        run(&scratch.workspace(), &files, false).unwrap();
        let (a, b) = (scratch.stamp("a"), scratch.stamp("b"));
        run(&scratch.workspace(), &files, false).unwrap();
        assert_eq!((scratch.stamp("a"), scratch.stamp("b")), (a, b));
        let files = generated(&[("a", "1", 0o644), ("b", "3", 0o755)]);
        run(&scratch.workspace(), &files, false).unwrap();
        assert_eq!(scratch.stamp("a"), a);
        assert_ne!(scratch.stamp("b"), b);
        let b = scratch.stamp("b");
        let files = generated(&[("a", "1", 0o644), ("b", "3", 0o644)]);
        run(&scratch.workspace(), &files, false).unwrap();
        assert_ne!(scratch.stamp("b"), b);
        assert_eq!(
            fs::regular_mode(&scratch.devcontainer().join("b")).unwrap(),
            Some(0o644)
        );
        let (a, b) = (scratch.stamp("a"), scratch.stamp("b"));
        let files = generated(&[("a", "", 0o644), ("b", "3", 0o644)]);
        run(&scratch.workspace(), &files, false).unwrap();
        assert_ne!(scratch.stamp("a"), a);
        assert_eq!(scratch.stamp("b"), b);
    }

    #[test]
    fn files_that_are_not_generated_and_the_directories_they_empty_are_removed_but_not_the_lock() {
        let scratch = Scratch::new("remove");
        let files = generated(&[("keep", "k", 0o644), ("sub/keep", "k", 0o644)]);
        run(&scratch.workspace(), &files, false).unwrap();
        scratch.put("old", "o");
        scratch.put("gone/deep/old", "o");
        scratch.put("sub/old", "o");
        scratch.put("empty/x", "o");
        scratch.put(LOCK, "{}");
        let keep = scratch.stamp("keep");
        run(&scratch.workspace(), &files, false).unwrap();
        assert_eq!(scratch.names(""), [LOCK, "keep", "sub"]);
        assert_eq!(scratch.names("sub"), ["keep"]);
        assert_eq!(scratch.stamp("keep"), keep);
    }

    fn with_lock(content: Option<&str>) -> Generated {
        let mut files = generated(&[("compose.yaml", "c", 0o644)]);
        files.lock = content.map(|content| Output {
            path: LOCK.to_owned(),
            content: content.as_bytes().to_vec(),
            mode: 0o644,
        });
        files
    }

    #[test]
    fn the_lock_is_written_replaced_and_removed_when_it_is_reset_and_left_otherwise() {
        let scratch = Scratch::new("lock_reset");
        let lock = scratch.devcontainer().join(LOCK);
        run(&scratch.workspace(), &with_lock(Some("a")), true).unwrap();
        assert_eq!(fs::read_nofollow(&lock, 10).unwrap(), Some(b"a".to_vec()));
        assert_eq!(fs::regular_mode(&lock).unwrap(), Some(0o644));
        scratch.put(LOCK, "by the cli");
        run(&scratch.workspace(), &with_lock(Some("b")), false).unwrap();
        assert_eq!(
            fs::read_nofollow(&lock, 20).unwrap(),
            Some(b"by the cli".to_vec())
        );
        run(&scratch.workspace(), &with_lock(Some("b")), true).unwrap();
        assert_eq!(fs::read_nofollow(&lock, 10).unwrap(), Some(b"b".to_vec()));
        let stamp = scratch.stamp(LOCK);
        run(&scratch.workspace(), &with_lock(Some("b")), true).unwrap();
        assert_ne!(scratch.stamp(LOCK), stamp);
        assert_eq!(fs::read_nofollow(&lock, 10).unwrap(), Some(b"b".to_vec()));
        run(&scratch.workspace(), &with_lock(None), false).unwrap();
        assert_eq!(scratch.names(""), ["compose.yaml", LOCK]);
        run(&scratch.workspace(), &with_lock(None), true).unwrap();
        assert_eq!(scratch.names(""), ["compose.yaml"]);
    }

    #[test]
    fn the_lock_is_written_with_its_mode() {
        let scratch = Scratch::new("lock_mode");
        let mut files = with_lock(Some("a"));
        if let Some(lock) = files.lock.as_mut() {
            lock.mode = 0o755;
        }
        run(&scratch.workspace(), &files, true).unwrap();
        assert_eq!(
            fs::regular_mode(&scratch.devcontainer().join(LOCK)).unwrap(),
            Some(0o755)
        );
    }

    #[test]
    fn a_lock_that_is_a_directory_is_replaced_by_the_file_or_removed_when_it_is_reset() {
        let scratch = Scratch::new("lock_dir");
        scratch.put("devcontainer-lock.json/x", "x");
        run(&scratch.workspace(), &with_lock(None), false).unwrap();
        assert_eq!(scratch.names(""), ["compose.yaml", LOCK]);
        run(&scratch.workspace(), &with_lock(Some("a")), true).unwrap();
        assert_eq!(
            fs::read_nofollow(&scratch.devcontainer().join(LOCK), 10).unwrap(),
            Some(b"a".to_vec())
        );
        scratch.put("devcontainer-lock.json.d/x", "x");
        scratch.put("keep/devcontainer-lock.json", "x");
        run(&scratch.workspace(), &with_lock(None), true).unwrap();
        assert_eq!(scratch.names(""), ["compose.yaml"]);
    }

    #[test]
    fn a_file_in_the_place_of_a_directory_and_the_other_way_round_are_replaced() {
        let scratch = Scratch::new("swap");
        scratch.put("a", "file");
        scratch.put("b/inner", "x");
        let files = generated(&[("a/inner", "1", 0o644), ("b", "2", 0o644)]);
        run(&scratch.workspace(), &files, false).unwrap();
        assert_eq!(scratch.names(""), ["a", "b"]);
        assert_eq!(scratch.names("a"), ["inner"]);
        assert_eq!(
            fs::read_nofollow(&scratch.devcontainer().join("b"), 10).unwrap(),
            Some(b"2".to_vec())
        );
    }

    #[test]
    fn a_symlink_anywhere_under_devcontainer_stops_before_anything_is_written() {
        let scratch = Scratch::new("symlink");
        scratch.put("sub/x", "x");
        link(Path::new("/"), &scratch.devcontainer().join("sub/link"));
        let files = generated(&[("compose.yaml", "c", 0o644)]);
        let err = run(&scratch.workspace(), &files, false).unwrap_err();
        assert!(
            matches!(&err, Error::DevcontainerEntry { what, .. } if what == "a symlink"),
            "{err}"
        );
        assert_eq!(scratch.names(""), ["sub"]);
    }

    #[test]
    fn a_devcontainer_that_is_a_symlink_or_a_file_stops() {
        let scratch = Scratch::new("top");
        fs::create_dir_all(&scratch.workspace(), 0o755).unwrap();
        link(&scratch.0, &scratch.devcontainer());
        let files = generated(&[("compose.yaml", "c", 0o644)]);
        let err = run(&scratch.workspace(), &files, false).unwrap_err();
        assert!(
            matches!(&err, Error::DevcontainerEntry { what, .. } if what == "a symlink"),
            "{err}"
        );
        assert_eq!(
            fs::list_dir(&scratch.0).unwrap().len(),
            1,
            "nothing was written through the symlink"
        );
        let other = Scratch::new("top_file");
        fs::create_dir_all(&other.workspace(), 0o755).unwrap();
        fs::write_replace(&other.devcontainer(), b"x", 0o644).unwrap();
        let err = run(&other.workspace(), &files, false).unwrap_err();
        assert!(
            matches!(&err, Error::DevcontainerEntry { what, .. } if what == "not a directory"),
            "{err}"
        );
        assert_eq!(fs::list_dir(&other.workspace()).unwrap().len(), 1);
    }

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_socket_under_devcontainer_stops_before_anything_is_written() {
        let scratch = Scratch::new("socket");
        scratch.put("sub/x", "x");
        let _socket =
            std::os::unix::net::UnixListener::bind(scratch.devcontainer().join("sub/sock"))
                .unwrap();
        let files = generated(&[("compose.yaml", "c", 0o644)]);
        let err = run(&scratch.workspace(), &files, false).unwrap_err();
        assert!(
            matches!(&err, Error::DevcontainerEntry { what, .. } if what == "neither a regular file nor a directory"),
            "{err}"
        );
        assert_eq!(scratch.names(""), ["sub"]);
    }

    #[test]
    fn a_control_file_with_the_name_of_a_temporary_file_is_written() {
        let scratch = Scratch::new("temp_name");
        let files = generated(&[
            ("Dockerfile", "d", 0o644),
            ("Dockerfile.wd-new/x", "x", 0o644),
        ]);
        run(&scratch.workspace(), &files, false).unwrap();
        run(&scratch.workspace(), &files, false).unwrap();
        assert_eq!(scratch.names(""), ["Dockerfile", "Dockerfile.wd-new"]);
        assert_eq!(scratch.names("Dockerfile.wd-new"), ["x"]);
    }

    #[test]
    fn the_directory_of_workspaces_is_created_when_it_is_missing() {
        let scratch = Scratch::new("parent");
        let workspace = scratch.0.join("workspaces/ws");
        let files = generated(&[("compose.yaml", "c", 0o644)]);
        run(&workspace, &files, false).unwrap();
        assert_eq!(
            fs::regular_mode(&workspace.join(DEVCONTAINER).join("compose.yaml")).unwrap(),
            Some(0o644)
        );
    }

    #[test]
    fn a_symlinked_workspace_directory_stops() {
        let scratch = Scratch::new("wsdir");
        let target = scratch.0.join("target");
        fs::create_dir_all(&target, 0o755).unwrap();
        link(&target, &scratch.workspace());
        let files = generated(&[("compose.yaml", "c", 0o644)]);
        assert!(matches!(
            run(&scratch.workspace(), &files, false).unwrap_err(),
            Error::Symlink { .. }
        ));
        assert!(fs::list_dir(&target).unwrap().is_empty());
    }

    #[test]
    fn unexpected_entries_are_left_in_place() {
        let scratch = Scratch::new("unexpected");
        fs::create_dir_all(&scratch.workspace(), 0o755).unwrap();
        fs::write_replace(
            &scratch.workspace().join(".devcontainer.json"),
            b"{}",
            0o644,
        )
        .unwrap();
        let files = generated(&[("compose.yaml", "c", 0o644)]);
        run(&scratch.workspace(), &files, false).unwrap();
        let kinds: Vec<(String, Kind)> = fs::list_dir(&scratch.workspace())
            .unwrap()
            .into_iter()
            .map(|(name, kind)| (name.to_string_lossy().into_owned(), kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (".devcontainer".to_owned(), Kind::Dir),
                (".devcontainer.json".to_owned(), Kind::File)
            ]
        );
    }
}
