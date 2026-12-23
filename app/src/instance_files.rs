//! The files of an instance apart from its worktrees: NOTES.md, `artifacts/`, `.claude/skills/` with the skills that the executable carries, and CLAUDE.md from its template.

use std::ffi::OsString;
use std::path::Path;

use crate::error::Error;
use crate::fs::{self, Kind};
use crate::instance;
use crate::name::Name;
use crate::output::quote;
use crate::workspace::Workspace;

/// The modes of what wd makes in an instance.
const FILE_MODE: u32 = 0o644;
const DIR_MODE: u32 = 0o755;
const FILE_MAX: u64 = 1 << 20;

const CLAUDE_MD: &str = include_str!("../templates/CLAUDE.md");

/// The files of `skills/` of the repo, each with its path below `.claude/skills/`, which is `<skill>/<file>` and sorted. A test checks the list against the directory.
const SKILLS: [(&str, &str); 8] = [
    ("adr/SKILL.md", include_str!("../../skills/adr/SKILL.md")),
    (
        "conclude/SKILL.md",
        include_str!("../../skills/conclude/SKILL.md"),
    ),
    (
        "grill/SKILL.md",
        include_str!("../../skills/grill/SKILL.md"),
    ),
    (
        "grill/upstream-LICENSE",
        include_str!("../../skills/grill/upstream-LICENSE"),
    ),
    (
        "grill/upstream-grilling.md",
        include_str!("../../skills/grill/upstream-grilling.md"),
    ),
    (
        "handoff/SKILL.md",
        include_str!("../../skills/handoff/SKILL.md"),
    ),
    ("task/SKILL.md", include_str!("../../skills/task/SKILL.md")),
    (
        "topic/SKILL.md",
        include_str!("../../skills/topic/SKILL.md"),
    ),
];

/// Makes the files of the instance that are not there, with CLAUDE.md last, so that an instance that has it has all of them. What is there is left as it is.
pub fn make(root: &Path, declared: &Workspace, name: &Name, purpose: &str) -> Result<(), Error> {
    let dir = instance::dir(root, name);
    make_file(&dir.join("NOTES.md"), b"")?;
    make_dir(&dir.join("artifacts"))?;
    make_skills(&dir)?;
    let branch = instance::branch(name);
    let repos: Vec<String> = declared
        .repos()
        .iter()
        .map(|repo| format!("- `repos/{}/` \u{2014} `{branch}`", repo.name().as_str()))
        .collect();
    let values = [
        ("instance", name.as_str().to_owned()),
        ("purpose", purpose.to_owned()),
        ("workspace", declared.name().as_str().to_owned()),
        ("control", declared.control().as_str().to_owned()),
        ("repos", repos.join("\n")),
    ];
    make_claude_md(&dir, &values)
}

/// Writes the file whole, unless something is at `path`.
fn make_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    if instance::exists(path)? {
        return Ok(());
    }
    fs::write_replace(path, bytes, FILE_MODE).map_err(|err| Error::write(path, err))
}

/// Makes the directory, unless something is at `path`.
fn make_dir(path: &Path) -> Result<(), Error> {
    match fs::make_dir(path, DIR_MODE) {
        Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => Err(Error::Filesystem {
            action: "create",
            path: path.to_owned(),
            reason: err.to_string(),
        }),
        _ => Ok(()),
    }
}

/// Makes CLAUDE.md in the instance directory `dir`, with the placeholders of the template filled from `values`.
fn make_claude_md(dir: &Path, values: &[(&str, String)]) -> Result<(), Error> {
    make_file(
        &dir.join("CLAUDE.md"),
        &substitute(CLAUDE_MD.as_bytes(), values),
    )
}

/// Makes `.claude/skills/` with the skills as they are in the instance directory `dir`. The directories are made even when nothing goes in them, since CLAUDE.md says where the skills are.
fn make_skills(dir: &Path) -> Result<(), Error> {
    let claude = dir.join(".claude");
    make_dir(&claude)?;
    let skills = claude.join("skills");
    make_dir(&skills)?;
    let mut made = "";
    for (path, content) in SKILLS {
        let (skill, _) = path.split_once('/').unwrap_or_default();
        if skill != made {
            make_dir(&skills.join(skill))?;
            made = skill;
        }
        make_file(&skills.join(path), content.as_bytes())?;
    }
    Ok(())
}

/// What in the instance directory `dir` wd did not make or somebody wrote in, one line each, apart from the worktrees. CLAUDE.md and the skills count as made by wd by how they begin, since what follows differs between the versions of wd.
pub fn others(dir: &Path, name: &Name, declared: &Workspace) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    for (entry, kind) in list(dir)? {
        let text = entry.to_string_lossy();
        let path = dir.join(&entry);
        match (&*text, kind) {
            ("repos", Kind::Dir) => {
                for (repo, _) in list(&path)? {
                    let repo = repo.to_string_lossy();
                    if !declared
                        .repos()
                        .iter()
                        .any(|own| own.name().as_str() == repo)
                    {
                        found.push(not_made(&format!("repos/{repo}")));
                    }
                }
            }
            ("NOTES.md", Kind::File) => {
                if !matches!(fs::read_nofollow(&path, 0), Ok(Some(_))) {
                    found.push("NOTES.md is not empty".to_owned());
                }
            }
            ("artifacts", Kind::Dir) => {
                if !list(&path)?.is_empty() {
                    found.push("artifacts/ is not empty".to_owned());
                }
            }
            (".claude", Kind::Dir) => found.extend(other_skills(&path)),
            ("CLAUDE.md", Kind::File) if is_claude_md(&path, name, declared) => {}
            _ => found.push(not_made(&text)),
        }
    }
    Ok(found)
}

fn list(dir: &Path) -> Result<Vec<(OsString, Kind)>, Error> {
    fs::list_dir(dir).map_err(|err| Error::dir("list", dir, err))
}

fn not_made(path: &str) -> String {
    format!("{} was not made by wd", quote(path))
}

/// The files of `.claude/`, which is at `claude`, that are not the skills of wd.
fn other_skills(claude: &Path) -> Vec<String> {
    let Ok(entries) = fs::list_tree(claude) else {
        // It ends at a symlink or a special file, neither of which wd makes.
        return vec![".claude/ has something that is no file and no directory".to_owned()];
    };
    entries
        .into_iter()
        .filter(|entry| !entry.is_dir)
        .filter(|entry| {
            let own = entry
                .path
                .strip_prefix("skills")
                .ok()
                .and_then(|path| SKILLS.iter().find(|(own, _)| Path::new(own) == path));
            !own.is_some_and(|(_, content)| {
                let opening = opening(content.as_bytes());
                read(&claude.join(&entry.path)).starts_with(opening)
            })
        })
        .map(|entry| not_made(&format!(".claude/{}", entry.path.to_string_lossy())))
        .collect()
}

/// The first two lines, which in a skill hold its name.
fn opening(content: &[u8]) -> &[u8] {
    let end = content
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(1)
        .map_or(content.len(), |(at, _)| at + 1);
    &content[..end]
}

/// Whether the file begins like the template, whatever the purpose is, up to the place of the control.
fn is_claude_md(path: &Path, name: &Name, declared: &Workspace) -> bool {
    let values = [
        ("instance", name.as_str().to_owned()),
        ("workspace", declared.name().as_str().to_owned()),
    ];
    let Some((head, rest)) = CLAUDE_MD.split_once("{{purpose}}") else {
        return false;
    };
    let middle = rest.split("{{control}}").next().unwrap_or(rest);
    let text = read(path);
    text.strip_prefix(&*substitute(head.as_bytes(), &values))
        .and_then(|rest| Some(&rest[rest.iter().position(|byte| *byte == b'\n')?..]))
        .is_some_and(|rest| rest.starts_with(&substitute(middle.as_bytes(), &values)))
}

/// The bytes of a file of wd, or nothing when it is larger than any or cannot be read.
fn read(path: &Path) -> Vec<u8> {
    match fs::read_nofollow(path, FILE_MAX) {
        Ok(Some(bytes)) => bytes,
        _ => Vec::new(),
    }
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
    fn bytes_that_are_not_utf8_pass_through() {
        let out = substitute(b"\xff{{instance}}\xfe", &values());
        assert_eq!(out, b"\xffwork\xfe");
    }

    #[test]
    fn the_embedded_skills_are_the_files_of_the_skills_directory_of_the_repo() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../skills");
        let mut on_disk = Vec::new();
        for entry in fs::list_tree(&root).unwrap() {
            if !entry.is_dir {
                let path = entry.path.to_str().unwrap().to_owned();
                let bytes = fs::read_limited(&root.join(&entry.path), 1 << 20).unwrap();
                let mode = fs::regular_mode(&root.join(&entry.path)).unwrap().unwrap();
                assert_eq!(
                    mode & 0o111,
                    0,
                    "{path} is executable, but the skills are written as 0644"
                );
                on_disk.push((path, bytes));
            }
        }
        on_disk.sort();
        let embedded: Vec<(String, Vec<u8>)> = SKILLS
            .iter()
            .map(|(path, content)| ((*path).to_owned(), content.as_bytes().to_vec()))
            .collect();
        assert!(!embedded.is_empty());
        assert_eq!(embedded, on_disk);
    }

    #[test]
    fn the_embedded_skills_are_sorted_and_one_directory_deep() {
        let paths: Vec<&str> = SKILLS.iter().map(|(path, _)| *path).collect();
        let mut sorted = paths.clone();
        sorted.sort_unstable();
        assert_eq!(paths, sorted);
        for path in paths {
            assert_eq!(path.split('/').count(), 2, "{path}");
            assert!(path.split('/').all(|part| !part.is_empty()), "{path}");
        }
    }
}
