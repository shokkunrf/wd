//! The files of an instance that the executable carries: CLAUDE.md from its template, and `.claude/skills/` with the skills.

use std::path::Path;

use crate::error::Error;
use crate::fs;

use super::{DIR_MODE, FILE_MODE};

const CLAUDE_MD: &str = include_str!("../../../../templates/CLAUDE.md");

/// The files of `skills/` of the repo, each with its path below `.claude/skills/`, which is `<skill>/<file>` and sorted. A test checks the list against the directory.
const SKILLS: [(&str, &str); 8] = [
    (
        "adr/SKILL.md",
        include_str!("../../../../../skills/adr/SKILL.md"),
    ),
    (
        "conclude/SKILL.md",
        include_str!("../../../../../skills/conclude/SKILL.md"),
    ),
    (
        "grill/SKILL.md",
        include_str!("../../../../../skills/grill/SKILL.md"),
    ),
    (
        "grill/upstream-LICENSE",
        include_str!("../../../../../skills/grill/upstream-LICENSE"),
    ),
    (
        "grill/upstream-grilling.md",
        include_str!("../../../../../skills/grill/upstream-grilling.md"),
    ),
    (
        "handoff/SKILL.md",
        include_str!("../../../../../skills/handoff/SKILL.md"),
    ),
    (
        "task/SKILL.md",
        include_str!("../../../../../skills/task/SKILL.md"),
    ),
    (
        "topic/SKILL.md",
        include_str!("../../../../../skills/topic/SKILL.md"),
    ),
];

/// Writes CLAUDE.md, with the placeholders of the template filled from `values`, and `.claude/skills/` with the skills as they are into the instance directory `dir`. The directories are made even when nothing goes in them, since CLAUDE.md says where the skills are.
pub fn write(dir: &Path, values: &[(&str, String)]) -> Result<(), Error> {
    let path = dir.join("CLAUDE.md");
    fs::write_replace(&path, &substitute(CLAUDE_MD.as_bytes(), values), FILE_MODE)
        .map_err(|err| Error::write(&path, err))?;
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
        let file = skills.join(path);
        fs::write_replace(&file, content.as_bytes(), FILE_MODE)
            .map_err(|err| Error::write(&file, err))?;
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
