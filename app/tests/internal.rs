// These tests run the built binary and real git as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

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

#[allow(clippy::unwrap_used)]
fn wd_with(args: &[&str], workspace: Option<&str>, stdin: &[u8]) -> Output {
    let mut command = Command::new(WD);
    command
        .args(args)
        .env_remove("WD_WORKSPACE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(workspace) = workspace {
        command.env("WD_WORKSPACE", workspace);
    }
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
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
        let hooks = scratch.path("hooks");
        fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-push");
        fs::write(
            &hook,
            format!("#!/bin/sh\nexec '{WD}' internal pre-push \"$@\"\n"),
        )
        .unwrap();
        fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
