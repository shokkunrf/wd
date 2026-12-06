// These tests run the built binary and a fake docker executable as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER_HASH: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// The fake `docker`. It logs each call and answers it from the files `answers/<key>.stdout`, `.stderr` and `.status`, where the key is the verb, or `network-<verb>` for the verbs of `docker network`. The n-th call of a key reads `<file>.<n>` first and falls back to `<file>`.
const DOCKER: &str = r#"#!/bin/sh
dir=@DIR@
PATH=/usr/bin:/bin
{
  echo "call: $*"
  echo "cwd: $(pwd)"
  env | grep -E '^GIT_' | sort | sed 's/^/env: /'
} >>"$dir/docker.log"
case "$1" in
  network) key="network-$2" ;;
  *) key="$1" ;;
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
answer stdout
status=$(answer status)
exit "${status:-0}"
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
        let dir = std::env::temp_dir().join(format!("wd-down-{}-{test}", std::process::id()));
        let host = Host { dir };
        for sub in ["home", "fakebin", "root/workspaces", "answers"] {
            fs::create_dir_all(host.dir.join(sub)).unwrap();
        }
        let dir = host.dir.display().to_string();
        write_executable(
            &host.dir.join("fakebin/docker"),
            &DOCKER.replace("@DIR@", &dir),
        );
        host
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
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
        self.answers("ps", "", &text, 0);
    }

    /// A container of this root's workspace `name` with the record that `workspace` wrote and the hash `hash`. `id` is the first digits of its ID.
    fn row(&self, id: &str, state: &str, name: &str, hash: &str) -> String {
        ps_full(
            &full_id(id),
            state,
            &self.workdir(name).to_string_lossy(),
            ["github.com/me/control", name, "me", "control", hash],
        )
    }

    /// The network `wd-demo_default` as docker lists and inspects it: its ID, which begins with the digits `id`, the labels `wd.workdir`, `wd.control` and `wd.name`, and the names of the containers connected to it. The `n`-th network is the `n`-th answer.
    fn network(&self, n: usize, id: &str, labels: [&str; 3], connected: &[&str]) {
        let id = full_id(id);
        let dir = self.dir.join("answers");
        let mut listed = fs::read_to_string(dir.join("network-ls.stdout")).unwrap_or_default();
        listed.push_str(&format!("{id} wd-demo_default\n"));
        fs::write(dir.join("network-ls.stdout"), listed).unwrap();
        let mut fields: Vec<String> = vec![id, urlquery("wd-demo_default")];
        fields.extend(labels.iter().map(|label| urlquery(label)));
        fields.extend(connected.iter().map(|name| urlquery(name)));
        let inspected = format!("{}\n", fields.join(" "));
        fs::write(dir.join(format!("network-inspect.stdout.{n}")), &inspected).unwrap();
        if n == 1 {
            fs::write(dir.join("network-inspect.stdout"), &inspected).unwrap();
        }
    }

    /// What `docker network inspect` prints for the `n`-th network instead of what `network` wrote.
    fn inspected(&self, n: usize, line: &str) {
        let dir = self.dir.join("answers");
        fs::write(dir.join(format!("network-inspect.stdout.{n}")), line).unwrap();
        fs::write(dir.join("network-inspect.stdout"), line).unwrap();
    }

    /// The network of this root's workspace `demo`, with the labels that `workspace` wrote.
    fn own_network(&self, id: &str, connected: &[&str]) {
        let workdir = self.workdir("demo").to_string_lossy().into_owned();
        self.network(
            1,
            id,
            [&workdir, "github.com/me/control", "demo"],
            connected,
        );
    }

    /// What a call of docker writes and which status it ends with; `key` is `ps`, `stop`, `rm` and the like.
    fn answers(&self, key: &str, stderr: &str, stdout: &str, status: i32) {
        let dir = self.dir.join("answers");
        fs::write(dir.join(format!("{key}.stderr")), stderr).unwrap();
        fs::write(dir.join(format!("{key}.stdout")), stdout).unwrap();
        fs::write(dir.join(format!("{key}.status")), status.to_string()).unwrap();
    }

    /// The arguments of each docker call, one string per call, with each full ID shown as its first digits.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("docker.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.strip_prefix("call: "))
            .map(short)
            .collect()
    }

    /// The calls that stop or remove a container, which are the ones that change what is there.
    fn removals(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| call.starts_with("stop ") || call.starts_with("rm "))
            .collect()
    }

    /// The calls that start with `word`.
    fn calls_of(&self, word: &str) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| call.starts_with(word))
            .collect()
    }

    /// `wd down` with only HOME, PATH and WD_ROOT set; add or remove variables on the result.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_wd"));
        command
            .arg("down")
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", self.dir.join("fakebin"))
            .env("WD_ROOT", self.root());
        command
    }

    fn down(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// What `wd down` writes to its standard error when it ends with 0.
    fn passes(&self, args: &[&str]) -> String {
        let out = self.down(args);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        stderr(&out)
    }

    /// What `wd down` writes to its standard error when it stops.
    fn stops(&self, args: &[&str]) -> String {
        let out = self.down(args);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        stderr(&out)
    }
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

/// The line of `docker ps` for a container, with the labels `wd.control`, `wd.name`, `wd.identity`, `wd.repos` and `wd.hash`.
fn ps_full(id: &str, state: &str, working_dir: &str, labels: [&str; 5]) -> String {
    let labels: Vec<String> = labels.iter().map(|label| urlquery(label)).collect();
    format!(
        "{id} {state} {} {}",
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

/// The text that wd wrote to its standard error, with each full ID shown as its first digits.
#[allow(clippy::unwrap_used)]
fn stderr(out: &Output) -> String {
    short(&String::from_utf8(out.stderr.clone()).unwrap())
}

/// The ID of 64 hexadecimal digits that begins with `digits`, which are what a test calls the container by.
fn full_id(digits: &str) -> String {
    format!("{digits:0<64}")
}

/// `text` with each run of 64 hexadecimal digits shown without its zeros at the end, which undoes `full_id`.
fn short(text: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for c in text.chars().chain(std::iter::once('\n')) {
        if c.is_ascii_digit() || ('a'..='f').contains(&c) {
            run.push(c);
            continue;
        }
        out.push_str(if run.len() == 64 {
            run.trim_end_matches('0')
        } else {
            &run
        });
        run.clear();
        out.push(c);
    }
    out.pop();
    out
}

/// The first line that is an error, which is the sentence of the error after the lines that down wrote before it.
fn error_line(text: &str) -> &str {
    text.lines()
        .find(|line| line.starts_with("wd: error: "))
        .unwrap_or_default()
}

/// The first line of `text`, which is the sentence of an error.
fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

#[test]
fn down_runs_only_on_the_host() {
    let host = Host::new("host-only");
    let out = host
        .command(&["demo"])
        .env("WD_WORKSPACE", "demo")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).starts_with("wd: error: `wd down` runs only on the host"));
    assert!(host.calls().is_empty());
}

#[test]
fn a_url_a_name_that_is_not_canonical_or_no_name_stops_before_docker_is_asked() {
    let host = Host::new("arguments");
    let text = host.stops(&["https://github.com/me/control"]);
    assert!(
        first_line(&text).contains("wd down points to a workspace by its name"),
        "{text}"
    );
    let text = host.stops(&["Demo"]);
    assert!(
        first_line(&text)
            .starts_with("wd: error: \"Demo\" is neither the URL of a control nor the name"),
        "{text}"
    );
    let text = host.stops(&[]);
    assert!(
        first_line(&text).starts_with("wd: error: wd down needs the name of a workspace"),
        "{text}"
    );
    let text = host.stops(&["demo", "other"]);
    assert!(first_line(&text).contains("unexpected argument"), "{text}");
    let text = host.stops(&["demo", "--identity", "me"]);
    assert!(first_line(&text).contains("invalid option"), "{text}");
    assert!(host.calls().is_empty());
}

#[test]
fn a_workspace_that_is_not_brought_up_stops_before_docker_is_asked() {
    let host = Host::new("not-brought-up");
    let text = host.stops(&["demo"]);
    assert_eq!(
        text,
        "wd: error: the workspace \"demo\" is not brought up on this host; run wd up <URL> --identity <key> first\n"
    );
    assert!(host.calls().is_empty());
}

#[test]
fn without_a_record_down_says_so_and_goes_on_by_the_labels_of_this_root() {
    let host = Host::new("no-record");
    fs::create_dir_all(host.root().join("workspaces/demo")).unwrap();
    host.containers(&[host.row("0a1b", "exited", "demo", HASH)]);
    let text = host.passes(&["demo"]);
    assert!(
        first_line(&text).starts_with("wd: no record: the directory of the workspace \"demo\" has no usable record (.devcontainer is missing)"),
        "{text}"
    );
    assert!(text.ends_with("wd: removed the container 0a1b\n"), "{text}");
    assert_eq!(host.removals(), ["stop 0a1b", "rm -v 0a1b"]);
    assert!(host.workdir("demo").parent().unwrap().exists());
}

#[test]
fn a_workspace_without_a_container_says_so_and_ends_with_zero() {
    let host = Host::new("no-container");
    host.workspace("demo");
    let text = host.passes(&["demo"]);
    assert_eq!(text, "wd: no container of the workspace \"demo\"\n");
    let calls = host.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].starts_with("network ls "), "{}", calls[1]);
    assert!(
        calls[0].starts_with(
            "ps -a --no-trunc --filter label=com.docker.compose.project=wd-demo --format "
        ),
        "{}",
        calls[0]
    );
}

#[test]
fn containers_are_stopped_and_removed_by_id_with_their_volumes_and_never_through_compose() {
    let host = Host::new("by-id");
    host.workspace("demo");
    host.containers(&[
        host.row("0a1b", "running", "demo", HASH),
        host.row("2c3d", "exited", "demo", HASH),
    ]);
    let text = host.passes(&["demo"]);
    assert_eq!(
        host.removals(),
        ["stop 0a1b", "rm -v 0a1b", "stop 2c3d", "rm -v 2c3d"]
    );
    assert!(text.contains("wd: removed the container 0a1b\n"), "{text}");
    assert!(text.contains("wd: removed the container 2c3d\n"), "{text}");
    assert!(host.calls_of("compose").is_empty());
    let log = fs::read_to_string(host.dir.join("docker.log")).unwrap();
    assert!(!log.contains("env: "), "{log}");
}

#[test]
fn a_running_container_says_that_dirty_and_unpushed_work_is_unknown_and_a_stopped_one_does_not() {
    let host = Host::new("unknown");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "running", "demo", HASH)]);
    let text = host.passes(&["demo"]);
    assert_eq!(
        first_line(&text),
        "wd: dirty and unpushed work in a container that is not stopped is unknown, since wd does not ask the container for it yet"
    );
    let host = Host::new("unknown-stopped");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "exited", "demo", HASH)]);
    let text = host.passes(&["demo"]);
    assert!(!text.contains("unknown"), "{text}");
    let text = host.passes(&["demo", "--force"]);
    assert!(!text.contains("unknown"), "{text}");
}

#[test]
fn a_paused_or_restarting_container_says_that_work_is_unknown_like_a_running_one() {
    for state in ["paused", "restarting", "removing"] {
        let host = Host::new(&format!("unknown-{state}"));
        host.workspace("demo");
        host.containers(&[host.row("0a1b", state, "demo", HASH)]);
        let text = host.passes(&["demo"]);
        assert!(text.contains("is unknown"), "{state}: {text}");
    }
    let host = Host::new("unknown-dead");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "dead", "demo", HASH)]);
    assert!(!host.passes(&["demo"]).contains("is unknown"));
}

#[test]
fn force_does_not_skip_the_notice_that_work_is_unknown() {
    let host = Host::new("force-notice");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "running", "demo", HASH)]);
    let text = host.passes(&["demo", "--force"]);
    assert!(text.contains("is unknown"), "{text}");
}

#[test]
fn containers_of_another_place_are_named_and_neither_stopped_nor_removed() {
    let host = Host::new("other-place");
    host.workspace("demo");
    host.containers(&[
        ps_full(
            &full_id("ffff"),
            "running",
            "/elsewhere/workspaces/demo/.devcontainer",
            ["github.com/me/control", "demo", "me", "control", HASH],
        ),
        ps_full(&full_id("eeee"), "exited", "", [""; 5]),
        host.row("0a1b", "exited", "demo", HASH),
    ]);
    let text = host.passes(&["demo"]);
    assert!(
        first_line(&text)
            .starts_with("wd: the containers of a workspace of another place stay as they are"),
        "{text}"
    );
    assert!(
        text.contains("wd: > ffff /elsewhere/workspaces/demo/.devcontainer\n"),
        "{text}"
    );
    assert!(
        text.contains("wd: > eeee (no working directory label)\n"),
        "{text}"
    );
    assert_eq!(host.removals(), ["stop 0a1b", "rm -v 0a1b"]);
}

#[test]
fn only_containers_of_another_place_leave_nothing_to_remove() {
    let host = Host::new("only-other");
    host.workspace("demo");
    host.containers(&[ps_full(
        &full_id("ffff"),
        "running",
        "/elsewhere/workspaces/demo/.devcontainer",
        [""; 5],
    )]);
    let text = host.passes(&["demo"]);
    assert!(
        text.ends_with("wd: no container of the workspace \"demo\"\n"),
        "{text}"
    );
    assert!(host.removals().is_empty());
}

#[test]
fn a_broken_record_on_a_container_stops_down_unless_force_removes_it_anyway() {
    let host = Host::new("broken");
    host.workspace("demo");
    host.containers(&[
        ps_full(
            &full_id("0a1b"),
            "exited",
            &host.workdir("demo").to_string_lossy(),
            ["github.com/me/control", "demo", "me", "control", "zz"],
        ),
        host.row("2c3d", "exited", "demo", HASH),
    ]);
    let text = host.stops(&["demo"]);
    assert!(
        first_line(&text)
            .contains("the record on these containers of the workspace \"demo\" is broken"),
        "{text}"
    );
    assert!(text.contains("run wd down demo --force"), "{text}");
    assert_eq!(host.calls().len(), 1);
    let text = host.passes(&["demo", "--force"]);
    assert!(text.contains("the record on these containers is broken, and --force removes them anyway:\nwd: > 0a1b\n"), "{text}");
    assert_eq!(
        host.removals(),
        ["stop 2c3d", "rm -v 2c3d", "stop 0a1b", "rm -v 0a1b"]
    );
}

#[test]
fn a_failing_stop_ends_down_before_the_container_is_removed() {
    let host = Host::new("stop-fails");
    host.workspace("demo");
    host.containers(&[
        host.row("0a1b", "exited", "demo", HASH),
        host.row("2c3d", "exited", "demo", HASH),
    ]);
    host.answers("stop", "permission denied\n", "", 1);
    let text = host.stops(&["demo"]);
    assert_eq!(
        text,
        "wd: error: docker stop of the container 0a1b failed: docker ended with exit status: 1; the containers before it are removed, so fix the cause and run wd down again\nwd: error: its message:\nwd: error: > permission denied\n"
    );
    assert_eq!(host.calls().len(), 2);
}

#[test]
fn a_failing_rm_ends_down_before_the_next_container() {
    let host = Host::new("rm-fails");
    host.workspace("demo");
    host.containers(&[
        host.row("0a1b", "exited", "demo", HASH),
        host.row("2c3d", "exited", "demo", HASH),
    ]);
    host.answers("rm", "in use\n", "", 1);
    let text = host.stops(&["demo"]);
    assert!(
        first_line(&text).starts_with("wd: error: docker rm of the container 0a1b failed"),
        "{text}"
    );
    assert_eq!(host.calls_of("stop").len(), 1);
}

#[test]
fn an_id_that_is_not_a_full_lowercase_hexadecimal_id_is_never_given_to_docker() {
    let full = full_id("0a1b");
    for (test, bad) in [
        ("option", "--force".to_owned()),
        ("short", "0a1b0a1b0a1b".to_owned()),
        ("upper", full.to_uppercase()),
        ("long", format!("{full}0")),
        ("name", format!("{}x", &full[..63])),
    ] {
        let host = Host::new(&format!("bad-id-{test}"));
        host.workspace("demo");
        let row = ps_full(
            &bad,
            "exited",
            &host.workdir("demo").to_string_lossy(),
            ["github.com/me/control", "demo", "me", "control", HASH],
        );
        host.containers(&[row]);
        let text = host.stops(&["demo"]);
        assert!(
            first_line(&text).contains("docker ps printed lines that wd cannot read"),
            "{test}: {text}"
        );
        assert!(
            text.contains("an ID that is not 64 lowercase hexadecimal digits"),
            "{test}: {text}"
        );
        assert_eq!(host.calls().len(), 1, "{test}");
    }
}

#[test]
fn every_id_is_checked_before_the_first_container_is_stopped() {
    let host = Host::new("bad-second-id");
    host.workspace("demo");
    let bad = ps_full(
        "2c3d",
        "exited",
        &host.workdir("demo").to_string_lossy(),
        ["github.com/me/control", "demo", "me", "control", HASH],
    );
    host.containers(&[host.row("0a1b", "exited", "demo", HASH), bad]);
    let text = host.stops(&["demo"]);
    assert!(
        first_line(&text).contains("docker ps printed lines that wd cannot read"),
        "{text}"
    );
    assert!(host.removals().is_empty());
    assert_eq!(host.calls().len(), 1);
}

#[test]
fn docker_that_cannot_list_the_containers_stops_down() {
    let host = Host::new("ps-fails");
    host.workspace("demo");
    host.answers("ps", "daemon is down\n", "", 3);
    let text = host.stops(&["demo"]);
    assert!(first_line(&text).contains("docker ps failed"), "{text}");
    assert_eq!(host.calls().len(), 1);
}

#[test]
fn the_hash_of_another_generation_does_not_matter_to_a_stopped_container() {
    let host = Host::new("hash-stopped");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "exited", "demo", OTHER_HASH)]);
    host.passes(&["demo"]);
    assert_eq!(host.calls_of("rm").len(), 1);
}

#[test]
fn a_running_container_of_other_generated_files_stops_down_before_anything_is_removed() {
    let host = Host::new("hash-differs");
    host.workspace("demo");
    host.containers(&[
        host.row("0a1b", "running", "demo", HASH),
        host.row("2c3d", "running", "demo", OTHER_HASH),
    ]);
    let out = host.down(&["demo"]);
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(&out);
    let workspace = host.root().join("workspaces/demo");
    assert!(
        text.starts_with(
            "wd: dirty and unpushed work in a container that is not stopped is unknown"
        ),
        "{text}"
    );
    let error: Vec<String> = text
        .lines()
        .filter_map(|line| line.strip_prefix("wd: error: "))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        error,
        [
            "the containers of the workspace \"demo\" that are not stopped were made from other generated files than the current ones".to_owned(),
            "wd cannot tell whether the repos that the new files drop hold work that is not saved, since it does not ask the container".to_owned(),
            format!(
                "check inside a container that the work is saved, with: devcontainer exec --workspace-folder {} --config {} -- sh",
                workspace.display(),
                workspace.join(".devcontainer/devcontainer.json").display()
            ),
            "then run wd down demo --force, since running it again stops the same way".to_owned(),
            "the containers:".to_owned(),
            "> 2c3d".to_owned(),
        ]
    );
    assert_eq!(host.calls().len(), 1);
}

#[test]
fn docker_runs_in_the_root_directory_and_never_from_an_empty_or_relative_path_entry() {
    let host = Host::new("docker-path");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "running", "demo", HASH)]);
    host.own_network("9f8e", &[]);
    let planted = host.dir.join("planted");
    fs::create_dir_all(&planted).unwrap();
    let marker = host.dir.join("planted-ran");
    write_executable(
        &planted.join("docker"),
        &format!("#!/bin/sh\necho ran >>{}\nexit 1\n", marker.display()),
    );
    // The entries name directories from the working directory of wd, which is the host's directory, and from `/`.
    let from_root = planted.strip_prefix("/").unwrap();
    let path = format!(
        ":planted:{}:.::{}",
        from_root.display(),
        host.dir.join("fakebin").display()
    );
    let out = host
        .command(&["demo", "--force"])
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!marker.exists());
    let log = fs::read_to_string(host.dir.join("docker.log")).unwrap();
    let dirs: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("cwd: "))
        .collect();
    assert!(dirs.len() > 3, "{log}");
    assert!(dirs.iter().all(|dir| *dir == "/"), "{dirs:?}");
}

#[test]
fn a_paused_or_restarting_container_of_other_generated_files_stops_down_like_a_running_one() {
    for state in ["paused", "restarting"] {
        let host = Host::new(&format!("hash-differs-{state}"));
        host.workspace("demo");
        host.containers(&[host.row("2c3d", state, "demo", OTHER_HASH)]);
        let text = host.stops(&["demo"]);
        assert!(
            text.contains("were made from other generated files than the current ones"),
            "{state}: {text}"
        );
        assert!(text.contains("wd: error: > 2c3d\n"), "{state}: {text}");
        assert!(!text.contains("devcontainer exec"), "{state}: {text}");
        assert!(
            text.contains("wd: error: the containers are paused or restarting, so they cannot be entered; make one run with docker and check inside it that the work is saved\n"),
            "{state}: {text}"
        );
        assert!(host.removals().is_empty(), "{state}");
    }
}

#[test]
fn a_running_container_next_to_a_paused_one_of_other_generated_files_can_be_entered() {
    let host = Host::new("hash-differs-running-and-paused");
    host.workspace("demo");
    host.containers(&[
        host.row("2c3d", "paused", "demo", OTHER_HASH),
        host.row("4e5f", "running", "demo", OTHER_HASH),
    ]);
    let text = host.stops(&["demo"]);
    assert!(
        text.contains(
            "wd: error: check inside a container that the work is saved, with: devcontainer exec"
        ),
        "{text}"
    );
    assert!(host.removals().is_empty());
}

#[test]
fn force_removes_a_running_container_of_other_generated_files_but_still_says_work_is_unknown() {
    let host = Host::new("hash-differs-force");
    host.workspace("demo");
    host.containers(&[host.row("2c3d", "running", "demo", OTHER_HASH)]);
    let text = host.passes(&["demo", "--force"]);
    assert!(text.contains("is unknown"), "{text}");
    assert_eq!(host.removals(), ["stop 2c3d", "rm -v 2c3d"]);
}

#[test]
fn a_stopped_container_of_other_generated_files_is_removed_without_a_word() {
    let host = Host::new("hash-differs-stopped");
    host.workspace("demo");
    host.containers(&[host.row("2c3d", "exited", "demo", OTHER_HASH)]);
    let text = host.passes(&["demo"]);
    assert_eq!(text, "wd: removed the container 2c3d\n");
}

#[test]
fn without_a_record_the_hash_is_not_compared() {
    let host = Host::new("hash-no-record");
    fs::create_dir_all(host.root().join("workspaces/demo")).unwrap();
    host.containers(&[host.row("2c3d", "running", "demo", OTHER_HASH)]);
    let text = host.passes(&["demo"]);
    assert!(text.contains("is unknown"), "{text}");
    assert_eq!(host.calls_of("rm").len(), 1);
}

#[test]
fn running_containers_of_the_current_generated_files_are_removed() {
    let host = Host::new("hash-same");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "running", "demo", HASH)]);
    host.passes(&["demo"]);
    assert_eq!(host.calls_of("rm").len(), 1);
}

const INSPECT_FORMAT: &str = "{{.Id}} {{urlquery .Name}} {{urlquery (index .Labels \"wd.workdir\")}} {{urlquery (index .Labels \"wd.control\")}} {{urlquery (index .Labels \"wd.name\")}}{{range .Containers}} {{urlquery .Name}}{{end}}";

const ELSEWHERE: &str = "/elsewhere/workspaces/demo/.devcontainer";

#[test]
fn a_workspace_without_a_network_leaves_nothing_to_do_for_it() {
    let host = Host::new("net-absent");
    host.workspace("demo");
    let text = host.passes(&["demo"]);
    assert_eq!(text, "wd: no container of the workspace \"demo\"\n");
    assert_eq!(host.calls_of("network").len(), 1);
}

#[test]
fn the_network_of_this_root_is_removed_by_id_after_the_containers() {
    let host = Host::new("net-removed");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "exited", "demo", HASH)]);
    host.own_network("abc123def456", &[]);
    let text = host.passes(&["demo"]);
    assert!(
        text.ends_with("wd: removed the network abc123def456\n"),
        "{text}"
    );
    let calls = host.calls();
    assert_eq!(
        calls[1..],
        [
            "stop 0a1b".to_owned(),
            "rm -v 0a1b".to_owned(),
            "network ls --no-trunc --filter name=^wd-demo_default$ --format {{.ID}} {{urlquery .Name}}"
                .to_owned(),
            format!("network inspect --format {INSPECT_FORMAT} abc123def456"),
            "network rm abc123def456".to_owned(),
        ]
    );
    assert!(host.calls_of("compose").is_empty());
}

#[test]
fn the_network_is_removed_when_there_was_no_container() {
    let host = Host::new("net-no-container");
    host.workspace("demo");
    host.own_network("abc123def456", &[]);
    let text = host.passes(&["demo"]);
    assert!(
        text.starts_with("wd: no container of the workspace \"demo\"\n"),
        "{text}"
    );
    assert_eq!(host.calls_of("network rm"), ["network rm abc123def456"]);
}

#[test]
fn a_network_of_another_workdir_is_named_and_kept_while_down_goes_on_and_ends_with_zero() {
    let host = Host::new("net-other-workdir");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "exited", "demo", HASH)]);
    host.network(
        1,
        "abc123def456",
        [ELSEWHERE, "github.com/me/control", "demo"],
        &["wd-demo-dev-1"],
    );
    for args in [vec!["demo"], vec!["demo", "--force"]] {
        let text = host.passes(&args);
        assert!(
            text.contains(&format!(
                "wd: a network of a workspace in another place stays as it is; its ID and wd.workdir:\nwd: > abc123def456 {ELSEWHERE}\n"
            )),
            "{text}"
        );
    }
    assert!(host.calls_of("network rm").is_empty());
    assert!(host.removals().contains(&"rm -v 0a1b".to_owned()));
}

#[test]
fn a_network_of_another_place_leaves_a_root_without_containers_with_nothing_to_remove() {
    let host = Host::new("net-other-root");
    host.workspace("demo");
    host.network(
        1,
        "abc123def456",
        [ELSEWHERE, "github.com/me/control", "demo"],
        &["wd-demo-dev-1"],
    );
    let text = host.passes(&["demo"]);
    assert_eq!(
        text,
        format!(
            "wd: no container of the workspace \"demo\"\nwd: a network of a workspace in another place stays as it is; its ID and wd.workdir:\nwd: > abc123def456 {ELSEWHERE}\n"
        )
    );
    assert!(host.removals().is_empty() && host.calls_of("network rm").is_empty());
}

#[test]
fn a_network_without_a_workdir_label_is_another_places_and_is_kept() {
    let host = Host::new("net-no-workdir");
    host.workspace("demo");
    host.network(1, "abc123def456", ["", "", ""], &[]);
    let text = host.passes(&["demo"]);
    assert!(
        text.contains("wd: > abc123def456 (no wd.workdir label)\n"),
        "{text}"
    );
    assert!(host.calls_of("network rm").is_empty());
}

#[test]
fn with_a_record_a_network_of_this_root_whose_control_or_name_differs_stops_down_with_both_values()
{
    let host = Host::new("net-record-labels");
    host.workspace("demo");
    host.containers(&[host.row("0a1b", "exited", "demo", HASH)]);
    let workdir = host.workdir("demo").to_string_lossy().into_owned();
    for (labels, expected) in [
        (
            [&workdir, "github.com/me/other", "demo"],
            "abc123def456 wd.control: the network has \"github.com/me/other\", the record has \"github.com/me/control\"",
        ),
        (
            [&workdir, "github.com/me/control", "other"],
            "abc123def456 wd.name: the network has \"other\", the record has \"demo\"",
        ),
    ] {
        host.network(1, "abc123def456", labels, &[]);
        for args in [vec!["demo"], vec!["demo", "--force"]] {
            let text = host.stops(&args);
            assert_eq!(
                error_line(&text),
                "wd: error: the network \"wd-demo_default\" differs from the record, so down stops and leaves it; make sure that no container is connected to it, remove it by hand with docker network rm, and run wd up demo again; the labels that differ:",
                "{text}"
            );
            assert!(
                text.contains(&format!("wd: error: > {expected}\n")),
                "{text}"
            );
        }
        fs::remove_file(host.dir.join("answers/network-ls.stdout")).unwrap();
    }
    assert!(host.calls_of("network rm").is_empty());
}

#[test]
fn a_network_that_differs_from_the_record_stops_down_before_one_that_is_in_use() {
    let host = Host::new("net-differs-before-in-use");
    host.workspace("demo");
    let workdir = host.workdir("demo").to_string_lossy().into_owned();
    host.network(
        1,
        "abc123def456",
        [&workdir, "github.com/me/control", "other"],
        &["wd-demo-dev-1"],
    );
    let text = host.stops(&["demo"]);
    assert!(
        error_line(&text).contains("differs from the record"),
        "{text}"
    );
    assert!(!text.contains("wd-demo-dev-1"), "{text}");
}

#[test]
fn without_a_record_only_the_workdir_of_the_network_is_compared() {
    let host = Host::new("net-no-record");
    fs::create_dir_all(host.root().join("workspaces/demo")).unwrap();
    let workdir = host.workdir("demo").to_string_lossy().into_owned();
    host.network(
        1,
        "abc123def456",
        [&workdir, "github.com/me/other", "anything"],
        &[],
    );
    host.passes(&["demo"]);
    assert_eq!(host.calls_of("network rm").len(), 1);
}

#[test]
fn a_network_with_connected_containers_stops_down_naming_them_even_with_force() {
    let host = Host::new("net-in-use");
    host.workspace("demo");
    host.own_network("abc123def456", &["wd-demo-dev-1", "other thing"]);
    for args in [vec!["demo"], vec!["demo", "--force"]] {
        let text = host.stops(&args);
        assert!(
            error_line(&text).starts_with("wd: error: containers are connected to the network \"wd-demo_default\", so it stays"),
            "{text}"
        );
        assert!(text.contains("wd: error: > wd-demo-dev-1\n"), "{text}");
        assert!(text.contains("wd: error: > other thing\n"), "{text}");
    }
    assert!(host.calls_of("network rm").is_empty());
}

#[test]
fn a_listed_network_with_another_name_is_ignored() {
    let host = Host::new("net-other-name");
    host.workspace("demo");
    host.answers(
        "network-ls",
        "",
        &format!(
            "{} wd-demo_default2\n{} xwd-demo_default\n",
            full_id("abc123def456"),
            full_id("def456abc123")
        ),
        0,
    );
    host.passes(&["demo"]);
    assert!(host.calls_of("network inspect").is_empty());
    assert!(host.calls_of("network rm").is_empty());
}

#[test]
fn several_networks_are_all_judged_before_one_is_removed() {
    let host = Host::new("net-several");
    host.workspace("demo");
    host.own_network("abc123def456", &[]);
    let workdir = host.workdir("demo").to_string_lossy().into_owned();
    host.network(
        2,
        "def456abc123",
        [&workdir, "github.com/me/control", "other"],
        &[],
    );
    let text = host.stops(&["demo"]);
    assert!(text.contains("wd: error: > def456abc123 wd.name"), "{text}");
    assert!(!text.contains("> abc123def456"), "{text}");
    assert!(host.calls_of("network rm").is_empty());
}

#[test]
fn of_several_networks_only_those_of_this_root_are_removed() {
    let host = Host::new("net-several-places");
    host.workspace("demo");
    host.own_network("abc123def456", &[]);
    host.network(
        2,
        "def456abc123",
        [ELSEWHERE, "github.com/me/control", "demo"],
        &[],
    );
    let text = host.passes(&["demo"]);
    assert!(text.contains("wd: > def456abc123 "), "{text}");
    assert_eq!(host.calls_of("network rm"), ["network rm abc123def456"]);
}

#[test]
fn a_network_id_that_is_not_a_full_lowercase_hexadecimal_id_is_never_given_to_docker() {
    for (test, bad) in [
        ("option", "--all".to_owned()),
        ("short", "abc123def456".to_owned()),
        ("upper", full_id("abc123def456").to_uppercase()),
    ] {
        let host = Host::new(&format!("net-bad-id-{test}"));
        host.workspace("demo");
        host.answers("network-ls", "", &format!("{bad} wd-demo_default\n"), 0);
        let text = host.stops(&["demo"]);
        assert!(
            error_line(&text).contains("docker network ls printed lines that wd cannot read"),
            "{test}: {text}"
        );
        assert!(host.calls_of("network inspect").is_empty(), "{test}");
    }
}

#[test]
fn an_inspect_of_another_id_or_name_than_the_listed_one_stops_down_before_a_removal() {
    let id = full_id("abc123def456");
    let other = full_id("def456abc123");
    for (test, line) in [
        ("id", format!("{other} wd-demo_default x x x\n")),
        ("name", format!("{id} wd-other_default x x x\n")),
    ] {
        let host = Host::new(&format!("net-inspect-mismatch-{test}"));
        host.workspace("demo");
        host.own_network("abc123def456", &[]);
        host.inspected(1, &line);
        let text = host.stops(&["demo"]);
        assert!(
            error_line(&text).contains("docker network inspect printed lines that wd cannot read"),
            "{test}: {text}"
        );
        assert!(
            text.contains("was inspected for the listed network"),
            "{test}: {text}"
        );
        assert!(host.calls_of("network rm").is_empty(), "{test}");
    }
}

#[test]
fn an_inspect_that_wd_cannot_read_stops_down() {
    let host = Host::new("net-unreadable");
    host.workspace("demo");
    host.own_network("abc123def456", &[]);
    host.inspected(1, &format!("{} only+two fields\n", full_id("abc123def456")));
    let text = host.stops(&["demo"]);
    assert!(error_line(&text).contains("cannot read"), "{text}");
    assert!(host.calls_of("network rm").is_empty());
}

#[test]
fn a_failing_network_call_stops_down_and_says_what_to_do() {
    for (key, call) in [
        ("network-ls", "network ls"),
        ("network-inspect", "network inspect"),
        ("network-rm", "network rm"),
    ] {
        let host = Host::new(&format!("net-fails-{key}"));
        host.workspace("demo");
        host.own_network("abc123def456", &[]);
        host.answers(
            key,
            "denied\n",
            &fs::read_to_string(host.dir.join(format!("answers/{key}.stdout"))).unwrap_or_default(),
            1,
        );
        if key == "network-inspect" {
            fs::remove_file(host.dir.join("answers/network-inspect.stdout.1")).unwrap();
        }
        let text = host.stops(&["demo"]);
        let text: String = text
            .lines()
            .filter(|line| line.starts_with("wd: error: "))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(
            text,
            format!(
                "wd: error: docker {call} failed: docker ended with exit status: 1; what wd down removed before stays removed, so fix the cause and run wd down again\nwd: error: its message:\nwd: error: > denied\n"
            ),
            "{key}"
        );
    }
}
