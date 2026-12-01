// These tests run the built binary and real git as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::Write;
#[cfg(debug_assertions)]
use std::io::{BufRead, BufReader};
#[cfg(debug_assertions)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
#[cfg(debug_assertions)]
use std::sync::{Arc, Mutex};

const WD: &str = env!("CARGO_BIN_EXE_wd");

/// A directory of its own, with a HOME and a git that reads no configuration of the machine.
struct Scratch {
    dir: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A leftover in the temporary directory is harmless, so a failure is not reported.
        #[allow(clippy::let_underscore_must_use)]
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[allow(clippy::unwrap_used)]
impl Scratch {
    fn new(test: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("wd-internal-{}-{test}", std::process::id()));
        fs::create_dir_all(dir.join("home")).unwrap();
        Scratch { dir }
    }

    fn path(&self, sub: &str) -> PathBuf {
        self.dir.join(sub)
    }

    /// Git with the author and the committer set, in `cwd`.
    fn git_command(&self, cwd: &Path) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(cwd)
            .env("HOME", self.path("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com");
        command
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Output {
        self.git_command(cwd).args(args).output().unwrap()
    }

    fn git_ok(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self.git(cwd, args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

fn wd_with(args: &[&str], workspace: Option<&str>, stdin: &[u8]) -> Output {
    let env: Vec<(&str, &str)> = workspace
        .map(|name| ("WD_WORKSPACE", name))
        .into_iter()
        .collect();
    wd_env(args, &env, stdin)
}

/// Runs wd with exactly the WD_ variables of `env`, whatever the test runs under.
#[allow(clippy::unwrap_used)]
fn wd_env(args: &[&str], env: &[(&str, &str)], stdin: &[u8]) -> Output {
    let mut command = Command::new(WD);
    command
        .args(args)
        .env_remove("WD_WORKSPACE")
        .env_remove("WD_IDENTITY")
        .env_remove("WD_TOKEN_REPOS")
        .env_remove("WD_TEST_TOKEN_SOCKET")
        .env_remove("GH_TOKEN")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    // A wd that stops before it reads its input closes the pipe, which is no failure of the test.
    #[allow(clippy::let_underscore_must_use)]
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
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
fn stderr_of(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

#[test]
fn an_internal_verb_on_the_host_stops_naming_the_verb() {
    let out = wd_with(
        &["internal", "pre-push", "origin", "https://github.com/o/r"],
        None,
        b"",
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(
        stderr_of(&out),
        "wd: error: `wd internal pre-push` runs only inside the container, but WD_WORKSPACE is not set, which marks the host; do not run it on the host\n"
    );
}

#[test]
fn an_internal_verb_stops_when_workspace_is_not_a_canonical_name() {
    for value in ["", "Demo", "a b"] {
        let out = wd_with(&["internal", "pre-push", "origin", "u"], Some(value), b"");
        assert_eq!(out.status.code(), Some(1), "{value:?}");
        let stderr = stderr_of(&out);
        assert!(
            stderr.starts_with("wd: error: WD_WORKSPACE is not usable: "),
            "{stderr}"
        );
        assert!(stderr.contains("wd down and then wd up"), "{stderr}");
    }
}

#[test]
fn an_unknown_or_missing_verb_stops_on_the_host_and_in_the_container() {
    for workspace in [None, Some("demo")] {
        let out = wd_with(&["internal", "frobnicate"], workspace, b"");
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(
            stderr_of(&out),
            "wd: error: unknown verb \"frobnicate\" of wd internal\n"
        );
        let out = wd_with(&["internal"], workspace, b"");
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(stderr_of(&out), "wd: error: missing verb of wd internal\n");
    }
}

#[test]
fn host_commands_stop_in_the_container_and_commands_for_anywhere_do_not() {
    for value in ["demo", ""] {
        let out = wd_with(&["up", "demo"], Some(value), b"");
        assert_eq!(out.status.code(), Some(1));
        assert!(
            stderr_of(&out).starts_with("wd: error: `wd up` runs only on the host"),
            "{value:?}"
        );
    }
    let out = wd_with(
        &["validate", "/nonexistent/workspace.yaml"],
        Some("demo"),
        b"",
    );
    assert!(
        stderr_of(&out).starts_with("wd: error: cannot read"),
        "{}",
        stderr_of(&out)
    );
}

/// A copy of the shell file `name` of the kit in the scratch directory, that runs the wd under test where the kit runs `/usr/local/wd/wd`.
#[allow(clippy::unwrap_used)]
fn shipped(scratch: &Scratch, name: &str, wd: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kit")
        .join(name);
    let text = fs::read_to_string(source).unwrap();
    assert!(text.contains("/usr/local/wd/wd"), "{name}");
    let copy = scratch.path("shipped").join(name);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    write_executable(&copy, &text.replace("/usr/local/wd/wd", wd));
    copy
}

/// A remote, and a shared bare repo of it with a worktree, set up as `internal up` does and with the hook of wd.
struct Pushing {
    scratch: Scratch,
    origin: PathBuf,
    bare: PathBuf,
    worktree: PathBuf,
}

#[allow(clippy::unwrap_used)]
impl Pushing {
    fn new(test: &str) -> Pushing {
        let scratch = Scratch::new(test);
        let origin = scratch.path("origin.git");
        let seed = scratch.path("seed");
        let bare = scratch.path("shared.git");
        let worktree = scratch.path("wt");
        for dir in [&origin, &seed, &bare] {
            fs::create_dir_all(dir).unwrap();
        }
        scratch.git_ok(&origin, &["init", "-q", "--bare", "-b", "main"]);
        scratch.git_ok(&seed, &["init", "-q", "-b", "main"]);
        fs::write(seed.join("f"), "1").unwrap();
        scratch.git_ok(&seed, &["add", "f"]);
        scratch.git_ok(&seed, &["commit", "-q", "-m", "first"]);
        scratch.git_ok(&seed, &["push", "-q", origin.to_str().unwrap(), "main"]);
        scratch.git_ok(&bare, &["init", "-q", "--bare"]);
        scratch.git_ok(
            &bare,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        scratch.git_ok(&bare, &["fetch", "-q", "--prune", "origin"]);
        scratch.git_ok(&bare, &["remote", "set-head", "origin", "-a"]);
        let hooks = shipped(&scratch, "hooks/pre-push", WD)
            .parent()
            .unwrap()
            .to_owned();
        scratch.git_ok(
            &bare,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );
        scratch.git_ok(
            &bare,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "wt/x",
                worktree.to_str().unwrap(),
                "origin/main",
            ],
        );
        fs::write(worktree.join("f"), "2").unwrap();
        scratch.git_ok(&worktree, &["commit", "-q", "-a", "-m", "second"]);
        Pushing {
            scratch,
            origin,
            bare,
            worktree,
        }
    }

    /// `git push` in `cwd`, with the container's marker, which the hook needs.
    fn push(&self, cwd: &Path, refspec: &str) -> Output {
        self.scratch
            .git_command(cwd)
            .env("WD_WORKSPACE", "demo")
            .args(["push", "-q", "origin", refspec])
            .output()
            .unwrap()
    }

    fn origin_has(&self, name: &str) -> bool {
        self.scratch
            .git(&self.origin, &["rev-parse", "-q", "--verify", name])
            .status
            .success()
    }
}

/// A `wd` that shows what it got, for the shell files of the kit to hand over to.
#[allow(clippy::unwrap_used)]
fn fake_wd(scratch: &Scratch) -> PathBuf {
    let path = scratch.path("fake-wd");
    let script = "#!/bin/sh
printf 'args:'
for arg in \"$@\"; do printf ' [%s]' \"$arg\"; done
printf '\\nenv:%s\\nstdin:' \"$WD_PROBE\"
cat
exit \"${WD_EXIT:-0}\"
";
    write_executable(&path, script);
    path
}

#[test]
fn each_shell_file_of_the_kit_hands_arguments_input_environment_and_exit_code_to_wd() {
    let scratch = Scratch::new("kit");
    let fake = fake_wd(&scratch);
    for (name, verb) in [
        ("git-credential-wd", "credential"),
        ("gh", "gh"),
        ("hooks/pre-push", "pre-push"),
    ] {
        let script = shipped(&scratch, name, fake.to_str().unwrap());
        for code in ["0", "1", "9"] {
            let mut child = Command::new(&script)
                .args(["get", "", "a b", "--help", "$HOME"])
                .env("WD_PROBE", "probe")
                .env("WD_EXIT", code)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(b"in\n").unwrap();
            let out = child.wait_with_output().unwrap();
            assert_eq!(out.status.code(), code.parse().ok(), "{name}");
            assert_eq!(
                String::from_utf8(out.stdout).unwrap(),
                format!(
                    "args: [internal] [{verb}] [get] [] [a b] [--help] [$HOME]\nenv:probe\nstdin:in\n"
                ),
                "{name}"
            );
        }
    }
}

#[test]
fn a_push_to_another_branch_goes_through_from_a_worktree_and_from_the_bare() {
    let p = Pushing::new("pass");
    let out = p.push(&p.worktree, "HEAD:wt/x");
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(p.origin_has("refs/heads/wt/x"));
    let out = p.push(&p.bare, "wt/x:refs/heads/adr/y");
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(p.origin_has("refs/heads/adr/y"));
    let out = p.push(&p.worktree, "HEAD:refs/tags/v1");
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(p.origin_has("refs/tags/v1"));
}

#[test]
fn a_push_to_the_branch_of_origin_head_is_refused_in_each_form() {
    let p = Pushing::new("refuse");
    for (cwd, refspec) in [
        (&p.worktree, "HEAD:main"),
        (&p.worktree, "HEAD:refs/heads/main"),
        (&p.worktree, "wt/x:main"),
        (&p.worktree, "+HEAD:main"),
        (&p.worktree, ":main"),
        (&p.bare, "wt/x:main"),
    ] {
        let out = p.push(cwd, refspec);
        assert_eq!(out.status.code(), Some(1), "{refspec}");
        let stderr = stderr_of(&out);
        assert!(
            stderr.contains(
                "wd: error: refusing to push to the branch \"main\" of \"origin\", which origin/HEAD points to; push a branch of your own and open a pull request\n"
            ),
            "{refspec}: {stderr}"
        );
    }
    let main = p.scratch.git_ok(&p.origin, &["rev-parse", "main"]);
    let first = p.scratch.git_ok(&p.bare, &["rev-parse", "origin/main"]);
    assert_eq!(main, first);
}

#[test]
fn one_refused_ref_stops_the_whole_push() {
    let p = Pushing::new("whole");
    let out = p
        .scratch
        .git_command(&p.worktree)
        .env("WD_WORKSPACE", "demo")
        .args(["push", "-q", "--atomic", "origin", "HEAD:wt/x", "HEAD:main"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(!p.origin_has("refs/heads/wt/x"));
}

#[test]
fn the_protected_branch_is_the_one_origin_head_points_to() {
    let p = Pushing::new("follows");
    let seed = p.scratch.path("seed");
    p.scratch.git_ok(
        &seed,
        &["push", "-q", p.origin.to_str().unwrap(), "main:develop"],
    );
    p.scratch
        .git_ok(&p.origin, &["symbolic-ref", "HEAD", "refs/heads/develop"]);
    p.scratch
        .git_ok(&p.bare, &["fetch", "-q", "--prune", "origin"]);
    p.scratch
        .git_ok(&p.bare, &["remote", "set-head", "origin", "-a"]);
    let out = p.push(&p.worktree, "HEAD:main");
    assert!(out.status.success(), "{}", stderr_of(&out));
    let out = p.push(&p.worktree, "HEAD:develop");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr_of(&out).contains("the branch \"develop\" of \"origin\""));
}

#[test]
fn a_push_is_refused_when_origin_head_is_not_set() {
    let p = Pushing::new("unset");
    p.scratch.git_ok(
        &p.bare,
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    let out = p.push(&p.worktree, "HEAD:wt/x");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_of(&out).contains(
            "wd: error: cannot tell the protected branch, so no push is allowed: refs/remotes/origin/HEAD is not set; run wd up"
        ),
        "{}",
        stderr_of(&out)
    );
    assert!(!p.origin_has("refs/heads/wt/x"));
}

#[test]
fn a_push_with_git_dir_is_judged_by_that_repo_and_not_by_the_working_directory() {
    let p = Pushing::new("gitdir");
    let other = p.scratch.path("other");
    fs::create_dir_all(&other).unwrap();
    p.scratch.git_ok(&other, &["init", "-q", "-b", "main"]);
    p.scratch.git_ok(
        &other,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ],
    );
    let git_dir = format!("--git-dir={}", p.bare.display());
    let push = |refspec: &str| {
        p.scratch
            .git_command(&other)
            .env("WD_WORKSPACE", "demo")
            .args([git_dir.as_str(), "push", "-q", "origin", refspec])
            .output()
            .unwrap()
    };
    let out = push("wt/x:refs/heads/main");
    assert_eq!(out.status.code(), Some(1), "{}", stderr_of(&out));
    assert!(stderr_of(&out).contains("the branch \"main\" of \"origin\""));
    let out = push("wt/x:refs/heads/develop");
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(p.origin_has("refs/heads/develop"));
}

#[test]
fn a_push_is_refused_when_origin_head_does_not_point_to_a_branch_of_origin() {
    let p = Pushing::new("outside");
    p.scratch.git_ok(
        &p.bare,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/heads/main",
        ],
    );
    let out = p.push(&p.worktree, "HEAD:wt/x");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_of(&out).contains(
            "wd: error: cannot tell the protected branch, so no push is allowed: refs/remotes/origin/HEAD does not point to a branch of origin; run wd up"
        ),
        "{}",
        stderr_of(&out)
    );
    assert!(!p.origin_has("refs/heads/wt/x"));
}

#[test]
fn the_hook_stops_without_its_repo_or_when_git_cannot_read_it() {
    let p = Pushing::new("nogitdir");
    let run = |git_dir: Option<&Path>| {
        let mut command = Command::new(WD);
        command
            .args(["internal", "pre-push", "origin", "u"])
            .current_dir(&p.worktree)
            .env("WD_WORKSPACE", "demo")
            .env_remove("GIT_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = git_dir {
            command.env("GIT_DIR", dir);
        }
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"refs/heads/a 1 refs/heads/b 0\n")
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let out = run(None);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_of(&out)
            .contains("so no push is allowed: GIT_DIR is not set, which git sets for a hook;"),
        "{}",
        stderr_of(&out)
    );
    let missing = p.scratch.path("missing.git");
    let out = run(Some(&missing));
    assert_eq!(out.status.code(), Some(1));
    let stderr = stderr_of(&out);
    assert!(
        stderr.contains("git failed to read refs/remotes/origin/HEAD (exit status: 128): fatal: not a git repository"),
        "{stderr}"
    );
    assert!(
        stderr.contains("check that the repo of the hook is intact"),
        "{stderr}"
    );
    assert_eq!(run(Some(&p.bare)).status.code(), Some(0));
}

#[test]
fn the_hook_reads_lines_of_four_fields_and_nothing_else() {
    let p = Pushing::new("lines");
    let run = |input: &[u8]| {
        let mut command = Command::new(WD);
        command
            .args(["internal", "pre-push", "origin", "u"])
            .current_dir(&p.worktree)
            .env("WD_WORKSPACE", "demo")
            .env("GIT_DIR", &p.bare)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    assert_eq!(run(b"").status.code(), Some(0));
    assert_eq!(
        run(b"refs/heads/a 1 refs/heads/b 0\n").status.code(),
        Some(0)
    );
    let out = run(b"refs/heads/a 1 refs/heads/main 0\n");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        run(b"HEAD@{1 minute ago} 1 refs/heads/b 0\n").status.code(),
        Some(0)
    );
    assert_eq!(
        run(b"HEAD@{1 minute ago} 1 refs/heads/main 0\n")
            .status
            .code(),
        Some(1)
    );
    let out = run(b"garbage\n");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_of(&out).contains("which is not <local ref> <local SHA> <remote ref> <remote SHA>")
    );
}

#[test]
fn the_hook_needs_both_arguments_and_no_more() {
    for args in [
        &["internal", "pre-push"][..],
        &["internal", "pre-push", "origin"],
        &["internal", "pre-push", "origin", "u", "x"],
    ] {
        let out = wd_with(args, Some("demo"), b"");
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(stderr_of(&out).starts_with("wd: error: "), "{args:?}");
    }
}

#[cfg(debug_assertions)]
const TOKEN: &str = "ghs_tok123";

#[cfg(debug_assertions)]
/// A token socket that answers each connection with `answer` and records the request lines, from a thread that outlives the test.
#[allow(clippy::unwrap_used)]
fn fake_issuer(socket: &Path, answer: &str) -> Arc<Mutex<Vec<String>>> {
    let requests: Arc<Mutex<Vec<String>>> = Arc::default();
    let listener = UnixListener::bind(socket).unwrap();
    let seen = Arc::clone(&requests);
    let answer = answer.to_owned();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            seen.lock().unwrap().push(line);
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    requests
}

#[cfg(debug_assertions)]
#[allow(clippy::unwrap_used)]
fn lines_of(requests: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    requests.lock().unwrap().clone()
}

#[cfg(debug_assertions)]
fn ok_answer() -> String {
    format!("ok {TOKEN} 2026-01-01T00:00:00Z\n")
}

#[cfg(debug_assertions)]
const GITHUB: &[u8] = b"protocol=https\nhost=github.com\n\n";

#[cfg(debug_assertions)]
/// The environment of a container whose token socket is `socket`.
fn container(socket: &str) -> Vec<(&str, &str)> {
    vec![
        ("WD_WORKSPACE", "demo"),
        ("WD_IDENTITY", "bot"),
        ("WD_TOKEN_REPOS", "autopilot-sandbox wd"),
        ("WD_TEST_TOKEN_SOCKET", socket),
    ]
}

#[cfg(debug_assertions)]
#[allow(clippy::unwrap_used)]
fn run_credential(op: &str, env: &[(&str, &str)], stdin: &[u8]) -> Output {
    wd_env(&["internal", "credential", op], env, stdin)
}

#[cfg(debug_assertions)]
#[test]
fn get_answers_github_over_https_with_a_token_for_the_repos_of_the_workspace() {
    let scratch = Scratch::new("cred-get");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let socket = socket.to_str().unwrap();
    let out = run_credential(
        "get",
        &container(socket),
        b"protocol=https\nhost=github.com\nusername=old\n\n",
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("username=x-access-token\npassword={TOKEN}\n")
    );
    assert!(out.stderr.is_empty());
    assert_eq!(lines_of(&requests), ["token bot autopilot-sandbox wd\n"]);
}

#[cfg(debug_assertions)]
#[test]
fn get_for_anything_else_prints_nothing_and_asks_nobody() {
    let scratch = Scratch::new("cred-other");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let socket = socket.to_str().unwrap();
    for input in [
        &b"protocol=http\nhost=github.com\n\n"[..],
        b"protocol=https\nhost=example.com\n\n",
        b"protocol=ssh\nhost=github.com\n\n",
        b"\n",
        b"",
    ] {
        let out = run_credential("get", &container(socket), input);
        assert_eq!(out.status.code(), Some(0), "{input:?}");
        assert!(out.stdout.is_empty(), "{input:?}");
        assert!(out.stderr.is_empty(), "{input:?}");
    }
    assert!(lines_of(&requests).is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn store_erase_and_an_unknown_operation_are_ignored() {
    let scratch = Scratch::new("cred-ignored");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let socket = socket.to_str().unwrap();
    for op in ["store", "erase", "capability", "GET"] {
        let input = b"protocol=https\nhost=github.com\nusername=x\npassword=y\n\n";
        let out = run_credential(op, &container(socket), input);
        assert_eq!(out.status.code(), Some(0), "{op}");
        assert!(out.stdout.is_empty(), "{op}");
        assert!(out.stderr.is_empty(), "{op}");
    }
    assert!(lines_of(&requests).is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn the_operation_is_required_and_alone() {
    for args in [
        &["internal", "credential"][..],
        &["internal", "credential", "get", "extra"],
        &["internal", "credential", "--get"],
    ] {
        let out = wd_env(args, &[("WD_WORKSPACE", "demo")], GITHUB);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
        assert!(stderr_of(&out).starts_with("wd: error: "), "{args:?}");
    }
    let out = wd_env(
        &["internal", "credential"],
        &[("WD_WORKSPACE", "demo")],
        b"",
    );
    assert_eq!(
        stderr_of(&out),
        "wd: error: missing operation of the credential helper; git gives get, store or erase\n"
    );
}

#[cfg(debug_assertions)]
#[test]
fn get_without_a_usable_identity_or_repos_stops_before_asking() {
    let scratch = Scratch::new("cred-env");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let socket = socket.to_str().unwrap();
    let without = |name: &str| -> Vec<(&str, &str)> {
        container(socket)
            .into_iter()
            .filter(|(key, _)| *key != name)
            .collect()
    };
    let with = |name: &'static str, value: &'static str| -> Vec<(&str, &str)> {
        let mut env = without(name);
        env.push((name, value));
        env
    };
    for (env, expected) in [
        (without("WD_IDENTITY"), "WD_IDENTITY is not set; "),
        (
            with("WD_IDENTITY", "Bot"),
            "WD_IDENTITY \"Bot\" is not a canonical name",
        ),
        (
            with("WD_IDENTITY", ""),
            "WD_IDENTITY \"\" is not a canonical name",
        ),
        (without("WD_TOKEN_REPOS"), "WD_TOKEN_REPOS is not set; "),
        (with("WD_TOKEN_REPOS", ""), "WD_TOKEN_REPOS has no repo; "),
        (
            with("WD_TOKEN_REPOS", " \n"),
            "WD_TOKEN_REPOS has no repo; ",
        ),
        (
            with("WD_TOKEN_REPOS", "ok a/b"),
            "WD_TOKEN_REPOS has \"a/b\", which is not a repo name",
        ),
        (
            with("WD_TOKEN_REPOS", "ok\u{b}\n x"),
            "WD_TOKEN_REPOS has \"ok\\u{b}\", which is not a repo name",
        ),
    ] {
        let out = run_credential("get", &env, GITHUB);
        assert_eq!(out.status.code(), Some(1), "{expected}");
        assert!(out.stdout.is_empty());
        let stderr = stderr_of(&out);
        assert!(
            stderr.starts_with(&format!("wd: error: {expected}")),
            "{expected}: {stderr}"
        );
        assert!(
            stderr.contains("run wd down and then wd up on the host"),
            "{stderr}"
        );
    }
    assert!(lines_of(&requests).is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn a_failing_issuer_stops_get_without_showing_a_token() {
    let scratch = Scratch::new("cred-fail");
    let gone = scratch.path("gone.sock");
    let denied = scratch.path("denied.sock");
    fake_issuer(&denied, "err identity is not github-app type: bot\n");
    let garbled = scratch.path("garbled.sock");
    fake_issuer(&garbled, "ok ghs_secret\n");
    for (socket, expected) in [
        (&gone, "cannot connect: No such file or directory"),
        (
            &denied,
            "the issuer answered: identity is not github-app type: bot",
        ),
        (
            &garbled,
            "the answer is neither `ok <token> <expires>` nor `err <reason>`",
        ),
    ] {
        let path = socket.to_str().unwrap();
        let out = run_credential("get", &container(path), GITHUB);
        assert_eq!(out.status.code(), Some(1), "{expected}");
        assert!(out.stdout.is_empty());
        let stderr = stderr_of(&out);
        assert!(
            stderr.starts_with(&format!(
                "wd: error: the token socket \"{path}\" did not issue a token: {expected}"
            )),
            "{stderr}"
        );
        assert!(!stderr.contains("ghs_secret"));
    }
}

#[cfg(debug_assertions)]
/// `git credential fill` for `input` with the shell file of the kit as the helper, without any network.
#[allow(clippy::unwrap_used)]
fn git_fill(scratch: &Scratch, env: &[(&str, &str)], input: &str) -> Output {
    let helper = shipped(scratch, "git-credential-wd", WD);
    let mut command = scratch.git_command(&scratch.dir);
    command
        .args(["credential", "fill"])
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "credential.helper")
        .env("GIT_CONFIG_VALUE_0", &helper)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[cfg(debug_assertions)]
#[test]
fn git_fills_a_github_credential_from_the_helper_and_nothing_for_other_hosts() {
    let scratch = Scratch::new("cred-git");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let socket = socket.to_str().unwrap();
    let out = git_fill(
        &scratch,
        &container(socket),
        "protocol=https\nhost=github.com\npath=o/r.git\n\n",
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("username=x-access-token\n"), "{stdout}");
    assert!(stdout.contains(&format!("password={TOKEN}\n")), "{stdout}");
    assert_eq!(lines_of(&requests), ["token bot autopilot-sandbox wd\n"]);

    let out = git_fill(
        &scratch,
        &container(socket),
        "protocol=https\nhost=example.com\n\n",
    );
    assert_ne!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout.clone()).unwrap();
    assert!(!stdout.contains(TOKEN), "{stdout}");
    assert!(
        stderr_of(&out).contains("terminal prompts disabled"),
        "{}",
        stderr_of(&out)
    );
    assert_eq!(lines_of(&requests).len(), 1);
}

#[cfg(debug_assertions)]
const FAKE_GH: &str = "#!/bin/sh
printf 'args:'
for arg in \"$@\"; do printf ' [%s]' \"$arg\"; done
printf '\\n'
printf 'token:%s\\n' \"${GH_TOKEN-unset}\"
printf 'stdin:'
cat
printf 'to stderr\\n' >&2
exit \"${FAKE_GH_EXIT:-0}\"
";

#[cfg(debug_assertions)]
/// A directory with a `gh` that shows what it got, for the PATH of a test.
#[allow(clippy::unwrap_used)]
fn fake_gh_dir(scratch: &Scratch, script: &str) -> PathBuf {
    let dir = scratch.path("realbin");
    fs::create_dir_all(&dir).unwrap();
    let gh = dir.join("gh");
    write_executable(&gh, script);
    dir
}

#[cfg(debug_assertions)]
/// A container whose PATH is `path`, which the fake gh needs to find cat, `path` being a directory of the real gh or more.
fn gh_env<'a>(socket: &'a str, path: &'a str) -> Vec<(&'a str, &'a str)> {
    let mut env = container(socket);
    env.push(("PATH", path));
    env
}

#[cfg(debug_assertions)]
/// The PATH of a test with the fake gh first and the system tools behind it.
fn with_system(bin: &Path) -> String {
    format!("{}:/usr/bin:/bin", bin.display())
}

#[cfg(debug_assertions)]
#[allow(clippy::unwrap_used)]
fn run_gh(env: &[(&str, &str)], args: &[&str], stdin: &[u8]) -> Output {
    let mut all = vec!["internal", "gh"];
    all.extend_from_slice(args);
    wd_env(&all, env, stdin)
}

#[cfg(debug_assertions)]
#[test]
fn gh_runs_the_real_gh_with_a_token_and_passes_arguments_input_and_output() {
    let scratch = Scratch::new("gh-token");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let bin = fake_gh_dir(&scratch, FAKE_GH);
    let path = format!("/usr/local/wd:{}", with_system(&bin));
    let env = gh_env(socket.to_str().unwrap(), &path);
    let args = ["--version", "-R", "o/r", "--", "", "a b", "--help", "$HOME"];
    let out = run_gh(&env, &args, b"input\n");
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    assert_eq!(
        String::from_utf8(out.stdout.clone()).unwrap(),
        format!(
            "args: [--version] [-R] [o/r] [--] [] [a b] [--help] [$HOME]\ntoken:{TOKEN}\nstdin:input\n"
        )
    );
    assert_eq!(stderr_of(&out), "to stderr\n");
    assert_eq!(lines_of(&requests), ["token bot autopilot-sandbox wd\n"]);
}

#[cfg(debug_assertions)]
#[test]
fn gh_passes_the_exit_code_of_the_real_gh_through() {
    let scratch = Scratch::new("gh-exit");
    let socket = scratch.path("token.sock");
    fake_issuer(&socket, &ok_answer());
    let bin = fake_gh_dir(&scratch, FAKE_GH);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    for code in ["0", "1", "4", "127"] {
        let mut env = gh_env(socket.to_str().unwrap(), &path);
        env.push(("FAKE_GH_EXIT", code));
        let out = run_gh(&env, &[], b"");
        assert_eq!(out.status.code(), code.parse().ok(), "{code}");
    }
}

#[cfg(debug_assertions)]
#[test]
fn a_token_of_the_token_socket_replaces_the_one_in_the_environment() {
    let scratch = Scratch::new("gh-replace");
    let socket = scratch.path("token.sock");
    fake_issuer(&socket, &ok_answer());
    let bin = fake_gh_dir(&scratch, FAKE_GH);
    let path = with_system(&bin);
    let mut env = gh_env(socket.to_str().unwrap(), &path);
    env.push(("GH_TOKEN", "from-the-environment"));
    let out = run_gh(&env, &[], b"");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(&format!("token:{TOKEN}\n")), "{stdout}");
}

#[cfg(debug_assertions)]
#[test]
fn without_a_token_socket_gh_runs_unchanged_and_asks_nobody() {
    let scratch = Scratch::new("gh-nosocket");
    let bin = fake_gh_dir(&scratch, FAKE_GH);
    let absent = scratch.path("absent.sock");
    let path = with_system(&bin);
    let mut env = gh_env(absent.to_str().unwrap(), &path);
    let out = run_gh(&env, &["auth", "status"], b"");
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "args: [auth] [status]\ntoken:unset\nstdin:"
    );
    env.push(("GH_TOKEN", "mine"));
    let out = run_gh(&env, &[], b"");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("token:mine\n"), "{stdout}");
    let plain = scratch.path("plain");
    fs::write(&plain, "").unwrap();
    let path = with_system(&bin);
    let env = gh_env(plain.to_str().unwrap(), &path);
    let out = run_gh(&env, &[], b"");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("token:unset\n"), "{stdout}");
}

#[cfg(debug_assertions)]
#[test]
fn gh_does_not_run_when_the_issuer_fails() {
    let scratch = Scratch::new("gh-fail");
    let socket = scratch.path("token.sock");
    fake_issuer(&socket, "err no such identity\n");
    let marker = scratch.path("ran");
    let script = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
    let bin = fake_gh_dir(&scratch, &script);
    let path = with_system(&bin);
    let env = gh_env(socket.to_str().unwrap(), &path);
    let out = run_gh(&env, &[], b"");
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(
        stderr_of(&out).contains("did not issue a token: the issuer answered: no such identity"),
        "{}",
        stderr_of(&out)
    );
    assert!(!marker.exists());
}

#[cfg(debug_assertions)]
#[test]
fn gh_stops_when_only_the_shim_is_in_path() {
    let scratch = Scratch::new("gh-none");
    let socket = scratch.path("token.sock");
    let requests = fake_issuer(&socket, &ok_answer());
    let empty = scratch.path("empty");
    fs::create_dir_all(&empty).unwrap();
    let path = format!("/usr/local/wd:{}", empty.display());
    let env = gh_env(socket.to_str().unwrap(), &path);
    let out = run_gh(&env, &[], b"");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr_of(&out),
        "wd: error: no executable gh is in PATH outside /usr/local/wd; install it in the image of the control\n"
    );
    assert!(lines_of(&requests).is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn gh_stops_when_the_real_gh_cannot_be_run() {
    let scratch = Scratch::new("gh-badexec");
    let bin = fake_gh_dir(&scratch, "#!/nonexistent/interpreter\n");
    let absent = scratch.path("absent.sock");
    let path = with_system(&bin);
    let env = gh_env(absent.to_str().unwrap(), &path);
    let out = run_gh(&env, &[], b"");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr_of(&out),
        format!(
            "wd: error: cannot run \"{}\": No such file or directory (os error 2); check that it is installed in the image of the control and that this user may run it\n",
            bin.join("gh").display()
        )
    );
}

#[cfg(debug_assertions)]
/// A directory with a `gh` whose interpreter cannot be executed, which makes exec fail with EACCES.
#[allow(clippy::unwrap_used)]
fn denied_gh_dir(scratch: &Scratch, name: &str) -> PathBuf {
    let dir = scratch.path(name);
    fs::create_dir_all(&dir).unwrap();
    let interpreter = dir.join("interpreter");
    fs::write(&interpreter, "").unwrap();
    fs::set_permissions(
        &interpreter,
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    let gh = dir.join("gh");
    write_executable(&gh, &format!("#!{}\n", interpreter.display()));
    dir
}

#[cfg(debug_assertions)]
#[test]
fn gh_goes_on_to_the_next_entry_of_path_when_one_is_not_allowed_to_run() {
    let scratch = Scratch::new("gh-denied");
    let absent = scratch.path("absent.sock");
    let denied = denied_gh_dir(&scratch, "denied");
    let bin = fake_gh_dir(&scratch, FAKE_GH);
    let path = format!("{}:{}", denied.display(), with_system(&bin));
    let env = gh_env(absent.to_str().unwrap(), &path);
    let out = run_gh(&env, &["auth"], b"");
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .starts_with("args: [auth]")
    );

    let path = denied.display().to_string();
    let out = run_gh(&gh_env(absent.to_str().unwrap(), &path), &[], b"");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_of(&out).contains(&format!(
            "wd: error: cannot run \"{}\": Permission denied (os error 13)",
            denied.join("gh").display()
        )),
        "{}",
        stderr_of(&out)
    );
}
