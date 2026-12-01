// These tests run the built binary and real git as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]
// Needs the seams of a build with debug assertions: WD_TEST_WORKSPACES and WD_TEST_TOKEN_SOCKET.
#![cfg(debug_assertions)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const WD: &str = env!("CARGO_BIN_EXE_wd");

const CONTROL_URL: &str = "https://github.com/me/control.git";

fn workspace_yaml(repos: &[(&str, &str)]) -> String {
    let mut text = "name: demo\ncontrol: control\nagent: claude\nrepos:\n".to_owned();
    for (name, branch) in repos {
        text.push_str(&format!(
            "  - name: {name}\n    url: https://github.com/me/{name}.git\n    default_ref: branch:{branch}\n"
        ));
    }
    text
}

/// A container in a fresh directory: the workspace `demo` at `workspaces/demo` standing for `/workspaces/demo`, a PATH with the three tools, a token socket that something listens on, and origins that the GitHub URLs are rewritten to, as the generated compose.yaml does with GIT_CONFIG_*. Nothing here reaches the network or a token socket of the machine.
struct Container {
    dir: PathBuf,
    _socket: UnixListener,
}

impl Drop for Container {
    fn drop(&mut self) {
        // A leftover in the temporary directory is harmless, so a failure is not reported.
        #[allow(clippy::let_underscore_must_use)]
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[allow(clippy::unwrap_used, clippy::panic)]
impl Container {
    fn new(test: &str) -> Container {
        let dir =
            std::env::temp_dir().join(format!("wd-internal-up-{}-{test}", std::process::id()));
        for sub in ["home", "bin", "origins", "workspaces/demo", "run"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::os::unix::fs::symlink(real_git(), dir.join("bin/git")).unwrap();
        let socket = UnixListener::bind(dir.join("run/token.sock")).unwrap();
        let container = Container {
            dir,
            _socket: socket,
        };
        for tool in ["gh", "tmux"] {
            container.tool(tool);
        }
        container
    }

    fn path(&self, sub: &str) -> PathBuf {
        self.dir.join(sub)
    }

    /// The workspace directory, which is `/workspaces/demo` to wd.
    fn root(&self) -> PathBuf {
        self.path("workspaces/demo")
    }

    fn bare(&self, repo: &str) -> PathBuf {
        self.root().join(format!("repos/{repo}.git"))
    }

    /// A worktree of the bare of `repo`, detached at `rev`, which something that wd does not list uses.
    fn occupy(&self, repo: &str, rev: &str) {
        let worktree = self.root().join("held").join(repo);
        self.setup_git(
            &self.dir,
            &[
                "--git-dir",
                self.bare(repo).to_str().unwrap(),
                "worktree",
                "add",
                "-q",
                "--detach",
                worktree.to_str().unwrap(),
                rev,
            ],
        );
    }

    fn tool(&self, name: &str) {
        write_executable(&self.path("bin").join(name), "#!/bin/sh\n");
    }

    /// A bare origin `origins/me/<repo>.git` with HEAD at `branch`, which holds `files`, and the ID of its commit.
    fn origin(&self, repo: &str, branch: &str, files: &[(&str, &str)]) -> String {
        let origin = self.path("origins/me").join(format!("{repo}.git"));
        if !origin.exists() {
            fs::create_dir_all(&origin).unwrap();
            self.setup_git(&origin, &["init", "-q", "--bare", "-b", branch]);
        }
        self.push(&origin, branch, files)
    }

    /// Commits `files` as the whole tree on `branch` of `origin`, and returns the ID of the commit.
    fn push(&self, origin: &Path, branch: &str, files: &[(&str, &str)]) -> String {
        let work = self.path("work");
        if work.exists() {
            fs::remove_dir_all(&work).unwrap();
        }
        fs::create_dir_all(&work).unwrap();
        self.setup_git(&work, &["init", "-q"]);
        for (name, content) in files {
            // A name that ends with #x is written executable, and one that ends with #l is a symlink to the content.
            let (name, kind) = match (name.strip_suffix("#x"), name.strip_suffix("#l")) {
                (Some(name), _) => (name, 'x'),
                (_, Some(name)) => (name, 'l'),
                _ => (*name, 'f'),
            };
            let path = work.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            match kind {
                'l' => std::os::unix::fs::symlink(content, &path).unwrap(),
                'x' => {
                    fs::write(&path, content).unwrap();
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
                }
                _ => fs::write(&path, content).unwrap(),
            }
        }
        self.setup_git(&work, &["add", "-A"]);
        self.setup_git(&work, &["commit", "-q", "--allow-empty", "-m", "c"]);
        self.setup_git(
            &work,
            &[
                "push",
                "-q",
                "--force",
                origin.to_str().unwrap(),
                &format!("HEAD:refs/heads/{branch}"),
            ],
        );
        self.setup_git(&work, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }

    /// An origin for the control, whose workspace.yaml names `repos`, and the ID of its commit.
    fn control(&self, repos: &[(&str, &str)]) -> String {
        self.origin(
            "control",
            "develop",
            &[("workspace.yaml", &workspace_yaml(repos))],
        )
    }

    /// Runs git for setting up a test, apart from any configuration of the machine.
    fn setup_git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.path("setup-home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap()
    }

    /// Git on a bare of the workspace, as a test inspects it.
    fn inspect(&self, repo: &str, args: &[&str]) -> String {
        let bare = self.bare(repo);
        self.setup_git(
            &self.dir,
            &[&["--git-dir", bare.to_str().unwrap()], args].concat(),
        )
        .trim_end()
        .to_owned()
    }

    /// Git on an origin of the test.
    fn inspect_origin(&self, repo: &str, args: &[&str]) -> String {
        let origin = self.path("origins/me").join(format!("{repo}.git"));
        self.setup_git(&origin, args).trim_end().to_owned()
    }

    /// `wd internal up` in the environment of the container, with only the variables that the generated compose.yaml gives and the seams for the tests; change them on the result.
    fn command(&self, args: &[&str]) -> Command {
        let origins = self.path("origins");
        let mut command = Command::new(WD);
        command
            .args(["internal", "up"])
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.path("home"))
            .env("PATH", self.path("bin"))
            .env("WD_WORKSPACE", "demo")
            .env("WD_TEST_WORKSPACES", self.path("workspaces"))
            .env("WD_TEST_TOKEN_SOCKET", self.path("run/token.sock"))
            .env("GIT_CONFIG_COUNT", "2")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.{}/.insteadOf", origins.display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .env(
                "GIT_CONFIG_KEY_1",
                format!("url.{}/.insteadOf", origins.display()),
            )
            .env("GIT_CONFIG_VALUE_1", "git@github.com:");
        command
    }

    /// Puts a git on PATH that answers `--version` with `script`, a piece of shell, and is the real git otherwise.
    fn fake_git_version(&self, script: &str) {
        let git = self.path("bin/git");
        fs::remove_file(&git).unwrap();
        write_executable(
            &git,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then\n{script}\nfi\nexec {} \"$@\"\n",
                real_git().display()
            ),
        );
    }

    /// `wd internal up` for the control at `sha`, given the way that the host does.
    fn up(&self, sha: &str) -> Output {
        self.command(&["demo", sha, "control", CONTROL_URL])
            .output()
            .unwrap()
    }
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

#[allow(clippy::unwrap_used, clippy::panic)]
fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

#[allow(clippy::unwrap_used)]
fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

fn assert_passes(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(out));
    assert!(out.stdout.is_empty());
}

/// Asserts that wd stopped with exit 1 and wrote one `wd: error: ` message that contains each of `parts`, and nothing to standard output.
fn assert_stops(out: &Output, parts: &[&str]) -> String {
    let text = stderr(out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(out.stdout.is_empty());
    assert!(text.starts_with("wd: error: "), "{text}");
    for part in parts {
        assert!(text.contains(part), "{part:?} is not in {text}");
    }
    text
}

#[test]
fn it_runs_only_in_the_container_and_with_a_canonical_workspace() {
    let container = Container::new("place");
    let sha = container.control(&[("control", "develop")]);
    let out = container
        .command(&["demo", &sha, "control", CONTROL_URL])
        .env_remove("WD_WORKSPACE")
        .output()
        .unwrap();
    assert_eq!(
        stderr(&out),
        "wd: error: `wd internal up` runs only inside the container, but WD_WORKSPACE is not set, which marks the host; do not run it on the host\n"
    );
    let out = container
        .command(&["demo", &sha, "control", CONTROL_URL])
        .env("WD_WORKSPACE", "Demo")
        .output()
        .unwrap();
    assert_stops(&out, &["WD_WORKSPACE is not usable"]);
    assert!(!container.root().join("repos").exists());
}

#[test]
fn the_four_arguments_are_checked_in_their_formats_naming_the_one_that_is_wrong() {
    let container = Container::new("args");
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let cases: [(&[&str], &str); 11] = [
        (&[], "missing <name>"),
        (&["demo"], "missing <SHA>"),
        (&["demo", sha], "missing <control repo>"),
        (&["demo", sha, "control"], "missing <control URL>"),
        (&["Demo", sha, "control", CONTROL_URL], "<name>"),
        (&["demo", "abc", "control", CONTROL_URL], "<SHA>"),
        (&["demo", &sha[1..], "control", CONTROL_URL], "<SHA>"),
        (&["demo", sha, "Control", CONTROL_URL], "<control repo>"),
        (&["demo", sha, "control", "file:///tmp/x"], "<control URL>"),
        (
            &["demo", sha, "control", "https://example.com/me/control"],
            "<control URL>",
        ),
        (
            &["demo", sha, "control", "/tmp/control.git"],
            "<control URL>",
        ),
    ];
    for (args, part) in cases {
        let out = container.command(args).output().unwrap();
        let text = assert_stops(&out, &[part]);
        assert!(text.contains("wd internal up"), "{text}");
    }
    let out = container
        .command(&["demo", sha, "control", CONTROL_URL, "extra"])
        .output()
        .unwrap();
    assert_stops(&out, &["unexpected argument \"extra\""]);
    assert!(!container.root().join("repos").exists());
}

#[test]
fn a_name_other_than_the_workspace_of_the_container_stops_naming_both() {
    let container = Container::new("name");
    let sha = container.control(&[("control", "develop")]);
    let out = container
        .command(&["other", &sha, "control", CONTROL_URL])
        .output()
        .unwrap();
    let text = assert_stops(
        &out,
        &[
            "the name \"other\"",
            "the workspace \"demo\"",
            "run wd down and then wd up for this workspace on the host",
        ],
    );
    assert!(!text.contains("WD_WORKSPACE"), "{text}");
    assert!(!text.contains("wd down demo"), "{text}");
    assert!(!container.root().join("repos").exists());
}

#[test]
fn every_tool_that_is_missing_is_named_at_once_before_anything_is_made() {
    let container = Container::new("tools");
    let sha = container.control(&[("control", "develop")]);
    fs::remove_file(container.path("bin/gh")).unwrap();
    fs::remove_file(container.path("bin/tmux")).unwrap();
    let text = assert_stops(
        &container.up(&sha),
        &["the tools that the image needs are missing: gh, tmux\n"],
    );
    assert!(
        text.contains("run wd down and then wd up for this workspace on the host"),
        "{text}"
    );
    assert!(!text.contains("wd down demo"), "{text}");
    fs::remove_file(container.path("bin/git")).unwrap();
    container.tool("gh");
    assert_stops(&container.up(&sha), &["are missing: git, tmux\n"]);
    assert!(!container.root().join("repos").exists());
}

#[test]
fn a_tool_that_cannot_be_run_or_is_in_a_relative_entry_of_path_is_missing() {
    let container = Container::new("tools_kinds");
    let sha = container.control(&[("control", "develop")]);
    fs::set_permissions(
        container.path("bin/tmux"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    fs::create_dir_all(container.path("bin/gh.d")).unwrap();
    let out = container
        .command(&["demo", &sha, "control", CONTROL_URL])
        .env("PATH", format!("bin:{}", container.path("bin").display()))
        .output()
        .unwrap();
    assert_stops(&out, &["are missing: tmux\n"]);
}

#[test]
fn a_git_older_than_2_36_stops_naming_the_version_it_printed_before_anything_is_made() {
    let container = Container::new("git_old");
    let sha = container.control(&[("control", "develop")]);
    for printed in [
        "git version 2.35.1",
        "git version 2.35.9 (Apple Git-1)",
        "git version 2.2.0",
        "git version 1.9.5",
    ] {
        container.fake_git_version(&format!("echo '{printed}'; exit 0"));
        let text = assert_stops(
            &container.up(&sha),
            &[
                "the container's git is too old",
                &format!("git --version printed \"{printed}\""),
                "git 2.36 or newer",
                "run wd down and then wd up for this workspace on the host",
            ],
        );
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(!text.contains("wd down demo"), "{text}");
        assert!(!container.root().join("repos").exists());
    }
}

#[test]
fn a_git_of_2_36_or_newer_passes_the_check() {
    let container = Container::new("git_new");
    let sha = container.control(&[("control", "develop")]);
    for printed in [
        "git version 2.36.0",
        "git version 2.36.0.rc1",
        "git version 2.39.5 (Apple Git-154)",
        "git version 3.0.1",
    ] {
        container.fake_git_version(&format!("echo '{printed}'; exit 0"));
        assert_passes(&container.up(&sha));
    }
    assert!(container.bare("control").is_dir());
}

#[test]
fn a_git_version_that_cannot_be_read_stops_before_anything_is_made() {
    let container = Container::new("git_unreadable");
    let sha = container.control(&[("control", "develop")]);
    for (script, shown) in [
        (
            "echo 'git version unknown'; exit 0",
            "printed \"git version unknown\"",
        ),
        ("exit 0", "printed \"\""),
        ("echo 'hello'; exit 0", "printed \"hello\""),
        (
            "echo 'git version 2.40.0'; exit 3",
            "failed with exit status: 3",
        ),
    ] {
        container.fake_git_version(script);
        assert_stops(
            &container.up(&sha),
            &[
                "cannot read the version of the container's git",
                shown,
                "git 2.36 or newer",
                "run wd down and then wd up for this workspace on the host",
            ],
        );
        assert!(!container.root().join("repos").exists());
    }
}

#[test]
fn a_missing_git_is_named_with_the_other_tools_and_not_asked_for_its_version() {
    let container = Container::new("git_missing");
    let sha = container.control(&[("control", "develop")]);
    fs::remove_file(container.path("bin/git")).unwrap();
    let text = assert_stops(&container.up(&sha), &["are missing: git\n"]);
    assert!(!text.contains("version"), "{text}");
}

#[test]
fn a_token_socket_that_cannot_be_connected_to_stops_telling_to_recreate_the_container() {
    let container = Container::new("socket");
    let sha = container.control(&[("control", "develop")]);
    let gone = container.path("run/gone.sock");
    fs::write(container.path("run/plain"), "").unwrap();
    for socket in [gone, container.path("run/plain")] {
        let out = container
            .command(&["demo", &sha, "control", CONTROL_URL])
            .env("WD_TEST_TOKEN_SOCKET", &socket)
            .output()
            .unwrap();
        let text = assert_stops(
            &out,
            &[
                "the token socket is no longer valid",
                ": cannot connect",
                "run wd down and then wd up for this workspace on the host",
            ],
        );
        assert!(text.contains(socket.to_str().unwrap()), "{text}");
    }
    assert!(!container.root().join("repos").exists());
}

#[test]
fn the_bare_of_the_control_is_made_with_the_origin_the_refspec_and_no_hooks_and_fetched() {
    let container = Container::new("control_bare");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    let bare = "control";
    assert_eq!(
        container.inspect(bare, &["config", "remote.origin.url"]),
        CONTROL_URL
    );
    assert_eq!(
        container.inspect(bare, &["config", "--get-all", "remote.origin.fetch"]),
        "+refs/heads/*:refs/remotes/origin/*"
    );
    assert_eq!(
        container.inspect(bare, &["rev-parse", "origin/develop"]),
        sha
    );
    assert_eq!(
        container.inspect(bare, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/develop"
    );
    assert_eq!(container.inspect(bare, &["config", "core.bare"]), "true");
    let hooks = container.bare(bare).join("hooks");
    assert!(!hooks.exists() || fs::read_dir(hooks).unwrap().next().is_none());
}

#[test]
fn a_bare_of_the_control_with_the_same_identifier_is_kept_as_it_is_and_fetched_again() {
    let container = Container::new("control_again");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    // The other form of the URL of the same repo.
    container.inspect(
        "control",
        &[
            "config",
            "remote.origin.url",
            "git@github.com:me/control.git",
        ],
    );
    let next = container.push(
        &container.path("origins/me/control.git"),
        "develop",
        &[
            ("workspace.yaml", &workspace_yaml(&[("control", "develop")])),
            ("more", "x"),
        ],
    );
    assert_passes(&container.up(&next));
    assert_eq!(
        container.inspect("control", &["config", "remote.origin.url"]),
        "git@github.com:me/control.git"
    );
    assert_eq!(
        container.inspect("control", &["rev-parse", "origin/develop"]),
        next
    );
}

#[test]
fn a_bare_of_the_control_with_another_identifier_and_a_worktree_stops_naming_both_and_is_not_fetched()
 {
    let container = Container::new("control_other");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.occupy("control", "refs/remotes/origin/develop");
    for (url, found) in [
        ("https://github.com/me/other.git", "\"github.com/me/other\""),
        (
            "git@github.com:you/control.git",
            "\"github.com/you/control\"",
        ),
        (
            "/tmp/local.git",
            "\"/tmp/local.git\", which is not an accepted URL",
        ),
    ] {
        container.inspect("control", &["config", "remote.origin.url", url]);
        let next = container.push(
            &container.path("origins/me/control.git"),
            "develop",
            &[
                ("workspace.yaml", &workspace_yaml(&[("control", "develop")])),
                ("note", found),
            ],
        );
        let text = assert_stops(
            &container.up(&sha),
            &[
                "the bare of the control repo \"control\" has another origin than the URL that the host gave",
                &format!("the bare has the origin:\nwd: error:   {found}"),
                "the URL that the host gave has the identifier:\nwd: error:   \"github.com/me/control\"",
                "save the work of the worktrees of repos/control.git in this container, remove the bare, and run wd up on the host\nwd: error: running wd up alone stops here again",
            ],
        );
        assert!(!text.contains("cannot reach"), "{text}");
        assert!(!text.contains("wd up demo"), "{text}");
        assert_eq!(
            container.inspect("control", &["config", "remote.origin.url"]),
            url
        );
        assert_ne!(
            container.inspect("control", &["rev-parse", "origin/develop"]),
            next
        );
    }
}

#[test]
fn a_bare_with_a_worktree_and_without_an_origin_url_counts_as_another_origin() {
    let container = Container::new("control_no_url");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.occupy("control", "refs/remotes/origin/develop");
    container.inspect("control", &["config", "--unset", "remote.origin.url"]);
    assert_stops(
        &container.up(&sha),
        &[
            "has the origin:\nwd: error:   no origin URL",
            "remove the bare, and run wd up on the host",
        ],
    );
    assert!(
        !container
            .inspect("control", &["config", "--list"])
            .contains("remote.origin.url")
    );
}

#[test]
fn a_bare_of_the_control_with_another_identifier_and_no_worktree_gets_the_url_and_is_fetched_from_it()
 {
    let container = Container::new("control_repoint");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    for (url, found) in [
        ("https://github.com/me/other.git", "\"github.com/me/other\""),
        (
            "git@github.com:you/control.git",
            "\"github.com/you/control\"",
        ),
        (
            "/tmp/local.git",
            "\"/tmp/local.git\", which is not an accepted URL",
        ),
    ] {
        container.inspect("control", &["config", "remote.origin.url", url]);
        container.inspect("control", &["update-ref", "refs/remotes/origin/old", &sha]);
        let next = container.push(
            &container.path("origins/me/control.git"),
            "develop",
            &[
                ("workspace.yaml", &workspace_yaml(&[("control", "develop")])),
                ("note", found),
            ],
        );
        let out = container.up(&next);
        assert_passes(&out);
        let text = stderr(&out);
        for part in [
            "wd: the bare of the repo \"control\" has no worktree, so its origin is changed\n",
            &format!("wd: the bare had the origin:\nwd:   {found}\n"),
            "wd: the bare now has the identifier:\nwd:   \"github.com/me/control\"\n",
        ] {
            assert!(text.contains(part), "{part:?} is not in {text}");
        }
        assert!(text.lines().all(|line| line.len() <= 190), "{text}");
        assert_eq!(
            container.inspect("control", &["config", "remote.origin.url"]),
            CONTROL_URL
        );
        assert_eq!(
            container.inspect("control", &["rev-parse", "origin/develop"]),
            next
        );
        assert!(
            container
                .inspect("control", &["for-each-ref", "refs/remotes/origin/old"])
                .is_empty()
        );
    }
}

#[test]
fn a_bare_without_an_origin_url_and_without_a_worktree_gets_the_origin() {
    let container = Container::new("control_add_origin");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.inspect("control", &["config", "--remove-section", "remote.origin"]);
    let out = container.up(&sha);
    assert_passes(&out);
    let text = stderr(&out);
    assert!(
        text.contains("wd: the bare had the origin:\nwd:   no origin URL\n"),
        "{text}"
    );
    assert_eq!(
        container.inspect("control", &["config", "remote.origin.url"]),
        CONTROL_URL
    );
    assert_eq!(
        container.inspect("control", &["rev-parse", "origin/develop"]),
        sha
    );
}

#[test]
fn what_a_stopped_making_of_a_bare_left_is_made_again() {
    let container = Container::new("making_left");
    let sha = container.control(&[("control", "develop")]);
    let left = container.root().join("repos/control.git.making");
    fs::create_dir_all(left.join("objects")).unwrap();
    fs::write(left.join("HEAD"), "not a bare").unwrap();
    assert_passes(&container.up(&sha));
    assert!(!left.exists());
    assert_eq!(
        container.inspect("control", &["config", "remote.origin.url"]),
        CONTROL_URL
    );
}

#[test]
fn a_bare_that_is_a_symlink_or_not_a_directory_is_not_used() {
    let container = Container::new("control_symlink");
    let sha = container.control(&[("control", "develop")]);
    fs::create_dir_all(container.root().join("repos")).unwrap();
    std::os::unix::fs::symlink("/tmp", container.bare("control")).unwrap();
    assert_stops(&container.up(&sha), &["symlink"]);
    fs::remove_file(container.bare("control")).unwrap();
    fs::write(container.bare("control"), "").unwrap();
    assert_stops(&container.up(&sha), &["not a directory"]);
}

#[test]
fn an_origin_that_cannot_be_fetched_stops_naming_the_repo_and_the_url_with_what_git_says() {
    let container = Container::new("fetch_fails");
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let text = assert_stops(
        &container.up(sha),
        &[
            "cannot reach origin of the repo \"control\"\n",
            "the URL is \"https://github.com/me/control.git\"",
        ],
    );
    assert!(text.lines().count() > 2, "{text}");
    assert!(container.bare("control").is_dir());
}

#[test]
fn a_commit_that_is_not_in_the_bare_after_the_fetch_stops_telling_the_host_to_run_up_again() {
    let container = Container::new("sha_missing");
    container.control(&[("control", "develop")]);
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let text = assert_stops(
        &container.up(sha),
        &[
            "origin and the control copy on the host differ",
            &format!("the commit \"{sha}\" is not in the bare of the control"),
            "run wd up on the host again",
        ],
    );
    assert!(!text.contains("wd up demo"), "{text}");
    // The fetch was done before the check.
    assert!(
        !container
            .inspect("control", &["rev-parse", "origin/develop"])
            .is_empty()
    );
}

#[test]
fn an_object_that_is_not_a_commit_is_not_the_commit() {
    let container = Container::new("sha_tree");
    container.control(&[("control", "develop")]);
    let tree = container.inspect_origin("control", &["rev-parse", "develop^{tree}"]);
    assert_stops(&container.up(&tree), &["is not in the bare of the control"]);
}

#[test]
fn a_commit_that_is_not_the_head_of_origin_is_read_as_it_is() {
    let container = Container::new("sha_old");
    let old = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&old));
    container.push(
        &container.path("origins/me/control.git"),
        "develop",
        &[("workspace.yaml", "not: valid\n")],
    );
    assert_passes(&container.up(&old));
}

#[test]
fn workspace_yaml_that_is_not_a_regular_file_or_missing_stops_naming_the_commit() {
    let container = Container::new("yaml_kinds");
    let cases: [(Vec<(&str, &str)>, &str); 4] = [
        (vec![("other", "x")], "it has no workspace.yaml"),
        (
            vec![("workspace.yaml#x", "name: demo\n")],
            "the mode \"100755\"",
        ),
        (
            vec![("workspace.yaml#l", "elsewhere")],
            "the mode \"120000\"",
        ),
        (vec![("workspace.yaml/x", "y")], "the mode \"040000\""),
    ];
    for (files, reason) in cases {
        let sha = container.origin("control", "develop", &files);
        assert_stops(
            &container.up(&sha),
            &[
                &format!("workspace.yaml at the commit \"{sha}\" of the control cannot be used"),
                reason,
            ],
        );
    }
}

#[test]
fn workspace_yaml_that_does_not_pass_validate_stops_with_one_line_per_problem() {
    let container = Container::new("yaml_invalid");
    let sha = container.origin(
        "control",
        "develop",
        &[("workspace.yaml", "name: demo\ncontrol: nowhere\nagent: claude\nrepos:\n  - name: control\n    url: https://github.com/me/control.git\n")],
    );
    let text = assert_stops(
        &container.up(&sha),
        &[
            &format!("workspace.yaml at the commit \"{sha}\" of the control is invalid\n"),
            "line 5, column 5: missing key `repos[control].default_ref`",
            "`control` is \"nowhere\", but no element of `repos` has that `name`",
            "fix workspace.yaml in the control",
        ],
    );
    assert_eq!(text.lines().count(), 4, "{text}");
    let sha = container.origin("control", "develop", &[("workspace.yaml", "name: [\n")]);
    assert_stops(&container.up(&sha), &["of the control is invalid", "line "]);
}

#[test]
fn workspace_yaml_over_the_size_limit_stops_naming_the_commit_without_reading_it() {
    let container = Container::new("yaml_big");
    let big = format!(
        "{}# {}\n",
        workspace_yaml(&[("control", "develop")]),
        "x".repeat(1 << 20)
    );
    let sha = container.origin("control", "develop", &[("workspace.yaml", &big)]);
    assert_stops(
        &container.up(&sha),
        &[
            &format!("workspace.yaml at the commit \"{sha}\" of the control cannot be used"),
            "over the limit of 1048576 bytes",
        ],
    );
}

#[test]
fn many_problems_of_workspace_yaml_are_cut_to_fifteen_lines_and_the_rest_is_counted() {
    let container = Container::new("yaml_many");
    let mut text = workspace_yaml(&[("control", "develop")]);
    for n in 0..30 {
        text.push_str(&format!(
            "  - name: r{n}\n    url: https://github.com/me/r{n}.git\n"
        ));
    }
    let sha = container.origin("control", "develop", &[("workspace.yaml", &text)]);
    let text = assert_stops(
        &container.up(&sha),
        &[
            "missing key `repos[r0].default_ref`",
            "fix workspace.yaml in the control",
        ],
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 17, "{text}");
    assert_eq!(lines[16], "wd: error: and 16 more");
}

#[test]
fn workspace_yaml_of_another_workspace_or_control_than_the_arguments_stops() {
    let container = Container::new("yaml_differs");
    let other = workspace_yaml(&[("control", "develop")]).replace("name: demo", "name: other");
    let sha = container.origin("control", "develop", &[("workspace.yaml", &other)]);
    assert_stops(
        &container.up(&sha),
        &["its name is \"other\", not \"demo\""],
    );
    let other = "name: demo\ncontrol: tool\nagent: claude\nrepos:\n  - name: control\n    url: https://github.com/me/control.git\n    default_ref: branch:develop\n  - name: tool\n    url: https://github.com/me/tool.git\n    default_ref: branch:develop\n";
    let sha = container.origin("control", "develop", &[("workspace.yaml", other)]);
    assert_stops(
        &container.up(&sha),
        &["its control is \"tool\", not \"control\""],
    );
    let other = workspace_yaml(&[("control", "develop")]).replace("me/control", "me/elsewhere");
    let sha = container.origin("control", "develop", &[("workspace.yaml", &other)]);
    assert_stops(
        &container.up(&sha),
        &[
            "the url of its control gives the identifier \"github.com/me/elsewhere\", not \"github.com/me/control\"",
        ],
    );
}

#[test]
fn git_runs_on_the_bare_whatever_git_variables_the_container_has_and_uses_its_configuration() {
    let container = Container::new("git_env");
    let sha = container.control(&[("control", "develop")]);
    let elsewhere = container.path("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let out = container
        .command(&["demo", &sha, "control", CONTROL_URL])
        .env("GIT_DIR", &elsewhere)
        .env("GIT_WORK_TREE", &elsewhere)
        .env("GIT_INDEX_FILE", elsewhere.join("index"))
        .env("GIT_NAMESPACE", "ns")
        .env("GIT_CONFIG_GLOBAL", "/nonexistent")
        .env("GIT_SSH_COMMAND", "false")
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(
        container.inspect("control", &["rev-parse", "origin/develop"]),
        sha
    );
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

const HOOKS: &str = "/usr/local/wd/hooks";

/// A control that lists `app` too, and the origin of `app` whose default branch is `main`, with the ID of the control commit.
fn with_app(container: &Container) -> String {
    container.origin("app", "main", &[("app.txt", "a")]);
    container.control(&[("control", "develop"), ("app", "main")])
}

#[test]
fn every_repo_of_workspace_yaml_gets_a_bare_with_its_origin_fetched_and_the_hooks_path() {
    let container = Container::new("bares");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    for (repo, url, branch) in [
        ("control", CONTROL_URL, "develop"),
        ("app", "https://github.com/me/app.git", "main"),
    ] {
        assert_eq!(
            container.inspect(repo, &["config", "remote.origin.url"]),
            url
        );
        assert_eq!(
            container.inspect(repo, &["config", "--get-all", "remote.origin.fetch"]),
            "+refs/heads/*:refs/remotes/origin/*"
        );
        assert_eq!(
            container.inspect(repo, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
            format!("refs/remotes/origin/{branch}")
        );
        assert_eq!(
            container.inspect(repo, &["config", "--get-all", "core.hooksPath"]),
            HOOKS
        );
        let hooks = container.bare(repo).join("hooks");
        assert!(!hooks.exists() || fs::read_dir(hooks).unwrap().next().is_none());
    }
    assert_eq!(
        container.inspect("app", &["rev-parse", "origin/main"]),
        container.inspect_origin("app", &["rev-parse", "main"])
    );
}

#[test]
fn a_second_run_fetches_what_origin_has_since_and_prunes_what_it_dropped() {
    let container = Container::new("bares_again");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    let origin = container.path("origins/me/app.git");
    container.inspect_origin("app", &["branch", "side", "main"]);
    assert_passes(&container.up(&sha));
    assert_eq!(
        container.inspect("app", &["rev-parse", "origin/side"]),
        container.inspect("app", &["rev-parse", "origin/main"])
    );
    container.setup_git(&origin, &["branch", "-D", "side"]);
    let next = container.push(&origin, "main", &[("app.txt", "b")]);
    assert_passes(&container.up(&sha));
    assert_eq!(
        container.inspect("app", &["rev-parse", "origin/main"]),
        next
    );
    assert_eq!(
        container.inspect("app", &["branch", "-r"]).lines().count(),
        2
    );
    assert_eq!(
        container.inspect("app", &["config", "--get-all", "core.hooksPath"]),
        HOOKS
    );
}

#[test]
fn the_hooks_path_is_written_again_each_time() {
    let container = Container::new("hooks_again");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    for repo in ["control", "app"] {
        container.inspect(repo, &["config", "core.hooksPath", "/elsewhere"]);
    }
    assert_passes(&container.up(&sha));
    for repo in ["control", "app"] {
        assert_eq!(
            container.inspect(repo, &["config", "--get-all", "core.hooksPath"]),
            HOOKS
        );
    }
}

#[test]
fn a_bare_of_a_repo_with_another_identifier_and_a_worktree_stops_naming_the_repo_and_both_identifiers()
 {
    let container = Container::new("repo_other");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    container.occupy("app", "refs/remotes/origin/main");
    container.inspect(
        "app",
        &[
            "config",
            "remote.origin.url",
            "https://github.com/me/control.git",
        ],
    );
    let text = assert_stops(
        &container.up(&sha),
        &[
            "the bare of the repo \"app\" has another origin than workspace.yaml gives the repo",
            "the bare has the origin:\nwd: error:   \"github.com/me/control\"",
            "the url of the repo in workspace.yaml has the identifier:\nwd: error:   \"github.com/me/app\"",
            "save the work of the worktrees of repos/app.git in this container, remove the bare, and run wd up on the host\nwd: error: running wd up alone stops here again",
        ],
    );
    assert!(!text.contains("wd up demo on the host again"), "{text}");
    assert_eq!(
        container.inspect("app", &["config", "remote.origin.url"]),
        "https://github.com/me/control.git"
    );
}

#[test]
fn a_bare_of_a_repo_without_a_worktree_gets_the_url_of_workspace_yaml_and_is_fetched_from_it() {
    let container = Container::new("repo_repoint");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    container.inspect(
        "app",
        &[
            "config",
            "remote.origin.url",
            "https://github.com/me/other.git",
        ],
    );
    let main = container.inspect("app", &["rev-parse", "origin/main"]);
    container.inspect("app", &["update-ref", "refs/remotes/origin/old", &main]);
    assert!(
        !container
            .inspect("app", &["for-each-ref", "refs/remotes/origin/old"])
            .is_empty()
    );
    let out = container.up(&sha);
    assert_passes(&out);
    let text = stderr(&out);
    for part in [
        "wd: the bare of the repo \"app\" has no worktree, so its origin is changed\n",
        "wd: the bare had the origin:\nwd:   \"github.com/me/other\"\n",
        "wd: the bare now has the identifier:\nwd:   \"github.com/me/app\"\n",
    ] {
        assert!(text.contains(part), "{part:?} is not in {text}");
    }
    assert!(!text.contains("repo \"control\""), "{text}");
    assert_eq!(
        container.inspect("app", &["config", "remote.origin.url"]),
        "https://github.com/me/app.git"
    );
    assert!(
        container
            .inspect("app", &["for-each-ref", "refs/remotes/origin/old"])
            .is_empty()
    );
    assert_eq!(
        container.inspect("app", &["rev-parse", "origin/main"]),
        container.inspect_origin("app", &["rev-parse", "main"])
    );
    container.inspect("app", &["config", "--remove-section", "remote.origin"]);
    let out = container.up(&sha);
    assert_passes(&out);
    assert!(
        stderr(&out).contains("wd: the bare had the origin:\nwd:   no origin URL\n"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        container.inspect("app", &["config", "remote.origin.url"]),
        "https://github.com/me/app.git"
    );
}

#[test]
fn an_origin_of_a_repo_that_cannot_be_fetched_stops_naming_the_repo() {
    let container = Container::new("repo_fetch");
    let sha = with_app(&container);
    fs::remove_dir_all(container.path("origins/me/app.git")).unwrap();
    assert_stops(
        &container.up(&sha),
        &[
            "cannot reach origin of the repo \"app\"\n",
            "the URL is \"https://github.com/me/app.git\"",
        ],
    );
    // The control was set up before it, and the repo after it was not reached.
    assert!(container.bare("control").is_dir());
    assert_eq!(
        container.inspect("control", &["config", "core.hooksPath"]),
        HOOKS
    );
}

#[test]
fn an_origin_that_has_no_branch_yet_is_fetched_without_a_head() {
    let container = Container::new("empty_origin");
    let origin = container.path("origins/me/app.git");
    fs::create_dir_all(&origin).unwrap();
    container.setup_git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let sha = container.control(&[("control", "develop"), ("app", "main")]);
    let out = container.up(&sha);
    assert_passes(&out);
    assert_eq!(
        stderr(&out),
        "wd: origin of the repo \"app\" has no default branch, so origin/HEAD is not set and the pre-push hook refuses every push in it; push a branch to origin and run wd up again\n"
    );
    assert_eq!(
        container.inspect("app", &["config", "core.hooksPath"]),
        HOOKS
    );
}
