// These tests run the built binary with fake docker and devcontainer executables, where the fake devcontainer runs the binary again as wd in the container, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const WD: &str = env!("CARGO_BIN_EXE_wd");
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const WORKSPACE_YAML: &str = "name: demo\ncontrol: control\nagent: claude\nrepos:\n  - name: control\n    url: https://github.com/me/control.git\n    default_ref: branch:main\n";
/// The most that the end of a session takes, which has a grace period before SIGKILL.
const LONGEST_END: Duration = Duration::from_secs(20);

/// The fake `devcontainer`. It logs each `exec`, and runs the command as the leader of a session, as docker does, with the binary under test in place of wd of the container. With the file `watch-fails` the watch ends without success. With the file `old` it answers as a wd that has no `internal exec`.
const DEVCONTAINER: &str = r#"#!/bin/sh
dir=@DIR@
PATH='@PATH@'
{
  echo "call: $(pwd)"
  echo "project: ${COMPOSE_PROJECT_NAME-unset}"
  for arg in "$@"; do echo "arg: $arg"; done
  env | grep -E '^GIT_' | sort | sed 's/^/env: /'
} >>"$dir/exec.log"
if test -e "$dir/old"; then
  echo 'wd: error: unknown verb "exec" of wd internal' >&2
  exit 1
fi
shift 7
unset WD_ROOT
export WD_WORKSPACE=demo WD_TEST_WORKSPACES="$dir/container"
if test "$3" = --watch; then
  if test -e "$dir/watch-fails"; then @WD@ "$@"; exit 1; fi
  exec @WD@ "$@"
fi
exec setsid -w @WD@ "$@"
"#;

const DOCKER: &str = "#!/bin/sh\nif test \"$1\" = ps; then /bin/cat @DIR@/docker-ps; fi\n";

/// A host with the workspace `demo`, whose container has the instance `work`.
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
        let dir = std::env::temp_dir().join(format!("wd-exec-{}-{test}", std::process::id()));
        let host = Host { dir };
        for sub in ["home", "fakebin", "container/demo/.wd"] {
            fs::create_dir_all(host.dir.join(sub)).unwrap();
        }
        for (name, script) in [("devcontainer", DEVCONTAINER), ("docker", DOCKER)] {
            let script = script
                .replace("@DIR@", host.dir.to_str().unwrap())
                .replace("@PATH@", &std::env::var("PATH").unwrap())
                .replace("@WD@", WD);
            write_executable(&host.dir.join("fakebin").join(name), &script);
        }
        let workdir = host.workdir();
        fs::create_dir_all(&workdir).unwrap();
        fs::write(
            workdir.join("compose.yaml"),
            format!(
                "name: \"wd-demo\"\nservices:\n  dev:\n    labels:\n      wd.control: \"github.com/me/control\"\n      wd.name: \"demo\"\n      wd.identity: \"me\"\n      wd.repos: \"control\"\n      wd.hash: \"{HASH}\"\n"
            ),
        )
        .unwrap();
        host.running("");
        fs::write(
            host.dir.join("container/demo/.wd/workspace.yaml"),
            WORKSPACE_YAML,
        )
        .unwrap();
        host.git(&["init", "-q", "--bare", "repos/control.git"]);
        host.git(&[
            "--git-dir=repos/control.git",
            "remote",
            "add",
            "origin",
            "https://github.com/me/control.git",
        ]);
        let tree = host.git(&["--git-dir=repos/control.git", "mktree"]);
        let commit = host.git(&["--git-dir=repos/control.git", "commit-tree", &tree]);
        host.git(&[
            "--git-dir=repos/control.git",
            "worktree",
            "add",
            "-q",
            "--detach",
            "instances/work/repos/control",
            &commit,
        ]);
        host
    }

    fn workdir(&self) -> PathBuf {
        self.dir.join("root/workspaces/demo/.devcontainer")
    }

    /// The directory of the instance `work` in the container.
    fn instance(&self) -> PathBuf {
        self.dir.join("container/demo/instances/work")
    }

    /// Git in the workspace of the container, whose output is given without its last newline.
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(self.dir.join("container/demo"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(
                ["AUTHOR", "COMMITTER"]
                    .into_iter()
                    .flat_map(|who| [(who, "NAME"), (who, "EMAIL")])
                    .map(|(who, what)| (format!("GIT_{who}_{what}"), "me")),
            )
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", stderr(&out));
        stdout(&out).trim_end().to_owned()
    }

    /// A running container of the workspace, with `agent` as its label `wd.agent`.
    fn running(&self, agent: &str) {
        fs::write(
            self.dir.join("docker-ps"),
            format!(
                "0a1b running {} github.com%2Fme%2Fcontrol demo me control {HASH} {agent}\n",
                self.workdir().to_str().unwrap().replace('/', "%2F")
            ),
        )
        .unwrap();
    }

    /// `wd exec` with only HOME, PATH and WD_ROOT set; add or remove variables on the result.
    fn command(&self, args: &[&str]) -> Command {
        // A background job of a script ignores SIGINT, which wd would inherit.
        let mut command = Command::new("/usr/bin/env");
        command
            .args(["--default-signal=INT,HUP", WD, "exec"])
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", self.dir.join("fakebin"))
            .env("WD_ROOT", self.dir.join("root"))
            .stdin(Stdio::null());
        command
    }

    /// Runs `command` in the instance `work`.
    fn exec(&self, command: &[&str]) -> Output {
        self.command(&[&["demo", "work", "--"], command].concat())
            .output()
            .unwrap()
    }

    /// The line that `wd exec` writes when it stops.
    fn stops(&self, args: &[&str]) -> String {
        let out = self.command(args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        stderr(&out)
    }

    fn log(&self) -> String {
        fs::read_to_string(self.dir.join("exec.log")).unwrap_or_default()
    }

    /// `wd internal exec` as it is typed in the container.
    fn internal(&self, args: &[&str]) -> Command {
        let mut command = Command::new(WD);
        command
            .args(["internal", "exec"])
            .args(args)
            .current_dir(&self.dir)
            .env("WD_WORKSPACE", "demo")
            .env("WD_TEST_WORKSPACES", self.dir.join("container"))
            .stdin(Stdio::null());
        command
    }

    /// The process IDs that a command wrote to the file `pids` of the instance, once there are `count`.
    fn pids(&self, count: usize) -> Vec<String> {
        let path = self.instance().join("pids");
        wait("the process IDs", || {
            fs::read_to_string(&path)
                .is_ok_and(|text| text.ends_with('\n') && text.split_whitespace().count() == count)
        });
        fs::read_to_string(&path)
            .unwrap()
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }
}

/// Writes an executable file through a child process, since a file that this process holds open for writing can be inherited by a child that another thread forks, and running it then fails with "Text file busy".
#[allow(clippy::unwrap_used)]
fn write_executable(path: &Path, content: &str) {
    let mut child = Command::new("sh")
        .args(["-c", "cat >\"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(content.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[allow(clippy::unwrap_used)]
fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

#[allow(clippy::unwrap_used)]
fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !done() {
        assert!(begin.elapsed() < LONGEST_END, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn is_running(pid: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| !stat.contains(") Z "))
}

#[allow(clippy::unwrap_used)]
fn send(signal: &str, child: &Child) {
    let status = Command::new("sh")
        .args(["-c", "kill -s \"$0\" \"$1\"", signal])
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn a_command_gets_its_arguments_unchanged_in_the_directory_of_the_instance() {
    let host = Host::new("arguments");
    let given = [
        "1e5",
        "007",
        "",
        "--",
        "-x",
        "=a",
        "a  b",
        "q'\"$HOME\\",
        "a\nb",
        "日本",
        "--watched",
    ];
    for agent in ["", "none"] {
        host.running(agent);
        let script = "pwd; printf '[%s]' \"$PWD\" \"$@\"";
        let out = host.exec(&[&["sh", "-c", script, "sh"], given.as_slice()].concat());
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(out.stderr.is_empty(), "{}", stderr(&out));
        let dir = host.instance().display().to_string();
        let args: String = given.iter().map(|arg| format!("[{arg}]")).collect();
        assert_eq!(stdout(&out), format!("{dir}\n[{dir}]{args}"));
    }
}

#[test]
fn the_calls_of_devcontainer_are_like_those_of_the_other_commands() {
    let host = Host::new("calls");
    let out = host
        .command(&["demo", "work", "--", "true"])
        .env("GIT_DIR", "/nowhere")
        .env("COMPOSE_PROJECT_NAME", "other")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let log = host.log();
    let calls: Vec<&str> = log.split("call: ").skip(1).collect();
    assert_eq!(calls.len(), 2, "{log}");
    let workdir = host.workdir();
    let head = format!(
        "{}\nproject: wd-demo\narg: exec\narg: --workspace-folder\narg: {}\narg: --config\narg: {}\narg: --\narg: /usr/local/wd/wd\narg: internal\narg: exec\n",
        workdir.display(),
        workdir.parent().unwrap().display(),
        workdir.join("devcontainer.json").display()
    );
    assert_eq!(calls[0], format!("{head}arg: --watch\n"));
    let rest = calls[1].strip_prefix(&head).unwrap();
    let rest = rest.strip_prefix("arg: --watched\narg: wd-exec-").unwrap();
    assert!(
        rest.ends_with("\narg: =work\narg: --\narg: =true\n"),
        "{rest}"
    );
}

#[test]
fn the_status_is_that_of_the_command() {
    let host = Host::new("status");
    for (script, status) in [("exit 0", 0), ("exit 7", 7), ("kill -KILL $$", 137)] {
        let out = host.exec(&["sh", "-c", script]);
        assert_eq!(out.status.code(), Some(status), "{script}");
        assert!(out.stderr.is_empty(), "{}", stderr(&out));
    }
    let out = host.exec(&["no-such-command"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("wd: error: cannot run \"no-such-command\": "),
        "{}",
        stderr(&out)
    );
}

#[test]
fn the_standard_streams_are_those_of_the_command() {
    let host = Host::new("streams");
    let mut child = host
        .command(&["demo", "work", "--", "sh", "-c", "cat; echo error >&2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"a\n\x00\xff")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"a\n\x00\xff");
    assert_eq!(out.stderr, b"error\n");
}

#[test]
fn a_command_goes_on_after_its_standard_input_ended() {
    let host = Host::new("input_ended");
    let out = host.exec(&["sh", "-c", "cat; sleep 0.5; echo done"]);
    assert_eq!(stdout(&out), "done\n");
}

#[test]
fn a_job_in_the_background_ends_with_the_command() {
    let host = Host::new("background");
    let out = host.exec(&["sh", "-c", "sleep 300 >/dev/null 2>&1 & echo $! >pids"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!is_running(&host.pids(1)[0]));
}

#[test]
fn a_process_of_another_session_goes_on() {
    let host = Host::new("other_session");
    let out = host.exec(&[
        "sh",
        "-c",
        "setsid sh -c 'echo $$ >pids; exec sleep 300' >/dev/null 2>&1 & until test -s pids; do sleep 0.01; done",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let pid = &host.pids(1)[0];
    assert!(is_running(pid));
    assert!(
        Command::new("sh")
            .args(["-c", "kill \"$0\"", pid])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn every_process_of_the_session_ends_when_wd_is_stopped() {
    for signal in ["TERM", "KILL", "HUP", "INT"] {
        for piped in [false, true] {
            let host = Host::new(&format!("stopped_{signal}_{piped}"));
            let script = "sleep 300 & echo $$ $! >pids; wait";
            let mut child = host
                .command(&["demo", "work", "--", "sh", "-c", script])
                .stdin(if piped { Stdio::piped() } else { Stdio::null() })
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let pids = host.pids(2);
            assert!(pids.iter().all(|pid| is_running(pid)));
            send(signal, &child);
            // The pipe stays open, so that only the end of wd can end the command.
            let input = child.stdin.take();
            let mut status = None;
            wait("the end of wd", || {
                status = child.try_wait().unwrap();
                status.is_some()
            });
            assert!(status.unwrap().signal().is_some());
            wait("the end of the session", || {
                !pids.iter().any(|pid| is_running(pid))
            });
            drop(input);
        }
    }
}

#[test]
fn a_process_that_ignores_sigterm_is_killed() {
    let host = Host::new("ignores");
    let script = "trap '' TERM; sleep 300 & echo $$ $! >pids; while :; do sleep 1; done";
    let mut child = host
        .command(&["demo", "work", "--", "sh", "-c", script])
        .spawn()
        .unwrap();
    let pids = host.pids(2);
    send("KILL", &child);
    child.wait().unwrap();
    wait("the end of the session", || {
        !pids.iter().any(|pid| is_running(pid))
    });
}

#[test]
fn a_process_gets_sigterm_and_the_time_to_clean_up() {
    let host = Host::new("cleans_up");
    let script = "trap 'sleep 0.3 && echo cleaned >cleaned; exit' TERM; echo $$ >pids; while :; do sleep 0.05; done";
    let mut child = host
        .command(&["demo", "work", "--", "sh", "-c", script])
        .spawn()
        .unwrap();
    let pids = host.pids(1);
    send("KILL", &child);
    child.wait().unwrap();
    wait("the end of the session", || !is_running(&pids[0]));
    assert!(host.instance().join("cleaned").exists());
}

#[test]
fn a_watch_that_fails_is_told_and_the_status_stays() {
    let host = Host::new("watch_fails");
    fs::write(host.dir.join("watch-fails"), "").unwrap();
    let out = host.exec(&["sh", "-c", "exit 7"]);
    assert_eq!(out.status.code(), Some(7));
    assert!(
        stderr(&out).starts_with("wd: wd could not make sure that every process"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_command_waits_for_a_run_that_is_making_its_instance() {
    let host = Host::new("being_made");
    let lock = fs::File::create(host.dir.join("container/demo/.wd/lock")).unwrap();
    lock.lock().unwrap();
    let away = host.dir.join("away");
    fs::rename(host.instance(), &away).unwrap();
    let mut child = host
        .command(&["demo", "work", "--", "echo", "ran"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut told = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(child.stderr.take().unwrap()),
        &mut told,
    )
    .unwrap();
    assert!(
        told.contains("another operation of wd is running"),
        "{told}"
    );
    fs::rename(&away, host.instance()).unwrap();
    drop(lock);
    assert_eq!(stdout(&child.wait_with_output().unwrap()), "ran\n");
}

#[test]
fn an_instance_that_is_absent_or_incomplete_runs_nothing() {
    let host = Host::new("no_instance");
    assert_eq!(
        host.stops(&["demo", "other", "--", "touch", "ran"]),
        "wd: error: there is no instance \"other\", so no command was run\nwd: error: make it with wd new on the host\n"
    );
    assert!(!host.dir.join("container/demo/instances/other").exists());
    fs::remove_dir_all(host.instance().join("repos/control")).unwrap();
    let text = host.stops(&["demo", "work", "--", "touch", "ran"]);
    assert!(
        text.contains("the instance \"work\" is there but is not complete"),
        "{text}"
    );
    assert!(text.contains("the repo \"control\""), "{text}");
    assert!(text.contains("wd exec"), "{text}");
    assert!(!host.instance().join("ran").exists());
}

#[test]
fn a_missing_command_stops_before_anything_runs() {
    let host = Host::new("usage");
    for (args, part) in [
        (&["demo", "work"][..], "needs a command after --"),
        (&["demo", "work", "--"], "needs a command after --"),
        (&["demo", "work", "npm", "test"], "needs a command after --"),
        (&["demo", "work", "ls", "-la"], "needs a command after --"),
        (&["demo"], "needs a command after --"),
        (
            &["demo", "--", "true"],
            "wd exec needs the name of an instance",
        ),
        (&[], "needs a command after --"),
        (&["demo", "work", "-x", "--", "true"], "-x"),
        (
            &["https://github.com/me/control.git", "work", "--", "true"],
            "https://github.com/me/control.git",
        ),
    ] {
        let text = host.stops(args);
        assert!(text.contains(part), "{args:?}: {text}");
    }
    assert_eq!(host.log(), "");
}

#[test]
fn a_shell_as_the_command_opens_in_the_instance_at_a_terminal() {
    let host = Host::new("shell");
    let mut command = Command::new("/usr/bin/script");
    let mut child = command
        .args(["-qec", &format!("{WD} exec demo work -- sh"), "/dev/null"])
        .env("HOME", host.dir.join("home"))
        .env("PATH", host.dir.join("fakebin"))
        .env("WD_ROOT", host.dir.join("root"))
        .env("SHELL", "/bin/sh")
        .env_remove("WD_WORKSPACE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"pwd >where\nexit 7\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(7), "{}", stdout(&out));
    assert_eq!(
        fs::read_to_string(host.instance().join("where")).unwrap(),
        format!("{}\n", host.instance().display())
    );
}

#[test]
fn a_watch_that_cannot_start_shows_what_wd_in_the_container_wrote_and_nothing_runs() {
    let host = Host::new("old");
    fs::write(host.dir.join("old"), "").unwrap();
    let text = host.stops(&["demo", "work", "--", "touch", "ran"]);
    assert!(
        text.starts_with("wd: error: wd internal exec failed with exit status: 1 in the container"),
        "{text}"
    );
    assert!(
        text.contains("> wd: error: unknown verb \"exec\" of wd internal"),
        "{text}"
    );
    assert_eq!(host.log().matches("call: ").count(), 1);
}

#[test]
fn without_a_running_container_nothing_is_called() {
    let host = Host::new("stopped");
    fs::write(host.dir.join("docker-ps"), "").unwrap();
    let text = host.stops(&["demo", "work", "--", "true"]);
    assert!(text.contains("wd up demo"), "{text}");
    assert_eq!(host.log(), "");
}

#[test]
fn inside_the_container_wd_exec_points_to_internal_exec() {
    let host = Host::new("inside");
    let out = host
        .command(&["demo", "work", "--", "true"])
        .env("WD_WORKSPACE", "demo")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("wd internal exec <instance> -- <command>"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn inside_the_container_wd_becomes_the_command() {
    let host = Host::new("becomes");
    let child = host
        .internal(&["work", "--", "sh", "-c", "echo $$; pwd"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        stdout(&out),
        format!("{pid}\n{}\n", host.instance().display())
    );
}

#[test]
fn a_command_whose_watch_is_gone_does_not_start() {
    let host = Host::new("no_watch");
    let out = host
        .internal(&["--watched", "wd-exec-0-0", "=work", "--", "=touch", "=ran"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(&out);
    assert!(text.contains("no command was started"), "{text}");
    assert!(!host.instance().join("ran").exists());
}

#[test]
fn a_command_that_leads_no_session_does_not_join_a_watch() {
    let host = Host::new("no_leader");
    let mut watch = host
        .internal(&["--watch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut socket = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(watch.stdout.take().unwrap()),
        &mut socket,
    )
    .unwrap();
    let out = host
        .internal(&[
            "--watched",
            socket.trim_end(),
            "=work",
            "--",
            "=touch",
            "=ran",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(!host.instance().join("ran").exists());
    drop(watch.stdin.take());
    assert!(watch.wait().unwrap().success());
}
