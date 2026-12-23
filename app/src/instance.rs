//! The instances of a workspace in the container, `instances/<instance>/`, and their instance.lock.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::commit_id::CommitId;
use crate::error::Error;
use crate::fs::{self, DirError, Kind};
use crate::instance::error::InstanceError;
use crate::name::Name;
use crate::output::quote;
use crate::yaml::{self, MAX_BYTES};

pub mod error;

const FILE: &str = "instance.lock";
const KEYS: [&str; 4] = ["created_at", "port_base", "refs", "sha"];
const FIRST_PORT_BASE: i64 = 10000;
const LAST_PORT_BASE: i64 = 32600;
const PORT_STEP: i64 = 100;
const FILE_MODE: u32 = 0o644;

/// What instance.lock holds, which passed the checks of its value formats.
#[derive(Debug, Clone)]
pub struct Lock {
    created_at: String,
    /// Absent until a port band is assigned to the instance.
    port_base: Option<i64>,
    /// The `pr:<N>` of each repo that an instance points to a pull request.
    refs: Vec<(Name, String)>,
    /// The commit that each repo's worktree was made from.
    sha: Vec<(Name, CommitId)>,
}

impl Lock {
    /// Reads the bytes of instance.lock, with the first problem as the reason.
    pub fn parse(bytes: &[u8]) -> Result<Lock, String> {
        read(bytes).map_err(|error| error.to_string())
    }

    /// The lock of an instance that is made now, from the commit of each repo that its worktree starts at. It has no `refs` and no port band.
    pub fn create(sha: Vec<(Name, CommitId)>) -> Result<Lock, Error> {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Instance(InstanceError::ClockUnusable))?
            .as_secs();
        Ok(Lock {
            created_at: timestamp(secs).ok_or(Error::Instance(InstanceError::ClockUnusable))?,
            port_base: None,
            refs: Vec::new(),
            sha,
        })
    }

    /// The `pr:<N>` of each repo that the instance points to a pull request.
    pub fn refs(&self) -> &[(Name, String)] {
        &self.refs
    }

    pub fn has_sha(&self, repo: &Name) -> bool {
        self.sha.iter().any(|(name, _)| name == repo)
    }

    pub fn sha(&self, repo: &Name) -> Option<&CommitId> {
        self.sha
            .iter()
            .find(|(name, _)| name == repo)
            .map(|(_, sha)| sha)
    }

    pub fn add_sha(&mut self, repo: Name, sha: CommitId) {
        self.sha.push((repo, sha));
    }

    /// Takes `repo` out of `sha` and `refs`, and tells whether it was in either.
    pub fn remove(&mut self, repo: &Name) -> bool {
        let before = self.sha.len() + self.refs.len();
        self.sha.retain(|(name, _)| name != repo);
        self.refs.retain(|(name, _)| name != repo);
        self.sha.len() + self.refs.len() != before
    }

    /// The text of the file, in the format that `set` writes. `sha` always has an entry, since every instance has a worktree of each repo.
    fn render(&self) -> String {
        let mut text = format!("created_at: {}\n", yaml::write_scalar(&self.created_at));
        if let Some(port_base) = self.port_base {
            text.push_str(&format!("port_base: {port_base}\n"));
        }
        if !self.refs.is_empty() {
            text.push_str("refs:\n");
            for (name, value) in &self.refs {
                text.push_str(&format!(
                    "  {}: {}\n",
                    yaml::write_scalar(name.as_str()),
                    yaml::write_scalar(value)
                ));
            }
        }
        text.push_str("sha:\n");
        for (name, sha) in &self.sha {
            text.push_str(&format!(
                "  {}: {}\n",
                yaml::write_scalar(name.as_str()),
                yaml::write_scalar(sha.as_str())
            ));
        }
        text
    }
}

fn read(bytes: &[u8]) -> Result<Lock, yaml::Error> {
    let root = yaml::parse(bytes)?;
    let top = root.as_map("the document")?;
    let mut created_at = None;
    let mut port_base = None;
    let mut refs = Vec::new();
    let mut sha = Vec::new();
    for entry in top {
        let wrong = |reason: String| yaml::Error::new(entry.value.pos(), reason);
        match entry.key.as_str() {
            "created_at" => {
                let text = entry.value.as_str("`created_at`")?;
                if !is_timestamp(text) {
                    return Err(wrong(format!(
                        "`created_at` is {}, which is not a UTC time like 2026-09-30T12:34:56Z",
                        quote(text)
                    )));
                }
                created_at = Some(text.to_owned());
            }
            "port_base" => {
                let value = entry.value.as_int("`port_base`")?;
                if !(FIRST_PORT_BASE..=LAST_PORT_BASE).contains(&value) {
                    return Err(wrong(format!(
                        "`port_base` is {value}, which is not between {FIRST_PORT_BASE} and {LAST_PORT_BASE}"
                    )));
                }
                if value % PORT_STEP != 0 {
                    return Err(wrong(format!(
                        "`port_base` is {value}, which is not a multiple of {PORT_STEP}"
                    )));
                }
                port_base = Some(value);
            }
            "refs" => {
                for item in entry.value.as_map("`refs`")? {
                    let name = Name::parse(&item.key).map_err(|reason| {
                        yaml::Error::new(
                            item.key_pos,
                            format!("a key of `refs` is invalid: {reason}"),
                        )
                    })?;
                    let value = item
                        .value
                        .as_str(&format!("`refs[{}]`", quote(&item.key)))?;
                    if !is_pull_request(value) {
                        return Err(yaml::Error::new(
                            item.value.pos(),
                            format!(
                                "`refs[{}]` is {}, which is not pr:<N>",
                                quote(&item.key),
                                quote(value)
                            ),
                        ));
                    }
                    refs.push((name, value.to_owned()));
                }
            }
            "sha" => {
                for item in entry.value.as_map("`sha`")? {
                    let name = Name::parse(&item.key).map_err(|reason| {
                        yaml::Error::new(
                            item.key_pos,
                            format!("a key of `sha` is invalid: {reason}"),
                        )
                    })?;
                    let value = item.value.as_str(&format!("`sha[{}]`", quote(&item.key)))?;
                    let id = CommitId::parse(value).map_err(|reason| {
                        yaml::Error::new(
                            item.value.pos(),
                            format!("`sha[{}]`: {reason}", quote(&item.key)),
                        )
                    })?;
                    sha.push((name, id));
                }
            }
            other => {
                return Err(yaml::Error::new(
                    entry.key_pos,
                    format!("unknown key {}", quote(other)),
                ));
            }
        }
    }
    let missing = |key: &str| yaml::Error::new(root.pos(), format!("missing key `{key}`"));
    Ok(Lock {
        created_at: created_at.ok_or_else(|| missing(KEYS[0]))?,
        port_base,
        refs,
        sha: if sha.is_empty() {
            return Err(missing(KEYS[3]));
        } else {
            sha
        },
    })
}

/// The UTC time `secs` seconds after the epoch as `YYYY-MM-DDTHH:MM:SSZ`, or None when the year has more than four digits.
fn timestamp(secs: u64) -> Option<String> {
    const DAY: u64 = 86_400;
    let (days, rest) = (i64::try_from(secs / DAY).ok()?, secs % DAY);
    // The days since 0000-03-01 are counted in eras of 400 years.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    if year > 9999 {
        return None;
    }
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    ))
}

/// `YYYY-MM-DDTHH:MM:SSZ`.
fn is_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 20
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            10 => *byte == b'T',
            13 | 16 => *byte == b':',
            19 => *byte == b'Z',
            _ => byte.is_ascii_digit(),
        })
}

/// `pr:` and a number without a leading zero.
fn is_pull_request(text: &str) -> bool {
    text.strip_prefix("pr:").is_some_and(|number| {
        !number.starts_with('0')
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// An instance whose lock was read.
#[derive(Debug)]
pub struct Instance {
    name: Name,
    pub lock: Lock,
}

impl Instance {
    pub fn new(name: Name, lock: Lock) -> Instance {
        Instance { name, lock }
    }

    pub fn name(&self) -> &Name {
        &self.name
    }

    /// `instances/<instance>/repos/<repo>/`, where the worktree of the repo is.
    pub fn worktree(&self, root: &Path, repo: &Name) -> PathBuf {
        self.dir(root).join("repos").join(repo.as_str())
    }

    fn dir(&self, root: &Path) -> PathBuf {
        dir(root, &self.name)
    }

    /// Writes instance.lock whole, so that no reader sees half of it.
    pub fn save(&self, root: &Path) -> Result<(), Error> {
        let path = self.dir(root).join(FILE);
        fs::write_replace(&path, self.lock.render().as_bytes(), FILE_MODE)
            .map_err(|err| Error::write(&path, err))
    }
}

/// `instances/<instance>/`.
pub fn dir(root: &Path, name: &Name) -> PathBuf {
    root.join("instances").join(name.as_str())
}

/// The instance `name`, or None when `instances/<instance>/` is not there. Anything there that is not an instance with an instance.lock that reads is an error, with the instance named.
pub fn find(root: &Path, name: &Name) -> Result<Option<Instance>, Error> {
    // `instances/` is checked like `list` does, so that a symlink there does not lead to an instance of another place.
    let instances = root.join("instances");
    let present = match fs::check_dir(&instances) {
        Ok(()) => true,
        Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return Err(Error::dir("open", &instances, err)),
    };
    if !present {
        return Ok(None);
    }
    let dir = dir(root, name);
    let present = fs::entry_exists(&dir).map_err(|err| Error::Filesystem {
        action: "check",
        path: dir.clone(),
        reason: err.to_string(),
    })?;
    if !present {
        return Ok(None);
    }
    let unreadable = |reason: String| {
        Error::Instance(InstanceError::InstanceUnreadable {
            instance: name.as_str().to_owned(),
            path: dir.join(FILE),
            reason,
        })
    };
    fs::check_dir(&dir).map_err(|err| match err {
        DirError::Io(err) => unreadable(err.to_string()),
        DirError::Symlink => unreadable("instances/<instance> is a symlink".to_owned()),
        DirError::NotDir => unreadable("it is not a directory".to_owned()),
    })?;
    read_lock(&dir.join(FILE))
        .map(|lock| {
            Some(Instance {
                name: name.clone(),
                lock,
            })
        })
        .map_err(unreadable)
}

/// The lock in the file at `path`, with why it cannot be had as the error.
fn read_lock(path: &Path) -> Result<Lock, String> {
    match fs::read_nofollow(path, MAX_BYTES as u64) {
        Ok(Some(bytes)) => Lock::parse(&bytes),
        Ok(None) => Err("it has no instance.lock".to_owned()),
        Err(err) => Err(format!("its instance.lock cannot be read: {err}")),
    }
}

/// An entry of `instances/` that is left alone, with why.
#[derive(Debug)]
pub struct Skipped {
    /// The name as it is shown, with control characters made visible.
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub instances: Vec<Instance>,
    pub skipped: Vec<Skipped>,
}

/// The instances under `root`, by name. An entry that is not named as an instance or has no instance.lock that reads is skipped.
pub fn list(root: &Path) -> Result<Listing, Error> {
    let dir = root.join("instances");
    let entries = match fs::list_dir(&dir) {
        Ok(entries) => entries,
        Err(DirError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Listing::default());
        }
        Err(err) => return Err(Error::dir("list", &dir, err)),
    };
    let mut listing = Listing::default();
    for (entry, kind) in entries {
        let shown = quote(&entry.to_string_lossy());
        let skip = |reason: String| Skipped {
            name: shown.clone(),
            reason,
        };
        let Some(Ok(name)) = entry.to_str().map(Name::parse) else {
            listing
                .skipped
                .push(skip("its name is not a canonical name".to_owned()));
            continue;
        };
        if kind != Kind::Dir {
            listing
                .skipped
                .push(skip("it is not a directory".to_owned()));
            continue;
        }
        match read_lock(&dir.join(&entry).join(FILE)) {
            Ok(lock) => listing.instances.push(Instance { name, lock }),
            Err(reason) => listing.skipped.push(skip(reason)),
        }
    }
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    fn lock(text: &str) -> Result<Lock, String> {
        Lock::parse(text.as_bytes())
    }

    #[test]
    fn a_lock_is_read_and_written_back_in_the_same_form() {
        let text = format!(
            "created_at: 2026-09-30T12:34:56Z\nport_base: 10100\nrefs:\n  wd: pr:16\nsha:\n  sandbox: {SHA}\n  wd: {SHA}\n"
        );
        let lock = lock(&text).unwrap();
        assert_eq!(lock.render(), text);
        let wd = Name::parse("wd").unwrap();
        assert_eq!(lock.sha(&wd).map(CommitId::as_str), Some(SHA));
    }

    #[test]
    fn refs_is_not_written_when_no_repo_points_to_a_pull_request() {
        let text =
            format!("created_at: 2026-09-30T12:34:56Z\nport_base: 10000\nsha:\n  wd: {SHA}\n");
        assert_eq!(lock(&text).unwrap().render(), text);
    }

    #[test]
    fn a_time_is_written_as_utc_to_the_second() {
        for (secs, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_000_000_000, "2001-09-09T01:46:40Z"),
            (1_798_675_199, "2026-12-30T23:59:59Z"),
            (4_107_542_399, "2100-02-28T23:59:59Z"),
            (253_402_300_799, "9999-12-31T23:59:59Z"),
        ] {
            assert_eq!(timestamp(secs).as_deref(), Some(text));
            assert!(is_timestamp(text));
        }
        assert_eq!(timestamp(253_402_300_800), None);
    }

    #[test]
    fn a_lock_that_is_made_now_has_the_time_the_shas_and_no_refs_or_port_base() {
        let wd = Name::parse("wd").unwrap();
        let made = Lock::create(vec![(wd.clone(), CommitId::parse(SHA).unwrap())]).unwrap();
        let text = made.render();
        assert!(text.ends_with(&format!("sha:\n  wd: {SHA}\n")), "{text}");
        assert!(!text.contains("refs") && !text.contains("port_base"));
        let read = lock(&text).unwrap();
        assert!(read.refs().is_empty());
        assert_eq!(read.sha(&wd).map(CommitId::as_str), Some(SHA));
    }

    #[test]
    fn a_lock_without_port_base_is_read_and_written_back_without_it() {
        let text = format!("created_at: 2026-09-30T12:34:56Z\nsha:\n  wd: {SHA}\n");
        assert_eq!(lock(&text).unwrap().render(), text);
    }

    #[test]
    fn adding_and_removing_repos_changes_sha_and_refs() {
        let mut lock = lock(&format!(
            "created_at: 2026-09-30T12:34:56Z\nport_base: 10000\nrefs:\n  wd: pr:1\nsha:\n  wd: {SHA}\n  app: {SHA}\n"
        ))
        .unwrap();
        let wd = Name::parse("wd").unwrap();
        let tool = Name::parse("tool").unwrap();
        assert!(lock.remove(&wd));
        assert!(!lock.remove(&wd));
        assert!(!lock.has_sha(&wd) && lock.has_sha(&Name::parse("app").unwrap()));
        lock.add_sha(tool, CommitId::parse(SHA).unwrap());
        assert_eq!(
            lock.render(),
            format!(
                "created_at: 2026-09-30T12:34:56Z\nport_base: 10000\nsha:\n  app: {SHA}\n  tool: {SHA}\n"
            )
        );
    }

    #[test]
    fn a_lock_with_a_wrong_key_or_value_is_not_read() {
        let good =
            format!("created_at: 2026-09-30T12:34:56Z\nport_base: 10000\nsha:\n  wd: {SHA}\n");
        assert!(lock(&good).is_ok());
        for (from, to) in [
            ("created_at: 2026-09-30T12:34:56Z\n", ""),
            ("2026-09-30T12:34:56Z", "yesterday"),
            ("port_base: 10000", "port_base: 9999"),
            ("port_base: 10000", "port_base: 32700"),
            ("port_base: 10000", "port_base: many"),
            ("port_base: 10000", "port_base: 10050"),
            ("port_base: 10000", "port_base: 10001"),
            ("  wd: 0123", "  Wd: 0123"),
            (SHA, "0123"),
            ("sha:\n", "sha2:\n"),
            ("created_at", "made_at"),
            ("sha:\n  wd", "refs:\n  wd: pr:01\nsha:\n  wd"),
            ("sha:\n  wd", "refs:\n  wd: branch:x\nsha:\n  wd"),
            ("sha:\n  wd", "refs:\n  Wd: pr:1\nsha:\n  wd"),
        ] {
            let text = good.replace(from, to);
            assert!(lock(&text).is_err(), "{text}");
        }
        for text in ["", "- a\n", "sha: x\n"] {
            assert!(lock(text).is_err(), "{text:?}");
        }
    }
}
