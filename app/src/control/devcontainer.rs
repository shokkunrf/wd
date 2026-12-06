//! The files of `.devcontainer/` at a commit of the control, listed by `git ls-tree` and checked before any is read.

pub const DIR: &str = ".devcontainer";
pub const JSON: &str = "devcontainer.json";
pub const LOCK: &str = "devcontainer-lock.json";
const COMPOSE: &str = "compose.yaml";

/// The most files that are copied, devcontainer.json and the lock file included.
pub const MAX_FILES: usize = 1024;
/// The most bytes of all files together, devcontainer.json and the lock file included.
pub const MAX_TOTAL: u64 = 16 << 20;
pub const MAX_JSON: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Regular,
    Executable,
}

impl Mode {
    /// The mode as git writes it, which is also how the hash writes it.
    pub fn git(self) -> &'static str {
        match self {
            Mode::Regular => "100644",
            Mode::Executable => "100755",
        }
    }

    /// The permission bits of the file that wd writes, whatever the umask is.
    pub fn bits(self) -> u32 {
        match self {
            Mode::Regular => 0o644,
            Mode::Executable => 0o755,
        }
    }
}

/// A file of `.devcontainer/` that is read.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relative to `.devcontainer/`, with `/` between the components.
    pub path: String,
    pub mode: Mode,
    pub object: String,
    pub size: u64,
}

/// A file of `.devcontainer/` with its content.
#[derive(Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub mode: Mode,
    pub content: Vec<u8>,
}

/// The files that wd copies, the devcontainer.json that it rewrites and the lock file that it copies only when the container is made.
#[derive(Debug)]
pub struct Devcontainer {
    pub json: Vec<u8>,
    pub lock: Option<File>,
    /// Without the lock file, in the order of `ls-tree`, which is by path.
    pub files: Vec<File>,
}

/// Why `.devcontainer/` cannot be used. Only the first one found is reported.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    Missing,
    NotDirectory {
        mode: String,
    },
    Mode {
        path: String,
        mode: String,
    },
    Path {
        path: String,
        reason: &'static str,
    },
    TooManyFiles {
        path: String,
    },
    TooLarge {
        path: String,
        total: u64,
    },
    JsonTooLarge {
        size: u64,
    },
    /// The path is, or is under, the compose.yaml that wd writes.
    ComposeYaml {
        path: String,
    },
    /// Something is under a directory named like the lock file, which wd and the devcontainer CLI write.
    LockDirectory {
        path: String,
    },
}

/// Why the listing could not be read at all.
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

/// Checks the output of `git ls-tree -r -z --long <commit> -- .devcontainer`.
pub fn parse(stdout: &[u8]) -> Result<Result<Vec<Entry>, Problem>, Unreadable> {
    let mut records = Vec::new();
    for record in stdout.split(|byte| *byte == 0).filter(|r| !r.is_empty()) {
        records.push(Record::parse(record).ok_or(Unreadable)?);
    }
    Ok(check(records))
}

struct Record {
    mode: String,
    object: String,
    size: Option<u64>,
    path: Vec<u8>,
}

impl Record {
    /// `<mode> <type> <object> <size>\t<path>`, where the size of an entry that is not a blob is `-`.
    fn parse(record: &[u8]) -> Option<Record> {
        let tab = record.iter().position(|byte| *byte == b'\t')?;
        let meta = std::str::from_utf8(&record[..tab]).ok()?;
        let fields: Vec<&str> = meta.split_whitespace().collect();
        let [mode, _, object, size] = fields[..] else {
            return None;
        };
        let size = match size {
            "-" => None,
            size => Some(size.parse().ok()?),
        };
        Some(Record {
            mode: mode.to_owned(),
            object: object.to_owned(),
            size,
            path: record[tab + 1..].to_vec(),
        })
    }
}

fn check(records: Vec<Record>) -> Result<Vec<Entry>, Problem> {
    let Some(first) = records.first() else {
        return Err(Problem::Missing);
    };
    if first.path == DIR.as_bytes() {
        return Err(Problem::NotDirectory {
            mode: first.mode.clone(),
        });
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    for record in &records {
        let shown = String::from_utf8_lossy(&record.path).into_owned();
        let Some(path) = record
            .path
            .strip_prefix(DIR.as_bytes())
            .and_then(|rest| rest.strip_prefix(b"/"))
        else {
            return Err(Problem::Path {
                path: shown,
                reason: "it is not under .devcontainer/",
            });
        };
        if path.starts_with(LOCK.as_bytes()) && path.get(LOCK.len()) == Some(&b'/') {
            return Err(Problem::LockDirectory { path: shown });
        }
        let mode = match record.mode.as_str() {
            "100644" => Mode::Regular,
            "100755" => Mode::Executable,
            mode => {
                return Err(Problem::Mode {
                    path: shown,
                    mode: mode.to_owned(),
                });
            }
        };
        let path = path_name(path).map_err(|reason| Problem::Path {
            path: shown.clone(),
            reason,
        })?;
        if path.split('/').next() == Some(COMPOSE) {
            return Err(Problem::ComposeYaml { path: shown });
        }
        if entries.len() >= MAX_FILES {
            return Err(Problem::TooManyFiles { path: shown });
        }
        // Only a blob has a size, and the modes above are those of blobs.
        let size = record.size.unwrap_or(0);
        if path == JSON && size > MAX_JSON {
            return Err(Problem::JsonTooLarge { size });
        }
        total += size;
        if total > MAX_TOTAL {
            return Err(Problem::TooLarge { path: shown, total });
        }
        entries.push(Entry {
            path,
            mode,
            object: record.object.clone(),
            size,
        });
    }
    if !entries.iter().any(|entry| entry.path == JSON) {
        return Err(Problem::Missing);
    }
    Ok(entries)
}

/// The contents that `git cat-file --batch` printed for the objects of `entries`, in their order, or None when the output is not as expected.
pub fn split_blobs(stdout: &[u8], entries: &[Entry]) -> Option<Vec<Vec<u8>>> {
    let mut rest = stdout;
    let mut blobs = Vec::with_capacity(entries.len());
    for entry in entries {
        let end = rest.iter().position(|byte| *byte == b'\n')?;
        let header = std::str::from_utf8(&rest[..end]).ok()?;
        if header != format!("{} blob {}", entry.object, entry.size) {
            return None;
        }
        let body = rest.get(end + 1..)?;
        let size = usize::try_from(entry.size).ok()?;
        let content = body.get(..size)?;
        rest = body.get(size..)?.strip_prefix(b"\n")?;
        blobs.push(content.to_vec());
    }
    rest.is_empty().then_some(blobs)
}

/// A path that stays inside `.devcontainer/` and names no `.git`.
fn path_name(path: &[u8]) -> Result<String, &'static str> {
    let path = std::str::from_utf8(path).map_err(|_| "it is not UTF-8")?;
    for component in path.split('/') {
        if component.is_empty() {
            return Err("it has an empty component");
        }
        if component == "." || component == ".." {
            return Err("it has a component \".\" or \"..\"");
        }
        if component.eq_ignore_ascii_case(".git") {
            return Err("it has a component \".git\"");
        }
        if component.chars().any(|c| c < ' ' || c == '\u{7f}') {
            return Err("it has a control character");
        }
    }
    Ok(path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(mode: &str, path: &str, size: u64) -> Vec<u8> {
        let kind = if mode == "160000" { "commit" } else { "blob" };
        let size = if mode == "160000" {
            "-".to_owned()
        } else {
            format!("{size:>7}")
        };
        format!("{mode} {kind} 0123abcd {size}\t{path}\0").into_bytes()
    }

    fn listing(lines: &[Vec<u8>]) -> Vec<u8> {
        lines.concat()
    }

    fn problem(lines: &[Vec<u8>]) -> Problem {
        parse(&listing(lines)).unwrap().unwrap_err()
    }

    fn json() -> Vec<u8> {
        line("100644", ".devcontainer/devcontainer.json", 10)
    }

    #[test]
    fn files_are_listed_with_their_modes_the_lock_included() {
        let entries = parse(&listing(&[
            line("100755", ".devcontainer/bin/setup.sh", 5),
            line("100644", ".devcontainer/devcontainer-lock.json", 9),
            json(),
            line("100644", ".devcontainer/日本/a b", 1),
        ]))
        .unwrap()
        .unwrap();
        let shown: Vec<(&str, Mode)> = entries.iter().map(|e| (e.path.as_str(), e.mode)).collect();
        assert_eq!(
            shown,
            [
                ("bin/setup.sh", Mode::Executable),
                ("devcontainer-lock.json", Mode::Regular),
                ("devcontainer.json", Mode::Regular),
                ("日本/a b", Mode::Regular),
            ]
        );
        assert_eq!(entries[2].object, "0123abcd");
        assert_eq!(entries[2].size, 10);
    }

    #[test]
    fn nothing_listed_or_no_devcontainer_json_is_missing() {
        assert_eq!(problem(&[]), Problem::Missing);
        assert_eq!(
            problem(&[line("100644", ".devcontainer/Dockerfile", 1)]),
            Problem::Missing
        );
        assert_eq!(
            problem(&[line("100644", ".devcontainer/devcontainer-lock.json", 1)]),
            Problem::Missing
        );
    }

    #[test]
    fn devcontainer_that_is_a_file_shows_its_mode() {
        for mode in ["100644", "120000", "160000"] {
            assert_eq!(
                problem(&[line(mode, ".devcontainer", 3)]),
                Problem::NotDirectory { mode: mode.into() }
            );
        }
    }

    #[test]
    fn modes_other_than_the_two_regular_ones_stop_with_the_path() {
        for mode in ["120000", "160000", "100664", "040000"] {
            assert_eq!(
                problem(&[json(), line(mode, ".devcontainer/x", 1)]),
                Problem::Mode {
                    path: ".devcontainer/x".into(),
                    mode: mode.into()
                },
                "{mode}"
            );
        }
    }

    #[test]
    fn the_lock_is_checked_like_the_other_files() {
        for mode in ["120000", "160000", "100664"] {
            assert_eq!(
                problem(&[
                    json(),
                    line(mode, ".devcontainer/devcontainer-lock.json", 1)
                ]),
                Problem::Mode {
                    path: ".devcontainer/devcontainer-lock.json".into(),
                    mode: mode.into()
                },
                "{mode}"
            );
        }
        let entries = parse(&listing(&[
            json(),
            line("100755", ".devcontainer/devcontainer-lock.json", 1),
        ]))
        .unwrap()
        .unwrap();
        let lock = entries.iter().find(|e| e.path == LOCK).unwrap();
        assert_eq!(lock.mode, Mode::Executable);
    }

    #[test]
    fn path_names_that_break_the_rules_stop() {
        for (path, reason) in [
            (".devcontainer/.git", "it has a component \".git\""),
            (".devcontainer/a/.GIT/b", "it has a component \".git\""),
            (".devcontainer/a//b", "it has an empty component"),
            (".devcontainer/a/../b", "it has a component \".\" or \"..\""),
            (".devcontainer/./b", "it has a component \".\" or \"..\""),
            (".devcontainer/a\tb", "it has a control character"),
            (".devcontainer/a\u{7f}", "it has a control character"),
            (".devcontainer/a\u{1}", "it has a control character"),
        ] {
            let found = problem(&[json(), line("100644", path, 1)]);
            assert_eq!(
                found,
                Problem::Path {
                    path: path.into(),
                    reason
                },
                "{path:?}"
            );
        }
        assert!(
            parse(&listing(&[
                json(),
                line("100644", ".devcontainer/.gitignore", 1)
            ]))
            .unwrap()
            .is_ok()
        );
    }

    #[test]
    fn a_path_that_is_not_utf8_stops() {
        let mut bad = b"100644 blob 0123abcd       1\t.devcontainer/a\xff\0".to_vec();
        bad.extend(json());
        let Err(Problem::Path { reason, .. }) = parse(&bad).unwrap() else {
            panic!("not a path problem");
        };
        assert_eq!(reason, "it is not UTF-8");
    }

    #[test]
    fn compose_yaml_overlaps_the_file_wd_writes() {
        assert_eq!(
            problem(&[json(), line("100644", ".devcontainer/compose.yaml", 1)]),
            Problem::ComposeYaml {
                path: ".devcontainer/compose.yaml".into()
            }
        );
        assert!(
            parse(&listing(&[
                json(),
                line("100644", ".devcontainer/sub/compose.yaml", 1)
            ]))
            .unwrap()
            .is_ok()
        );
    }

    #[test]
    fn a_directory_named_compose_yaml_overlaps_the_file_wd_writes() {
        assert_eq!(
            problem(&[json(), line("100644", ".devcontainer/compose.yaml/x", 1)]),
            Problem::ComposeYaml {
                path: ".devcontainer/compose.yaml/x".into()
            }
        );
        assert!(
            parse(&listing(&[
                json(),
                line("100644", ".devcontainer/sub/compose.yaml/x", 1)
            ]))
            .unwrap()
            .is_ok()
        );
    }

    #[test]
    fn something_under_a_directory_named_like_the_lock_stops_but_the_lock_itself_does_not() {
        assert_eq!(
            problem(&[
                json(),
                line("100644", ".devcontainer/devcontainer-lock.json/x", 1)
            ]),
            Problem::LockDirectory {
                path: ".devcontainer/devcontainer-lock.json/x".into()
            }
        );
        assert!(
            parse(&listing(&[
                json(),
                line("100644", ".devcontainer/devcontainer-lock.json", 1),
                line("100644", ".devcontainer/devcontainer-lock.jsonx", 1),
                line("100644", ".devcontainer/sub/devcontainer-lock.json/x", 1),
            ]))
            .unwrap()
            .is_ok()
        );
    }

    fn entry(object: &str, size: u64) -> Entry {
        Entry {
            path: "a".into(),
            mode: Mode::Regular,
            object: object.into(),
            size,
        }
    }

    #[test]
    fn the_output_of_cat_file_batch_is_split_by_the_sizes_of_the_listing() {
        let entries = [entry("aa", 3), entry("bb", 0), entry("aa", 3)];
        assert_eq!(
            split_blobs(b"aa blob 3\nx\ny\nbb blob 0\n\naa blob 3\nx\ny\n", &entries),
            Some(vec![b"x\ny".to_vec(), Vec::new(), b"x\ny".to_vec()])
        );
        for bad in [
            &b"aa blob 3\nx\ny\nbb blob 0\n\n"[..],
            b"aa blob 3\nx\ny\nbb blob 0\n\naa blob 3\nx\ny\nextra",
            b"aa missing\n",
            b"aa blob 4\nx\ny\n\n",
            b"cc blob 3\nx\ny\n",
            b"aa blob 3\nx\ny",
            b"aa blob 3\nx\nyz",
            b"",
        ] {
            assert_eq!(split_blobs(bad, &entries), None, "{bad:?}");
        }
        assert_eq!(split_blobs(b"", &[]), Some(Vec::new()));
    }

    #[test]
    fn the_count_includes_devcontainer_json_and_the_lock() {
        let mut lines = vec![
            json(),
            line("100644", ".devcontainer/devcontainer-lock.json", 1),
        ];
        for index in 0..MAX_FILES - 2 {
            lines.push(line("100644", &format!(".devcontainer/f{index:04}"), 1));
        }
        assert!(parse(&listing(&lines)).unwrap().is_ok());
        lines.push(line("100644", ".devcontainer/zzz", 1));
        assert_eq!(
            problem(&lines),
            Problem::TooManyFiles {
                path: ".devcontainer/zzz".into()
            }
        );
    }

    #[test]
    fn the_total_includes_devcontainer_json_and_the_lock() {
        let big = MAX_TOTAL - 10;
        let lines = vec![
            json(),
            line("100644", ".devcontainer/devcontainer-lock.json", 5),
            line("100644", ".devcontainer/big", big - 5),
        ];
        assert!(parse(&listing(&lines)).unwrap().is_ok());
        let mut over = lines.clone();
        over.push(line("100644", ".devcontainer/zzz", 1));
        assert_eq!(
            problem(&over),
            Problem::TooLarge {
                path: ".devcontainer/zzz".into(),
                total: MAX_TOTAL + 1
            }
        );
        let huge = vec![
            json(),
            line("100644", ".devcontainer/devcontainer-lock.json", MAX_TOTAL),
        ];
        assert_eq!(
            problem(&huge),
            Problem::TooLarge {
                path: ".devcontainer/devcontainer-lock.json".into(),
                total: MAX_TOTAL + 10
            }
        );
    }

    #[test]
    fn devcontainer_json_is_limited_to_1_mib() {
        assert!(
            parse(&listing(&[line(
                "100644",
                ".devcontainer/devcontainer.json",
                MAX_JSON
            )]))
            .unwrap()
            .is_ok()
        );
        assert_eq!(
            problem(&[line(
                "100644",
                ".devcontainer/devcontainer.json",
                MAX_JSON + 1
            )]),
            Problem::JsonTooLarge { size: MAX_JSON + 1 }
        );
    }

    #[test]
    fn a_line_that_is_not_a_record_is_unreadable() {
        for bad in [&b"nonsense\0"[..], b"100644 blob abc\t.devcontainer/x\0"] {
            assert_eq!(parse(bad), Err(Unreadable));
        }
    }
}
