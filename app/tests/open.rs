// These tests run the built binary and fake docker and devcontainer executables as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The fake `devcontainer`. It logs each `exec` and answers it from the files `answers/<key>.stdout`, `.stderr` and `.status`, where the key is the command that runs in the container. The n-th call of a key reads `<file>.<n>` first and falls back to `<file>`. It does not end while `hold.<key>` is there.
const DEVCONTAINER: &str = r#"#!/bin/sh
dir=@DIR@
if test "$1" != exec; then
  echo "unexpected: $*" >>"$dir/unexpected.log"
  exit 9
fi
PATH=/usr/bin:/bin
{
  echo "call: $(pwd)"
  echo "project: ${COMPOSE_PROJECT_NAME-unset}"
  for arg in "$@"; do echo "arg: $arg"; done
  env | grep -E '^GIT_' | sort | sed 's/^/env: /'
} >>"$dir/exec.log"
shift 5
shift
case "$1" in
  tmux) key="tmux-$2" ;;
  claude) key="claude-$2-$3" ;;
  /usr/local/wd/wd) key="wd-$3" ;;
  *) key=other ;;
esac
mkdir -p "$dir/answers"
n=$(cat "$dir/answers/count.$key" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" >"$dir/answers/count.$key"
answer() {
  if test -f "$dir/answers/$key.$1.$n"; then cat "$dir/answers/$key.$1.$n"
  elif test -f "$dir/answers/$key.$1"; then cat "$dir/answers/$key.$1"
  fi
}
answer stderr >&2
while test -e "$dir/hold.$key"; do sleep 0.01; done
answer stdout
status=$(answer status)
exit "${status:-0}"
"#;

/// The fake `docker`. It logs every call, prints `docker-ps` for `ps`, and answers the other calls like `devcontainer` answers, with the key `docker-<verb>`.
const DOCKER: &str = r#"#!/bin/sh
dir=@DIR@
PATH=/usr/bin:/bin
echo "$*" >>"$dir/docker.log"
env | grep -E '^GIT_' | sort >>"$dir/docker-env.log"
if test "$1" = ps; then
  if test -f "$dir/docker-fails"; then cat "$dir/docker-fails" >&2; exit 3; fi
  cat "$dir/docker-ps" 2>/dev/null
  exit 0
fi
exit 0
"#;

/// A host in a fresh directory with its own HOME, PATH and root.
struct Host {
    dir: PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        // A leftover in the temporary directory is harmless, so a failure is not reported.
        #[allow(clippy::let_underscore_must_use)]
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[allow(clippy::unwrap_used)]
impl Host {
    fn new(test: &str) -> Host {
        let dir = std::env::temp_dir().join(format!("wd-open-{}-{test}", std::process::id()));
        let host = Host { dir };
        for sub in ["home", "fakebin", "root/workspaces"] {
            fs::create_dir_all(host.dir.join(sub)).unwrap();
        }
        let dir = host.dir.display().to_string();
        host.install("devcontainer", &DEVCONTAINER.replace("@DIR@", &dir));
        host.install("docker", &DOCKER.replace("@DIR@", &dir));
        host
    }

    fn fakebin(&self) -> PathBuf {
        self.dir.join("fakebin")
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    fn install(&self, name: &str, script: &str) {
        write_executable(&self.fakebin().join(name), script);
    }

    /// `$WD_ROOT/workspaces/<name>/.devcontainer`, which is the working directory that compose labels a container with.
    fn workdir(&self, name: &str) -> PathBuf {
        self.root()
            .join("workspaces")
            .join(name)
            .join(".devcontainer")
    }

    /// Brings the workspace `name` up as far as the record goes: its generated files with the five labels.
    fn workspace(&self, name: &str) {
        let workdir = self.workdir(name);
        fs::create_dir_all(&workdir).unwrap();
        fs::write(
            workdir.join("compose.yaml"),
            format!(
                "name: \"wd-{name}\"\nservices:\n  dev:\n    init: true\n    labels:\n      wd.control: \"github.com/me/control\"\n      wd.name: \"{name}\"\n      wd.identity: \"me\"\n      wd.repos: \"control\"\n      wd.hash: \"{HASH}\"\nnetworks:\n  default:\n    labels:\n      wd.control: \"github.com/me/control\"\n      wd.name: \"{name}\"\n      wd.workdir: \"{}\"\n",
                workdir.display()
            ),
        )
        .unwrap();
        fs::write(workdir.join("devcontainer.json"), "{}\n").unwrap();
    }

    /// What `docker ps` prints next, one row per container.
    fn containers(&self, rows: &[String]) {
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(self.dir.join("docker-ps"), text).unwrap();
    }

    /// A running container of this root's workspace `name` with the record that `workspace` wrote.
    fn running(&self, name: &str) {
        self.containers(&[self.row("0a1b", "running", name, HASH)]);
    }

    fn row(&self, id: &str, state: &str, name: &str, hash: &str) -> String {
        ps_full(
            id,
            state,
            &self.workdir(name).to_string_lossy(),
            ["github.com/me/control", name, "me", "control", hash],
        )
    }

    /// What a command that runs in the container writes and which status it ends with; `key` is `claude-auth-status`, `wd-open`, `tmux-has-session` and the like. A list of statuses answers the calls in turn.
    fn answers(&self, key: &str, stderr: &str, stdout: &str, status: i32) {
        let dir = self.dir.join("answers");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{key}.stderr")), stderr).unwrap();
        fs::write(dir.join(format!("{key}.stdout")), stdout).unwrap();
        fs::write(dir.join(format!("{key}.status")), status.to_string()).unwrap();
    }

    /// The `devcontainer exec` calls, one string per call: the working directory, the project, the arguments and the GIT_ variables.
    fn exec_calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("exec.log"))
            .unwrap_or_default()
            .split("call: ")
            .skip(1)
            .map(str::to_owned)
            .collect()
    }

    /// The arguments of each `devcontainer exec` after `--`, one string per call, separated by spaces.
    fn commands(&self) -> Vec<String> {
        self.exec_calls()
            .iter()
            .map(|call| {
                let args: Vec<&str> = call
                    .lines()
                    .filter_map(|line| line.strip_prefix("arg: "))
                    .collect();
                let split = args.iter().position(|arg| *arg == "--").unwrap();
                args[split + 1..].join(" ")
            })
            .collect()
    }

    fn docker_calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("docker.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Whether the fake devcontainer was called with anything but `exec`.
    fn unexpected(&self) -> String {
        fs::read_to_string(self.dir.join("unexpected.log")).unwrap_or_default()
    }

    fn command(&self, args: &[&str]) -> Command {
        self.command_of("open", args)
    }

    /// The command `name` of wd with only HOME, PATH and WD_ROOT set; add or remove variables on the result.
    fn command_of(&self, name: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_wd"));
        command
            .arg(name)
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", self.fakebin())
            .env("WD_ROOT", self.root())
            .env("WD_TEST_POLL_MS", "5");
        command
    }

    fn open(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn new_instance(&self, args: &[&str]) -> Output {
        self.command_of("new", args).output().unwrap()
    }

    /// The line that `wd open` writes when it stops, which is the first one of its standard error.
    fn stops(&self, args: &[&str]) -> String {
        let out = self.open(args);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        stderr(&out)
    }

    /// The workspace `demo` with a running container, a login, no session yet, and a session whose screen shows a URL once it starts.
    fn ready(&self) {
        self.workspace("demo");
        self.running("demo");
        self.answers("tmux-has-session", "", "", 1);
        self.screens(&[CONNECTED]);
    }

    /// The screens that the successive `tmux capture-pane` calls print; the last one is printed for every call after them.
    fn screens(&self, screens: &[&str]) {
        let dir = self.dir.join("answers");
        fs::create_dir_all(&dir).unwrap();
        for (index, screen) in screens.iter().enumerate() {
            fs::write(
                dir.join(format!("tmux-capture-pane.stdout.{}", index + 1)),
                screen,
            )
            .unwrap();
        }
        fs::write(
            dir.join("tmux-capture-pane.stdout"),
            screens.last().unwrap(),
        )
        .unwrap();
    }

    /// The status that the `n`-th call of `key` ends with, with what it writes to its standard error.
    fn answer_nth(&self, key: &str, n: usize, stderr: &str, status: i32) {
        let dir = self.dir.join("answers");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{key}.stderr.{n}")), stderr).unwrap();
        fs::write(dir.join(format!("{key}.status.{n}")), status.to_string()).unwrap();
    }

    /// The commands of the calls that start with `word`, such as `tmux send-keys`.
    fn commands_of(&self, word: &str) -> Vec<String> {
        self.commands()
            .into_iter()
            .filter(|command| command.starts_with(word))
            .collect()
    }

    /// What wd writes to its standard error for a session of the instance `work`, as the command that attaches to it.
    fn attach_line(&self) -> String {
        let workspace = self.root().join("workspaces/demo");
        format!(
            "devcontainer exec --workspace-folder {} --config {} -- tmux attach -t '=wd-work'",
            workspace.display(),
            workspace.join(".devcontainer/devcontainer.json").display()
        )
    }
}

const CONNECTED: &str =
    "Remote Control\nremote-control is active\nhttps://claude.ai/code/session_01Ab-c\n";
const INSTANCE_DIR: &str = "/workspaces/demo/instances/work";
const REAL_CHOICES: &str = " ❯ No, exit\n   Yes, I trust this folder\n";
const CURSOR_ON_TRUST: &str = "   No, exit\n ❯ Yes, I trust this folder\n";

/// The trust dialog of Claude Code 2.1.357 for `path`, with `choices` in place of the two choice lines of the capture, whose cursor is on the exit.
fn trust_screen(path: &str, choices: &str) -> String {
    let fixture = include_str!("fixtures/trust-screen-2.1.357.txt");
    assert!(fixture.contains(REAL_CHOICES));
    fixture
        .replace("<PATH>", path)
        .replace(REAL_CHOICES, choices)
}

fn trust_on_exit() -> String {
    trust_screen(INSTANCE_DIR, REAL_CHOICES)
}

fn trust_on_trust() -> String {
    trust_screen(INSTANCE_DIR, CURSOR_ON_TRUST)
}

fn boxed(screen: &str) -> String {
    screen.lines().map(|line| format!("│ {line} │\n")).collect()
}

/// What docker prints for a label through urlquery.
fn urlquery(text: &str) -> String {
    let mut quoted = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                quoted.push(char::from(byte));
            }
            b' ' => quoted.push('+'),
            byte => quoted.push_str(&format!("%{byte:02X}")),
        }
    }
    quoted
}

/// The line of `docker ps` for a container, with the labels `wd.control`, `wd.name`, `wd.identity`, `wd.repos` and `wd.hash`, and without `wd.agent`.
fn ps_full(id: &str, state: &str, working_dir: &str, labels: [&str; 5]) -> String {
    let labels: Vec<String> = labels.iter().map(|label| urlquery(label)).collect();
    format!(
        "{id} {state} {} {} ",
        urlquery(working_dir),
        labels.join(" ")
    )
}

/// Writes an executable file through a child process, since a file that this process holds open for writing can be inherited by a child that another thread forks, and running it then fails with "Text file busy".
#[allow(clippy::unwrap_used)]
fn write_executable(path: &Path, content: &str) {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let mut child = Command::new("sh")
        .args(["-c", "cat >\"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(&temp)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(content.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    fs::rename(&temp, path).unwrap();
}

#[allow(clippy::unwrap_used)]
fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

/// The first line of `text`, which is the sentence of an error.
fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

#[test]
fn open_runs_only_on_the_host() {
    let host = Host::new("host-only");
    let out = host
        .command(&["demo", "work"])
        .env("WD_WORKSPACE", "demo")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).starts_with("wd: error: `wd open` runs only on the host"));
    assert!(host.docker_calls().is_empty() && host.exec_calls().is_empty());
}

#[test]
fn a_url_as_the_first_argument_stops_and_says_to_point_by_name() {
    let host = Host::new("url-first");
    for url in [
        "https://github.com/me/control",
        "git@github.com:me/control.git",
    ] {
        let text = host.stops(&[url, "work"]);
        assert!(
            first_line(&text).contains("points to a workspace by its name"),
            "{text}"
        );
        assert!(text.contains(url), "{text}");
    }
    let text = host.stops(&["https://github.com/me/control", "work"]);
    assert!(text.contains("points to a workspace by its name"), "{text}");
    assert!(host.docker_calls().is_empty() && host.exec_calls().is_empty());
}

#[test]
fn a_first_argument_that_is_not_canonical_is_named() {
    let host = Host::new("not-canonical");
    let text = host.stops(&["Demo", "work"]);
    assert!(
        first_line(&text)
            .starts_with("wd: error: \"Demo\" is neither the URL of a control nor the name"),
        "{text}"
    );
    assert!(host.docker_calls().is_empty());
}

#[test]
fn the_options_of_up_are_not_accepted() {
    let host = Host::new("options");
    for args in [
        ["demo", "work", "--name", "x"],
        ["demo", "work", "--identity", "me"],
    ] {
        let text = host.stops(&args);
        assert!(first_line(&text).contains("invalid option"), "{text}");
        assert!(first_line(&text).contains(args[2]), "{text}");
    }
    assert!(host.docker_calls().is_empty());
}

#[test]
fn a_missing_workspace_name_or_instance_stops() {
    let host = Host::new("missing");
    let text = host.stops(&[]);
    assert!(
        first_line(&text).starts_with("wd: error: wd open needs the name of a workspace"),
        "{text}"
    );
    let text = host.stops(&["demo"]);
    assert!(
        first_line(&text).contains("needs the name of an instance: wd open <name> <instance>"),
        "{text}"
    );
    assert!(host.docker_calls().is_empty());
}

#[test]
fn several_names_or_a_name_that_is_not_canonical_are_named() {
    let host = Host::new("names");
    let text = host.stops(&["demo", "one", "two"]);
    assert!(
        first_line(&text).contains("takes one instance name, but it was given \"one\", \"two\""),
        "{text}"
    );
    let text = host.stops(&["demo", "Work"]);
    assert!(
        first_line(&text).starts_with(
            "wd: error: the instance name is invalid: \"Work\" is not a canonical name"
        ),
        "{text}"
    );
    assert!(host.docker_calls().is_empty());
}

#[test]
fn a_workspace_that_is_not_brought_up_stops_before_anything_is_asked_of_docker() {
    let host = Host::new("not-brought-up");
    let text = host.stops(&["demo", "work"]);
    assert_eq!(
        text,
        "wd: error: the workspace \"demo\" is not brought up on this host; run wd up <URL> --identity <key> first\n"
    );
    assert!(host.docker_calls().is_empty() && host.exec_calls().is_empty());
}

#[test]
fn a_workspace_without_a_record_stops_with_the_way_to_recreate_it() {
    let host = Host::new("no-record");
    fs::create_dir_all(host.root().join("workspaces/demo")).unwrap();
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text).starts_with("wd: error: the workspace directory \"demo\" has no usable record: .devcontainer is missing; run wd down demo, remove the directory by hand, and run wd up <URL> --identity <key> again"),
        "{text}"
    );
    host.workspace("demo");
    fs::write(host.workdir("demo").join("compose.yaml"), "name: x\n").unwrap();
    let text = host.stops(&["demo", "work"]);
    assert!(text.contains("has no usable record"), "{text}");
    assert!(host.docker_calls().is_empty() && host.exec_calls().is_empty());
}

#[test]
fn without_a_running_container_of_this_root_open_stops_and_starts_nothing() {
    let host = Host::new("no-container");
    host.workspace("demo");
    let other = ps_full(
        "ffff",
        "running",
        "/elsewhere/workspaces/demo/.devcontainer",
        ["github.com/me/control", "demo", "me", "control", HASH],
    );
    for rows in [
        vec![],
        vec![host.row("0a1b", "exited", "demo", HASH)],
        vec![host.row("0a1b", "created", "demo", HASH)],
        vec![other],
    ] {
        host.containers(&rows);
        let text = host.stops(&["demo", "work"]);
        assert_eq!(
            text,
            "wd: error: the workspace \"demo\" has no running container of this root; run wd up demo first\n"
        );
    }
    assert!(host.exec_calls().is_empty());
    assert!(host.unexpected().is_empty());
    for call in host.docker_calls() {
        assert!(
            call.starts_with("ps -a --no-trunc --filter label=com.docker.compose.project=wd-demo "),
            "{call}"
        );
    }
}

#[test]
fn a_container_of_another_place_does_not_hide_the_running_one_of_this_root() {
    let host = Host::new("other-place");
    host.ready();
    let mut rows = vec![ps_full(
        "ffff",
        "running",
        "/elsewhere/.devcontainer",
        [""; 5],
    )];
    rows.push(host.row("0a1b", "running", "demo", HASH));
    host.containers(&rows);
    host.answers("claude-auth-status", "", "", 1);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text).contains("Claude is not logged in"),
        "{text}"
    );
}

#[test]
fn a_broken_label_of_a_record_on_a_container_of_this_root_does_not_stop_open() {
    let host = Host::new("broken-label");
    host.workspace("demo");
    host.containers(&[ps_full(
        "0a1b",
        "running",
        &host.workdir("demo").to_string_lossy(),
        ["github.com/me/control", "demo", "me", "control", "xyz"],
    )]);
    host.answers("claude-auth-status", "", "", 1);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text).contains("Claude is not logged in"),
        "{text}"
    );
    assert!(!text.contains("is broken"), "{text}");
}

#[test]
fn docker_that_fails_stops_without_running_anything_in_a_container() {
    let host = Host::new("docker-fails");
    host.workspace("demo");
    fs::write(host.dir.join("docker-fails"), "daemon is down\n").unwrap();
    let text = host.stops(&["demo", "work"]);
    assert!(first_line(&text).contains("docker ps failed"), "{text}");
    assert!(host.exec_calls().is_empty());
}

#[test]
fn a_claude_that_is_not_logged_in_stops_with_the_command_that_logs_in() {
    let host = Host::new("not-logged-in");
    host.ready();
    host.answers("claude-auth-status", "", "", 1);
    let text = host.stops(&["demo", "work"]);
    let workspace = host.root().join("workspaces/demo");
    let config = workspace.join(".devcontainer/devcontainer.json");
    assert_eq!(
        text,
        format!(
            "wd: error: Claude is not logged in in the container of the workspace \"demo\": claude auth status ended with exit status: 1; log in by hand with: devcontainer exec --workspace-folder {} --config {} -- claude auth login\n",
            workspace.display(),
            config.display()
        )
    );
    assert_eq!(host.commands(), ["claude auth status"]);
    assert!(host.unexpected().is_empty());
}

#[test]
fn a_claude_that_is_not_logged_in_shows_the_end_of_what_the_command_wrote() {
    let host = Host::new("not-logged-in-output");
    host.ready();
    host.answers(
        "claude-auth-status",
        "no credentials\n\x1b[31mexpired\x1b[0m\n",
        "{\"loggedIn\": false}\n",
        1,
    );
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text).starts_with("wd: error: Claude is not logged in in the container"),
        "{text}"
    );
    assert!(
        text.contains(
            "wd: error: its standard error:\nwd: error: > no credentials\nwd: error: > expired\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("wd: error: its standard output:\nwd: error: > {\"loggedIn\": false}\n"),
        "{text}"
    );
}

#[test]
fn a_claude_that_could_not_run_is_told_from_one_that_is_not_logged_in() {
    for (test, stderr, stdout, status) in [
        ("missing", "sh: claude: not found\n", "", 127),
        (
            "no-container",
            "",
            "{\"outcome\":\"error\",\"message\":\"Dev container not found.\"}\n",
            1,
        ),
    ] {
        let host = Host::new(&format!("claude-cannot-run-{test}"));
        host.ready();
        host.answers("claude-auth-status", stderr, stdout, status);
        let text = host.stops(&["demo", "work"]);
        assert!(
            first_line(&text).starts_with(
                "wd: error: claude auth status could not run in the container of the workspace \"demo\""
            ),
            "{text}"
        );
        assert!(
            first_line(&text).contains("it is unknown whether Claude is logged in"),
            "{text}"
        );
        assert!(!text.contains("log in by hand"), "{text}");
        assert!(text.contains("wd: error: > "), "{text}");
        assert_eq!(host.commands(), ["claude auth status"]);
    }
}

#[test]
fn every_call_into_the_container_names_the_workspace_by_its_paths_and_pins_the_project() {
    let host = Host::new("exec-shape");
    host.ready();
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let workspace = host.root().join("workspaces/demo");
    let calls = host.exec_calls();
    assert_eq!(calls.len(), 5);
    for call in &calls {
        let lines: Vec<&str> = call.lines().collect();
        assert_eq!(
            lines[0],
            workspace.join(".devcontainer").display().to_string()
        );
        assert_eq!(lines[1], "project: wd-demo");
        assert_eq!(
            &lines[2..8],
            [
                "arg: exec".to_owned(),
                "arg: --workspace-folder".to_owned(),
                format!("arg: {}", workspace.display()),
                "arg: --config".to_owned(),
                format!(
                    "arg: {}",
                    workspace.join(".devcontainer/devcontainer.json").display()
                ),
                "arg: --".to_owned(),
            ]
        );
        assert!(
            lines[8..].iter().all(|line| !line.starts_with("env: ")),
            "{call}"
        );
    }
    assert_eq!(
        host.commands(),
        [
            "claude auth status",
            "/usr/local/wd/wd internal open work",
            "tmux has-session -t =wd-work",
            "tmux new-session -d -x 250 -y 50 -s wd-work -c /workspaces/demo/instances/work claude --continue --remote-control --name demo/work",
            "tmux capture-pane -p -J -t =wd-work:",
        ]
    );
}

#[test]
fn a_stop_of_internal_open_shows_what_it_wrote_as_a_quote_block() {
    let host = Host::new("internal-open-stops");
    host.ready();
    host.answers(
        "wd-open",
        "wd: error: the repo \"sandbox\" does not reach origin\nand \x1b[31mmore\x1b[0m\n",
        "out line\n",
        1,
    );
    let text = host.stops(&["demo", "work"]);
    let expected = [
        "wd internal open failed with exit status: 1 in the container of the workspace \"demo\" for the instance \"work\"; its output below shows the cause",
        "its standard error:",
        "> wd: error: the repo \"sandbox\" does not reach origin",
        "> and more",
        "its standard output:",
        "> out line",
    ];
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), expected.len(), "{text}");
    for (line, expected) in lines.iter().zip(expected) {
        assert_eq!(*line, format!("wd: error: {expected}"));
    }
}

#[test]
fn a_wait_of_wd_in_the_container_is_told_while_it_waits_and_not_again_with_the_rest() {
    let host = Host::new("internal-open-waits");
    host.ready();
    let waiting =
        "wd: another operation of wd is running in this workspace; waiting for it to end\n";
    host.answers("wd-open", &format!("{waiting}wd: error: stopped\n"), "", 1);
    let hold = host.dir.join("hold.wd-open");
    fs::write(&hold, "").unwrap();
    let mut child = host
        .command(&["demo", "work"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = BufReader::new(child.stderr.take().unwrap());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut first = String::new();
        pipe.read_line(&mut first).unwrap();
        sender.send((first, pipe))
    });
    let read = receiver.recv_timeout(std::time::Duration::from_secs(60));
    let running = child.try_wait().unwrap().is_none();
    fs::remove_file(&hold).unwrap();
    let (first, mut pipe) = read.expect("it wrote no line while it waited");
    assert_eq!(first, waiting);
    assert!(running);
    let mut rest = String::new();
    pipe.read_to_string(&mut rest).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
    assert!(rest.contains("> wd: error: stopped"), "{rest}");
    assert!(!rest.contains("another operation"), "{rest}");
}

#[test]
fn only_the_last_twenty_lines_of_what_internal_open_wrote_are_shown() {
    let host = Host::new("internal-open-tail");
    host.ready();
    let many: String = (1..=25).map(|n| format!("line {n}\n")).collect();
    host.answers("wd-open", &many, "", 1);
    let text = host.stops(&["demo", "work"]);
    assert!(!text.contains("> line 5\n"), "{text}");
    assert!(
        text.contains("> line 6\n") && text.contains("> line 25\n"),
        "{text}"
    );
    assert!(
        text.contains("(the lines before these are omitted)"),
        "{text}"
    );
}

#[test]
fn a_started_session_prints_only_its_url_and_the_attach_line_goes_to_standard_error() {
    let host = Host::new("session-url");
    host.ready();
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        String::from_utf8(out.stdout.clone()).unwrap(),
        "https://claude.ai/code/session_01Ab-c\n"
    );
    assert_eq!(
        stderr(&out),
        format!(
            "wd: to attach from a terminal, run: {}\n",
            host.attach_line()
        )
    );
    assert!(host.commands_of("tmux send-keys").is_empty());
}

#[test]
fn the_name_of_the_instance_directory_and_the_label_come_from_the_record_not_from_the_call() {
    let host = Host::new("session-record-name");
    host.ready();
    host.workspace("alias");
    let compose = host.workdir("alias").join("compose.yaml");
    let text = fs::read_to_string(&compose).unwrap();
    fs::write(
        &compose,
        text.replace("wd.name: \"alias\"", "wd.name: \"demo\""),
    )
    .unwrap();
    host.containers(&[host.row("0a1b", "running", "alias", HASH)]);
    let out = host.open(&["alias", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        host.commands()
            .contains(&"tmux new-session -d -x 250 -y 50 -s wd-work -c /workspaces/demo/instances/work claude --continue --remote-control --name demo/work".to_owned())
    );
    assert!(
        stderr(&out).contains(
            "workspaces/alias/.devcontainer/devcontainer.json -- tmux attach -t '=wd-work'"
        )
    );
}

#[test]
fn a_session_that_already_runs_is_not_started_again() {
    let host = Host::new("session-running");
    host.ready();
    host.answers("tmux-has-session", "", "", 0);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    assert_eq!(
        stderr(&out),
        format!(
            "wd: the session wd-work is already running\nwd: to attach from a terminal, run: {}\n",
            host.attach_line()
        )
    );
    assert_eq!(host.commands_of("tmux").len(), 1);
}

#[test]
fn a_session_that_another_open_starts_first_is_attached_to_and_is_not_a_failure() {
    let host = Host::new("session-race");
    host.ready();
    host.answers("tmux-new-session", "duplicate session: wd-work\n", "", 1);
    host.answer_nth("tmux-has-session", 2, "", 0);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    let text = stderr(&out);
    assert!(
        text.ends_with(&format!(
            "wd: the session wd-work is already running\nwd: to attach from a terminal, run: {}\n",
            host.attach_line()
        )),
        "{text}"
    );
    assert!(host.commands_of("tmux capture-pane").is_empty());
}

#[test]
fn a_failing_new_session_stops_and_shows_its_standard_error() {
    let host = Host::new("session-new-fails");
    host.ready();
    host.answers("tmux-new-session", "no server\nduplicate session\n", "", 1);
    let text = host.stops(&["demo", "work"]);
    assert_eq!(
        text,
        "wd: error: tmux new-session for the session \"wd-work\" failed with exit status: 1 in the container\nwd: error: its standard error:\nwd: error: > no server\nwd: error: > duplicate session\nwd: error: check that tmux is in the image of the container and works there, then run wd open demo work again\n"
    );
    assert!(host.commands_of("tmux capture-pane").is_empty());
}

#[test]
fn the_trust_dialog_is_approved_when_the_cursor_is_on_the_choice_that_trusts() {
    let host = Host::new("session-trust");
    host.ready();
    let on_trust = trust_on_trust();
    host.screens(&[&on_trust, &on_trust, CONNECTED]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        host.commands_of("tmux send-keys"),
        ["tmux send-keys -t =wd-work: Enter"]
    );
    assert!(out.stdout.starts_with(b"https://claude.ai/code/"));
}

#[test]
fn the_trust_dialog_moves_the_cursor_down_until_it_is_on_the_choice_that_trusts() {
    let host = Host::new("session-trust-down");
    host.ready();
    let (on_exit, on_trust) = (trust_on_exit(), trust_on_trust());
    host.screens(&[&on_exit, &on_trust, CONNECTED]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        host.commands_of("tmux send-keys"),
        [
            "tmux send-keys -t =wd-work: Down",
            "tmux send-keys -t =wd-work: Enter"
        ]
    );
}

#[test]
fn a_trust_dialog_that_the_cursor_does_not_reach_stops_with_the_attach_line() {
    let host = Host::new("session-trust-stuck");
    host.ready();
    host.screens(&[&trust_on_exit()]);
    let text = host.stops(&["demo", "work"]);
    assert_eq!(
        text,
        format!(
            "wd: error: Claude Code asks whether to trust the folder in the session \"wd-work\" and wd could not approve it; approve it by hand in the session: {}\n",
            host.attach_line()
        )
    );
    assert_eq!(host.commands_of("tmux send-keys").len(), 3);
    assert!(
        host.commands_of("tmux send-keys")
            .iter()
            .all(|command| command.ends_with(" Down"))
    );
}

#[test]
fn a_dialog_for_another_folder_or_without_the_path_gets_no_key_and_stops() {
    let other = trust_screen("/workspaces/demo/instances/other", CURSOR_ON_TRUST);
    let without = trust_on_trust().replace(INSTANCE_DIR, "");
    for (index, screen) in [other, without].iter().enumerate() {
        let host = Host::new(&format!("session-trust-folder-{index}"));
        host.ready();
        host.screens(&[screen]);
        let text = host.stops(&["demo", "work"]);
        assert_eq!(
            text,
            format!(
                "wd: error: Claude Code asks whether to trust the folder in the session \"wd-work\" and wd could not approve it; approve it by hand in the session: {}\n",
                host.attach_line()
            )
        );
        assert!(host.commands_of("tmux send-keys").is_empty());
    }
}

#[test]
fn the_numbered_and_the_boxed_dialog_are_answered_like_the_real_one() {
    let numbered_on_exit = trust_screen(
        INSTANCE_DIR,
        "   1. Yes, I trust this folder\n ❯ 2. No, exit\n",
    );
    let numbered_on_trust = trust_screen(
        INSTANCE_DIR,
        " ❯ 1. Yes, I trust this folder\n   2. No, exit\n",
    );
    let boxed_on_exit = boxed(&trust_on_exit());
    let boxed_on_trust = boxed(&trust_screen(
        INSTANCE_DIR,
        "│ ❯ Yes, I trust this folder │\n│   No, exit │\n",
    ));
    for (name, on_exit, on_trust) in [
        ("numbered", numbered_on_exit, numbered_on_trust),
        ("boxed", boxed_on_exit, boxed_on_trust),
    ] {
        let host = Host::new(&format!("session-trust-{name}"));
        host.ready();
        host.screens(&[&on_exit, &on_trust, CONNECTED]);
        let out = host.open(&["demo", "work"]);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", stderr(&out));
        assert_eq!(
            host.commands_of("tmux send-keys"),
            [
                "tmux send-keys -t =wd-work: Down",
                "tmux send-keys -t =wd-work: Enter"
            ],
            "{name}"
        );
    }
}

#[test]
fn a_line_of_the_trust_choice_outside_the_block_of_choices_is_not_answered_with_enter() {
    let injected = "❯ Yes, I trust this folder\n";
    for (index, screen) in [
        format!("{}{injected}", trust_on_exit()),
        format!("{injected}{}", trust_on_exit()),
    ]
    .iter()
    .enumerate()
    {
        let host = Host::new(&format!("session-trust-injected-{index}"));
        host.ready();
        host.screens(&[screen]);
        let text = host.stops(&["demo", "work"]);
        assert!(
            first_line(&text)
                .starts_with("wd: error: Claude Code asks whether to trust the folder"),
            "{text}"
        );
        assert!(
            host.commands_of("tmux send-keys")
                .iter()
                .all(|command| command.ends_with(" Down"))
        );
    }
}

#[test]
fn a_first_run_screen_is_answered_once_with_enter() {
    let host = Host::new("session-first-run");
    host.ready();
    host.screens(&[
        "Choose the text style\n",
        "Choose the text style\n",
        "Security notes\n",
        CONNECTED,
    ]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        host.commands_of("tmux send-keys"),
        [
            "tmux send-keys -t =wd-work: Enter",
            "tmux send-keys -t =wd-work: Enter"
        ]
    );
}

#[test]
fn a_first_run_screen_that_stays_stops_with_the_end_of_the_screen_and_the_attach_line() {
    let host = Host::new("session-first-run-stuck");
    host.ready();
    host.screens(&["Choose the text style\nline two\n"]);
    let text = host.stops(&["demo", "work"]);
    assert_eq!(
        text,
        format!(
            "wd: error: Claude Code shows a screen in the session \"wd-work\" that wd cannot get past; go through it by hand in the session: {}\nwd: error: the end of the screen:\nwd: error: > Choose the text style\nwd: error: > line two\n",
            host.attach_line()
        )
    );
    assert_eq!(host.commands_of("tmux send-keys").len(), 1);
}

#[test]
fn an_unknown_screen_is_not_answered_and_stops_with_the_end_of_the_screen_and_the_attach_line() {
    let host = Host::new("session-unknown");
    host.ready();
    host.screens(&["Do you want to continue?\n ❯ 1. Yes\n   2. No\n"]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    assert_eq!(
        stderr(&out),
        format!(
            "wd: error: Claude Code shows a screen in the session \"wd-work\" that wd cannot get past; go through it by hand in the session: {}\nwd: error: the end of the screen:\nwd: error: > Do you want to continue?\nwd: error: >  ❯ 1. Yes\nwd: error: >    2. No\n",
            host.attach_line()
        )
    );
    assert!(host.commands_of("tmux send-keys").is_empty());
    assert_eq!(host.commands_of("tmux capture-pane").len(), 30);
}

#[test]
fn a_session_that_is_active_without_a_url_shows_the_end_of_the_screen_and_ends_with_zero() {
    let host = Host::new("session-active-no-url");
    host.ready();
    host.screens(&["Remote Control\nremote-control is active\n"]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    assert_eq!(
        stderr(&out),
        format!(
            "wd: the session says that remote control is active, but no URL that connects to it is on its screen; the end of the screen:\nwd: > Remote Control\nwd: > remote-control is active\nwd: to attach from a terminal, run: {}\n",
            host.attach_line()
        )
    );
    assert!(host.commands_of("tmux send-keys").is_empty());
    assert_eq!(host.commands_of("tmux capture-pane").len(), 6);
}

#[test]
fn a_url_that_is_drawn_after_the_session_says_it_is_active_is_still_shown() {
    let host = Host::new("session-url-late");
    host.ready();
    let active = "Remote Control\nremote-control is active\n";
    host.screens(&[active, active, active, CONNECTED]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        String::from_utf8(out.stdout.clone()).unwrap(),
        "https://claude.ai/code/session_01Ab-c\n"
    );
    assert_eq!(
        stderr(&out),
        format!(
            "wd: to attach from a terminal, run: {}\n",
            host.attach_line()
        )
    );
    assert_eq!(host.commands_of("tmux capture-pane").len(), 4);
}

#[test]
fn a_directory_that_claude_breaks_over_lines_is_still_approved() {
    let host = Host::new("session-trust-wrapped");
    host.ready();
    let wrapped = INSTANCE_DIR.replace("/instances", "/inst\n  ances");
    let on_trust = trust_screen(&wrapped, CURSOR_ON_TRUST);
    host.screens(&[&on_trust, &on_trust, CONNECTED]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        host.commands_of("tmux send-keys"),
        ["tmux send-keys -t =wd-work: Enter"]
    );
}

#[test]
fn one_key_goes_to_a_screen_so_that_the_trust_and_the_first_run_screen_are_answered_in_turn() {
    let host = Host::new("session-one-key");
    host.ready();
    host.screens(&[
        &format!("Security notes\n{}", trust_on_trust()),
        "Security notes\n",
        CONNECTED,
    ]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let steps: Vec<String> = host
        .commands()
        .into_iter()
        .filter(|command| {
            command.starts_with("tmux send-keys") || command.starts_with("tmux capture-pane")
        })
        .map(|command| command.split(' ').nth(1).unwrap().to_owned())
        .collect();
    assert_eq!(
        steps,
        [
            "capture-pane",
            "send-keys",
            "capture-pane",
            "send-keys",
            "capture-pane"
        ]
    );
}

#[test]
fn a_dialog_whose_screen_only_mentions_the_trust_text_is_not_approved() {
    let host = Host::new("session-trust-text-elsewhere");
    host.ready();
    host.screens(&[
        "status: ❯ Yes, I trust this folder\nDo you want to use this API key?\n ❯ 1. Yes\n   2. No\n",
    ]);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text).starts_with("wd: error: Claude Code asks whether to trust the folder"),
        "{text}"
    );
    assert!(host.commands_of("tmux send-keys").is_empty());
}

#[test]
fn trust_text_after_the_approval_is_not_answered_again() {
    let host = Host::new("session-trust-after");
    host.ready();
    host.screens(&[
        &trust_on_trust(),
        "Tip: you can trust this folder later\n ❯ 2. something\n",
    ]);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text)
            .contains("shows a screen in the session \"wd-work\" that wd cannot get past"),
        "{text}"
    );
    assert!(!text.contains("asks whether to trust the folder"), "{text}");
    assert_eq!(
        host.commands_of("tmux send-keys"),
        ["tmux send-keys -t =wd-work: Enter"]
    );
}

#[test]
fn a_first_run_screen_that_is_still_shown_does_not_hide_the_next_one() {
    let host = Host::new("session-first-run-hidden");
    host.ready();
    host.screens(&[
        "Choose the text style\n",
        "Choose the text style\nSecurity notes\n",
        "Choose the text style\nSecurity notes\n",
        CONNECTED,
    ]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(host.commands_of("tmux send-keys").len(), 2);
}

#[test]
fn only_the_text_that_matches_the_url_is_shown_as_the_url() {
    let host = Host::new("session-url-only");
    host.ready();
    host.screens(&[
        "\x1b[31mhttps://claude.ai/code/abc123\x1b[0m; rm -rf ~ \nhttps://evil.example/code/x\n",
    ]);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        String::from_utf8(out.stdout.clone()).unwrap(),
        "https://claude.ai/code/abc123\n"
    );
}

#[test]
fn a_session_that_ended_while_waiting_is_started_once_more_without_continue() {
    let host = Host::new("session-gone-restart");
    host.ready();
    host.screens(&["Starting claude\n", CONNECTED]);
    host.answer_nth("tmux-capture-pane", 1, "can't find session\n", 1);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        String::from_utf8(out.stdout.clone()).unwrap(),
        "https://claude.ai/code/session_01Ab-c\n"
    );
    let starts = host.commands_of("tmux new-session");
    assert_eq!(
        starts,
        [
            "tmux new-session -d -x 250 -y 50 -s wd-work -c /workspaces/demo/instances/work claude --continue --remote-control --name demo/work",
            "tmux new-session -d -x 250 -y 50 -s wd-work -c /workspaces/demo/instances/work claude --remote-control --name demo/work",
        ]
    );
}

#[test]
fn a_session_that_ended_again_without_continue_stops_with_the_last_screen() {
    let host = Host::new("session-gone-twice");
    host.ready();
    host.screens(&["Starting claude\n", "Starting claude\n", "Starting again\n"]);
    host.answer_nth("tmux-capture-pane", 2, "can't find session\n", 1);
    host.answer_nth("tmux-capture-pane", 4, "can't find session\n", 1);
    let text = host.stops(&["demo", "work"]);
    assert_eq!(
        text,
        "wd: error: claude exited right after starting and again without --continue, so the session \"wd-work\" is gone; run wd open again\nwd: error: the end of the last screen:\nwd: error: > Starting again\n"
    );
    assert_eq!(host.commands_of("tmux new-session").len(), 2);
}

#[test]
fn a_session_that_ended_after_it_connected_is_not_started_again() {
    let host = Host::new("session-gone-after-connected");
    host.ready();
    host.screens(&[
        "Remote Control\nremote-control is active\n",
        "Remote Control\nremote-control is active\n",
    ]);
    host.answer_nth("tmux-capture-pane", 2, "can't find session\n", 1);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text)
            .starts_with("wd: error: claude exited right after starting, so the session"),
        "{text}"
    );
    assert_eq!(host.commands_of("tmux new-session").len(), 1);
}

/// The stop of a tmux call on a session that may exist says how to look at it, how to end it and to open again.
fn assert_session_may_run(host: &Host, text: &str) {
    let workspace = host.root().join("workspaces/demo");
    let enter = format!(
        "devcontainer exec --workspace-folder {} --config {} -- tmux",
        workspace.display(),
        workspace.join(".devcontainer/devcontainer.json").display()
    );
    let steps = format!(
        "wd: error: the session may still run; to look at it, run: {enter} attach -t '=wd-work'\nwd: error: to end it, run: {enter} kill-session -t '=wd-work'\nwd: error: then fix the cause and run wd open demo work again\n"
    );
    assert!(text.ends_with(&steps), "{text}");
}

#[test]
fn a_failing_capture_of_a_session_that_still_exists_is_reported_as_a_tmux_failure() {
    let host = Host::new("session-capture-fails");
    host.ready();
    host.answer_nth("tmux-capture-pane", 1, "boom\n", 1);
    host.answer_nth("tmux-has-session", 2, "", 0);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text).starts_with(
            "wd: error: tmux capture-pane for the session \"wd-work\" failed with exit status: 1"
        ),
        "{text}"
    );
    assert!(text.contains("> boom"), "{text}");
    assert_session_may_run(&host, &text);
}

#[test]
fn a_failing_send_keys_is_reported_as_a_tmux_failure() {
    let host = Host::new("session-send-fails");
    host.ready();
    host.screens(&[&trust_on_trust()]);
    host.answers("tmux-send-keys", "no pane\n", "", 1);
    let text = host.stops(&["demo", "work"]);
    assert!(
        first_line(&text)
            .starts_with("wd: error: tmux send-keys for the session \"wd-work\" failed"),
        "{text}"
    );
    assert_session_may_run(&host, &text);
}

#[test]
fn nothing_of_the_session_is_started_when_internal_open_stops() {
    let host = Host::new("session-after-stop");
    host.ready();
    host.answers("wd-open", "no\n", "", 1);
    host.stops(&["demo", "work"]);
    assert!(host.commands_of("tmux").is_empty());
}

#[test]
fn new_makes_the_instance_in_the_container_without_a_login_or_a_session_and_prints_its_name() {
    let host = Host::new("new");
    host.workspace("demo");
    host.running("demo");
    host.answers("claude-auth-status", "", "", 1);
    host.answers("wd-new", "", "work\n", 0);
    let out = host.new_instance(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(String::from_utf8(out.stdout.clone()).unwrap(), "work\n");
    assert_eq!(stderr(&out), "");
    assert_eq!(host.commands(), ["/usr/local/wd/wd internal new work"]);
}

#[test]
fn a_repo_that_goes_on_from_the_branch_of_origin_is_told_by_new_and_by_open_and_nothing_else_is() {
    let host = Host::new("goes-on");
    host.ready();
    let told = "wd: the repo \"control\" goes on from the branch wt/work that origin has\n";
    let written = format!(
        "{told}wd: the repo \"other\" goes on from the branch wt/work that origin has\nwd: a line of something else\n"
    );
    host.answers("wd-new", &written, "work\n", 0);
    host.answers("wd-open", &written, "", 0);
    let out = host.new_instance(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr(&out), told);
    let out = host.open(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stderr(&out),
        format!(
            "{told}wd: to attach from a terminal, run: {}\n",
            host.attach_line()
        )
    );
}

#[test]
fn a_stop_of_new_names_new_and_shows_what_the_container_wrote() {
    let host = Host::new("new-stops");
    host.workspace("demo");
    let stops = |args: &[&str]| {
        let out = host.new_instance(args);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let text = stderr(&out);
        assert!(!text.contains("wd open"), "{text}");
        text
    };
    for (args, part) in [
        (
            vec![],
            "wd new needs the name of a workspace: wd new <name>",
        ),
        (vec!["demo"], "wd new needs the name of an instance: wd new"),
        (vec!["demo", "one", "two"], "wd new takes one instance name"),
        (
            vec!["demo", "wd#16"],
            "the instance name is invalid: \"wd#16\"",
        ),
        (vec!["demo", "Work"], "the instance name is invalid"),
        (vec!["gone", "work"], "gone"),
        (vec!["demo", "work"], "run wd up demo first"),
    ] {
        let text = stops(&args);
        assert!(first_line(&text).contains(part), "{text}");
    }
    assert!(host.exec_calls().is_empty());
    host.running("demo");
    host.answers("wd-new", "wd: error: it is there already\n", "", 1);
    let text = stops(&["demo", "work"]);
    assert!(
        first_line(&text).ends_with("; its output below shows the cause"),
        "{text}"
    );
    assert!(text.contains("> wd: error: it is there already"), "{text}");
    host.answers("wd-new", "", "", 1);
    let text = stops(&["demo", "work"]);
    assert!(
        text.ends_with("it wrote nothing; run wd new demo work again\n"),
        "{text}"
    );
}

#[test]
fn new_inside_the_container_stops_and_tells_of_internal_new() {
    let host = Host::new("new-inside");
    let out = host
        .command_of("new", &["demo", "work"])
        .env("WD_WORKSPACE", "demo")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(&out);
    assert!(
        text.starts_with("wd: error: `wd new` runs only on the host"),
        "{text}"
    );
    assert!(text.contains("wd internal new <instance>"), "{text}");
}

#[test]
fn an_open_of_a_workspace_without_an_agent_makes_nothing_and_tells_of_new_and_exec() {
    let host = Host::new("no-agent");
    host.workspace("demo");
    let row = host.row("0a1b", "running", "demo", HASH);
    host.containers(&[format!("{row}none")]);
    assert_eq!(
        host.stops(&["demo", "work"]),
        "wd: error: the container of the workspace \"demo\" was made for agent: none, so wd starts no agent in it and nothing was made; make the instance with wd new demo work, and run a command in it with wd exec demo work -- <command>; if workspace.yaml has another agent now, run wd up demo first\n"
    );
    assert!(host.exec_calls().is_empty());
    let out = host.new_instance(&["demo", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(host.commands(), ["/usr/local/wd/wd internal new work"]);
}

#[test]
fn delete_calls_internal_delete_in_the_container_and_shows_what_it_wrote() {
    let host = Host::new("delete");
    host.workspace("demo");
    host.running("demo");
    host.answers("wd-delete", "wd: the instance \"work\" is deleted\n", "", 0);
    for (args, command) in [
        (
            &["demo", "work"][..],
            "/usr/local/wd/wd internal delete work",
        ),
        (
            &["demo", "work", "--force"],
            "/usr/local/wd/wd internal delete work --force",
        ),
        (
            &["--force", "demo", "work"],
            "/usr/local/wd/wd internal delete work --force",
        ),
    ] {
        let out = host.command_of("delete", args).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        assert_eq!(
            stderr(&out),
            "wd: what it wrote to its standard error:\nwd: > wd: the instance \"work\" is deleted\n"
        );
        assert_eq!(host.commands().last().unwrap(), command);
    }
}

#[test]
fn a_delete_that_cannot_be_done_stops_and_calls_nothing_more() {
    let host = Host::new("delete-stops");
    host.workspace("demo");
    host.running("demo");
    let stops = |args: &[&str]| {
        let out = host.command_of("delete", args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        stderr(&out)
    };
    for (args, part) in [
        (
            &["demo"][..],
            "wd delete needs the name of an instance: wd delete <name> <instance>",
        ),
        (&["demo", "work", "--all"], "--all"),
        (&["demo", "app#1"], "app#1"),
        (&["demo", "work", "other"], "takes one instance name"),
    ] {
        let text = stops(args);
        assert!(text.contains(part), "{text}");
    }
    host.containers(&[]);
    for args in [&["demo", "work"][..], &["demo", "work", "--force"]] {
        assert!(stops(args).contains("wd up demo"));
    }
    assert!(host.exec_calls().is_empty());
    host.running("demo");
    host.answers("wd-delete", "wd: error: NOTES.md is not empty\n", "", 1);
    let text = stops(&["demo", "work"]);
    assert!(
        first_line(&text).ends_with("; its output below shows the cause"),
        "{text}"
    );
    assert!(
        text.contains("> wd: error: NOTES.md is not empty"),
        "{text}"
    );
}

#[test]
fn delete_shows_every_command_that_brings_a_branch_back() {
    let host = Host::new("delete-back");
    host.workspace("demo");
    host.running("demo");
    let commands: String = (0..30).map(|n| format!("git -C r{n}\n")).collect();
    for status in [0, 1] {
        host.answers("wd-delete", "", &commands, status);
        let out = host
            .command_of("delete", &["demo", "work", "--force"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(status));
        let text = stderr(&out);
        for n in 0..30 {
            assert!(text.contains(&format!("> git -C r{n}\n")), "{n}: {text}");
        }
    }
}

#[test]
fn delete_inside_the_container_stops_and_tells_of_internal_delete() {
    let host = Host::new("delete-inside");
    let out = host
        .command_of("delete", &["demo", "work"])
        .env("WD_WORKSPACE", "demo")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("wd internal delete <instance>"),
        "{}",
        stderr(&out)
    );
}
