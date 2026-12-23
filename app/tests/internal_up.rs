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

    /// Adds a commit with `file` of `content` on top of `branch` of the origin of `repo`, and returns its ID.
    fn advance(&self, repo: &str, branch: &str, file: &str, content: &str) -> String {
        let origin = self.path("origins/me").join(format!("{repo}.git"));
        let work = self.path("advance");
        if work.exists() {
            fs::remove_dir_all(&work).unwrap();
        }
        self.setup_git(
            &self.dir,
            &[
                "clone",
                "-q",
                "-b",
                branch,
                origin.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        fs::write(work.join(file), content).unwrap();
        self.setup_git(&work, &["add", "-A"]);
        self.setup_git(&work, &["commit", "-q", "-m", "next"]);
        self.setup_git(&work, &["push", "-q", "origin", &format!("HEAD:{branch}")]);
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
            .envs(self.git_config())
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

    /// The configuration that the generated compose.yaml gives the container, with the GitHub URLs rewritten to `origins/`, and with every transport but a local path refused, so that no test reaches the network whatever URL a bare has.
    fn git_config(&self) -> Vec<(String, String)> {
        let rewrite = format!("url.{}/.insteadOf", self.path("origins").display());
        let entries = [
            (rewrite.as_str(), "https://github.com/"),
            (rewrite.as_str(), "git@github.com:"),
            ("protocol.allow", "never"),
            ("protocol.https.allow", "never"),
            ("protocol.http.allow", "never"),
            ("protocol.ssh.allow", "never"),
            ("protocol.git.allow", "never"),
            ("protocol.ext.allow", "never"),
            ("protocol.file.allow", "always"),
        ];
        let mut env = vec![("GIT_CONFIG_COUNT".to_owned(), entries.len().to_string())];
        for (index, (key, value)) in entries.into_iter().enumerate() {
            env.push((format!("GIT_CONFIG_KEY_{index}"), key.to_owned()));
            env.push((format!("GIT_CONFIG_VALUE_{index}"), value.to_owned()));
        }
        env
    }

    /// Git on an origin of the test.
    fn inspect_origin(&self, repo: &str, args: &[&str]) -> String {
        let origin = self.path("origins/me").join(format!("{repo}.git"));
        self.setup_git(&origin, args).trim_end().to_owned()
    }

    /// What `internal open` leaves: the instance `name` with a worktree on `wt/<name>` of each `(repo, branch)` made from `origin/<branch>` of the bare, and an instance.lock that records the commits.
    fn instance(&self, name: &str, repos: &[(&str, &str)]) {
        let mut sha = String::new();
        for (repo, branch) in repos {
            let bare = self.bare(repo);
            let base = format!("refs/remotes/origin/{branch}");
            let commit = self.inspect(repo, &["rev-parse", &base]);
            let worktree = self.worktree(name, repo);
            self.setup_git(
                &self.dir,
                &[
                    "--git-dir",
                    bare.to_str().unwrap(),
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &format!("wt/{name}"),
                    worktree.to_str().unwrap(),
                    &base,
                ],
            );
            sha.push_str(&format!("  {repo}: {commit}\n"));
        }
        self.lock(
            name,
            &format!("created_at: 2026-09-30T12:34:56Z\nport_base: 10100\nsha:\n{sha}"),
        );
    }

    fn lock(&self, name: &str, text: &str) {
        let dir = self.root().join("instances").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("instance.lock"), text).unwrap();
    }

    fn read_lock(&self, name: &str) -> String {
        fs::read_to_string(
            self.root()
                .join("instances")
                .join(name)
                .join("instance.lock"),
        )
        .unwrap()
    }

    fn worktree(&self, instance: &str, repo: &str) -> PathBuf {
        self.root()
            .join("instances")
            .join(instance)
            .join("repos")
            .join(repo)
    }

    /// `wd internal up` in the environment of the container, with only the variables that the generated compose.yaml gives and the seams for the tests; change them on the result.
    fn command(&self, args: &[&str]) -> Command {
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
            .envs(self.git_config());
        command
    }

    /// Puts a git on PATH that runs the real git and then `after`, a piece of shell that looks at `$*`.
    fn wrap_git(&self, after: &str) {
        let git = self.path("bin/git");
        fs::remove_file(&git).unwrap();
        write_executable(
            &git,
            &format!(
                "#!/bin/sh\n{} \"$@\"\nstatus=$?\n{after}\nexit $status\n",
                real_git().display()
            ),
        );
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

fn quote(path: &Path) -> String {
    format!("\"{}\"", path.display())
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
fn a_run_that_stops_while_the_bare_is_made_leaves_no_bare_without_an_origin() {
    let container = Container::new("making_stops");
    let sha = container.control(&[("control", "develop")]);
    container.wrap_git(
        "case \"$*\" in *\"remote add\"*) echo 'fatal: simulated failure' >&2; status=128 ;; esac",
    );
    assert_stops(
        &container.up(&sha),
        &["git remote add failed with", "fatal: simulated failure"],
    );
    assert!(!container.bare("control").exists());
    container.wrap_git(":");
    assert_passes(&container.up(&sha));
    assert_eq!(
        container.inspect("control", &["config", "remote.origin.url"]),
        CONTROL_URL
    );
    let repos: Vec<String> = fs::read_dir(container.root().join("repos"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(repos, ["control.git"]);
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

/// The instance.lock that `instance` writes for repos at `shas`, with `refs` between when it is not empty.
fn lock_text(refs: &str, shas: &[(&str, &str)]) -> String {
    let mut text = "created_at: 2026-09-30T12:34:56Z\nport_base: 10100\n".to_owned();
    if !refs.is_empty() {
        text.push_str(&format!("refs:\n{refs}"));
    }
    text.push_str("sha:\n");
    for (repo, sha) in shas {
        text.push_str(&format!("  {repo}: {sha}\n"));
    }
    text
}

#[test]
fn a_repo_that_an_instance_does_not_know_gets_a_worktree_from_default_ref_and_an_entry_in_the_lock()
{
    let container = Container::new("wt_add");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    let worktree = container.worktree("work", "app");
    assert_eq!(fs::read_to_string(worktree.join("app.txt")).unwrap(), "a");
    assert_eq!(
        container
            .setup_git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        "wt/work"
    );
    assert_eq!(
        container
            .setup_git(&worktree, &["rev-parse", "HEAD"])
            .trim(),
        base
    );
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {base}\n")
    );
    assert_eq!(
        container.inspect(
            "app",
            &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
        ),
        ""
    );
    // Nothing is made or changed on a second run.
    assert_passes(&container.up(&sha));
    assert_eq!(container.read_lock("work").matches("app:").count(), 1);
}

#[test]
fn the_worktree_starts_from_the_branch_of_default_ref_of_each_repo() {
    let container = Container::new("wt_branch");
    container.origin("app", "main", &[("app.txt", "a")]);
    let origin = container.path("origins/me/app.git");
    container.push(&origin, "feat/x", &[("app.txt", "x")]);
    let wanted = container.inspect_origin("app", &["rev-parse", "feat/x"]);
    let first = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&first));
    container.instance("work", &[("control", "develop")]);
    let sha = container.control(&[("control", "develop"), ("app", "feat/x")]);
    assert_passes(&container.up(&sha));
    assert!(
        container
            .read_lock("work")
            .contains(&format!("  app: {wanted}\n"))
    );
    assert_eq!(
        fs::read_to_string(container.worktree("work", "app").join("app.txt")).unwrap(),
        "x"
    );
}

#[test]
fn every_instance_gets_the_worktrees_it_lacks_and_one_that_has_all_is_not_touched() {
    let container = Container::new("wt_many");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("one", &[("control", "develop")]);
    container.instance("two", &[("control", "develop")]);
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    container.instance("three", &[("control", "develop"), ("app", "main")]);
    let full = container.read_lock("three");
    let stamp = fs::metadata(container.root().join("instances/three/instance.lock"))
        .unwrap()
        .modified()
        .unwrap();
    assert_passes(&container.up(&sha));
    for name in ["one", "two"] {
        assert!(container.worktree(name, "app").join("app.txt").is_file());
        assert!(container.read_lock(name).contains("  app: "), "{name}");
    }
    assert_eq!(container.read_lock("three"), full);
    assert_eq!(
        fs::metadata(container.root().join("instances/three/instance.lock"))
            .unwrap()
            .modified()
            .unwrap(),
        stamp
    );
}

#[test]
fn the_other_keys_of_the_lock_stay_when_it_is_written() {
    let container = Container::new("wt_keys");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    container.lock(
        "work",
        &lock_text("  control: pr:7\n", &[("control", &control)]),
    );
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    assert_eq!(
        container.read_lock("work"),
        lock_text(
            "  control: pr:7\n",
            &[("control", &control), ("app", &base)]
        )
    );
}

#[test]
fn a_local_branch_that_origin_has_all_of_is_moved_and_one_with_other_commits_stops() {
    let container = Container::new("wt_branch_kept");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    let old = container.inspect("app", &["rev-parse", "origin/main"]);
    container.inspect("app", &["branch", "wt/work", &old]);
    let next = container.advance("app", "main", "app.txt", "b");
    assert_passes(&container.up(&sha));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), next);
    let worktree = container.worktree("work", "app");
    assert_eq!(
        container
            .setup_git(&worktree, &["rev-parse", "HEAD"])
            .trim(),
        next
    );
    // A branch with a commit of its own is kept, and its worktree is not made.
    container.inspect(
        "app",
        &["worktree", "remove", "--force", worktree.to_str().unwrap()],
    );
    container.lock("work", &lock_text("", &[("control", &control)]));
    let own = container.inspect(
        "app",
        &[
            "commit-tree",
            "-m",
            "own",
            &format!("{next}^{{tree}}"),
            "-p",
            &next,
        ],
    );
    container.inspect("app", &["update-ref", "refs/heads/wt/work", &own]);
    let text = assert_stops(
        &container.up(&sha),
        &[
            "the branch \"wt/work\" of the repo \"app\" has commits that its base lacks",
            "those commits are not in \"origin/main\"",
        ],
    );
    assert!(text.contains("repos/app.git"), "{text}");
    assert!(
        text.contains("merge them into the base through a pull request"),
        "{text}"
    );
    assert!(text.contains("git branch -m"), "{text}");
    assert!(!text.contains("push the branch to origin"), "{text}");
    assert!(text.contains("lost for good"), "{text}");
    assert!(text.contains("run wd up again"), "{text}");
    assert!(!container.read_lock("work").contains("app:"));
    assert!(!worktree.exists());
}

#[test]
fn a_branch_that_is_checked_out_in_another_worktree_stops_and_is_not_moved() {
    let container = Container::new("wt_checked_out");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    let elsewhere = container.path("elsewhere");
    container.inspect(
        "app",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt/work",
            elsewhere.to_str().unwrap(),
            "origin/main",
        ],
    );
    let old = container.inspect("app", &["rev-parse", "wt/work"]);
    let next = container.advance("app", "main", "app.txt", "b");
    assert_ne!(old, next);
    let text = assert_stops(
        &container.up(&sha),
        &[
            "the branch \"wt/work\" of the repo \"app\" is checked out in another worktree",
            "elsewhere",
            "run wd up again",
        ],
    );
    assert!(!text.contains("already used"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), old);
    assert_eq!(
        container.read_lock("work"),
        lock_text("", &[("control", &control)])
    );
    assert!(!container.worktree("work", "app").exists());
}

#[test]
fn a_lock_without_port_base_is_read_and_stays_without_it_when_it_is_written() {
    let container = Container::new("wt_no_port");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    let before = format!("created_at: 2026-09-30T12:34:56Z\nsha:\n  control: {control}\n");
    container.lock("work", &before);
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {base}\n")
    );
}

#[test]
fn a_worktree_that_a_stopped_run_made_without_saving_the_lock_is_recorded_by_the_next_run() {
    let container = Container::new("wt_resume");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let dir = container.root().join("instances/work");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let out = container.up(&sha);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_stops(&out, &["instance.lock"]);
    let worktree = container.worktree("work", "app");
    assert!(worktree.join("app.txt").is_file());
    assert_eq!(container.read_lock("work"), before);
    // Origin has moved on since, and the worktree is recorded at the commit that it was made from.
    let made_from = container.inspect("app", &["rev-parse", "origin/main"]);
    container.advance("app", "main", "app.txt", "b");
    assert_passes(&container.up(&sha));
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {made_from}\n")
    );
    assert_eq!(fs::read_to_string(worktree.join("app.txt")).unwrap(), "a");
    assert_passes(&container.up(&sha));
    assert_eq!(container.read_lock("work").matches("app:").count(), 1);
}

/// Runs `wd internal up` while a directory is at the path of the worktree, so that the bare of the repo is there and nothing else is made, and then clears the path.
#[allow(clippy::unwrap_used)]
fn make_the_bare_of_app_with_the_path_taken(container: &Container, sha: &str, worktree: &Path) {
    fs::create_dir_all(worktree).unwrap();
    fs::write(worktree.join("mine.txt"), "").unwrap();
    assert_stops(&container.up(sha), &["is there"]);
    fs::remove_dir_all(worktree).unwrap();
}

#[test]
fn a_worktree_that_a_stopped_run_made_and_the_user_deleted_is_made_again_and_recorded() {
    let container = Container::new("wt_resume_deleted");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let dir = container.root().join("instances/work");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let out = container.up(&sha);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_stops(&out, &["instance.lock"]);
    let worktree = container.worktree("work", "app");
    assert!(worktree.join("app.txt").is_file());
    fs::remove_dir_all(&worktree).unwrap();
    // The bare still lists the worktree, which only `worktree prune` forgets.
    assert!(
        container
            .inspect("app", &["worktree", "list", "--porcelain"])
            .contains("prunable")
    );
    let made_from = container.inspect("app", &["rev-parse", "origin/main"]);
    let out = container.up(&sha);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(worktree.join("app.txt").is_file());
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {made_from}\n")
    );
    assert_eq!(
        container.inspect("app", &["rev-parse", "wt/work"]),
        made_from
    );
    let listed = container.inspect("app", &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("prunable"), "{listed}");
    assert_eq!(listed.matches("worktree ").count(), 2, "{listed}");
    assert_passes(&container.up(&sha));
}

#[test]
fn a_deleted_worktree_with_a_commit_that_origin_lacks_stops_for_the_branch_and_not_for_the_path() {
    let container = Container::new("wt_deleted_commits");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let sha = with_app(&container);
    let worktree = container.worktree("work", "app");
    let shown = worktree.to_str().unwrap();
    make_the_bare_of_app_with_the_path_taken(&container, &sha, &worktree);
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    container.inspect(
        "app",
        &["worktree", "add", "-q", "-b", "wt/work", shown, &base],
    );
    fs::write(worktree.join("app.txt"), "mine").unwrap();
    container.setup_git(&worktree, &["commit", "-q", "-am", "mine"]);
    fs::remove_dir_all(&worktree).unwrap();
    let text = assert_stops(
        &container.up(&sha),
        &["the branch \"wt/work\" of the repo \"app\" has commits that its base lacks"],
    );
    assert!(!text.contains("cannot be made at"), "{text}");
    assert!(!worktree.exists());
}

/// Makes a stale entry in the bare of app at the path of the worktree of `work`: the worktree is made with `args` before the path and the base, a commit is made in it when `commit` is set, and its directory is deleted. Returns the commit that the entry has.
#[allow(clippy::unwrap_used)]
fn make_a_stale_entry(
    container: &Container,
    worktree: &Path,
    args: &[&str],
    commit: bool,
) -> String {
    let shown = worktree.to_str().unwrap();
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    container.inspect(
        "app",
        &[&["worktree", "add", "-q"], args, &[shown, &base]].concat(),
    );
    if commit {
        fs::write(worktree.join("app.txt"), "mine").unwrap();
        container.setup_git(worktree, &["commit", "-q", "-am", "mine"]);
    }
    let head = container.setup_git(worktree, &["rev-parse", "HEAD"]);
    fs::remove_dir_all(worktree).unwrap();
    head.trim().to_owned()
}

#[test]
fn only_the_stale_entry_at_the_path_of_the_worktree_is_forgotten_and_another_one_stays() {
    let container = Container::new("wt_stale_other");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let worktree = container.worktree("work", "app");
    make_the_bare_of_app_with_the_path_taken(&container, &sha, &worktree);
    make_a_stale_entry(&container, &worktree, &["-b", "wt/work"], false);
    // A scratch worktree somewhere else, detached at a commit that only it has, whose directory is gone.
    let scratch = container.path("scratch/tmp");
    let only_here = make_a_stale_entry(&container, &scratch, &["--detach"], true);
    let admin = container.bare("app").join("worktrees");
    let entries = fs::read_dir(&admin).unwrap().count();
    assert_eq!(entries, 2);
    assert_passes(&container.up(&sha));
    assert!(worktree.join("app.txt").is_file());
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {base}\n")
    );
    let listed = container.inspect("app", &["worktree", "list", "--porcelain"]);
    assert!(listed.contains(scratch.to_str().unwrap()), "{listed}");
    assert!(listed.contains("prunable"), "{listed}");
    assert_eq!(fs::read_dir(&admin).unwrap().count(), 2);
    assert_eq!(
        container.inspect("app", &["rev-parse", "--verify", &only_here]),
        only_here
    );
    assert_passes(&container.up(&sha));
    assert_eq!(fs::read_dir(&admin).unwrap().count(), 2);
}

#[test]
fn a_stale_detached_entry_at_the_path_with_a_commit_that_origin_lacks_stops_and_stays() {
    let container = Container::new("wt_stale_detached");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let worktree = container.worktree("work", "app");
    make_the_bare_of_app_with_the_path_taken(&container, &sha, &worktree);
    let only_here = make_a_stale_entry(&container, &worktree, &["--detach"], true);
    let text = assert_stops(
        &container.up(&sha),
        &[
            worktree.to_str().unwrap(),
            &format!("\"{only_here}\""),
            "the base \"origin/main\" does not have it",
        ],
    );
    assert!(text.contains("repos/app.git"), "{text}");
    assert!(!worktree.exists());
    assert_eq!(container.read_lock("work"), before);
    let listed = container.inspect("app", &["worktree", "list", "--porcelain"]);
    assert!(listed.contains(worktree.to_str().unwrap()), "{listed}");
    assert_eq!(
        container.inspect("app", &["rev-parse", "--verify", &only_here]),
        only_here
    );
}

#[test]
fn a_stale_detached_entry_at_the_path_at_a_commit_that_origin_has_is_forgotten() {
    let container = Container::new("wt_stale_origin");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let worktree = container.worktree("work", "app");
    make_the_bare_of_app_with_the_path_taken(&container, &sha, &worktree);
    make_a_stale_entry(&container, &worktree, &["--detach"], false);
    assert_passes(&container.up(&sha));
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    assert!(worktree.join("app.txt").is_file());
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {base}\n")
    );
    let listed = container.inspect("app", &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("prunable"), "{listed}");
}

#[test]
fn a_locked_worktree_whose_directory_is_gone_is_in_the_way_until_it_is_unlocked() {
    let container = Container::new("wt_locked_gone");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let worktree = container.worktree("work", "app");
    let shown = worktree.to_str().unwrap();
    make_the_bare_of_app_with_the_path_taken(&container, &sha, &worktree);
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    container.inspect(
        "app",
        &["worktree", "add", "-q", "-b", "wt/work", shown, &base],
    );
    container.inspect("app", &["worktree", "lock", shown]);
    fs::remove_dir_all(&worktree).unwrap();
    let text = assert_stops(
        &container.up(&sha),
        &[shown, "its directory is missing", "git worktree unlock"],
    );
    assert!(text.contains("repos/app.git"), "{text}");
    assert!(!worktree.exists());
    assert_eq!(container.read_lock("work"), before);
    container.inspect("app", &["worktree", "unlock", shown]);
    assert_passes(&container.up(&sha));
    assert!(worktree.join("app.txt").is_file());
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  app: {base}\n")
    );
}

#[test]
fn a_path_that_is_taken_by_something_else_stops_naming_the_path_and_the_lock_stays() {
    let container = Container::new("wt_in_the_way");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let before = container.read_lock("work");
    let sha = with_app(&container);
    let worktree = container.worktree("work", "app");
    let shown = worktree.to_str().unwrap();
    fs::create_dir_all(&worktree).unwrap();
    fs::write(worktree.join("mine.txt"), "").unwrap();
    let text = assert_stops(&container.up(&sha), &[shown, "is there"]);
    assert!(text.contains("not a worktree"), "{text}");
    assert_eq!(container.read_lock("work"), before);
    fs::remove_dir_all(&worktree).unwrap();
    // A worktree of the bare on another branch, and one with a commit that origin does not have.
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    container.inspect(
        "app",
        &["worktree", "add", "-q", "-b", "other", shown, &base],
    );
    let text = assert_stops(
        &container.up(&sha),
        &[shown, "not on the branch \"wt/work\""],
    );
    assert!(text.contains("repos/app.git"), "{text}");
    container.inspect("app", &["worktree", "remove", shown]);
    container.inspect(
        "app",
        &["worktree", "add", "-q", "-b", "wt/work", shown, &base],
    );
    fs::write(worktree.join("app.txt"), "mine").unwrap();
    container.setup_git(&worktree, &["commit", "-q", "-am", "mine"]);
    assert_stops(
        &container.up(&sha),
        &[shown, "has commits that \"origin/main\" does not have"],
    );
    assert_eq!(container.read_lock("work"), before);
}

#[test]
fn an_empty_directory_at_the_path_of_a_new_worktree_is_used() {
    let container = Container::new("wt_empty_dir");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    fs::create_dir_all(container.worktree("work", "app")).unwrap();
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    assert!(container.worktree("work", "app").join("app.txt").is_file());
}

#[test]
fn a_default_ref_that_origin_does_not_have_stops_before_the_worktree_and_keeps_the_earlier_ones() {
    let container = Container::new("wt_base_missing");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    container.origin("app", "main", &[("app.txt", "a")]);
    container.origin("tool", "main", &[("tool.txt", "t")]);
    let sha = container.control(&[("control", "develop"), ("app", "main"), ("tool", "nowhere")]);
    assert_stops(
        &container.up(&sha),
        &["origin of the repo \"tool\" has no branch \"nowhere\""],
    );
    // The worktree of app was made and recorded, so that the next run does not make it again.
    assert!(container.worktree("work", "app").join("app.txt").is_file());
    assert!(container.read_lock("work").contains("  app: "));
    assert!(!container.worktree("work", "tool").exists());
    assert!(!container.read_lock("work").contains("tool:"));
}

#[test]
fn an_entry_of_instances_that_is_not_an_instance_is_named_and_left_alone() {
    let container = Container::new("wt_skipped");
    let sha = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&sha));
    container.instance("work", &[("control", "develop")]);
    let instances = container.root().join("instances");
    fs::create_dir_all(instances.join("Bad Name")).unwrap();
    fs::create_dir_all(instances.join("nolock")).unwrap();
    fs::create_dir_all(instances.join("broken")).unwrap();
    fs::write(instances.join("broken/instance.lock"), "port_base: 1\n").unwrap();
    fs::write(instances.join("file"), "").unwrap();
    std::os::unix::fs::symlink("work", instances.join("link")).unwrap();
    let sha = with_app(&container);
    let out = container.up(&sha);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stderr(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5, "{text}");
    for (name, reason) in [
        ("\"Bad Name\"", "its name is not a canonical name"),
        (
            "\"broken\"",
            "line 1, column 12: `port_base` is 1, which is not between 10000 and 32600",
        ),
        ("\"file\"", "it is not a directory"),
        ("\"link\"", "it is not a directory"),
        ("\"nolock\"", "it has no instance.lock"),
    ] {
        let line = format!("wd: the entry {name} of instances/ is left alone: {reason}");
        assert!(lines.contains(&line.as_str()), "{line}\n{text}");
    }
    assert!(container.worktree("work", "app").is_dir());
    assert!(!instances.join("nolock/repos").exists());
}

#[test]
fn a_workspace_without_instances_has_nothing_to_add() {
    let container = Container::new("wt_none");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    assert!(!container.root().join("instances").exists());
}

/// Brings a workspace with `control` and `app` up, with the instances `names` that have a worktree of both, and returns the commit of a control that no longer lists `app`.
fn without_app(container: &Container, names: &[&str]) -> String {
    let sha = with_app(container);
    assert_passes(&container.up(&sha));
    for name in names {
        container.instance(name, &[("control", "develop"), ("app", "main")]);
    }
    container.control(&[("control", "develop")])
}

#[test]
fn a_repo_that_workspace_yaml_dropped_loses_its_worktrees_its_lock_entries_and_its_bare() {
    let container = Container::new("rm_all");
    let next = without_app(&container, &["one", "two"]);
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    let app = container.inspect("app", &["rev-parse", "origin/main"]);
    container.lock(
        "one",
        &lock_text("  app: pr:3\n", &[("control", &control), ("app", &app)]),
    );
    // Origin of the dropped repo is not asked for anything.
    fs::remove_dir_all(container.path("origins/me/app.git")).unwrap();
    let out = container.up(&next);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stderr.is_empty(), "{}", stderr(&out));
    assert!(!container.bare("app").exists());
    for name in ["one", "two"] {
        assert!(!container.worktree(name, "app").exists());
        assert!(
            container
                .worktree(name, "control")
                .join("workspace.yaml")
                .is_file()
        );
    }
    assert_eq!(
        container.read_lock("one"),
        lock_text("", &[("control", &control)])
    );
    assert!(!container.read_lock("two").contains("app"));
    assert!(container.read_lock("two").contains("port_base: 10100"));
    // The control no longer lists the worktree of the dropped repo.
    assert_eq!(
        container
            .inspect("control", &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        3
    );
    assert_passes(&container.up(&next));
}

#[test]
fn a_dropped_repo_without_instances_loses_only_its_bare() {
    let container = Container::new("rm_bare");
    let next = without_app(&container, &[]);
    assert_passes(&container.up(&next));
    assert!(!container.bare("app").exists());
    assert!(container.bare("control").is_dir());
}

#[test]
fn a_change_in_a_worktree_of_a_dropped_repo_stops_naming_the_repo_and_the_instance_and_removes_nothing()
 {
    let container = Container::new("rm_dirty");
    let next = without_app(&container, &["one", "two"]);
    let lock = container.read_lock("one");
    fs::write(container.worktree("one", "app").join("app.txt"), "changed").unwrap();
    let text = assert_stops(
        &container.up(&next),
        &["the worktree of the repo \"app\" in the instance \"one\" has changes"],
    );
    assert!(!text.contains("\"two\""), "{text}");
    assert_eq!(container.read_lock("one"), lock);
    assert!(container.worktree("two", "app").join("app.txt").is_file());
    assert!(container.bare("app").is_dir());
    fs::write(container.worktree("one", "app").join("app.txt"), "a").unwrap();
    fs::write(
        container.worktree("two", "app").join("new.txt"),
        "untracked",
    )
    .unwrap();
    assert_stops(
        &container.up(&next),
        &["the worktree of the repo \"app\" in the instance \"two\" has changes"],
    );
    assert!(container.worktree("one", "app").join("app.txt").is_file());
}

#[test]
fn work_that_only_the_bare_has_stops_the_removal_and_nothing_else_is_done_before_it() {
    let container = Container::new("rm_unpushed");
    without_app(&container, &["one"]);
    let worktree = container.worktree("one", "app");
    fs::write(worktree.join("app.txt"), "mine").unwrap();
    container.setup_git(&worktree, &["commit", "-q", "-am", "mine"]);
    // A repo that the new workspace.yaml adds is not made before the check.
    container.origin("tool", "main", &[("tool.txt", "t")]);
    let next_with_tool = container.control(&[("control", "develop"), ("tool", "main")]);
    let text = assert_stops(
        &container.up(&next_with_tool),
        &["the repo \"app\" has commits that origin does not have"],
    );
    assert!(!text.contains("has changes"), "{text}");
    assert!(!container.bare("tool").exists());
    assert!(container.bare("app").is_dir());
    // Pushed, the work is saved, and the tracking branch of origin is updated by the push.
    container.setup_git(
        &worktree,
        &[
            "push",
            "--no-verify",
            "-q",
            "origin",
            "HEAD:refs/heads/wt/one",
        ],
    );
    let next = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&next));
    assert!(!container.bare("app").exists());
}

#[test]
fn a_commit_on_another_branch_or_in_the_stash_of_the_bare_is_work_that_is_not_saved() {
    let container = Container::new("rm_other_refs");
    let next = without_app(&container, &["one"]);
    let tip = container.inspect("app", &["rev-parse", "origin/main"]);
    let own = container.inspect(
        "app",
        &[
            "commit-tree",
            "-m",
            "own",
            &format!("{tip}^{{tree}}"),
            "-p",
            &tip,
        ],
    );
    for reference in ["refs/heads/side", "refs/stash", "refs/tags/t"] {
        container.inspect("app", &["update-ref", reference, &own]);
        assert_stops(
            &container.up(&next),
            &["the repo \"app\" has commits that origin does not have"],
        );
        container.inspect("app", &["update-ref", "-d", reference]);
    }
    assert_passes(&container.up(&next));
}

#[test]
fn the_commit_that_the_lock_records_is_not_work_even_when_no_ref_of_origin_has_it() {
    let container = Container::new("rm_base");
    let next = without_app(&container, &[]);
    let tip = container.inspect("app", &["rev-parse", "origin/main"]);
    let base = container.inspect(
        "app",
        &[
            "commit-tree",
            "-m",
            "base",
            &format!("{tip}^{{tree}}"),
            "-p",
            &tip,
        ],
    );
    container.inspect("app", &["update-ref", "refs/heads/wt/one", &base]);
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    container.lock("one", &lock_text("", &[("control", &control)]));
    assert_stops(
        &container.up(&next),
        &["the repo \"app\" has commits that origin does not have"],
    );
    container.lock(
        "one",
        &lock_text("", &[("control", &control), ("app", &base)]),
    );
    assert_passes(&container.up(&next));
    assert!(!container.bare("app").exists());
    assert_eq!(
        container.read_lock("one"),
        lock_text("", &[("control", &control)])
    );
}

#[test]
fn an_untracked_file_is_a_change_whatever_show_untracked_files_says() {
    let container = Container::new("rm_untracked");
    let next = without_app(&container, &["one"]);
    container.inspect("app", &["config", "status.showUntrackedFiles", "no"]);
    let new = container.worktree("one", "app").join("new.txt");
    fs::write(&new, "untracked").unwrap();
    assert_stops(
        &container.up(&next),
        &["the worktree of the repo \"app\" in the instance \"one\" has changes"],
    );
    assert!(new.is_file() && container.bare("app").is_dir());
}

/// Brings up `control` and `app`, whose origin has a `.gitignore` of `*.log`, with the instance `one` that has both worktrees, and returns the commit of a control that dropped `app`.
fn without_app_that_ignores_logs(container: &Container) -> String {
    container.origin(
        "app",
        "main",
        &[("app.txt", "a"), (".gitignore", "*.log\n")],
    );
    let sha = container.control(&[("control", "develop"), ("app", "main")]);
    assert_passes(&container.up(&sha));
    container.instance("one", &[("control", "develop"), ("app", "main")]);
    container.control(&[("control", "develop")])
}

/// What `git status` shows in `worktree` with the home of the container, where the global configuration is.
#[allow(clippy::unwrap_used)]
fn status_of(container: &Container, worktree: &Path) -> String {
    let out = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(worktree)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", container.path("home"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn an_untracked_file_that_the_global_excludes_file_hides_is_a_change() {
    let container = Container::new("rm_global_excludes");
    let next = without_app_that_ignores_logs(&container);
    fs::create_dir_all(container.path("home")).unwrap();
    fs::write(container.path("home/ignore"), "*.md\n").unwrap();
    fs::write(
        container.path("home/.gitconfig"),
        format!(
            "[core]\n\texcludesFile = {}\n",
            container.path("home/ignore").display()
        ),
    )
    .unwrap();
    let notes = container.worktree("one", "app").join("NOTES.md");
    fs::write(&notes, "mine").unwrap();
    assert_eq!(status_of(&container, &container.worktree("one", "app")), "");
    assert_stops(
        &container.up(&next),
        &["the worktree of the repo \"app\" in the instance \"one\" has changes"],
    );
    assert!(notes.is_file() && container.bare("app").is_dir());
}

#[test]
fn an_untracked_file_that_the_info_exclude_of_the_bare_hides_is_a_change() {
    let container = Container::new("rm_info_exclude");
    let next = without_app_that_ignores_logs(&container);
    fs::create_dir_all(container.bare("app").join("info")).unwrap();
    fs::write(container.bare("app").join("info/exclude"), "secret.txt\n").unwrap();
    let secret = container.worktree("one", "app").join("secret.txt");
    fs::write(&secret, "mine").unwrap();
    assert_eq!(status_of(&container, &container.worktree("one", "app")), "");
    assert_stops(
        &container.up(&next),
        &["the worktree of the repo \"app\" in the instance \"one\" has changes"],
    );
    assert!(secret.is_file() && container.bare("app").is_dir());
}

#[test]
fn a_file_that_the_gitignore_of_the_repo_names_is_not_a_change_and_goes_with_the_worktree() {
    let container = Container::new("rm_gitignored");
    let next = without_app_that_ignores_logs(&container);
    let log = container.worktree("one", "app").join("debug.log");
    fs::write(&log, "noise").unwrap();
    assert_eq!(status_of(&container, &container.worktree("one", "app")), "");
    assert_passes(&container.up(&next));
    assert!(!container.worktree("one", "app").exists());
    assert!(!container.bare("app").exists());
}

#[test]
fn a_worktree_of_a_dropped_repo_that_wd_does_not_know_stops_naming_its_path_and_removes_nothing() {
    let container = Container::new("rm_foreign");
    let next = without_app(&container, &["one", "Upper"]);
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    container.instance("two", &[("control", "develop"), ("app", "main")]);
    container.lock(
        "two",
        &fs::read_to_string(container.root().join("instances/two/instance.lock"))
            .unwrap()
            .replace("port_base: 10100", "port_base: 1"),
    );
    fs::write(container.worktree("two", "app").join("new.txt"), "mine").unwrap();
    let elsewhere = container.path("elsewhere");
    container.inspect(
        "app",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            elsewhere.to_str().unwrap(),
            &base,
        ],
    );
    let out = container.up(&next);
    let text = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    for part in [
        "wd: the entry \"two\" of instances/ is left alone",
        "wd: the entry \"Upper\" of instances/ is left alone",
    ] {
        assert!(text.contains(part), "{text}");
    }
    let text = assert_stops(
        &Output {
            stderr: text
                .lines()
                .skip_while(|line| !line.starts_with("wd: error: "))
                .map(|line| format!("{line}\n"))
                .collect::<String>()
                .into_bytes(),
            ..out
        },
        &[
            &format!(
                "has the worktree {}",
                quote(&container.worktree("two", "app"))
            ),
            &format!(
                "has the worktree {}",
                quote(&container.worktree("Upper", "app"))
            ),
            &format!("has the worktree {}", quote(&elsewhere)),
            "a worktree that wd does not remove",
        ],
    );
    assert!(!text.contains("\"one\""), "{text}");
    assert!(container.bare("app").is_dir());
    for path in [
        container.worktree("one", "app"),
        container.worktree("two", "app").join("new.txt"),
        container.worktree("Upper", "app"),
        elsewhere,
    ] {
        assert!(path.exists(), "{}", path.display());
    }
    assert!(container.read_lock("one").contains("app:"));
}

#[test]
fn a_locked_worktree_whose_directory_is_gone_stops_before_anything_is_removed() {
    let container = Container::new("rm_stays");
    let next = without_app(&container, &["one", "two"]);
    let locked = container.worktree("two", "app");
    container.inspect("app", &["worktree", "lock", locked.to_str().unwrap()]);
    fs::remove_dir_all(&locked).unwrap();
    let lock = container.read_lock("one");
    let text = assert_stops(
        &container.up(&next),
        &[&format!("has the worktree {}", quote(&locked))],
    );
    assert!(!text.contains("already"), "{text}");
    assert!(container.bare("app").is_dir());
    assert!(container.worktree("one", "app").is_dir());
    assert_eq!(container.read_lock("one"), lock);
    assert!(container.read_lock("two").contains("app:"));
    container.inspect("app", &["worktree", "unlock", locked.to_str().unwrap()]);
    assert_passes(&container.up(&next));
    assert!(!container.bare("app").exists());
}

#[test]
fn a_locked_worktree_of_an_instance_stops_naming_it_before_any_other_worktree_is_removed() {
    let container = Container::new("rm_locked");
    let next = without_app(&container, &["one", "two"]);
    let locked = container.worktree("two", "app");
    container.inspect("app", &["worktree", "lock", locked.to_str().unwrap()]);
    let lock = container.read_lock("one");
    let text = assert_stops(
        &container.up(&next),
        &[&format!("has the worktree {}", quote(&locked))],
    );
    assert!(!text.contains("already"), "{text}");
    assert!(container.bare("app").is_dir() && locked.is_dir());
    assert!(container.worktree("one", "app").is_dir());
    assert_eq!(container.read_lock("one"), lock);
    container.inspect("app", &["worktree", "unlock", locked.to_str().unwrap()]);
    assert_passes(&container.up(&next));
    assert!(!container.bare("app").exists());
}

#[test]
fn work_that_appears_in_the_bare_right_before_it_goes_stops_and_keeps_the_lock_entries() {
    let container = Container::new("rm_last");
    let next = without_app(&container, &["one", "two"]);
    let tip = container.inspect("app", &["rev-parse", "origin/main"]);
    let own = container.inspect(
        "app",
        &[
            "commit-tree",
            "-m",
            "own",
            &format!("{tip}^{{tree}}"),
            "-p",
            &tip,
        ],
    );
    let bare = container.bare("app");
    // The commit appears once, after `worktree prune`, which is the last git call before the final check.
    let done = container.path("run/injected");
    container.wrap_git(&format!(
        "case \"$*\" in *\"repos/app.git worktree prune\"*) [ -e {done} ] || {{ : > {done}; {git} --git-dir {bare} update-ref refs/heads/side {own}; }} ;; esac",
        done = done.display(),
        git = real_git().display(),
        bare = bare.display()
    ));
    let lock = container.read_lock("one");
    let text = assert_stops(
        &container.up(&next),
        &[
            "the repo \"app\" has commits that origin does not have",
            "the bares of them are not removed, although the worktrees of the instances that had no change are removed already",
        ],
    );
    assert!(!text.contains("has changes"), "{text}");
    assert!(bare.is_dir());
    for name in ["one", "two"] {
        assert!(!container.worktree(name, "app").exists());
        assert!(container.read_lock(name).contains(&format!("app: {tip}")));
    }
    assert_eq!(container.read_lock("one"), lock);
    assert_eq!(container.inspect("app", &["rev-parse", "side"]), own);
    // The work is saved by hand, and origin has since lost the commit that the instances started from, as an earlier fetch of the repo would have shown.
    container.inspect("app", &["update-ref", "-d", "refs/heads/side"]);
    let rewritten = container.inspect(
        "app",
        &["commit-tree", "-m", "rewritten", &format!("{tip}^{{tree}}")],
    );
    container.inspect(
        "app",
        &["update-ref", "refs/remotes/origin/main", &rewritten],
    );
    let out = container.up(&next);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!bare.exists());
    assert!(!container.read_lock("one").contains("app"));
    assert!(!container.read_lock("two").contains("app"));
}

#[test]
fn a_worktree_that_appears_after_the_prune_stops_the_removal_naming_it_and_keeps_the_lock_entries()
{
    let container = Container::new("rm_after_prune");
    let next = without_app(&container, &["one", "two"]);
    let tip = container.inspect("app", &["rev-parse", "origin/main"]);
    let bare = container.bare("app");
    let appeared = container.path("scratch/appeared");
    // A worktree is made once, after `worktree prune`, which is the last git call before the final check.
    let done = container.path("run/injected");
    container.wrap_git(&format!(
        "case \"$*\" in *\"repos/app.git worktree prune\"*) [ -e {done} ] || {{ : > {done}; {git} --git-dir {bare} worktree add -q --detach {appeared} {tip}; }} ;; esac",
        done = done.display(),
        git = real_git().display(),
        bare = bare.display(),
        appeared = appeared.display()
    ));
    let text = assert_stops(
        &container.up(&next),
        &[
            &format!("has the worktree {}", quote(&appeared)),
            "the bares of them are not removed, although the worktrees of the instances that had no change are removed already",
        ],
    );
    assert!(!text.contains("has changes"), "{text}");
    assert!(bare.is_dir() && appeared.is_dir());
    for name in ["one", "two"] {
        assert!(!container.worktree(name, "app").exists());
        assert!(container.read_lock(name).contains(&format!("app: {tip}")));
    }
    // The worktree is removed by hand, and the next run goes on.
    container.inspect("app", &["worktree", "remove", appeared.to_str().unwrap()]);
    assert_passes(&container.up(&next));
    assert!(!bare.exists());
    assert!(!container.read_lock("one").contains("app"));
}

#[test]
fn a_worktree_that_git_cannot_remove_stops_with_what_git_says_and_keeps_the_lock_entries() {
    let container = Container::new("rm_git_fails");
    let next = without_app(&container, &["one", "two"]);
    let tip = container.inspect("app", &["rev-parse", "origin/main"]);
    let bare = container.bare("app");
    container.wrap_git(
        "case \"$*\" in *\"repos/app.git worktree remove\"*instances/two/*) echo 'fatal: cannot remove' >&2; status=128 ;; esac",
    );
    let text = assert_stops(
        &container.up(&next),
        &["git worktree remove failed with", "fatal: cannot remove"],
    );
    assert!(!text.contains("has changes"), "{text}");
    assert!(bare.is_dir());
    for name in ["one", "two"] {
        assert!(container.read_lock(name).contains(&format!("app: {tip}")));
    }
    container.wrap_git(":");
    assert_passes(&container.up(&next));
    assert!(!bare.exists());
}

#[test]
fn work_that_appears_in_the_bare_while_another_repo_is_fetched_is_found_before_the_bare_goes() {
    let container = Container::new("rm_late");
    without_app(&container, &["one"]);
    container.origin("tool", "main", &[("tool.txt", "t")]);
    let with_tool = container.control(&[("control", "develop"), ("tool", "main")]);
    let tip = container.inspect("app", &["rev-parse", "origin/main"]);
    let own = container.inspect(
        "app",
        &[
            "commit-tree",
            "-m",
            "own",
            &format!("{tip}^{{tree}}"),
            "-p",
            &tip,
        ],
    );
    let bare = container.bare("app");
    container.wrap_git(&format!(
        "case \"$*\" in *\"repos/tool.git fetch\"*) {} --git-dir {} update-ref refs/heads/side {own} ;; esac",
        real_git().display(),
        bare.display()
    ));
    let text = assert_stops(
        &container.up(&with_tool),
        &["the repo \"app\" has commits that origin does not have"],
    );
    assert!(!text.contains("has changes"), "{text}");
    assert!(bare.is_dir() && container.worktree("one", "app").is_dir());
    assert!(container.read_lock("one").contains("app:"));
    assert_eq!(container.inspect("app", &["rev-parse", "side"]), own);
}

#[test]
fn a_worktree_path_that_is_a_file_or_a_dangling_symlink_is_named_in_the_error() {
    let container = Container::new("rm_not_dir");
    let next = without_app(&container, &["one"]);
    let worktree = container.worktree("one", "app");
    let shown = worktree.to_str().unwrap();
    container.inspect("app", &["worktree", "remove", "--force", shown]);
    fs::write(&worktree, "").unwrap();
    let text = assert_stops(&container.up(&next), &[shown]);
    assert!(!text.contains("install git"), "{text}");
    fs::remove_file(&worktree).unwrap();
    std::os::unix::fs::symlink("nowhere", &worktree).unwrap();
    let text = assert_stops(&container.up(&next), &[shown]);
    assert!(!text.contains("install git"), "{text}");
    assert!(container.bare("app").is_dir());
}

#[test]
fn what_a_stopped_removal_left_of_a_bare_is_removed_and_is_not_a_bare() {
    let container = Container::new("rm_leftover");
    let next = without_app(&container, &["one"]);
    let leftover = container.root().join("repos/app.git.removing");
    fs::create_dir_all(leftover.join("objects")).unwrap();
    fs::write(leftover.join("HEAD"), "").unwrap();
    let before = container.read_lock("one");
    let out = container.up(&next);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stderr(&out),
        "wd: the entry \"app.git.removing\" of repos/ is what a stopped run left of the bare of the repo \"app\", and it is removed\n"
    );
    assert!(!leftover.exists() && !container.bare("app").exists());
    assert_ne!(container.read_lock("one"), before);
    let repos: Vec<String> = fs::read_dir(container.root().join("repos"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(repos, ["control.git"]);
}

#[test]
fn the_details_of_the_work_that_is_not_saved_are_cut_to_fifteen_lines() {
    let container = Container::new("rm_many");
    let names: Vec<String> = (0..20).map(|n| format!("i{n:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let next = without_app(&container, &refs);
    for name in &names {
        fs::write(container.worktree(name, "app").join("app.txt"), "changed").unwrap();
    }
    let text = assert_stops(
        &container.up(&next),
        &["has changes", "wd: error: and 7 more"],
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 17, "{text}");
    assert!(
        lines[0].contains("there is work that is not saved"),
        "{text}"
    );
}

#[test]
fn what_a_stopped_making_of_the_bare_of_a_dropped_repo_left_is_removed() {
    let container = Container::new("making_dropped");
    let next = without_app(&container, &["one"]);
    let left = container.root().join("repos/gone.git.making");
    fs::create_dir_all(left.join("objects")).unwrap();
    assert_eq!(
        stderr(&container.up(&next)),
        "wd: the entry \"gone.git.making\" of repos/ is what a stopped run left of the bare of the repo \"gone\", and it is removed\n"
    );
    assert!(!left.exists());
}

#[test]
fn an_entry_of_repos_that_is_not_the_bare_of_a_repo_is_named_and_left_alone() {
    let container = Container::new("rm_entries");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    let repos = container.root().join("repos");
    fs::create_dir_all(repos.join("Upper.git")).unwrap();
    fs::create_dir_all(repos.join("plain")).unwrap();
    fs::write(repos.join("notes.txt"), "").unwrap();
    std::os::unix::fs::symlink("app.git", repos.join("link.git")).unwrap();
    let out = container.up(&sha);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stderr(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    for name in ["Upper.git", "link.git", "notes.txt", "plain"] {
        let line = format!(
            "wd: the entry \"{name}\" of repos/ is not the bare repo of a repo and is left alone"
        );
        assert!(lines.contains(&line.as_str()), "{line}\n{text}");
    }
    assert!(repos.join("Upper.git").is_dir() && repos.join("notes.txt").is_file());
}

#[test]
fn a_directory_of_a_dropped_name_that_is_not_a_repo_stops_with_what_git_says() {
    let container = Container::new("rm_not_repo");
    let sha = with_app(&container);
    assert_passes(&container.up(&sha));
    fs::create_dir_all(container.bare("stray")).unwrap();
    assert_stops(
        &container.up(&sha),
        &["git rev-list failed with", "repos/stray.git"],
    );
}

fn applied(container: &Container) -> PathBuf {
    container.root().join(".wd/workspace.yaml")
}

#[test]
fn the_workspace_yaml_of_the_commit_is_copied_byte_for_byte_into_wd_with_the_other_files_left() {
    let container = Container::new("copy");
    let text = format!(
        "{}# a comment that is kept\n",
        workspace_yaml(&[("control", "develop")])
    );
    let sha = container.origin("control", "develop", &[("workspace.yaml", &text)]);
    fs::create_dir_all(container.root().join(".wd/claude")).unwrap();
    fs::write(container.root().join(".wd/port.lock"), "").unwrap();
    assert_passes(&container.up(&sha));
    assert_eq!(fs::read_to_string(applied(&container)).unwrap(), text);
    assert_eq!(
        fs::metadata(applied(&container))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o644
    );
    assert!(container.root().join(".wd/port.lock").is_file());
    assert!(container.root().join(".wd/claude").is_dir());
    assert_eq!(
        fs::read_dir(container.root().join(".wd")).unwrap().count(),
        3
    );
}

#[test]
fn the_copy_is_replaced_by_the_next_run_with_the_commit_that_the_host_passed() {
    let container = Container::new("copy_again");
    let old = container.control(&[("control", "develop")]);
    assert_passes(&container.up(&old));
    assert!(
        !fs::read_to_string(applied(&container))
            .unwrap()
            .contains("app")
    );
    container.origin("app", "main", &[("a", "a")]);
    let next = container.control(&[("control", "develop"), ("app", "main")]);
    // A later commit of the control is not what the host passed.
    container.advance("control", "develop", "workspace.yaml", "name: demo\n");
    assert_passes(&container.up(&next));
    assert_eq!(
        fs::read_to_string(applied(&container)).unwrap(),
        workspace_yaml(&[("control", "develop"), ("app", "main")])
    );
}

#[test]
fn the_copy_is_left_as_it_was_when_an_earlier_step_stops() {
    let container = Container::new("copy_stops");
    let old = with_app(&container);
    assert_passes(&container.up(&old));
    container.instance("one", &[("control", "develop"), ("app", "main")]);
    let before = fs::read_to_string(applied(&container)).unwrap();
    let next = container.control(&[("control", "develop")]);
    fs::write(container.worktree("one", "app").join("app.txt"), "changed").unwrap();
    assert_stops(&container.up(&next), &["has changes"]);
    assert_eq!(fs::read_to_string(applied(&container)).unwrap(), before);
    let sha = "0123456789abcdef0123456789abcdef01234567";
    assert_stops(&container.up(sha), &["is not in the bare of the control"]);
    assert_eq!(fs::read_to_string(applied(&container)).unwrap(), before);
}

#[test]
fn a_wd_directory_that_is_a_symlink_or_a_file_is_not_written_through() {
    let container = Container::new("copy_symlink");
    let sha = container.control(&[("control", "develop")]);
    let elsewhere = container.path("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, container.root().join(".wd")).unwrap();
    assert_stops(&container.up(&sha), &["symlink"]);
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    fs::remove_file(container.root().join(".wd")).unwrap();
    fs::write(container.root().join(".wd"), "").unwrap();
    assert_stops(&container.up(&sha), &["not a directory"]);
}

#[test]
fn a_copy_that_is_a_symlink_is_replaced_and_not_written_through() {
    let container = Container::new("copy_link");
    let sha = container.control(&[("control", "develop")]);
    let target = container.path("target.yaml");
    fs::write(&target, "mine").unwrap();
    fs::create_dir_all(container.root().join(".wd")).unwrap();
    std::os::unix::fs::symlink(&target, applied(&container)).unwrap();
    assert_passes(&container.up(&sha));
    assert_eq!(fs::read_to_string(&target).unwrap(), "mine");
    assert!(fs::symlink_metadata(applied(&container)).unwrap().is_file());
}
