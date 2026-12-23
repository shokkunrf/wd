//! The generated files: compose.yaml, devcontainer.json and the files copied from the control, with the hash that records them.

use std::path::{Path, PathBuf};

use super::features;
use super::inspect::{Build, Checked, Source};
use super::jsonc::{self, Member, Value};
use super::sha256;
use crate::commands::up::error::UpError;
use crate::control::devcontainer::File;
use crate::error::Error;
use crate::name::Name;
use crate::record;
use crate::unwritable;
use crate::workspace::{Agent, Workspace};

/// What the host resolves, which no file of the control gives.
#[derive(Debug)]
pub(super) struct Resolved {
    /// The name that the workspace has on this host, which may differ from `name` of workspace.yaml.
    pub call_name: Name,
    /// `<host>/<owner>/<repo>` of the control.
    pub control: String,
    /// The key of the identity ledger.
    pub identity: Name,
    pub login: String,
    pub email: String,
    /// The absolute path of the token socket.
    pub socket: PathBuf,
    /// The absolute path of `.devcontainer/` of the workspace directory, as `Root::workdir` gives it.
    pub workdir: PathBuf,
}

/// A file that `up` writes under `.devcontainer/`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Output {
    /// Relative to `.devcontainer/`.
    pub path: String,
    pub content: Vec<u8>,
    /// The permission bits, whatever the umask is.
    pub mode: u32,
}

#[derive(Debug)]
pub(super) struct Generated {
    /// The copied files other than the lock file, then devcontainer.json, then compose.yaml, so that compose.yaml, which carries the hash, is written last.
    pub files: Vec<Output>,
    /// The lock file of the control, which is hashed always but written only when no container of this root is there.
    pub lock: Option<Output>,
    /// The value of `wd.hash`, which the containers carry as a label.
    pub hash: String,
}

/// Computes every generated file. The same input gives the same bytes.
pub(super) fn run(
    workspace: &Workspace,
    resolved: &Resolved,
    checked: &Checked,
    copied: &[File],
    lock: Option<&File>,
) -> Result<Generated, Error> {
    let socket = host_path(&resolved.socket)?;
    let workdir = resolved.workdir.to_string_lossy();
    let json = devcontainer_json(workspace, checked);
    let mut copied: Vec<&File> = copied.iter().collect();
    let mut hashed: Vec<&File> = copied.iter().copied().chain(lock).collect();
    for files in [&mut copied, &mut hashed] {
        files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    }

    let (before, after) = compose(workspace, resolved, checked.source(), socket, &workdir);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(before.as_bytes());
    bytes.extend_from_slice(after.as_bytes());
    bytes.extend_from_slice(json.as_bytes());
    for file in &hashed {
        bytes.extend_from_slice(
            format!("{} {} {}\n", file.mode.git(), file.content.len(), file.path).as_bytes(),
        );
        bytes.extend_from_slice(&file.content);
    }
    let hash = sha256::hex(&bytes);

    let hash_line = format!("      {}: {}\n", record::HASH, quoted(&hash));
    let output = |file: &File| Output {
        path: file.path.clone(),
        content: file.content.clone(),
        mode: file.mode.bits(),
    };
    let mut files: Vec<Output> = copied.into_iter().map(output).collect();
    files.push(Output {
        path: "devcontainer.json".to_owned(),
        content: json.into_bytes(),
        mode: 0o644,
    });
    files.push(Output {
        path: "compose.yaml".to_owned(),
        content: format!("{before}{hash_line}{after}").into_bytes(),
        mode: 0o644,
    });
    let lock = lock.map(output);
    Ok(Generated { files, lock, hash })
}

/// The path of the token socket as it can be a source of a volume in compose.yaml.
fn host_path(path: &Path) -> Result<&str, Error> {
    let fail = |found| {
        Error::Up(UpError::SocketPath {
            path: path.to_string_lossy().into_owned(),
            found,
        })
    };
    let text = path.to_str().ok_or_else(|| fail(None))?;
    match text
        .chars()
        .find(|c| *c == ':' || unwritable::is_unwritable(*c))
    {
        None => Ok(text),
        found => Err(fail(found)),
    }
}

/// `text` in double quotes, with `"` and `\` escaped and `$` doubled so that compose does not interpolate it.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '$' => out.push_str("$$"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The names and values that wd sets in the environment of the container.
fn environment(workspace: &Workspace, resolved: &Resolved) -> Vec<(&'static str, String)> {
    let name = workspace.name().as_str();
    let token_repos: Vec<&str> = workspace
        .repos()
        .iter()
        .map(|repo| repo.url().repo_as_written())
        .collect();
    vec![
        ("WD_WORKSPACE", name.to_owned()),
        ("WD_IDENTITY", resolved.identity.as_str().to_owned()),
        ("WD_TOKEN_REPOS", token_repos.join(" ")),
        match workspace.agent() {
            Agent::Claude => (
                "CLAUDE_CONFIG_DIR",
                format!("/workspaces/{name}/.wd/claude"),
            ),
            agent @ Agent::None => ("WD_AGENT", agent.word().to_owned()),
        },
        ("GIT_AUTHOR_NAME", resolved.login.clone()),
        ("GIT_AUTHOR_EMAIL", resolved.email.clone()),
        ("GIT_COMMITTER_NAME", resolved.login.clone()),
        ("GIT_COMMITTER_EMAIL", resolved.email.clone()),
        ("GIT_CONFIG_COUNT", "2".to_owned()),
        ("GIT_CONFIG_KEY_0", "credential.helper".to_owned()),
        (
            "GIT_CONFIG_VALUE_0",
            "/usr/local/wd/wd internal credential".to_owned(),
        ),
        (
            "GIT_CONFIG_KEY_1",
            "url.https://github.com/.insteadOf".to_owned(),
        ),
        ("GIT_CONFIG_VALUE_1", "git@github.com:".to_owned()),
    ]
}

/// compose.yaml in two parts, between which the line of `wd.hash` goes.
fn compose(
    workspace: &Workspace,
    resolved: &Resolved,
    source: &Source,
    socket: &str,
    workdir: &str,
) -> (String, String) {
    let name = workspace.name().as_str();
    let mut before = String::new();
    let mut line = |indent: usize, text: String| {
        before.push_str(&" ".repeat(indent));
        before.push_str(&text);
        before.push('\n');
    };
    line(
        0,
        format!("name: {}", quoted(&resolved.call_name.project())),
    );
    line(0, "services:".to_owned());
    line(2, "dev:".to_owned());
    match source {
        Source::Image(image) => line(4, format!("image: {}", quoted(image))),
        Source::Build(build) => {
            for (indent, text) in build_lines(build) {
                line(indent, text);
            }
        }
    }
    line(4, "init: true".to_owned());
    line(4, "command: sleep infinity".to_owned());
    line(4, "volumes:".to_owned());
    line(
        6,
        format!("- {}", quoted(&format!("..:/workspaces/{name}"))),
    );
    line(
        6,
        format!(
            "- {}",
            quoted(&format!(
                "../.devcontainer:/workspaces/{name}/.devcontainer:ro"
            ))
        ),
    );
    line(
        6,
        format!("- {}", quoted(&format!("{socket}:/wd/token.sock"))),
    );
    line(4, "environment:".to_owned());
    for (key, value) in environment(workspace, resolved) {
        line(6, format!("{key}: {}", quoted(&value)));
    }
    line(4, "labels:".to_owned());
    let repos: Vec<&str> = workspace
        .repos()
        .iter()
        .map(|r| r.name().as_str())
        .collect();
    for (key, value) in [
        (record::CONTROL, resolved.control.as_str()),
        (record::NAME, name),
        (record::IDENTITY, resolved.identity.as_str()),
        (record::REPOS, &repos.join(",")),
    ] {
        line(6, format!("{key}: {}", quoted(value)));
    }
    if let agent @ Agent::None = workspace.agent() {
        line(6, format!("{}: {}", record::AGENT, quoted(agent.word())));
    }
    let mut after = String::new();
    let mut line = |indent: usize, text: String| {
        after.push_str(&" ".repeat(indent));
        after.push_str(&text);
        after.push('\n');
    };
    line(0, "networks:".to_owned());
    line(2, "default:".to_owned());
    line(4, "labels:".to_owned());
    for (key, value) in [
        (record::CONTROL, resolved.control.as_str()),
        (record::NAME, name),
        (record::WORKDIR, workdir),
    ] {
        line(6, format!("{key}: {}", quoted(value)));
    }
    (before, after)
}

fn build_lines(build: &Build) -> Vec<(usize, String)> {
    let mut lines = vec![
        (4, "build:".to_owned()),
        (6, "context: \".\"".to_owned()),
        (6, format!("dockerfile: {}", quoted(build.dockerfile()))),
    ];
    if !build.args().is_empty() {
        lines.push((6, "args:".to_owned()));
        for (key, value) in build.args() {
            lines.push((8, format!("{}: {}", quoted(key), quoted(value))));
        }
    }
    if let Some(target) = build.target() {
        lines.push((6, format!("target: {}", quoted(target))));
    }
    lines
}

/// devcontainer.json: wd's keys first, then the control's without `image` and `build`, and the features of wd after the control's.
fn devcontainer_json(workspace: &Workspace, checked: &Checked) -> String {
    let name = workspace.name().as_str();
    let mut wd_features = vec![Member::new(
        &features::wd(),
        Value::object(vec![Member::new(
            "version",
            Value::string(&features::wd_version_option()),
        )]),
    )];
    wd_features.extend(
        features::agent(workspace.agent())
            .map(|feature| Member::new(&feature, Value::object(Vec::new()))),
    );
    let mut members = vec![
        Member::new(
            "dockerComposeFile",
            Value::array(vec![Value::string("compose.yaml")]),
        ),
        Member::new("service", Value::string("dev")),
        Member::new(
            "workspaceFolder",
            Value::string(&format!("/workspaces/{name}")),
        ),
    ];
    let mut has_features = false;
    for member in checked.members() {
        match member.key.as_str() {
            "image" | "build" => {}
            "features" => {
                has_features = true;
                let mut all = member
                    .value
                    .as_object()
                    .map(<[Member]>::to_vec)
                    .unwrap_or_default();
                all.extend(wd_features.iter().cloned());
                members.push(Member::new("features", Value::object(all)));
            }
            _ => members.push(member.clone()),
        }
    }
    if !has_features {
        members.push(Member::new("features", Value::object(wd_features)));
    }
    jsonc::write(&Value::object(members))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::devcontainer::Mode;
    use crate::yaml;

    const WORKSPACE_YAML: &str = "name: autopilot
control: sandbox
agent: claude
repos:
  - name: sandbox
    url: git@github.com:shokkunrf/autopilot-sandbox.git
    default_ref: branch:develop
  - name: wd
    url: git@github.com:shokkunrf/wd.git
    default_ref: branch:develop
";

    const CONTROL_JSON: &str = r#"{
  // The tools are installed in the Dockerfile
  "name": "autopilot",
  "build": {
    "dockerfile": "Dockerfile",
    "args": { "UBUNTU_VERSION": "24.04" },
  },
  "remoteUser": "dev",
  "containerEnv": { "TZ": "Asia/Tokyo" },
  "features": {
    "ghcr.io/devcontainers/features/node:1": { "version": "22" },
  },
}
"#;

    const DOCKERFILE: &str = "ARG UBUNTU_VERSION
FROM ubuntu:${UBUNTU_VERSION}
RUN apt-get update \\
    && apt-get install -y --no-install-recommends ca-certificates curl git gh tmux \\
    && userdel --remove ubuntu && useradd --create-home dev
";

    const COMPOSE: &str = r#"name: "wd-autopilot"
services:
  dev:
    build:
      context: "."
      dockerfile: "Dockerfile"
      args:
        "UBUNTU_VERSION": "24.04"
    init: true
    command: sleep infinity
    volumes:
      - "..:/workspaces/autopilot"
      - "../.devcontainer:/workspaces/autopilot/.devcontainer:ro"
      - "/run/user/1000/wd/token.sock:/wd/token.sock"
    environment:
      WD_WORKSPACE: "autopilot"
      WD_IDENTITY: "bot"
      WD_TOKEN_REPOS: "autopilot-sandbox wd"
      CLAUDE_CONFIG_DIR: "/workspaces/autopilot/.wd/claude"
      GIT_AUTHOR_NAME: "example-bot[bot]"
      GIT_AUTHOR_EMAIL: "12345+example-bot[bot]@users.noreply.github.com"
      GIT_COMMITTER_NAME: "example-bot[bot]"
      GIT_COMMITTER_EMAIL: "12345+example-bot[bot]@users.noreply.github.com"
      GIT_CONFIG_COUNT: "2"
      GIT_CONFIG_KEY_0: "credential.helper"
      GIT_CONFIG_VALUE_0: "/usr/local/wd/wd internal credential"
      GIT_CONFIG_KEY_1: "url.https://github.com/.insteadOf"
      GIT_CONFIG_VALUE_1: "git@github.com:"
    labels:
      wd.control: "github.com/shokkunrf/autopilot-sandbox"
      wd.name: "autopilot"
      wd.identity: "bot"
      wd.repos: "sandbox,wd"
      wd.hash: "<hash>"
networks:
  default:
    labels:
      wd.control: "github.com/shokkunrf/autopilot-sandbox"
      wd.name: "autopilot"
      wd.workdir: "/home/me/wd/workspaces/autopilot/.devcontainer"
"#;

    const JSON: &str = r#"{
  "dockerComposeFile": [
    "compose.yaml"
  ],
  "service": "dev",
  "workspaceFolder": "/workspaces/autopilot",
  "name": "autopilot",
  "remoteUser": "dev",
  "containerEnv": {
    "TZ": "Asia/Tokyo"
  },
  "features": {
    "ghcr.io/devcontainers/features/node:1": {
      "version": "22"
    },
    "ghcr.io/shokkunrf/devcontainer-features/wd:2.0.0": {
      "version": "v<version>"
    },
    "ghcr.io/shokkunrf/devcontainer-features/claude-code:1.1.3": {}
  }
}
"#;

    fn workspace() -> Workspace {
        let root = yaml::parse(WORKSPACE_YAML.as_bytes()).unwrap();
        crate::workspace::check(&root).unwrap()
    }

    fn workspace_without_agent() -> Workspace {
        let yaml = WORKSPACE_YAML.replace("agent: claude", "agent: none");
        crate::workspace::read(yaml.as_bytes()).unwrap()
    }

    fn resolved() -> Resolved {
        Resolved {
            call_name: Name::parse("autopilot").unwrap(),
            control: "github.com/shokkunrf/autopilot-sandbox".to_owned(),
            identity: Name::parse("bot").unwrap(),
            login: "example-bot[bot]".to_owned(),
            email: "12345+example-bot[bot]@users.noreply.github.com".to_owned(),
            socket: PathBuf::from("/run/user/1000/wd/token.sock"),
            workdir: PathBuf::from("/home/me/wd/workspaces/autopilot/.devcontainer"),
        }
    }

    fn dockerfile() -> File {
        File {
            path: "Dockerfile".to_owned(),
            mode: Mode::Regular,
            content: DOCKERFILE.as_bytes().to_vec(),
        }
    }

    fn lock(content: &str) -> File {
        File {
            path: "devcontainer-lock.json".to_owned(),
            mode: Mode::Regular,
            content: content.as_bytes().to_vec(),
        }
    }

    fn generate_with(json: &str, copied: &[File]) -> Generated {
        generate_with_lock(json, copied, None)
    }

    fn generate_with_lock(json: &str, copied: &[File], lock: Option<&File>) -> Generated {
        let checked = super::super::inspect::check(json.as_bytes(), workspace().agent()).unwrap();
        run(&workspace(), &resolved(), &checked, copied, lock).unwrap()
    }

    fn text(generated: &Generated, path: &str) -> String {
        let file = generated.files.iter().find(|f| f.path == path).unwrap();
        String::from_utf8(file.content.clone()).unwrap()
    }

    fn hash_of(generated: &Generated) -> String {
        text(generated, "compose.yaml")
            .lines()
            .find_map(|line| line.strip_prefix("      wd.hash: \""))
            .unwrap()
            .trim_end_matches('"')
            .to_owned()
    }

    #[test]
    fn the_example_of_the_spec_is_generated_byte_for_byte() {
        let generated = generate_with(CONTROL_JSON, &[dockerfile()]);
        let version = crate::VERSION;
        assert_eq!(
            text(&generated, "compose.yaml"),
            COMPOSE.replace("<hash>", &hash_of(&generated))
        );
        assert_eq!(
            text(&generated, "devcontainer.json"),
            JSON.replace("<version>", version)
        );
        let paths: Vec<&str> = generated.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["Dockerfile", "devcontainer.json", "compose.yaml"]);
        let modes: Vec<u32> = generated.files.iter().map(|f| f.mode).collect();
        assert_eq!(modes, [0o644, 0o644, 0o644]);
    }

    #[test]
    fn the_hash_covers_compose_without_its_line_the_json_and_the_copied_files_in_path_order() {
        let script = File {
            path: "bin/setup.sh".to_owned(),
            mode: Mode::Executable,
            content: b"#!/bin/sh\n".to_vec(),
        };
        let generated = generate_with(CONTROL_JSON, &[dockerfile(), script]);
        let compose = text(&generated, "compose.yaml");
        let without: String = compose
            .lines()
            .filter(|line| !line.starts_with("      wd.hash: "))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(compose.lines().count(), without.lines().count() + 1);
        let mut expected = without.into_bytes();
        expected.extend(text(&generated, "devcontainer.json").into_bytes());
        expected.extend(format!("100644 {} Dockerfile\n{DOCKERFILE}", DOCKERFILE.len()).bytes());
        expected.extend(b"100755 10 bin/setup.sh\n#!/bin/sh\n");
        assert_eq!(hash_of(&generated), sha256::hex(&expected));
        let modes: Vec<(&str, u32)> = generated
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.mode))
            .collect();
        assert_eq!(
            modes,
            [
                ("Dockerfile", 0o644),
                ("bin/setup.sh", 0o755),
                ("devcontainer.json", 0o644),
                ("compose.yaml", 0o644),
            ]
        );
    }

    #[test]
    fn the_lock_of_the_control_is_in_the_hash_by_path_order_and_is_kept_apart_from_the_files() {
        let script = File {
            path: "bin/setup.sh".to_owned(),
            mode: Mode::Executable,
            content: b"#!/bin/sh\n".to_vec(),
        };
        let lock = lock("{\"features\": {}}\n");
        let generated = generate_with_lock(CONTROL_JSON, &[dockerfile(), script], Some(&lock));
        let compose = text(&generated, "compose.yaml");
        let without: String = compose
            .lines()
            .filter(|line| !line.starts_with("      wd.hash: "))
            .map(|line| format!("{line}\n"))
            .collect();
        let mut expected = without.into_bytes();
        expected.extend(text(&generated, "devcontainer.json").into_bytes());
        expected.extend(format!("100644 {} Dockerfile\n{DOCKERFILE}", DOCKERFILE.len()).bytes());
        expected.extend(b"100755 10 bin/setup.sh\n#!/bin/sh\n");
        expected.extend(b"100644 17 devcontainer-lock.json\n{\"features\": {}}\n");
        assert_eq!(hash_of(&generated), sha256::hex(&expected));
        let paths: Vec<&str> = generated.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "Dockerfile",
                "bin/setup.sh",
                "devcontainer.json",
                "compose.yaml"
            ]
        );
        assert_eq!(
            generated.lock,
            Some(Output {
                path: "devcontainer-lock.json".to_owned(),
                content: lock.content.clone(),
                mode: 0o644,
            })
        );
        assert_eq!(generate_with(CONTROL_JSON, &[]).lock, None);
    }

    #[test]
    fn a_change_of_the_lock_its_mode_or_its_absence_changes_the_hash_and_the_lock_keeps_its_mode() {
        let base = hash_of(&generate_with_lock(
            CONTROL_JSON,
            &[dockerfile()],
            Some(&lock("a")),
        ));
        let hash =
            |lock: Option<&File>| hash_of(&generate_with_lock(CONTROL_JSON, &[dockerfile()], lock));
        assert_eq!(hash(Some(&lock("a"))), base);
        assert_ne!(hash(Some(&lock("b"))), base);
        assert_ne!(hash(None), base);
        let mut executable = lock("a");
        executable.mode = Mode::Executable;
        assert_ne!(hash(Some(&executable)), base);
        let generated = generate_with_lock(CONTROL_JSON, &[], Some(&executable));
        assert_eq!(generated.lock.map(|lock| lock.mode), Some(0o755));
    }

    #[test]
    fn the_same_input_gives_the_same_bytes_whatever_the_order_of_the_copied_files() {
        let other = File {
            path: "a".to_owned(),
            mode: Mode::Regular,
            content: b"x".to_vec(),
        };
        let first = generate_with(CONTROL_JSON, &[dockerfile(), other]);
        let other = File {
            path: "a".to_owned(),
            mode: Mode::Regular,
            content: b"x".to_vec(),
        };
        let second = generate_with(CONTROL_JSON, &[other, dockerfile()]);
        assert_eq!(first.files, second.files);
    }

    #[test]
    fn a_change_of_a_copied_file_its_mode_or_the_json_changes_the_hash() {
        let base = hash_of(&generate_with(CONTROL_JSON, &[dockerfile()]));
        let mut changed = dockerfile();
        changed.content.extend(b"# more\n");
        assert_ne!(hash_of(&generate_with(CONTROL_JSON, &[changed])), base);
        let mut executable = dockerfile();
        executable.mode = Mode::Executable;
        assert_ne!(hash_of(&generate_with(CONTROL_JSON, &[executable])), base);
        let edited = CONTROL_JSON.replace("Asia/Tokyo", "UTC");
        assert_ne!(hash_of(&generate_with(&edited, &[dockerfile()])), base);
        assert_ne!(hash_of(&generate_with(CONTROL_JSON, &[])), base);
    }

    #[test]
    fn an_image_is_written_to_compose_and_features_are_added_when_the_control_has_none() {
        let generated = generate_with("{\"image\": \"ubuntu:24.04\", \"name\": \"x\"}", &[]);
        let compose = text(&generated, "compose.yaml");
        assert!(compose.contains("  dev:\n    image: \"ubuntu:24.04\"\n    init: true\n"));
        assert!(!compose.contains("build:"));
        assert_eq!(
            text(&generated, "devcontainer.json"),
            format!(
                "{{\n  \"dockerComposeFile\": [\n    \"compose.yaml\"\n  ],\n  \"service\": \"dev\",\n  \"workspaceFolder\": \"/workspaces/autopilot\",\n  \"name\": \"x\",\n  \"features\": {{\n    \"ghcr.io/shokkunrf/devcontainer-features/wd:2.0.0\": {{\n      \"version\": \"v{}\"\n    }},\n    \"ghcr.io/shokkunrf/devcontainer-features/claude-code:1.1.3\": {{}}\n  }}\n}}\n",
                crate::VERSION
            )
        );
    }

    #[test]
    fn features_keep_the_position_of_the_control_and_other_values_are_written_as_read() {
        let generated = generate_with(
            "{\"features\": {}, \"image\": \"a\", \"remoteUser\": \"dev\", \"forwardPorts\": [3000, 1E3, 0.50], \"customizations\": {\"b\": 1, \"a\": null, \"c\": true}}",
            &[],
        );
        let json = text(&generated, "devcontainer.json");
        let keys: Vec<&str> = json
            .lines()
            .filter(|l| l.starts_with("  \""))
            .map(|l| l.split('"').nth(1).unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "dockerComposeFile",
                "service",
                "workspaceFolder",
                "features",
                "remoteUser",
                "forwardPorts",
                "customizations"
            ]
        );
        assert!(json.contains("    3000,\n    1E3,\n    0.50\n"));
        assert!(json.contains("    \"b\": 1,\n    \"a\": null,\n    \"c\": true\n"));
    }

    #[test]
    fn values_of_the_control_are_quoted_and_dollars_are_doubled_in_compose() {
        let generated = generate_with(
            "{\"build\": {\"dockerfile\": \"D\\\"x\", \"target\": \"t$1\", \"args\": {\"A\": \"${B}\\\\ \\\"q\\\"\", \"C\": \"\"}}}",
            &[],
        );
        let compose = text(&generated, "compose.yaml");
        assert!(compose.contains(
            "      dockerfile: \"D\\\"x\"\n      args:\n        \"A\": \"$${B}\\\\ \\\"q\\\"\"\n        \"C\": \"\"\n      target: \"t$$1\"\n"
        ));
    }

    #[test]
    fn a_token_socket_that_compose_cannot_hold_stops() {
        let checked = super::super::inspect::check(b"{\"image\": \"a\"}", Agent::Claude).unwrap();
        for (path, shown) in [
            ("/run/a:b/token.sock", "has a colon"),
            ("/run/a\nb/token.sock", "has the character U+000A"),
            ("/run/a\u{85}b", "has the character U+0085"),
            ("/run/a\u{2028}b", "has the character U+2028"),
            ("/run/a\u{fffe}b", "has the character U+FFFE"),
            ("/run/a\u{ffff}b", "has the character U+FFFF"),
        ] {
            let mut resolved = resolved();
            resolved.socket = PathBuf::from(path);
            let err = run(&workspace(), &resolved, &checked, &[], None).unwrap_err();
            assert!(
                matches!(err, Error::Up(UpError::SocketPath { .. })),
                "{path:?}"
            );
            assert!(err.to_string().contains(shown), "{path:?}: {err}");
        }
    }

    #[test]
    fn the_environment_has_exactly_the_names_that_the_control_may_not_set() {
        for workspace in [workspace(), workspace_without_agent()] {
            let mut written: Vec<&str> = environment(&workspace, &resolved())
                .iter()
                .map(|(name, _)| *name)
                .collect();
            let mut reserved = super::super::inspect::compose_env(workspace.agent());
            written.sort_unstable();
            reserved.sort_unstable();
            assert_eq!(written, reserved);
        }
    }

    #[test]
    fn without_an_agent_only_the_label_and_the_variable_that_say_so_replace_what_wd_adds_for_claude()
     {
        let json = CONTROL_JSON
            .replace(
                "\"TZ\"",
                "\"CLAUDE_CONFIG_DIR\": \"/workspaces/autopilot/.wd/auth/claude\", \"TZ\"",
            )
            .replace(
                "\"features\": {",
                "\"features\": { \"ghcr.io/shokkunrf/devcontainer-features/claude-code:1\": {},",
            );
        let checked = super::super::inspect::check(json.as_bytes(), Agent::None).unwrap();
        let generated = run(
            &workspace_without_agent(),
            &resolved(),
            &checked,
            &[dockerfile()],
            None,
        )
        .unwrap();
        assert_eq!(
            text(&generated, "compose.yaml"),
            COMPOSE
                .replace(
                    "CLAUDE_CONFIG_DIR: \"/workspaces/autopilot/.wd/claude\"",
                    "WD_AGENT: \"none\""
                )
                .replace(
                    "      wd.hash: ",
                    "      wd.agent: \"none\"\n      wd.hash: "
                )
                .replace("<hash>", &hash_of(&generated))
        );
        let json = text(&generated, "devcontainer.json");
        assert!(
            json.contains("\"CLAUDE_CONFIG_DIR\": \"/workspaces/autopilot/.wd/auth/claude\""),
            "{json}"
        );
        assert!(
            json.contains("devcontainer-features/claude-code:1\": {}"),
            "{json}"
        );
        assert_eq!(json.matches("claude-code").count(), 1, "{json}");
        assert!(json.contains("devcontainer-features/wd:"), "{json}");
    }

    #[test]
    fn a_name_on_this_host_differs_from_the_name_of_workspace_yaml_only_in_the_project_and_the_directory()
     {
        let mut resolved = resolved();
        resolved.call_name = Name::parse("other").unwrap();
        let checked = super::super::inspect::check(b"{\"image\": \"a\"}", Agent::Claude).unwrap();
        let generated = run(&workspace(), &resolved, &checked, &[], None).unwrap();
        let compose = text(&generated, "compose.yaml");
        assert!(compose.starts_with("name: \"wd-other\"\n"));
        assert!(compose.contains("      wd.name: \"autopilot\"\n"));
        assert!(compose.contains("\"..:/workspaces/autopilot\""));
    }
}
