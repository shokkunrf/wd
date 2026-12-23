//! The check of the control's devcontainer.json against the items that wd decides, and the values that the generator takes from it.

use super::features;
use super::jsonc::{self, Kind, Member, Value};
use crate::output::quote;
use crate::unwritable;
use crate::workspace::Agent;
use crate::yaml::{Error, Pos};

/// The names that wd writes in the environment of every container.
const COMPOSE_ENV: [&str; 12] = [
    "WD_WORKSPACE",
    "WD_IDENTITY",
    "WD_TOKEN_REPOS",
    "GIT_AUTHOR_NAME",
    "GIT_COMMITTER_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_EMAIL",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_KEY_0",
    "GIT_CONFIG_VALUE_0",
    "GIT_CONFIG_KEY_1",
    "GIT_CONFIG_VALUE_1",
];

const BUILD_KEYS: [&str; 4] = ["dockerfile", "context", "args", "target"];
const FORBIDDEN_KEYS: [&str; 4] = [
    "service",
    "runServices",
    "workspaceFolder",
    "workspaceMount",
];
const HOST_REFERENCES: [&str; 6] = [
    "${localEnv:",
    "${env:",
    "${localWorkspaceFolder}",
    "${localWorkspaceFolder:",
    "${localWorkspaceFolderBasename}",
    "${localWorkspaceFolderBasename:",
];

/// The names that wd writes in the environment of a container for `agent`, which the control cannot set.
pub(super) fn compose_env(agent: Agent) -> Vec<&'static str> {
    let mut names = COMPOSE_ENV.to_vec();
    names.push(match agent {
        Agent::Claude => "CLAUDE_CONFIG_DIR",
        Agent::None => "WD_AGENT",
    });
    names
}

/// How the container is made, which goes to compose.yaml.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Source {
    Image(String),
    Build(Build),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Build {
    /// Relative to `.devcontainer/`, with `.` and `..` folded.
    dockerfile: String,
    /// In the order of the control.
    args: Vec<(String, String)>,
    target: Option<String>,
}

impl Build {
    pub(super) fn dockerfile(&self) -> &str {
        &self.dockerfile
    }

    pub(super) fn args(&self) -> &[(String, String)] {
        &self.args
    }

    pub(super) fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }
}

/// A devcontainer.json that passed every check.
#[derive(Debug)]
pub(super) struct Checked {
    source: Source,
    /// The members of the top-level object, `image` and `build` among them.
    members: Vec<Member>,
}

impl Checked {
    pub(super) fn source(&self) -> &Source {
        &self.source
    }

    pub(super) fn members(&self) -> &[Member] {
        &self.members
    }
}

/// Checks the bytes of devcontainer.json for a workspace with `agent`, or gives every problem with its position.
pub(super) fn check(bytes: &[u8], agent: Agent) -> Result<Checked, Vec<Error>> {
    let root = jsonc::parse(bytes).map_err(|err| vec![err])?;
    let members = root.members.as_slice();
    let mut problems = Vec::new();
    let image = typed_string(members, "image", &mut problems);
    let build = build(members, root.pos, &mut problems);
    let source = match (image, build) {
        (Some(image), None) if find(members, "build").is_none() => Some(Source::Image(image)),
        (None, Some(build)) if find(members, "image").is_none() => Some(Source::Build(build)),
        _ => None,
    };
    match (find_member(members, "image"), find_member(members, "build")) {
        (Some(image), Some(build)) => {
            let later = if build.key_pos.line > image.key_pos.line
                || (build.key_pos.line == image.key_pos.line
                    && build.key_pos.column > image.key_pos.column)
            {
                build.key_pos
            } else {
                image.key_pos
            };
            problems.push(Error::new(
                later,
                "`image` and `build` are both given; keep one of them",
            ));
        }
        (None, None) => problems.push(Error::new(
            root.pos,
            "neither `image` nor `build` is given; one of them is required",
        )),
        _ => {}
    }
    for key in ["image", "build"] {
        if let Some(member) = find_member(members, key) {
            control_characters(&member.value, key, &mut problems);
        }
    }
    for (key, hint) in [
        ("dockerFile", "write it as `build.dockerfile`"),
        ("context", "write it as `build.context`"),
        (
            "dockerComposeFile",
            "the compose form is not accepted; write the container with `image` or `build`",
        ),
    ] {
        if let Some(member) = find_member(members, key) {
            problems.push(Error::new(
                member.key_pos,
                format!("`{key}` is not accepted at the top level; {hint}"),
            ));
        }
    }
    for key in FORBIDDEN_KEYS {
        if let Some(member) = find_member(members, key) {
            problems.push(Error::new(
                member.key_pos,
                format!("`{key}` is decided by wd; remove it"),
            ));
        }
    }
    features_check(members, agent, &mut problems);
    typed_string(members, "remoteUser", &mut problems);
    for key in ["containerEnv", "remoteEnv"] {
        env_check(members, key, agent, &mut problems);
    }
    for member in members {
        host_references(&member.key, member.key_pos, &mut problems);
        scan(&member.value, &mut problems);
    }
    match source {
        Some(source) if problems.is_empty() => Ok(Checked {
            source,
            members: members.to_vec(),
        }),
        _ => Err(problems),
    }
}

fn find<'a>(members: &'a [Member], key: &str) -> Option<&'a Value> {
    find_member(members, key).map(|member| &member.value)
}

fn find_member<'a>(members: &'a [Member], key: &str) -> Option<&'a Member> {
    members.iter().find(|member| member.key == key)
}

fn wrong_type(value: &Value, key: &str, wanted: &str, problems: &mut Vec<Error>) {
    problems.push(Error::new(
        value.pos,
        format!("`{key}` must be {wanted}, but it is {}", value.describe()),
    ));
}

/// The string at `key`, or nothing after reporting that it is not a string.
fn typed_string(members: &[Member], key: &str, problems: &mut Vec<Error>) -> Option<String> {
    let value = find(members, key)?;
    match value.as_str() {
        Some(text) => Some(text.to_owned()),
        None => {
            wrong_type(value, key, "a string", problems);
            None
        }
    }
}

/// `missing_pos` is where a key that is not there is reported.
fn build(members: &[Member], missing_pos: Pos, problems: &mut Vec<Error>) -> Option<Build> {
    let value = find(members, "build")?;
    let Some(fields) = value.as_object() else {
        wrong_type(value, "build", "an object", problems);
        return None;
    };
    let before = problems.len();
    for field in fields {
        if !BUILD_KEYS.contains(&field.key.as_str()) {
            problems.push(Error::new(
                field.key_pos,
                format!(
                    "`build.{}` is not accepted; `build` has only `dockerfile`, `context`, `args` and `target`",
                    crate::output::escape(&field.key)
                ),
            ));
        }
    }
    let dockerfile = match find(fields, "dockerfile") {
        None => {
            problems.push(Error::new(
                missing_pos,
                "`build.dockerfile` is missing; `build` needs the Dockerfile in `.devcontainer/`",
            ));
            None
        }
        Some(path) => match path.as_str() {
            None => {
                wrong_type(path, "build.dockerfile", "a string", problems);
                None
            }
            Some(text) => match fold(text) {
                Ok(folded) => Some(folded),
                Err(reason) => {
                    problems.push(Error::new(
                        path.pos,
                        format!(
                            "`build.dockerfile` is {}, but {reason}; point `build` at a Dockerfile inside `.devcontainer/`",
                            quote(text)
                        ),
                    ));
                    None
                }
            },
        },
    };
    if let Some(context) = find(fields, "context") {
        match context.as_str() {
            None => wrong_type(context, "build.context", "a string", problems),
            Some(".") => {}
            Some(text) => problems.push(Error::new(
                context.pos,
                format!(
                    "`build.context` is {}, but only \".\" is accepted, since the context is always `.devcontainer/`; remove it or write \".\"",
                    quote(text)
                ),
            )),
        }
    }
    let target = match find(fields, "target") {
        None => None,
        Some(target) => match target.as_str() {
            Some(text) => Some(text.to_owned()),
            None => {
                wrong_type(target, "build.target", "a string", problems);
                None
            }
        },
    };
    let args = args(fields, problems);
    if problems.len() > before {
        return None;
    }
    Some(Build {
        dockerfile: dockerfile?,
        args: args?,
        target,
    })
}

fn args(fields: &[Member], problems: &mut Vec<Error>) -> Option<Vec<(String, String)>> {
    let Some(value) = find(fields, "args") else {
        return Some(Vec::new());
    };
    let Some(entries) = value.as_object() else {
        wrong_type(value, "build.args", "an object", problems);
        return None;
    };
    let before = problems.len();
    let mut args = Vec::new();
    for entry in entries {
        if !is_arg_name(&entry.key) {
            problems.push(Error::new(
                entry.key_pos,
                format!(
                    "the name {} of `build.args` does not match ^[A-Za-z_][A-Za-z0-9_]*$; rename it",
                    quote(&entry.key)
                ),
            ));
        }
        match entry.value.as_str() {
            Some(text) => args.push((entry.key.clone(), text.to_owned())),
            None => wrong_type(
                &entry.value,
                &format!("build.args.{}", crate::output::escape(&entry.key)),
                "a string",
                problems,
            ),
        }
    }
    (problems.len() == before).then_some(args)
}

fn is_arg_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `path` relative to `.devcontainer/` with `.` and `..` folded.
fn fold(path: &str) -> Result<String, &'static str> {
    if path.starts_with('/') {
        return Err("it is an absolute path");
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err("it points outside `.devcontainer/`");
                }
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err("it names no file");
    }
    Ok(parts.join("/"))
}

/// Checks that the strings of `image` and `build`, keys included, can be written in double quotes in compose.yaml.
fn control_characters(value: &Value, path: &str, problems: &mut Vec<Error>) {
    let mut check = |text: &str, pos: Pos, path: &str| {
        if let Some(c) = text.chars().find(|c| unwritable::is_unwritable(*c)) {
            problems.push(Error::new(
                pos,
                format!(
                    "`{}` has the character U+{:04X}, which compose.yaml cannot hold; remove it",
                    crate::output::escape(path),
                    u32::from(c)
                ),
            ));
        }
    };
    walk(value, path, &mut check);
}

/// Calls `visit` with the text, the position and the path of every string, keys of objects included.
fn walk(value: &Value, path: &str, visit: &mut impl FnMut(&str, Pos, &str)) {
    match &value.kind {
        Kind::String(text) => visit(text, value.pos, path),
        Kind::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                walk(item, &format!("{path}[{index}]"), visit);
            }
        }
        Kind::Object(members) => {
            for member in members {
                let member_path = format!("{path}.{}", member.key);
                visit(&member.key, member.key_pos, &member_path);
                walk(&member.value, &member_path, visit);
            }
        }
        Kind::Null | Kind::Bool(_) | Kind::Number(_) => {}
    }
}

fn features_check(members: &[Member], agent: Agent, problems: &mut Vec<Error>) {
    let Some(value) = find(members, "features") else {
        return;
    };
    let Some(features) = value.as_object() else {
        wrong_type(value, "features", "an object", problems);
        return;
    };
    for feature in features {
        if features::is_reserved(&feature.key, agent) {
            problems.push(Error::new(
                feature.key_pos,
                format!(
                    "`features` has {}, which wd adds itself in any version; remove it",
                    quote(&feature.key)
                ),
            ));
        }
    }
}

fn env_check(members: &[Member], key: &str, agent: Agent, problems: &mut Vec<Error>) {
    let Some(value) = find(members, key) else {
        return;
    };
    let Some(vars) = value.as_object() else {
        wrong_type(value, key, "an object", problems);
        return;
    };
    for var in vars {
        let name = var.key.as_str();
        let reason = if name.starts_with("WD_") {
            "a name that starts with \"WD_\" is wd's"
        } else if compose_env(agent).contains(&name) {
            "wd sets it in the environment of the container"
        } else if name == "PATH" {
            "the wd feature sets it; add to it with ENV in the Dockerfile"
        } else {
            continue;
        };
        problems.push(Error::new(
            var.key_pos,
            format!(
                "`{key}` has the name {}, but {reason}; rename it",
                quote(name)
            ),
        ));
    }
}

/// Reports each string that has a reference to the host's environment or paths.
fn scan(value: &Value, problems: &mut Vec<Error>) {
    let mut visit = |text: &str, pos: Pos, _: &str| host_references(text, pos, problems);
    walk(value, "", &mut visit);
}

fn host_references(text: &str, pos: Pos, problems: &mut Vec<Error>) {
    let found = HOST_REFERENCES
        .into_iter()
        .filter_map(|reference| text.find(reference).map(|at| (at, reference)))
        .min();
    if let Some((_, reference)) = found {
        problems.push(Error::new(
            pos,
            format!("the string has {reference}, which depends on the host; remove it"),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(text: &str) -> Vec<String> {
        match check(text.as_bytes(), Agent::Claude) {
            Err(problems) => problems.iter().map(ToString::to_string).collect(),
            Ok(checked) => panic!("passed: {checked:?}"),
        }
    }

    fn one(text: &str) -> String {
        let all = problems(text);
        assert_eq!(all.len(), 1, "{all:?}");
        all.into_iter().next().unwrap()
    }

    fn passes(text: &str) -> Checked {
        check(text.as_bytes(), Agent::Claude).unwrap_or_else(|p| panic!("{p:?}"))
    }

    #[test]
    fn an_image_or_a_build_passes_with_the_values_for_compose() {
        let image = passes("{\"image\": \"ubuntu:24.04\", \"anything\": [1, {\"x\": null}]}");
        assert_eq!(image.source(), &Source::Image("ubuntu:24.04".into()));
        assert_eq!(image.members().len(), 2);
        let build = passes(
            "{\"build\": {\"dockerfile\": \"./sub/../Dockerfile\", \"context\": \".\", \"target\": \"dev\", \"args\": {\"B\": \"2\", \"A_1\": \"x\"}}}",
        );
        assert_eq!(
            build.source(),
            &Source::Build(Build {
                dockerfile: "Dockerfile".into(),
                args: vec![("B".into(), "2".into()), ("A_1".into(), "x".into())],
                target: Some("dev".into()),
            })
        );
    }

    #[test]
    fn unchecked_keys_pass() {
        passes(
            "{\"image\": \"a\", \"mounts\": [\"type=bind\"], \"runArgs\": [\"--privileged\"], \"initializeCommand\": \"x\", \"customizations\": {\"vscode\": {}}, \"remoteUser\": \"dev\", \"containerEnv\": {\"TZ\": \"Asia/Tokyo\", \"A\": 1}, \"remoteEnv\": {}, \"features\": {\"ghcr.io/devcontainers/features/node:1\": {\"version\": \"22\"}}}",
        );
    }

    #[test]
    fn json_that_cannot_be_read_gives_one_problem_with_its_place() {
        assert_eq!(
            one("{\n  \"image\": \"a\",\n  \"image\": \"b\"\n}"),
            "line 3, column 3: the key \"image\" is repeated; its first place is line 2, column 3"
        );
    }

    #[test]
    fn image_and_build_need_exactly_one() {
        assert_eq!(
            one("{\n  \"name\": \"x\"\n}"),
            "line 1, column 1: neither `image` nor `build` is given; one of them is required"
        );
        assert_eq!(
            one("{\n  \"image\": \"a\",\n  \"build\": {\"dockerfile\": \"D\"}\n}"),
            "line 3, column 3: `image` and `build` are both given; keep one of them"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\"}, \"image\": \"a\"}"),
            "line 1, column 32: `image` and `build` are both given; keep one of them"
        );
    }

    #[test]
    fn types_are_named_with_the_position_of_the_value() {
        assert_eq!(
            one("{\"image\": 1}"),
            "line 1, column 11: `image` must be a string, but it is a number"
        );
        assert_eq!(
            one("{\"image\": \"a\", \"remoteUser\": null}"),
            "line 1, column 30: `remoteUser` must be a string, but it is null"
        );
        for key in ["features", "containerEnv", "remoteEnv"] {
            assert_eq!(
                one(&format!("{{\"image\": \"a\", \"{key}\": []}}")),
                format!(
                    "line 1, column {}: `{key}` must be an object, but it is an array",
                    20 + key.len()
                )
            );
        }
        assert_eq!(
            one("{\"build\": \"D\"}"),
            "line 1, column 11: `build` must be an object, but it is a string"
        );
    }

    #[test]
    fn the_build_is_checked_key_by_key() {
        assert_eq!(
            one("{\n  \"build\": {}\n}"),
            "line 1, column 1: `build.dockerfile` is missing; `build` needs the Dockerfile in `.devcontainer/`"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"cache\": 1}}"),
            "line 1, column 31: `build.cache` is not accepted; `build` has only `dockerfile`, `context`, `args` and `target`"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": 1}}"),
            "line 1, column 26: `build.dockerfile` must be a string, but it is a number"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"context\": \"..\"}}"),
            "line 1, column 42: `build.context` is \"..\", but only \".\" is accepted, since the context is always `.devcontainer/`; remove it or write \".\""
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"target\": []}}"),
            "line 1, column 41: `build.target` must be a string, but it is an array"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"args\": []}}"),
            "line 1, column 39: `build.args` must be an object, but it is an array"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"args\": {\"1A\": \"x\"}}}"),
            "line 1, column 40: the name \"1A\" of `build.args` does not match ^[A-Za-z_][A-Za-z0-9_]*$; rename it"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"args\": {\"A\": 1}}}"),
            "line 1, column 45: `build.args.A` must be a string, but it is a number"
        );
    }

    #[test]
    fn the_dockerfile_must_stay_inside_the_devcontainer_directory() {
        for (path, ok) in [
            ("Dockerfile", Some("Dockerfile")),
            ("./a/../b/Dockerfile", Some("b/Dockerfile")),
            ("a//b", Some("a/b")),
            ("a/b/../../c", Some("c")),
            ("/Dockerfile", None),
            ("../Dockerfile", None),
            ("a/../../Dockerfile", None),
            (".", None),
            ("", None),
            ("a/..", None),
        ] {
            assert_eq!(fold(path).ok().as_deref(), ok, "{path}");
        }
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"../D\"}}"),
            "line 1, column 26: `build.dockerfile` is \"../D\", but it points outside `.devcontainer/`; point `build` at a Dockerfile inside `.devcontainer/`"
        );
    }

    #[test]
    fn control_characters_in_image_and_build_name_the_code_point() {
        assert_eq!(
            one("{\"image\": \"a\\nb\"}"),
            "line 1, column 11: `image` has the character U+000A, which compose.yaml cannot hold; remove it"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\", \"args\": {\"A\": \"x\\u0085\"}}}"),
            "line 1, column 45: `build.args.A` has the character U+0085, which compose.yaml cannot hold; remove it"
        );
        assert_eq!(
            one("{\"build\": {\"dockerfile\": \"D\\u007f\"}}"),
            "line 1, column 26: `build.dockerfile` has the character U+007F, which compose.yaml cannot hold; remove it"
        );
        for separator in ["\\u2028", "\\u2029", "\\ufffe", "\\uffff"] {
            let found = one(&format!("{{\"image\": \"a{separator}b\"}}"));
            assert!(found.contains("which compose.yaml cannot hold"), "{found}");
        }
        passes("{\"image\": \"a\", \"name\": \"x\\ny\\u2028\"}");
    }

    #[test]
    fn keys_that_wd_decides_are_named() {
        assert_eq!(
            one("{\"image\": \"a\", \"dockerComposeFile\": \"c.yml\"}"),
            "line 1, column 16: `dockerComposeFile` is not accepted at the top level; the compose form is not accepted; write the container with `image` or `build`"
        );
        assert_eq!(
            one("{\"image\": \"a\", \"dockerFile\": \"D\"}"),
            "line 1, column 16: `dockerFile` is not accepted at the top level; write it as `build.dockerfile`"
        );
        assert_eq!(
            one("{\"image\": \"a\", \"context\": \".\"}"),
            "line 1, column 16: `context` is not accepted at the top level; write it as `build.context`"
        );
        for key in FORBIDDEN_KEYS {
            assert_eq!(
                one(&format!("{{\"image\": \"a\", \"{key}\": \"x\"}}")),
                format!("line 1, column 16: `{key}` is decided by wd; remove it")
            );
        }
    }

    #[test]
    fn features_of_wd_are_refused_in_any_version() {
        assert_eq!(
            one(
                "{\n  \"image\": \"a\",\n  \"features\": {\n    \"ghcr.io/shokkunrf/devcontainer-features/wd:0.1.0\": {}\n  }\n}"
            ),
            "line 4, column 5: `features` has \"ghcr.io/shokkunrf/devcontainer-features/wd:0.1.0\", which wd adds itself in any version; remove it"
        );
        let all = problems(
            "{\"image\": \"a\", \"features\": {\"ghcr.io/shokkunrf/devcontainer-features/claude-code@sha256:00\": {}, \"ghcr.io/devcontainers/features/node:1\": {}}}",
        );
        assert_eq!(all.len(), 1);
        assert_eq!(
            one(
                "{\"image\": \"a\", \"features\": {\"GHCR.io/Shokkunrf/Devcontainer-Features/WD:1\": {}}}"
            ),
            "line 1, column 29: `features` has \"GHCR.io/Shokkunrf/Devcontainer-Features/WD:1\", which wd adds itself in any version; remove it"
        );
    }

    #[test]
    fn environment_names_of_wd_are_refused() {
        for key in ["containerEnv", "remoteEnv"] {
            for name in [
                "WD_X",
                "WD_",
                "WD_IDENTITY",
                "GIT_CONFIG_KEY_1",
                "CLAUDE_CONFIG_DIR",
                "PATH",
            ] {
                let found = one(&format!(
                    "{{\"image\": \"a\", \"{key}\": {{\"{name}\": \"1\"}}}}"
                ));
                assert!(
                    found.starts_with(&format!(
                        "line 1, column {}: `{key}` has the name \"{name}\"",
                        21 + key.len()
                    )),
                    "{found}"
                );
            }
        }
        passes(
            "{\"image\": \"a\", \"containerEnv\": {\"WDX\": \"1\", \"path\": \"1\", \"GIT_X\": \"1\"}}",
        );
    }

    #[test]
    fn host_references_are_refused_in_keys_and_values_but_not_in_comments() {
        for (text, reference) in [
            ("${localEnv:HOME}", "${localEnv:"),
            ("a${env:X}", "${env:"),
            ("${localWorkspaceFolder}/x", "${localWorkspaceFolder}"),
            (
                "x${localWorkspaceFolderBasename}",
                "${localWorkspaceFolderBasename}",
            ),
            ("${localWorkspaceFolder:x}", "${localWorkspaceFolder:"),
            (
                "${localWorkspaceFolderBasename:x}",
                "${localWorkspaceFolderBasename:",
            ),
        ] {
            assert_eq!(
                one(&format!("{{\"image\": \"a\", \"name\": \"{text}\"}}")),
                format!(
                    "line 1, column 24: the string has {reference}, which depends on the host; remove it"
                )
            );
            assert_eq!(
                one(&format!("{{\"image\": \"a\", \"{text}\": 1}}")),
                format!(
                    "line 1, column 16: the string has {reference}, which depends on the host; remove it"
                )
            );
        }
        passes(
            "{\"image\": \"a\", // ${localEnv:HOME}\n \"name\": \"${containerEnv:X} ${containerWorkspaceFolder} ${localWorkspaceFolderX}\"}",
        );
        assert_eq!(
            one("{\"image\": \"a\", \"x\": [{\"y\": \"${env:A}\"}]}"),
            "line 1, column 28: the string has ${env:, which depends on the host; remove it"
        );
    }

    #[test]
    fn every_problem_is_reported_in_the_order_of_the_table() {
        let all = problems(
            "{\"image\": 1, \"service\": \"x\", \"features\": {\"ghcr.io/shokkunrf/devcontainer-features/wd\": {}}, \"remoteUser\": 2}",
        );
        assert_eq!(all.len(), 4, "{all:?}");
        assert!(all[0].contains("`image` must be a string"));
        assert!(all[1].contains("`service` is decided"));
        assert!(all[2].contains("`features` has"));
        assert!(all[3].contains("`remoteUser` must be a string"));
    }
}
