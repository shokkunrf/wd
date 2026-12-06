//! The files of an instance that the kit directory gives: CLAUDE.md and `.claude/` from the templates, and `.claude/skills/` from the skills.

use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::fs::{self, DirError, ReadError, TreeError, WriteError};

use super::{DIR_MODE, FILE_MODE};

const TEMPLATES: &str = "templates";
const TEMPLATE_CLAUDE_MD: &str = "templates/CLAUDE.md";
const TEMPLATE_CLAUDE_DIR: &str = "templates/.claude";
const SKILLS: &str = "skills";
/// The name of the purpose among the values of the templates. Its placeholder, `{{purpose}}`, only CLAUDE.md may have, since the purpose can come from a title that anyone writes.
pub const PURPOSE_KEY: &str = "purpose";
/// The most that a file of the kit may be.
const MAX_FILE: u64 = 1 << 20;
const EXECUTABLE_FILE_MODE: u32 = 0o755;

/// A file or a directory of a tree of the kit, with the path under the tree's root.
struct Entry {
    path: PathBuf,
    /// The bytes of a file, which a directory has none of.
    content: Option<Vec<u8>>,
    mode: u32,
}

/// What the kit gives an instance, read whole before anything of the instance is made, so that a kit that cannot be used stops the run first.
pub struct Kit {
    claude_md: Vec<u8>,
    /// The tree of `templates/.claude`, which is optional.
    claude_dir: Option<Vec<Entry>>,
    /// The tree of `skills`, which is optional.
    skills: Option<Vec<Entry>>,
}

impl Kit {
    /// Reads the templates and the skills under `kit`. Only regular files and directories are taken, and a symlink anywhere stops the run, and so does a `{{purpose}}` in a file of `templates/.claude/`.
    pub fn load(kit: &Path) -> Result<Kit, Error> {
        check_templates(&kit.join(TEMPLATES))?;
        let claude_md_path = kit.join(TEMPLATE_CLAUDE_MD);
        let claude_md = read_file(&claude_md_path)?.ok_or(Error::TemplatesMissing {
            path: claude_md_path,
        })?;
        let claude_dir = read_tree(&kit.join(TEMPLATE_CLAUDE_DIR))?;
        let placeholder = format!("{{{{{PURPOSE_KEY}}}}}").into_bytes();
        for entry in claude_dir.iter().flatten() {
            if let Some(content) = &entry.content
                && content
                    .windows(placeholder.len())
                    .any(|window| window == placeholder.as_slice())
            {
                return Err(Error::KitPurposePlaceholder {
                    path: kit.join(TEMPLATE_CLAUDE_DIR).join(&entry.path),
                });
            }
        }
        let skills = read_tree(&kit.join(SKILLS))?;
        if skills.is_some()
            && let Some(dir) = &claude_dir
            && dir.iter().any(|entry| entry.path == Path::new(SKILLS))
        {
            return Err(Error::KitConflict {
                path: kit.join(TEMPLATE_CLAUDE_DIR).join(SKILLS),
            });
        }
        Ok(Kit {
            claude_md,
            claude_dir,
            skills,
        })
    }

    /// Writes CLAUDE.md and `.claude/` into the instance directory `dir`, with the placeholders of the templates filled from `values` and the skills copied as they are.
    pub fn write(&self, dir: &Path, values: &[(&str, String)]) -> Result<(), Error> {
        let path = dir.join("CLAUDE.md");
        fs::write_replace(&path, &substitute(&self.claude_md, values), FILE_MODE)
            .map_err(|err| Error::write(&path, err))?;
        // `.claude/` and `.claude/skills/` are always there, empty when the kit gives nothing, since CLAUDE.md says where the skills are.
        let claude = dir.join(".claude");
        make_dir(&claude)?;
        if let Some(entries) = &self.claude_dir {
            // `load` refuses the placeholder there, and the value is left out as well so that this write does not depend on it.
            copy(entries, &claude, Some(&without_purpose(values)))?;
        }
        let skills = claude.join(SKILLS);
        let templated = self
            .claude_dir
            .iter()
            .flatten()
            .any(|entry| entry.path == Path::new(SKILLS));
        if let Some(entries) = &self.skills {
            make_dir(&skills)?;
            copy(entries, &skills, None)?;
        } else if !templated {
            make_dir(&skills)?;
        }
        Ok(())
    }
}

/// `values` without the purpose.
fn without_purpose<'a>(values: &[(&'a str, String)]) -> Vec<(&'a str, String)> {
    values
        .iter()
        .filter(|(key, _)| *key != PURPOSE_KEY)
        .map(|(key, value)| (*key, value.clone()))
        .collect()
}

/// Copies the entries under `to`, with the placeholders filled when `values` are given.
fn copy(entries: &[Entry], to: &Path, values: Option<&[(&str, String)]>) -> Result<(), Error> {
    for entry in entries {
        let path = to.join(&entry.path);
        match (&entry.content, values) {
            (None, _) => make_dir(&path)?,
            (Some(content), Some(values)) => {
                fs::write_replace(&path, &substitute(content, values), entry.mode)
                    .map_err(|err| Error::write(&path, err))?;
            }
            (Some(content), None) => {
                fs::write_replace(&path, content, entry.mode)
                    .map_err(|err| Error::write(&path, err))?;
            }
        }
    }
    Ok(())
}

fn make_dir(path: &Path) -> Result<(), Error> {
    fs::make_dir(path, DIR_MODE).map_err(|err| Error::Filesystem {
        action: "create",
        path: path.to_owned(),
        reason: err.to_string(),
    })
}

/// The bytes of the regular file, or None when nothing is there.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    fs::read_nofollow(path, MAX_FILE).map_err(|err| match err {
        ReadError::Symlink => entry_error(path, "a symlink"),
        ReadError::NotRegular => entry_error(path, "not a regular file"),
        ReadError::TooLarge(size) => Error::KitFileTooLarge {
            path: path.to_owned(),
            size,
            limit: MAX_FILE,
        },
        err @ ReadError::Io(_) => Error::Unreadable {
            path: path.to_owned(),
            reason: err.to_string(),
        },
    })
}

/// Stops for a `templates/` that is a symlink or not a directory, which reading the files under it would follow. Absent is left to the stop for the missing templates.
fn check_templates(path: &Path) -> Result<(), Error> {
    match fs::check_dir(path) {
        Ok(()) => Ok(()),
        Err(DirError::Symlink) => Err(entry_error(path, "a symlink")),
        Err(DirError::NotDir) => Err(entry_error(path, "not a directory")),
        Err(DirError::Io(err))
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(())
        }
        Err(DirError::Io(err)) => Err(Error::Filesystem {
            action: "check",
            path: path.to_owned(),
            reason: err.to_string(),
        }),
    }
}

fn entry_error(path: &Path, what: &'static str) -> Error {
    Error::KitEntry {
        path: path.to_owned(),
        what,
    }
}

/// The files and directories under `root`, parents first, or None when `root` is absent.
fn read_tree(root: &Path) -> Result<Option<Vec<Entry>>, Error> {
    let present = fs::entry_exists(root).map_err(|err| Error::Filesystem {
        action: "check",
        path: root.to_owned(),
        reason: err.to_string(),
    })?;
    if !present {
        return Ok(None);
    }
    let listed = fs::list_tree(root).map_err(|err| match err {
        TreeError::Io(err) => Error::Filesystem {
            action: "list",
            path: root.to_owned(),
            reason: err.to_string(),
        },
        TreeError::Dir(DirError::Symlink) => entry_error(root, "a symlink"),
        TreeError::Dir(DirError::NotDir) => entry_error(root, "not a directory"),
        TreeError::Dir(DirError::Io(err)) => Error::Filesystem {
            action: "list",
            path: root.to_owned(),
            reason: err.to_string(),
        },
        TreeError::Unexpected { path, what } => entry_error(&path, what),
    })?;
    let mut entries = Vec::new();
    for listed in listed {
        if listed.is_dir {
            entries.push(Entry {
                path: listed.path,
                content: None,
                mode: DIR_MODE,
            });
            continue;
        }
        let path = root.join(&listed.path);
        let content = read_file(&path)?.ok_or_else(|| Error::Unreadable {
            path: path.clone(),
            reason: "it was there a moment ago and is gone".to_owned(),
        })?;
        // The executable bit stays, for the scripts of a skill.
        let executable = fs::regular_mode(&path)
            .map_err(|err| match err {
                WriteError::Io(err) => Error::Unreadable {
                    path: path.clone(),
                    reason: err.to_string(),
                },
                WriteError::Symlink => entry_error(&path, "a symlink"),
                WriteError::NotRegular => entry_error(&path, "not a regular file"),
            })?
            .is_some_and(|mode| mode & 0o111 != 0);
        entries.push(Entry {
            path: listed.path,
            content: Some(content),
            mode: if executable {
                EXECUTABLE_FILE_MODE
            } else {
                FILE_MODE
            },
        });
    }
    Ok(Some(entries))
}

/// `template` with each `{{key}}` of `values` replaced in one pass from left to right, so that a value that has a placeholder in it is not filled in again. A `{{...}}` that is not a key of `values` stays as it is.
fn substitute(template: &[u8], values: &[(&str, String)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(template.len());
    let mut at = 0;
    while at < template.len() {
        if let Some((value, length)) = placeholder(&template[at..], values) {
            out.extend_from_slice(value.as_bytes());
            at += length;
        } else {
            out.push(template[at]);
            at += 1;
        }
    }
    out
}

/// The value of the placeholder that `text` starts with, and the length of the placeholder.
fn placeholder<'a>(text: &[u8], values: &'a [(&str, String)]) -> Option<(&'a str, usize)> {
    let rest = text.strip_prefix(b"{{")?;
    let key = rest
        .iter()
        .take_while(|byte| byte.is_ascii_lowercase())
        .count();
    rest.get(key..)?.strip_prefix(b"}}")?;
    let (_, value) = values
        .iter()
        .find(|(name, _)| name.as_bytes() == &rest[..key])?;
    Some((value.as_str(), key + 4))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> Vec<(&'static str, String)> {
        vec![
            ("instance", "work".to_owned()),
            ("purpose", "fix {{repos}} and {{instance}}".to_owned()),
            ("repos", "- a\n- b".to_owned()),
        ]
    }

    fn filled(template: &str) -> String {
        String::from_utf8(substitute(template.as_bytes(), &values())).unwrap()
    }

    #[test]
    fn each_placeholder_is_filled_once_and_a_value_is_not_filled_again() {
        assert_eq!(
            filled("# {{instance}}\n\n{{purpose}}\n\n{{repos}}\n"),
            "# work\n\nfix {{repos}} and {{instance}}\n\n- a\n- b\n"
        );
    }

    #[test]
    fn what_is_not_a_known_placeholder_stays_as_it_is() {
        for text in [
            "{{unknown}}",
            "{{ instance }}",
            "{{Instance}}",
            "{{instance}",
            "{{}}",
            "{ {instance}}",
            "{{instance",
            "{{",
            "{",
            "${{x}} {{9}}",
        ] {
            assert_eq!(filled(text), text);
        }
        assert_eq!(filled("{{{instance}}}"), "{work}");
        assert_eq!(filled("{{instance}}{{instance}}"), "workwork");
    }

    #[test]
    fn the_values_for_the_claude_directory_leave_out_the_purpose_and_keep_the_rest() {
        let kept = without_purpose(&values());
        let keys: Vec<&str> = kept.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, ["instance", "repos"]);
        assert_eq!(
            String::from_utf8(substitute(b"{{purpose}} {{repos}}", &kept)).unwrap(),
            "{{purpose}} - a\n- b"
        );
    }

    #[test]
    fn bytes_that_are_not_utf8_pass_through() {
        let out = substitute(b"\xff{{instance}}\xfe", &values());
        assert_eq!(out, b"\xffwork\xfe");
    }
}
