//! The only place that touches the filesystem.

use std::ffi::OsString;
use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Symlink,
    NotRegular,
    /// The size of the file in bytes.
    TooLarge(u64),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Io(err) => write!(f, "{err}"),
            ReadError::Symlink => write!(f, "a symlink"),
            ReadError::NotRegular => write!(f, "not a regular file"),
            ReadError::TooLarge(size) => write!(f, "file is {size} bytes"),
        }
    }
}

impl From<io::Error> for ReadError {
    fn from(err: io::Error) -> Self {
        ReadError::Io(err)
    }
}

/// Reads a regular file of at most `limit` bytes, following symlinks. A FIFO is never opened.
#[allow(clippy::disallowed_methods)]
pub fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, ReadError> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(ReadError::NotRegular);
    }
    let file: File = OpenOptions::new().read(true).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(ReadError::NotRegular);
    }
    read_open(file, limit)
}

/// Reads a regular file of at most `limit` bytes without following a symlink at the path, or None when it is absent.
#[allow(clippy::disallowed_methods)]
pub fn read_nofollow(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, ReadError> {
    // O_NONBLOCK keeps a FIFO from blocking the open; the type check below then rejects it.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Err(ReadError::Symlink),
        Err(err) => return Err(ReadError::Io(err)),
    };
    read_open(file, limit).map(Some)
}

/// Opens the regular file at `path` without following a symlink there, and makes it empty when it is absent.
#[allow(clippy::disallowed_methods)]
pub fn open_or_create(path: &Path) -> Result<File, ReadError> {
    let opened = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Err(ReadError::Symlink),
        Err(err) => return Err(ReadError::Io(err)),
    };
    if !file.metadata()?.is_file() {
        return Err(ReadError::NotRegular);
    }
    Ok(file)
}

fn read_open(file: File, limit: u64) -> Result<Vec<u8>, ReadError> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(ReadError::NotRegular);
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    let read = bytes.len() as u64;
    if read > limit || meta.len() > limit {
        return Err(ReadError::TooLarge(read.max(meta.len())));
    }
    Ok(bytes)
}

#[derive(Debug)]
pub enum WriteError {
    Io(io::Error),
    Symlink,
    NotRegular,
}

/// Writes a new file, or returns false when a regular file is already there and leaves it as it is. A file that cannot be written whole is removed.
#[allow(clippy::disallowed_methods)]
pub fn write_new(path: &Path, bytes: &[u8], mode: u32) -> Result<bool, WriteError> {
    let opened = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path);
    match opened {
        Ok(mut file) => file
            .write_all(bytes)
            .map(|()| true)
            .map_err(|err| WriteError::Io(std::fs::remove_file(path).err().unwrap_or(err))),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            regular_or_absent(path).map(|()| false)
        }
        Err(err) => Err(WriteError::Io(err)),
    }
}

/// Checks that `write_new` would either write the file or find a regular file there.
#[allow(clippy::disallowed_methods)]
pub fn regular_or_absent(path: &Path) -> Result<(), WriteError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(WriteError::Io(err)),
    };
    if meta.file_type().is_symlink() {
        Err(WriteError::Symlink)
    } else if meta.is_file() {
        Ok(())
    } else {
        Err(WriteError::NotRegular)
    }
}

#[derive(Debug)]
pub enum DirError {
    Io(io::Error),
    Symlink,
    NotDir,
}

/// The working directory, without a symlink in it.
pub fn working_dir() -> io::Result<PathBuf> {
    std::env::current_dir()
}

/// Whether an entry of any type, a dangling symlink included, has this path.
#[allow(clippy::disallowed_methods)]
pub fn entry_exists(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        // A file in place of a parent directory means nothing can be under it.
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Whether the path leads to a directory, following symlinks.
#[allow(clippy::disallowed_methods)]
pub fn is_dir(path: &Path) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.is_dir()),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Whether the path leads to a socket, following symlinks.
#[allow(clippy::disallowed_methods)]
pub fn is_socket(path: &Path) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_socket()),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Whether the path leads to a regular file that this user may be able to execute, following symlinks. A path that cannot be examined is not one.
#[allow(clippy::disallowed_methods)]
pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && may_execute(meta.mode(), meta.uid(), own_uid().ok())
}

/// The groups of the user are unknown without unsafe, so a group or other bit counts for a file of someone else, and the caller goes on to the next file when exec fails with EACCES.
fn may_execute(mode: u32, owner: u32, user: Option<u32>) -> bool {
    match user {
        Some(uid) if uid != 0 && uid == owner => mode & 0o100 != 0,
        Some(uid) if uid != 0 => mode & 0o011 != 0,
        _ => mode & 0o111 != 0,
    }
}

/// The path with every symlink resolved. The path must exist.
#[allow(clippy::disallowed_methods)]
pub fn realpath(path: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

/// Creates the directory and its missing parents with `mode`, following symlinks on the way.
#[allow(clippy::disallowed_methods)]
pub fn create_dir_all(path: &Path, mode: u32) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(mode).create(path)
}

/// Creates the one directory `path` with exactly `mode`, whose parent exists. It fails with `AlreadyExists` when anything is at `path`, so that of two callers only one makes it.
#[allow(clippy::disallowed_methods)]
pub fn make_dir(path: &Path, mode: u32) -> io::Result<()> {
    DirBuilder::new().mode(mode).create(path)?;
    // The mode given to create went through the umask.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// Creates the directory if it is absent, and checks that what is there is a directory and not a symlink.
#[allow(clippy::disallowed_methods)]
pub fn ensure_dir(path: &Path) -> Result<(), DirError> {
    match std::fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => check_dir(path),
        Err(err) => Err(DirError::Io(err)),
    }
}

/// Checks that what is at `path` is a directory and not a symlink.
#[allow(clippy::disallowed_methods)]
pub fn check_dir(path: &Path) -> Result<(), DirError> {
    let meta = std::fs::symlink_metadata(path).map_err(DirError::Io)?;
    if meta.file_type().is_symlink() {
        Err(DirError::Symlink)
    } else if meta.is_dir() {
        Ok(())
    } else {
        Err(DirError::NotDir)
    }
}

/// Removes a directory tree that is absent or a real directory; a symlink or a file is left in place.
#[allow(clippy::disallowed_methods)]
pub fn remove_dir_tree(path: &Path) -> Result<(), DirError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(DirError::Io(err)),
    };
    if meta.file_type().is_symlink() {
        Err(DirError::Symlink)
    } else if meta.is_dir() {
        std::fs::remove_dir_all(path).map_err(DirError::Io)
    } else {
        Err(DirError::NotDir)
    }
}

/// Removes everything in the directory. A symlink in it is removed and not followed.
#[allow(clippy::disallowed_methods)]
pub fn empty_dir(path: &Path) -> Result<(), DirError> {
    for (name, kind) in list_dir(path)? {
        let entry = path.join(name);
        match kind {
            Kind::Dir => std::fs::remove_dir_all(entry),
            _ => std::fs::remove_file(entry),
        }
        .map_err(DirError::Io)?;
    }
    Ok(())
}

/// Follows a symlink at `path`, as connecting to a socket always does.
#[allow(clippy::disallowed_methods)]
pub fn connect(path: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(path)
}

/// Listens at `name` of the abstract namespace, which leaves no file whatever ends the listener.
#[allow(clippy::disallowed_methods)]
pub fn listen_abstract(name: &str) -> io::Result<UnixListener> {
    UnixListener::bind_addr(&SocketAddr::from_abstract_name(name)?)
}

#[allow(clippy::disallowed_methods)]
pub fn connect_abstract(name: &str) -> io::Result<UnixStream> {
    UnixStream::connect_addr(&SocketAddr::from_abstract_name(name)?)
}

/// The user ID that wd runs as, which owns /proc/self.
#[allow(clippy::disallowed_methods)]
pub fn own_uid() -> io::Result<u32> {
    std::fs::metadata("/proc/self").map(|meta| meta.uid())
}

/// What a directory entry is, without following a symlink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

/// The names in a directory that is not a symlink, with what each is, sorted by name.
#[allow(clippy::disallowed_methods)]
pub fn list_dir(dir: &Path) -> Result<Vec<(OsString, Kind)>, DirError> {
    let meta = std::fs::symlink_metadata(dir).map_err(DirError::Io)?;
    if meta.file_type().is_symlink() {
        return Err(DirError::Symlink);
    }
    if !meta.is_dir() {
        return Err(DirError::NotDir);
    }
    // The listing is of the directory opened here, so a swap of the path after the check above is caught or does not matter.
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(dir)
        .map_err(DirError::Io)?;
    let opened = handle.metadata().map_err(DirError::Io)?;
    if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
        return Err(DirError::Io(io::Error::other(
            "the directory was replaced while it was being read",
        )));
    }
    let through_handle = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
    let mut entries = Vec::new();
    for entry in
        std::fs::read_dir(&through_handle).map_err(|err| DirError::Io(proc_unavailable(&err)))?
    {
        let entry = entry.map_err(DirError::Io)?;
        let kind = entry.file_type().map_err(DirError::Io)?;
        let kind = if kind.is_symlink() {
            Kind::Symlink
        } else if kind.is_dir() {
            Kind::Dir
        } else if kind.is_file() {
            Kind::File
        } else {
            Kind::Other
        };
        entries.push((entry.file_name(), kind));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

/// Names /proc as the cause, since the error of a missing /proc is NotFound, which would read as a missing directory.
fn proc_unavailable(err: &io::Error) -> io::Error {
    io::Error::other(format!(
        "cannot list through /proc/self/fd; check that /proc is mounted: {err}"
    ))
}

/// A file or directory under a directory, with its path relative to that directory.
#[derive(Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: PathBuf,
    pub is_dir: bool,
}

#[derive(Debug)]
pub enum TreeError {
    Io(io::Error),
    /// The directory is not a real directory.
    Dir(DirError),
    /// An entry that is neither a regular file nor a directory.
    Unexpected {
        path: PathBuf,
        what: &'static str,
    },
}

/// Every file and directory under `dir`, parents before their entries, ending at the first symlink or entry of another kind.
pub fn list_tree(dir: &Path) -> Result<Vec<TreeEntry>, TreeError> {
    let mut found = Vec::new();
    walk(dir, Path::new(""), &mut found)?;
    Ok(found)
}

fn walk(root: &Path, rel: &Path, found: &mut Vec<TreeEntry>) -> Result<(), TreeError> {
    // Joining an empty path would put a slash after the root, which makes a symlink there look like a directory.
    let here = if rel.as_os_str().is_empty() {
        root.to_owned()
    } else {
        root.join(rel)
    };
    let entries = list_dir(&here).map_err(|err| match err {
        DirError::Io(err) => TreeError::Io(err),
        err => TreeError::Dir(err),
    })?;
    for (name, kind) in entries {
        let path = rel.join(name);
        match kind {
            Kind::File => found.push(TreeEntry {
                path,
                is_dir: false,
            }),
            Kind::Dir => {
                found.push(TreeEntry {
                    path: path.clone(),
                    is_dir: true,
                });
                walk(root, &path, found)?;
            }
            Kind::Symlink => {
                return Err(TreeError::Unexpected {
                    path: root.join(path),
                    what: "a symlink",
                });
            }
            Kind::Other => {
                return Err(TreeError::Unexpected {
                    path: root.join(path),
                    what: "neither a regular file nor a directory",
                });
            }
        }
    }
    Ok(())
}

/// The permission bits of a regular file, or None when nothing is there.
#[allow(clippy::disallowed_methods)]
pub fn regular_mode(path: &Path) -> Result<Option<u32>, WriteError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(WriteError::Io(err)),
    };
    if meta.file_type().is_symlink() {
        Err(WriteError::Symlink)
    } else if meta.is_file() {
        Ok(Some(meta.mode() & 0o7777))
    } else {
        Err(WriteError::NotRegular)
    }
}

/// The name of the file that `write_replace` writes first, which is short so that it fits next to a name of any length and has a control character that no path of the control has.
const TEMP_NAME: &str = ".wd-new\u{1}";

/// Writes `bytes` to a new file beside `path` with exactly `mode`, and renames it over `path`.
#[allow(clippy::disallowed_methods)]
pub fn write_replace(path: &Path, bytes: &[u8], mode: u32) -> Result<(), WriteError> {
    let temp = path.with_file_name(TEMP_NAME);
    // A file that an interrupted write left is not wanted.
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(WriteError::Io(err)),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temp)
        .map_err(WriteError::Io)?;
    file.write_all(bytes).map_err(WriteError::Io)?;
    // The mode given to open went through the umask.
    file.set_permissions(std::fs::Permissions::from_mode(mode))
        .map_err(WriteError::Io)?;
    std::fs::rename(&temp, path).map_err(WriteError::Io)
}

/// Removes a regular file that is there, without following a symlink.
#[allow(clippy::disallowed_methods)]
pub fn remove_file(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}

/// Removes a directory that is empty.
#[allow(clippy::disallowed_methods)]
pub fn remove_empty_dir(path: &Path) -> io::Result<()> {
    std::fs::remove_dir(path)
}

/// Makes a symlink at `link` to `target`, which the tests need to set up what the checks refuse.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
pub fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// The inode and the modification time of a file, without following a symlink.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
pub fn stamp(path: &Path) -> io::Result<(u64, i64, i64)> {
    let meta = std::fs::symlink_metadata(path)?;
    Ok((meta.ino(), meta.mtime(), meta.mtime_nsec()))
}

/// Binds a socket at `path`, which the tests need to set up what the checks refuse.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
pub fn listen(path: &Path) -> io::Result<std::os::unix::net::UnixListener> {
    std::os::unix::net::UnixListener::bind(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_executable_by_the_owner_bit_for_its_owner_and_by_any_other_bit_for_others() {
        assert!(may_execute(0o755, 1000, Some(1000)));
        assert!(!may_execute(0o611, 1000, Some(1000)));
        assert!(!may_execute(0o644, 1000, Some(1000)));
        assert!(may_execute(0o611, 1000, Some(1001)));
        assert!(may_execute(0o610, 1000, Some(1001)));
        assert!(!may_execute(0o700, 1000, Some(1001)));
        assert!(may_execute(0o001, 1000, Some(0)));
        assert!(!may_execute(0o666, 1000, Some(0)));
        assert!(may_execute(0o100, 1000, None));
        assert!(!may_execute(0o644, 1000, None));
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("wd-fs-{}-{test}", std::process::id()));
            remove_dir_tree(&dir).unwrap();
            create_dir_all(&dir, 0o755).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A leftover in the temporary directory is harmless.
            #[allow(clippy::let_underscore_must_use)]
            let _ = remove_dir_tree(&self.0);
        }
    }

    #[test]
    fn a_directory_is_listed_by_name_with_what_each_entry_is() {
        let scratch = Scratch::new("list");
        create_dir_all(&scratch.0.join("d"), 0o755).unwrap();
        write_replace(&scratch.0.join("f"), b"x", 0o644).unwrap();
        symlink(Path::new("f"), &scratch.0.join("a")).unwrap();
        let listed: Vec<(String, Kind)> = list_dir(&scratch.0)
            .unwrap()
            .into_iter()
            .map(|(name, kind)| (name.to_string_lossy().into_owned(), kind))
            .collect();
        assert_eq!(
            listed,
            [
                ("a".to_owned(), Kind::Symlink),
                ("d".to_owned(), Kind::Dir),
                ("f".to_owned(), Kind::File)
            ]
        );
    }

    #[test]
    fn a_symlink_or_a_file_is_not_listed_as_a_directory() {
        let scratch = Scratch::new("not_dir");
        write_replace(&scratch.0.join("f"), b"x", 0o644).unwrap();
        symlink(&scratch.0, &scratch.0.join("link")).unwrap();
        assert!(matches!(
            list_dir(&scratch.0.join("link")),
            Err(DirError::Symlink)
        ));
        assert!(matches!(
            list_dir(&scratch.0.join("f")),
            Err(DirError::NotDir)
        ));
        assert!(matches!(
            list_dir(&scratch.0.join("none")),
            Err(DirError::Io(_))
        ));
    }

    #[test]
    fn a_replaced_file_has_exactly_the_given_mode_and_no_temporary_file_is_left() {
        let scratch = Scratch::new("write");
        let path = scratch.0.join("f");
        write_replace(&path, b"one", 0o755).unwrap();
        write_replace(&path, b"two", 0o600).unwrap();
        assert_eq!(regular_mode(&path).unwrap(), Some(0o600));
        assert_eq!(read_nofollow(&path, 10).unwrap(), Some(b"two".to_vec()));
        assert_eq!(list_dir(&scratch.0).unwrap().len(), 1);
    }

    #[test]
    fn a_file_whose_name_is_as_long_as_a_name_can_be_replaced() {
        let scratch = Scratch::new("long");
        let path = scratch.0.join("a".repeat(255));
        write_replace(&path, b"one", 0o644).unwrap();
        write_replace(&path, b"two", 0o644).unwrap();
        assert_eq!(read_nofollow(&path, 10).unwrap(), Some(b"two".to_vec()));
        assert_eq!(list_dir(&scratch.0).unwrap().len(), 1);
    }

    #[test]
    fn a_missing_proc_is_not_reported_as_a_missing_directory() {
        let err = proc_unavailable(&io::Error::from(ErrorKind::NotFound));
        assert_ne!(err.kind(), ErrorKind::NotFound);
        assert!(
            err.to_string()
                .starts_with("cannot list through /proc/self/fd; check that /proc is mounted: ")
        );
    }
}
