// These tests run the built binary and real git as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]
// Needs the seams of a build with debug assertions: WD_TEST_WORKSPACES, WD_TEST_TOKEN_SOCKET and WD_TEST_KIT.
#![cfg(debug_assertions)]

use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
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
            std::env::temp_dir().join(format!("wd-internal-open-{}-{test}", std::process::id()));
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

    /// `wd internal <verb>` in the environment of the container, with only the variables that the generated compose.yaml gives and the seams for the tests; change them on the result.
    fn command(&self, verb: &str, args: &[&str]) -> Command {
        let mut command = Command::new(WD);
        command
            .args(["internal", verb])
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.path("home"))
            .env("PATH", self.path("bin"))
            .env("WD_WORKSPACE", "demo")
            .env("WD_TEST_WORKSPACES", self.path("workspaces"))
            .env("WD_TEST_TOKEN_SOCKET", self.path("run/token.sock"))
            .env("WD_TEST_KIT", self.path("kit"))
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

    /// `wd internal up` for the control at `sha`, given the way that the host does.
    fn up(&self, sha: &str) -> Output {
        self.command("up", &["demo", sha, "control", CONTROL_URL])
            .output()
            .unwrap()
    }

    /// `wd internal open` as the host gives its arguments.
    fn open(&self, args: &[&str]) -> Output {
        self.command("open", args).output().unwrap()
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

/// A container where `wd internal up` has run for a workspace of `control` (branch `develop`), `app` (branch `main`) and `tool` (branch `develop`), in this order.
fn ready(test: &str) -> Container {
    let container = Container::new(test);
    container.origin("app", "main", &[("app.txt", "a")]);
    container.origin("tool", "develop", &[("tool.txt", "t")]);
    let sha = container.control(&[("control", "develop"), ("app", "main"), ("tool", "develop")]);
    assert_passes(&container.up(&sha));
    container.kit(&[(
        "templates/CLAUDE.md",
        "# {{instance}}\n\n{{purpose}}\n\n{{repos}}\n",
    )]);
    container
}

const REPOS: [(&str, &str); 3] = [("control", "develop"), ("app", "main"), ("tool", "develop")];

#[allow(clippy::unwrap_used)]
impl Container {
    fn instance_dir(&self, name: &str) -> PathBuf {
        self.root().join("instances").join(name)
    }

    /// The names that `git worktree list` shows for the bare of `repo`, apart from the bare.
    fn worktrees(&self, repo: &str) -> Vec<String> {
        self.inspect(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .skip(1)
            .map(str::to_owned)
            .collect()
    }

    /// The commit that `rev` is in the worktree of `repo` in the instance.
    fn head(&self, instance: &str, repo: &str, rev: &str) -> String {
        self.setup_git(&self.worktree(instance, repo), &["rev-parse", rev])
            .trim()
            .to_owned()
    }

    /// Makes the kit directory hold `files`, as the names of `origin` do: a name that ends with #x is written executable, one that ends with #l is a symlink to the content, and one that ends with a slash is an empty directory.
    fn kit(&self, files: &[(&str, &str)]) {
        let kit = self.path("kit");
        if kit.exists() {
            fs::remove_dir_all(&kit).unwrap();
        }
        fs::create_dir_all(&kit).unwrap();
        for (name, content) in files {
            if let Some(dir) = name.strip_suffix('/') {
                fs::create_dir_all(kit.join(dir)).unwrap();
                continue;
            }
            let (name, kind) = match (name.strip_suffix("#x"), name.strip_suffix("#l")) {
                (Some(name), _) => (name, 'x'),
                (_, Some(name)) => (name, 'l'),
                _ => (*name, 'f'),
            };
            let path = kit.join(name);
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
    }

    /// Makes git of the container fail with `message` when its arguments contain `pattern`, and run the real git otherwise.
    fn fail_git_on(&self, pattern: &str, message: &str) {
        self.fail_git_when(&[(pattern, message)]);
    }

    /// Like `fail_git_on` for several patterns, of which the first that matches counts.
    fn fail_git_when(&self, rules: &[(&str, &str)]) {
        let git = self.path("bin/git");
        fs::remove_file(&git).unwrap();
        let cases: String = rules
            .iter()
            .map(|(pattern, message)| format!("*'{pattern}'*) echo '{message}' >&2; exit 1;;\n"))
            .collect();
        write_executable(
            &git,
            &format!(
                "#!/bin/sh\ncase \"$*\" in\n{cases}esac\nexec {} \"$@\"\n",
                real_git().display()
            ),
        );
    }

    /// Puts the real git back on PATH.
    fn use_real_git(&self) {
        let git = self.path("bin/git");
        fs::remove_file(&git).unwrap();
        std::os::unix::fs::symlink(real_git(), git).unwrap();
    }

    /// The pattern of the arguments of the git call that makes the worktree of `repo` in the instance `work`.
    fn adding(&self, repo: &str) -> String {
        format!(
            "worktree add --no-track -b wt/work {}",
            self.worktree("work", repo).display()
        )
    }

    /// Makes the run of `wd internal open work` stop when its last worktree is made, by taking `artifacts`, which comes next, in the instance.
    fn stop_after_the_last_worktree(&self) {
        let artifacts = self.instance_dir("work").join("artifacts");
        self.wrap_git(&format!(
            "case \"$*\" in\n*'worktree add'*'repos/tool'*) /bin/mkdir -p {};;\nesac",
            artifacts.display()
        ));
    }

    /// Makes git of the container run the real git and then log its arguments to `git.log`.
    fn log_git(&self) {
        let log = self.path("git.log");
        self.wrap_git(&format!("echo \"$*\" >> {}", log.display()));
    }

    fn git_log(&self) -> String {
        fs::read_to_string(self.path("git.log")).unwrap_or_default()
    }

    /// An origin commit that is not in any branch, on top of `branch` of `repo`, as a commit that only a local branch could have.
    fn local_commit(&self, repo: &str, branch: &str) -> String {
        let tree = self.inspect(repo, &["rev-parse", &format!("origin/{branch}^{{tree}}")]);
        let parent = self.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        self.inspect(repo, &["commit-tree", &tree, "-p", &parent, "-m", "mine"])
    }
}

/// The names in a directory, sorted.
#[allow(clippy::unwrap_used)]
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn it_runs_only_in_the_container() {
    let container = ready("place");
    let out = container
        .command("open", &["work", "purpose"])
        .env_remove("WD_WORKSPACE")
        .output()
        .unwrap();
    assert_eq!(
        stderr(&out),
        "wd: error: `wd internal open` runs only inside the container, but WD_WORKSPACE is not set, which marks the host; do not run it on the host\n"
    );
    assert!(!container.instance_dir("work").exists());
    let out = container
        .command("open", &["work", "purpose"])
        .env("WD_WORKSPACE", "Demo")
        .output()
        .unwrap();
    assert_stops(&out, &["WD_WORKSPACE is not usable"]);
}

#[test]
fn an_instance_gets_a_worktree_of_every_repo_on_its_branch_at_origin_and_its_files_and_lock() {
    let container = ready("happy");
    let out = container.open(&["work", "fix the thing"]);
    assert_passes(&out);
    assert_eq!(stderr(&out), "");
    for (repo, branch) in REPOS {
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(container.head("work", repo, "HEAD"), base);
        assert_eq!(
            container
                .setup_git(
                    &container.worktree("work", repo),
                    &["rev-parse", "--abbrev-ref", "HEAD"]
                )
                .trim(),
            "wt/work"
        );
        assert_eq!(
            container.inspect(
                repo,
                &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
            ),
            ""
        );
    }
    let dir = container.instance_dir("work");
    assert_eq!(
        names(&dir),
        [
            ".claude",
            "CLAUDE.md",
            "NOTES.md",
            "artifacts",
            "instance.lock",
            "repos"
        ]
    );
    assert_eq!(fs::read(dir.join("NOTES.md")).unwrap(), b"");
    assert_eq!(names(&dir.join("artifacts")), Vec::<String>::new());
    let lock = container.read_lock("work");
    let lines: Vec<&str> = lock.lines().collect();
    assert_eq!(lines.len(), 5, "{lock}");
    let time = lines[0].strip_prefix("created_at: ").unwrap();
    assert_eq!(time.len(), 20, "{lock}");
    assert!(time.ends_with('Z') && time.as_bytes()[10] == b'T', "{lock}");
    assert_eq!(lines[1], "sha:");
    for (line, (repo, branch)) in lines[2..].iter().zip(REPOS) {
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(*line, format!("  {repo}: {base}"));
    }
    assert_eq!(
        fs::metadata(dir.join("instance.lock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(dir.join("artifacts"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
}

#[test]
fn a_purpose_that_starts_with_a_hyphen_or_has_two_hundred_multibyte_characters_is_taken() {
    let container = ready("purposes");
    assert_passes(&container.open(&["one", "-fix"]));
    assert_passes(&container.open(&["two", "--version"]));
    assert_passes(&container.open(&["three", &"あ".repeat(200)]));
}

#[test]
fn the_branch_of_origin_with_the_name_of_the_instance_is_the_base_of_a_repo_that_has_it() {
    let container = ready("own_branch");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    let next = container.advance("app", "wt/work", "next.txt", "n");
    assert_passes(&container.open(&["work", "continue"]));
    assert_eq!(container.head("work", "app", "HEAD"), next);
    assert!(container.worktree("work", "app").join("next.txt").is_file());
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    assert_eq!(container.head("work", "control", "HEAD"), control);
    let lock = container.read_lock("work");
    assert!(lock.contains(&format!("  app: {next}\n")), "{lock}");
    assert!(lock.contains(&format!("  control: {control}\n")), "{lock}");
}

#[test]
fn an_open_fetches_every_bare_and_does_not_point_origin_head_anywhere() {
    let container = ready("fetch_only");
    container.inspect(
        "app",
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ],
    );
    container.log_git();
    assert_passes(&container.open(&["work", "p"]));
    let log = container.git_log();
    assert_eq!(
        log.matches("fetch --prune origin").count(),
        REPOS.len(),
        "{log}"
    );
    assert!(!log.contains("set-head"), "{log}");
    assert_eq!(
        container.inspect("app", &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/develop"
    );
}

#[test]
fn a_local_branch_that_origin_has_all_of_is_moved_to_the_base_and_keeps_no_upstream() {
    let container = ready("branch_moved");
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    assert_eq!(
        container.inspect(
            "app",
            &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
        ),
        "refs/remotes/origin/main"
    );
    let next = container.advance("app", "main", "next.txt", "n");
    assert_passes(&container.open(&["work", "again"]));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), next);
    assert_eq!(container.head("work", "app", "HEAD"), next);
    assert_eq!(
        container.inspect(
            "app",
            &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
        ),
        ""
    );
}

#[test]
fn a_local_branch_with_commits_that_origin_lacks_stops_naming_it_and_everything_is_taken_back() {
    let container = ready("branch_kept");
    let mine = container.local_commit("app", "main");
    container.inspect("app", &["branch", "wt/work", &mine]);
    let out = container.open(&["work", "again"]);
    let text = assert_stops(
        &out,
        &[
            "has commits that its base lacks",
            "those commits are not in \"origin/main\"",
            "\"wt/work\"",
            "\"app\"",
            "push the branch to origin, where it becomes the base",
            "lost for good",
            "run wd open again",
        ],
    );
    assert!(!text.contains("pull request"), "{text}");
    assert_eq!(text.lines().count(), 4, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
}

#[test]
fn an_instance_that_is_open_with_the_same_refs_is_not_touched_and_nothing_is_fetched() {
    let container = ready("again");
    assert_passes(&container.open(&["work", "first"]));
    let lock = container.read_lock("work");
    let file = container.worktree("work", "app").join("app.txt");
    fs::write(&file, "mine").unwrap();
    container.advance("app", "main", "next.txt", "n");
    container.log_git();
    let out = container.open(&["work", "another purpose"]);
    assert_passes(&out);
    assert_eq!(
        stderr(&out),
        "wd: the instance \"work\" is open already, so nothing was changed\n"
    );
    assert_eq!(container.git_log(), "");
    assert_eq!(container.read_lock("work"), lock);
    assert_eq!(fs::read_to_string(file).unwrap(), "mine");
    assert!(!container.worktree("work", "app").join("next.txt").exists());
    // The log does see the fetches of a run that opens an instance.
    assert_passes(&container.open(&["second", "p"]));
    assert!(container.git_log().contains("fetch --prune origin"));
    assert!(
        container
            .worktree("second", "app")
            .join("next.txt")
            .exists()
    );
}

#[test]
fn an_instance_whose_lock_has_the_refs_that_were_asked_for_is_open_and_other_refs_stop_showing_both()
 {
    let container = ready("refs");
    assert_passes(&container.open(&["work", "first"]));
    let lock = container.read_lock("work");
    let with_refs = lock.replace("sha:\n", "refs:\n  app: pr:7\n  control: pr:3\nsha:\n");
    container.lock("work", &with_refs);
    container.log_git();
    let out = container.open(&["work", "p", "control=pr:3", "app=pr:7"]);
    assert_passes(&out);
    assert!(stderr(&out).contains("open already"));
    assert_eq!(container.git_log(), "");
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "\"work\"",
            "asked for: none",
            "recorded in instance.lock: \"app=pr:7\", \"control=pr:3\"",
        ],
    );
    assert_eq!(text.lines().count(), 4, "{text}");
    assert_stops(
        &container.open(&["work", "p", "app=pr:7"]),
        &[
            "asked for: \"app=pr:7\"",
            "recorded in instance.lock: \"app=pr:7\", \"control=pr:3\"",
        ],
    );
    assert_eq!(container.read_lock("work"), with_refs);
    assert_eq!(container.git_log(), "");
}

#[test]
fn an_instance_whose_lock_cannot_be_read_stops_naming_it_and_nothing_is_changed() {
    let container = ready("unreadable");
    let dir = container.instance_dir("work");
    fs::create_dir_all(dir.join("repos")).unwrap();
    fs::write(dir.join("keep.txt"), "mine").unwrap();
    container.log_git();
    let named = [
        "the instance \"work\" is there",
        "instance.lock",
        "nothing was changed",
    ];
    assert_stops(
        &container.open(&["work", "p"]),
        &[&named[..], &["it has no instance.lock"]].concat(),
    );
    fs::write(dir.join("instance.lock"), "port_base: 1\n").unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[&named[..], &["`port_base` is 1"]].concat(),
    );
    fs::remove_file(dir.join("instance.lock")).unwrap();
    std::os::unix::fs::symlink("/nonexistent", dir.join("instance.lock")).unwrap();
    assert_stops(&container.open(&["work", "p"]), &named);
    assert_eq!(fs::read_to_string(dir.join("keep.txt")).unwrap(), "mine");
    assert_eq!(container.git_log(), "");
    fs::remove_dir_all(&dir).unwrap();
    fs::write(&dir, "x").unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["the instance \"work\" is there", "not a directory"],
    );
    fs::remove_file(&dir).unwrap();
    std::os::unix::fs::symlink(container.path("home"), &dir).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["the instance \"work\" is there", "symlink"],
    );
    assert!(container.path("home").read_dir().unwrap().next().is_none());
}

#[test]
fn a_pull_request_argument_stops_as_not_supported_after_it_is_checked() {
    let container = ready("pr");
    let text = assert_stops(
        &container.open(&["work", "p", "app=pr:7"]),
        &["not supported yet", "\"app=pr:7\""],
    );
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(!container.instance_dir("work").exists());
    assert_stops(
        &container.open(&["work", "p", "nope=pr:7"]),
        &["the repo \"nope\"", "not in repos of workspace.yaml"],
    );
    assert!(!container.root().join("instances").exists());
}

#[test]
fn an_argument_that_is_not_in_its_format_stops_naming_it_before_anything_is_made() {
    let container = ready("args");
    let long = "x".repeat(201);
    let cases: [(&[&str], &str); 13] = [
        (&[], "wd internal open is missing <instance>"),
        (&["work"], "wd internal open is missing <purpose>"),
        (
            &["Work", "p"],
            "the argument <instance> of wd internal open is invalid",
        ),
        (&["w", "p"], "the argument <instance>"),
        (
            &["work", ""],
            "the argument <purpose> of wd internal open is invalid\nwd: error: it has 0 characters",
        ),
        (
            &["work", &long],
            "it has 201 characters, but it takes 1 to 200",
        ),
        (
            &["work", "a\nb"],
            "it has a control character or a line break",
        ),
        (
            &["work", "a\tb"],
            "it has a control character or a line break",
        ),
        (
            &["work", "a\u{7f}b"],
            "it has a control character or a line break",
        ),
        (
            &["work", "a\u{2028}b"],
            "it has a control character or a line break",
        ),
        (
            &["work", "p", "app"],
            "the argument <repo>=pr:<N> of wd internal open is invalid\nwd: error: \"app\" has no \"=\"",
        ),
        (&["work", "p", "app=pr:0"], "<repo>=pr:<N>"),
        (
            &["work", "p", "app=pr:7", "app=pr:8"],
            "the repo \"app\" is given twice",
        ),
    ];
    for (args, part) in cases {
        let text = assert_stops(&container.open(args), &[part]);
        assert!(!text.contains("xxxxxxxxxx"), "{text}");
    }
    for bad in [
        "app=pr:01",
        "app=pr:",
        "app=pr:1x",
        "app=branch:x",
        "App=pr:1",
        "app=PR:1",
        "=pr:1",
    ] {
        assert_stops(&container.open(&["work", "p", bad]), &["<repo>=pr:<N>"]);
    }
    let out = container
        .command("open", &["work", "p"])
        .arg(std::ffi::OsStr::from_bytes(b"app=pr:\xff"))
        .output()
        .unwrap();
    assert_stops(&out, &["is not valid UTF-8"]);
    assert!(!container.root().join("instances").exists());
}

#[test]
fn a_long_invalid_instance_or_repo_name_is_shown_cut() {
    let container = ready("long_names");
    let long = "X".repeat(150);
    let repo_ref = format!("{long}=pr:7");
    for args in [vec!["work", "p", &repo_ref], vec![&long, "p"]] {
        let text = assert_stops(&container.open(&args), &["is not a canonical name"]);
        assert!(text.contains(&format!("{}...", "X".repeat(60))), "{text}");
        assert!(!text.contains(&"X".repeat(61)), "{text}");
        assert_eq!(text.lines().count(), 4, "{text}");
    }
    assert!(!container.root().join("instances").exists());
}

#[test]
fn a_workspace_that_up_has_not_finished_or_wrote_wrongly_stops_before_anything_is_made() {
    let container = ready("copy");
    let copy = container.root().join(".wd/workspace.yaml");
    let good = fs::read(&copy).unwrap();
    fs::remove_file(&copy).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "wd up has not finished",
            "workspace.yaml",
            "run wd up on the host",
        ],
    );
    fs::write(&copy, "name: demo\n").unwrap();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["workspace.yaml", "run wd up on the host to write it again"],
    );
    assert!(text.contains("missing key"), "{text}");
    fs::write(&copy, good).unwrap();
    assert!(!container.root().join("instances").exists());
}

#[test]
fn a_bare_that_is_missing_stops_telling_to_run_up_before_anything_is_made() {
    let container = ready("no_bare");
    fs::remove_dir_all(container.bare("tool")).unwrap();
    container.log_git();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the bare of the repo \"tool\" is not there",
            "run wd up on the host",
        ],
    );
    assert!(!container.root().join("instances").exists());
    assert_eq!(container.git_log(), "");
}

#[test]
fn an_origin_that_cannot_be_fetched_stops_naming_the_repo_and_leaves_no_instance() {
    let container = ready("fetch_fails");
    fs::rename(
        container.path("origins/me/app.git"),
        container.path("origins/me/app.git.moved"),
    )
    .unwrap();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["cannot reach origin of the repo \"app\""],
    );
    assert!(text.lines().count() <= 17, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

/// Makes the default branch of `app` in the copy of workspace.yaml one that origin does not have.
#[allow(clippy::unwrap_used)]
fn point_app_to_a_missing_branch(container: &Container) {
    let copy = container.root().join(".wd/workspace.yaml");
    let text = fs::read_to_string(&copy).unwrap();
    fs::write(&copy, text.replace("branch:main", "branch:gone")).unwrap();
}

#[test]
fn a_missing_base_stops_before_anything_is_made() {
    let container = ready("base_missing");
    point_app_to_a_missing_branch(&container);
    container.log_git();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "origin of the repo \"app\" has no branch \"gone\"",
            "fix default_ref in workspace.yaml and run wd up on the host, or push the branch, and run wd open again",
        ],
    );
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(!container.root().join("instances").exists());
    assert!(!container.git_log().contains("worktree add"));
    assert!(!container.git_log().contains("update-ref"));
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn every_repo_that_stops_the_open_is_named_at_once_and_nothing_is_made() {
    let container = ready("blocked");
    let mine = container.local_commit("app", "main");
    container.inspect("app", &["branch", "wt/work", &mine]);
    let elsewhere = container.path("elsewhere");
    container.inspect(
        "control",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt/work",
            elsewhere.to_str().unwrap(),
            "origin/develop",
        ],
    );
    fs::write(
        container.root().join(".wd/workspace.yaml"),
        workspace_yaml(&[("control", "develop"), ("app", "main"), ("tool", "gone")]),
    )
    .unwrap();
    container.log_git();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "3 repos stop opening the instance \"work\"",
            "the branch \"wt/work\" of the repo \"control\" is checked out in another worktree",
            "elsewhere",
            "the branch \"wt/work\" of the repo \"app\" has commits that its base lacks",
            "origin of the repo \"tool\" has no branch \"gone\"",
        ],
    );
    assert_eq!(text.lines().count(), 10, "{text}");
    assert!(!container.root().join("instances").exists());
    assert!(!container.git_log().contains("worktree add"));
    assert!(!container.git_log().contains("worktree remove"));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
    assert_eq!(container.worktrees("control").len(), 1);
}

#[test]
fn a_branch_that_is_checked_out_in_another_worktree_stops_and_is_not_moved() {
    let container = ready("checked_out");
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
    let next = container.advance("app", "main", "next.txt", "n");
    let old = container.inspect("app", &["rev-parse", "wt/work"]);
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the branch \"wt/work\" of the repo \"app\" is checked out in another worktree",
            "elsewhere",
            "run wd open again",
        ],
    );
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(!container.instance_dir("work").exists());
    assert_ne!(old, next);
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), old);
    assert_eq!(container.worktrees("app").len(), 1);
}

#[test]
fn a_local_branch_behind_the_branch_of_origin_is_moved_to_it_and_one_ahead_of_it_stops() {
    let container = ready("local_and_origin");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    let next = container.advance("app", "wt/work", "next.txt", "n");
    container.inspect("app", &["fetch", "-q", "origin"]);
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    assert_passes(&container.open(&["work", "p"]));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), next);
    assert_eq!(container.head("work", "app", "HEAD"), next);
    let container = ready("local_ahead_of_origin");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    container.inspect("app", &["fetch", "-q", "origin"]);
    let mine = container.local_commit("app", "wt/work");
    container.inspect("app", &["branch", "wt/work", &mine]);
    assert_stops(
        &container.open(&["work", "p"]),
        &["those commits are not in \"origin/wt/work\"", "\"app\""],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
}

#[test]
fn a_branch_that_moves_after_it_was_checked_is_not_reset_and_the_instance_is_taken_back() {
    let container = ready("moved");
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    let mine = container.local_commit("app", "main");
    let bare = container.bare("app");
    let marker = container.path("moved.marker");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'merge-base'*) [ -e {marker} ] || {{ : > {marker}; {git} --git-dir {bare} update-ref refs/heads/wt/work {mine}; }};;\nesac",
        marker = marker.display(),
        git = real_git().display(),
        bare = bare.display()
    ));
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the branch \"wt/work\" of the repo \"app\" moved while wd open ran",
            "run wd open again",
        ],
    );
    assert!(!text.contains("wd up"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn a_branch_that_cannot_be_updated_without_moving_is_a_git_failure_and_not_a_move() {
    let container = ready("locked_ref");
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    let tip = container.inspect("app", &["rev-parse", "wt/work"]);
    let bare = container.bare("app");
    let stale_lock = bare.join("refs/heads/wt/work.lock");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'merge-base'*) : > {lock};;\nesac",
        lock = stale_lock.display()
    ));
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["git update-ref failed", "run wd open again"],
    );
    assert!(!text.contains("moved while"), "{text}");
    assert!(!text.contains("wd up"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), tip);
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn a_stop_after_a_worktree_is_made_removes_the_worktree_and_the_instance_and_keeps_the_branch() {
    let container = ready("rollback");
    container.fail_git_on(&container.adding("app"), "fatal: simulated failure");
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "git worktree add failed",
            "run wd open again",
            "fatal: simulated failure",
        ],
    );
    assert!(!text.contains("wd up"), "{text}");
    assert!(text.lines().count() <= 4, "{text}");
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("control"), Vec::<String>::new());
    // The branch that the run made stays, and the next run moves it.
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    assert_eq!(
        container.inspect("control", &["rev-parse", "wt/work"]),
        control
    );
    container.use_real_git();
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn a_worktree_that_git_keeps_when_a_checkout_hook_fails_is_removed_with_the_instance() {
    let container = ready("rollback_hook");
    let hooks = container.path("hooks");
    fs::create_dir_all(&hooks).unwrap();
    write_executable(&hooks.join("post-checkout"), "#!/bin/sh\nexit 1\n");
    container.inspect(
        "app",
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["git worktree add failed"],
    );
    assert!(!text.contains("rm -rf"), "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
    container.inspect("app", &["config", "--unset", "core.hooksPath"]);
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn a_stop_after_every_worktree_is_made_removes_all_of_them_and_the_instance_and_keeps_the_branches()
{
    let container = ready("rollback_all");
    container.stop_after_the_last_worktree();
    let text = assert_stops(&container.open(&["work", "p"]), &["artifacts"]);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, branch) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(container.inspect(repo, &["rev-parse", "wt/work"]), base);
    }
    container.use_real_git();
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn a_rollback_leaves_another_instance_as_it_was() {
    let container = ready("rollback_beside");
    assert_passes(&container.open(&["other", "first"]));
    let dir = container.instance_dir("other");
    let kept = container.worktree("other", "app").join("mine.txt");
    fs::write(&kept, "mine").unwrap();
    let lock = container.read_lock("other");
    let files = names(&dir);
    let worktrees: Vec<Vec<String>> = REPOS
        .iter()
        .map(|(repo, _)| container.worktrees(repo))
        .collect();
    let heads: Vec<String> = REPOS
        .iter()
        .map(|(repo, _)| container.inspect(repo, &["rev-parse", "wt/other"]))
        .collect();
    container.stop_after_the_last_worktree();
    assert_stops(&container.open(&["work", "second"]), &["artifacts"]);
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.read_lock("other"), lock);
    assert_eq!(names(&dir), files);
    assert_eq!(fs::read_to_string(&kept).unwrap(), "mine");
    for (index, (repo, _)) in REPOS.iter().enumerate() {
        assert_eq!(container.worktrees(repo), worktrees[index]);
        assert_eq!(
            container.inspect(repo, &["rev-parse", "wt/other"]),
            heads[index]
        );
        assert!(container.worktree("other", repo).join(".git").exists());
    }
}

#[test]
fn a_rollback_that_cannot_remove_the_worktrees_lists_each_with_the_command_that_removes_it() {
    let container = ready("rollback_fails");
    let artifacts = container.instance_dir("work").join("artifacts");
    let real = real_git();
    let git = container.path("bin/git");
    fs::remove_file(&git).unwrap();
    write_executable(
        &git,
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n*'worktree remove --force'*) echo '  fatal: simulated failure  ' >&2; exit 1;;\nesac\n{} \"$@\"\nstatus=$?\ncase \"$*\" in\n*'worktree add'*'repos/tool'*) /bin/mkdir -p {};;\nesac\nexit $status\n",
            real.display(),
            artifacts.display()
        ),
    );
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "artifacts",
            "could not be taken back completely",
            "worktree remove --force",
            "# it failed: fatal: simulated failure",
            "then, when nothing in it is needed, rm -r",
        ],
    );
    assert!(text.lines().count() <= 16, "{text}");
    assert!(
        text.contains(&format!("wd: error: cd {}\n", container.root().display())),
        "{text}"
    );
    for repo in ["control", "app", "tool"] {
        let line = format!(
            "git -C repos/{repo}.git worktree remove --force instances/work/repos/{repo}\nwd: error:   # it failed"
        );
        assert!(text.contains(&line), "{line}\n{text}");
        assert!(container.worktree("work", repo).is_dir());
    }
    assert!(text.contains("rm -r instances/work"), "{text}");
    // What is left is not an instance, and a later run does not touch it.
    assert_stops(
        &container.open(&["work", "p"]),
        &["the instance \"work\" is there", "it has no instance.lock"],
    );
    assert!(container.worktree("work", "control").is_dir());
    // The commands in the message take it back.
    container.use_real_git();
    for repo in ["tool", "app", "control"] {
        container.inspect(
            repo,
            &[
                "worktree",
                "remove",
                "--force",
                container.worktree("work", repo).to_str().unwrap(),
            ],
        );
    }
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn an_instance_that_another_run_makes_after_the_check_is_not_touched_and_the_run_stops() {
    let container = ready("claimed");
    let dir = container.instance_dir("work");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'fetch --prune'*) /bin/mkdir -p {0} && echo theirs > {0}/mark;;\nesac",
        dir.display()
    ));
    assert_stops(
        &container.open(&["work", "p"]),
        &["was made by another run", "\"work\""],
    );
    assert_eq!(fs::read_to_string(dir.join("mark")).unwrap(), "theirs\n");
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn an_instances_directory_that_is_a_symlink_stops_the_open_and_nothing_is_made_through_it() {
    let container = ready("symlinked_instances");
    let target = container.path("elsewhere");
    fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(&target, container.root().join("instances")).unwrap();
    assert_stops(&container.open(&["work", "p"]), &["symlink"]);
    assert!(names(&target).is_empty());
    fs::create_dir_all(target.join("work")).unwrap();
    fs::write(target.join("work/instance.lock"), "created_at: x\n").unwrap();
    assert_stops(&container.open(&["work", "p"]), &["symlink"]);
    assert_eq!(names(&target), ["work"]);
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn the_stale_entry_at_the_path_is_forgotten_and_another_one_stays() {
    let container = ready("stale");
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    for name in ["work", "other"] {
        let path = container.worktree(name, "app");
        container.inspect(
            "app",
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("wt/{name}"),
                path.to_str().unwrap(),
                &base,
            ],
        );
        fs::remove_dir_all(container.instance_dir(name)).unwrap();
    }
    assert_passes(&container.open(&["work", "p"]));
    assert!(container.worktree("work", "app").join("app.txt").is_file());
    let listed = container.inspect("app", &["worktree", "list", "--porcelain"]);
    let other = container.worktree("other", "app");
    assert!(listed.contains(other.to_str().unwrap()), "{listed}");
    assert_eq!(listed.matches("prunable").count(), 1, "{listed}");
}

#[test]
fn a_stale_entry_detached_at_a_commit_that_origin_lacks_stops_and_stays() {
    let container = ready("stale_detached");
    let mine = container.local_commit("app", "main");
    let path = container.worktree("work", "app");
    container.inspect(
        "app",
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            path.to_str().unwrap(),
            &mine,
        ],
    );
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "detached at the commit",
            &mine,
            "would lose the commit",
            "run wd open again",
        ],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("app").len(), 1);
    assert_eq!(container.worktrees("control"), Vec::<String>::new());
}

#[test]
fn a_locked_entry_at_the_path_is_in_the_way_and_is_not_removed() {
    let container = ready("locked");
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    let path = container.worktree("work", "app");
    let shown = path.to_str().unwrap();
    container.inspect(
        "app",
        &["worktree", "add", "-q", "-b", "wt/work", shown, &base],
    );
    container.inspect("app", &["worktree", "lock", shown]);
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            shown,
            "does not prune",
            "git worktree unlock",
            "run wd open again",
        ],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("app").len(), 1);
}

#[test]
fn up_reads_the_lock_that_open_wrote_and_adds_the_worktree_of_a_new_repo_without_a_port_band() {
    let container = ready("then_up");
    assert_passes(&container.open(&["work", "p"]));
    let before = container.read_lock("work");
    container.origin("extra", "main", &[("extra.txt", "e")]);
    let sha = container.control(&[
        ("control", "develop"),
        ("app", "main"),
        ("tool", "develop"),
        ("extra", "main"),
    ]);
    let out = container.up(&sha);
    assert_passes(&out);
    assert_eq!(stderr(&out), "");
    let extra = container.inspect("extra", &["rev-parse", "origin/main"]);
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  extra: {extra}\n")
    );
    assert_eq!(container.head("work", "extra", "HEAD"), extra);
    let out = container.open(&["work", "p"]);
    assert_passes(&out);
    assert!(stderr(&out).contains("open already"));
}

/// The line that the template gets for a repo of the instance `work`.
fn repo_line(container: &Container, repo: &str, branch: &str) -> String {
    let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
    format!(
        "- `repos/{repo}/` — `wt/work`（基点 `origin/{branch}` の `{}`）",
        &base[..12]
    )
}

#[test]
fn claude_md_and_the_claude_directory_come_from_the_templates_and_the_skills_are_copied_as_they_are()
 {
    let container = ready("kit");
    container.kit(&[
        (
            "templates/CLAUDE.md",
            "# {{instance}} of {{workspace}}\ncontrol {{control}}\n{{purpose}}\n{{repos}}\n{{unknown}} {{ instance }}\n",
        ),
        ("templates/.claude/settings.json", "{\"name\": \"{{instance}}\"}\n"),
        ("templates/.claude/commands/go.md", "go {{workspace}}"),
        ("templates/.claude/hooks/run#x", "#!/bin/sh\necho {{instance}}\n"),
        ("templates/.claude/empty/", ""),
        ("skills/demo/SKILL.md", "skill {{instance}}\n"),
        ("skills/demo/bin/tool#x", "#!/bin/sh\n"),
        ("skills/other/", ""),
    ]);
    assert_passes(&container.open(&["work", "fix {{repos}} & {{instance}}"]));
    let dir = container.instance_dir("work");
    let expected = format!(
        "# work of demo\ncontrol control\nfix {{{{repos}}}} & {{{{instance}}}}\n{}\n{}\n{}\n{{{{unknown}}}} {{{{ instance }}}}\n",
        repo_line(&container, "control", "develop"),
        repo_line(&container, "app", "main"),
        repo_line(&container, "tool", "develop"),
    );
    assert_eq!(fs::read_to_string(dir.join("CLAUDE.md")).unwrap(), expected);
    let claude = dir.join(".claude");
    assert_eq!(
        fs::read_to_string(claude.join("settings.json")).unwrap(),
        "{\"name\": \"work\"}\n"
    );
    assert_eq!(
        fs::read_to_string(claude.join("commands/go.md")).unwrap(),
        "go demo"
    );
    assert_eq!(
        fs::read_to_string(claude.join("hooks/run")).unwrap(),
        "#!/bin/sh\necho work\n"
    );
    assert_eq!(
        fs::read_to_string(claude.join("skills/demo/SKILL.md")).unwrap(),
        "skill {{instance}}\n"
    );
    assert!(claude.join("empty").is_dir());
    assert!(claude.join("skills/other").is_dir());
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir.join("CLAUDE.md")), 0o644);
    assert_eq!(mode(claude.clone()), 0o755);
    assert_eq!(mode(claude.join("settings.json")), 0o644);
    assert_eq!(mode(claude.join("hooks/run")), 0o755);
    assert_eq!(mode(claude.join("hooks")), 0o755);
    assert_eq!(mode(claude.join("skills")), 0o755);
    assert_eq!(mode(claude.join("skills/demo/SKILL.md")), 0o644);
    assert_eq!(mode(claude.join("skills/demo/bin/tool")), 0o755);
    // The purpose is in CLAUDE.md and nowhere else of the instance.
    assert!(!container.read_lock("work").contains("fix"));
    assert_eq!(fs::read(dir.join("NOTES.md")).unwrap(), b"");
}

#[test]
fn the_claude_directory_and_its_skills_directory_are_made_whatever_the_kit_has() {
    let container = ready("kit_parts");
    container.kit(&[("templates/CLAUDE.md", "x"), ("skills/demo/SKILL.md", "s")]);
    assert_passes(&container.open(&["one", "p"]));
    let claude = container.instance_dir("one").join(".claude");
    assert_eq!(names(&claude), ["skills"]);
    assert!(claude.join("skills/demo/SKILL.md").is_file());
    container.kit(&[
        ("templates/CLAUDE.md", "x"),
        ("templates/.claude/a.md", "a"),
    ]);
    assert_passes(&container.open(&["two", "p"]));
    let claude = container.instance_dir("two").join(".claude");
    assert_eq!(names(&claude), ["a.md", "skills"]);
    assert!(names(&claude.join("skills")).is_empty());
    container.kit(&[("templates/CLAUDE.md", "x")]);
    assert_passes(&container.open(&["three", "p"]));
    let dir = container.instance_dir("three");
    assert_eq!(
        names(&dir),
        [
            ".claude",
            "CLAUDE.md",
            "NOTES.md",
            "artifacts",
            "instance.lock",
            "repos"
        ]
    );
    assert_eq!(names(&dir.join(".claude")), ["skills"]);
    assert!(names(&dir.join(".claude/skills")).is_empty());
    for dir in [dir.join(".claude"), dir.join(".claude/skills")] {
        assert_eq!(
            fs::metadata(dir).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

#[test]
fn the_purpose_placeholder_in_a_file_of_the_claude_templates_stops_naming_the_file() {
    let container = ready("purpose_in_claude");
    container.log_git();
    for file in [
        "templates/.claude/settings.json",
        "templates/.claude/hooks/deep/run#x",
    ] {
        container.kit(&[
            ("templates/CLAUDE.md", "{{purpose}}"),
            (file, "{\"description\": \"{{purpose}}\"}"),
        ]);
        let text = assert_stops(
            &container.open(&["work", "x\", \"permissions\": {}, \"y\": \""]),
            &[
                file.trim_end_matches("#x"),
                "has the placeholder {{purpose}}",
                "only to CLAUDE.md",
            ],
        );
        assert_eq!(text.lines().count(), 4, "{text}");
        assert!(!container.root().join("instances").exists());
    }
    assert_eq!(container.git_log(), "");
    // Other placeholders, and a purpose that is written differently, are allowed there.
    container.kit(&[
        ("templates/CLAUDE.md", "{{purpose}}"),
        (
            "templates/.claude/a.json",
            "{{instance}} {{ purpose }} {{Purpose}}",
        ),
    ]);
    assert_passes(&container.open(&["work", "p"]));
    assert_eq!(
        fs::read_to_string(container.instance_dir("work").join(".claude/a.json")).unwrap(),
        "work {{ purpose }} {{Purpose}}"
    );
}

#[test]
fn the_template_that_the_repo_ships_fills_in_without_a_placeholder_left() {
    let container = ready("shipped");
    let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kit");
    let out = container
        .command("open", &["work", "fix the thing"])
        .env("WD_TEST_KIT", kit)
        .output()
        .unwrap();
    assert_passes(&out);
    let text = fs::read_to_string(container.instance_dir("work").join("CLAUDE.md")).unwrap();
    assert!(!text.contains("{{"), "{text}");
    assert!(text.starts_with("# work\n\nfix the thing\n"), "{text}");
    assert!(text.contains("workspace `demo`"), "{text}");
    assert!(text.contains("`repos/control/`"), "{text}");
    for (repo, branch) in REPOS {
        assert!(
            text.contains(&repo_line(&container, repo, branch)),
            "{text}"
        );
    }
    assert!(
        text.contains("既定ブランチへのpushはpre-push hookが拒む"),
        "{text}"
    );
    assert!(!text.contains("pushするのは"), "{text}");
    let claude = container.instance_dir("work").join(".claude");
    assert!(text.contains("`.claude/skills/`"), "{text}");
    assert!(names(&claude.join("skills")).is_empty());
}

#[test]
fn templates_that_are_missing_stop_before_anything_is_made() {
    let container = ready("no_templates");
    container.log_git();
    for files in [
        Vec::new(),
        vec![("templates/.claude/a", "a")],
        vec![("skills/a", "a")],
    ] {
        container.kit(&files);
        let text = assert_stops(
            &container.open(&["work", "p"]),
            &["the feature's templates are missing", "templates/CLAUDE.md"],
        );
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(!container.root().join("instances").exists());
    }
    assert_eq!(container.git_log(), "");
    fs::remove_dir_all(container.path("kit")).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["the feature's templates are missing"],
    );
}

#[test]
fn a_symlink_or_a_file_of_another_kind_in_the_templates_or_the_skills_stops_naming_it() {
    let container = ready("kit_symlinks");
    let cases: [(Vec<(&str, &str)>, &str); 7] = [
        (
            vec![("templates/CLAUDE.md#l", "/etc/hostname")],
            "templates/CLAUDE.md",
        ),
        (
            vec![
                ("templates/CLAUDE.md", "x"),
                ("templates/.claude/a#l", "/etc/hostname"),
            ],
            "templates/.claude/a",
        ),
        (
            vec![
                ("templates/CLAUDE.md", "x"),
                ("templates/.claude/d/e/f#l", "nowhere"),
            ],
            "templates/.claude/d/e/f",
        ),
        (
            vec![
                ("templates/CLAUDE.md", "x"),
                ("skills/s/SKILL.md#l", "/etc/hostname"),
            ],
            "skills/s/SKILL.md",
        ),
        (
            vec![("templates/CLAUDE.md", "x"), ("skills#l", "/etc")],
            "kit/skills",
        ),
        (
            vec![
                ("templates/CLAUDE.md", "x"),
                ("templates/.claude#l", "/etc"),
            ],
            "templates/.claude",
        ),
        (
            vec![("elsewhere/CLAUDE.md", "x"), ("templates#l", "elsewhere")],
            "kit/templates",
        ),
    ];
    for (files, named) in cases {
        container.kit(&files);
        let text = assert_stops(&container.open(&["work", "p"]), &[named, "a symlink"]);
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(!container.root().join("instances").exists());
        for (repo, _) in REPOS {
            assert_eq!(container.worktrees(repo), Vec::<String>::new());
        }
    }
    let kit = container.path("kit");
    container.kit(&[("templates/CLAUDE.md", "x"), ("skills/s/a", "a")]);
    let fifo = Command::new("mkfifo")
        .arg(kit.join("skills/s/pipe"))
        .status()
        .unwrap();
    assert!(fifo.success());
    assert_stops(
        &container.open(&["work", "p"]),
        &["skills/s/pipe", "neither a regular file nor a directory"],
    );
    container.kit(&[("templates/CLAUDE.md", "x")]);
    fs::write(kit.join("skills"), "a file").unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["kit/skills", "not a directory"],
    );
}

#[test]
fn a_file_of_the_kit_over_a_mebibyte_stops_and_one_of_exactly_a_mebibyte_is_copied() {
    let container = ready("kit_large");
    let exact = "a".repeat(1 << 20);
    let over = "a".repeat((1 << 20) + 1);
    container.kit(&[("templates/CLAUDE.md", "x"), ("skills/s/big.txt", &exact)]);
    assert_passes(&container.open(&["one", "p"]));
    assert_eq!(
        fs::read(
            container
                .instance_dir("one")
                .join(".claude/skills/s/big.txt")
        )
        .unwrap()
        .len(),
        1 << 20
    );
    for files in [
        vec![("templates/CLAUDE.md", over.as_str())],
        vec![
            ("templates/CLAUDE.md", "x"),
            ("templates/.claude/b", over.as_str()),
        ],
        vec![
            ("templates/CLAUDE.md", "x"),
            ("skills/s/big.txt", over.as_str()),
        ],
    ] {
        container.kit(&files);
        assert_stops(
            &container.open(&["two", "p"]),
            &["1048577 bytes", "over the limit of 1048576 bytes"],
        );
        assert!(!container.instance_dir("two").exists());
    }
}

#[test]
fn skills_in_the_templates_and_in_the_skills_directory_stop_as_a_conflict() {
    let container = ready("kit_conflict");
    container.kit(&[
        ("templates/CLAUDE.md", "x"),
        ("templates/.claude/skills/a", "a"),
        ("skills/b", "b"),
    ]);
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "templates/.claude/skills",
            "made from the skills of the kit",
        ],
    );
    assert!(!container.root().join("instances").exists());
    container.kit(&[
        ("templates/CLAUDE.md", "x"),
        ("templates/.claude/skills/a", "a"),
    ]);
    assert_passes(&container.open(&["work", "p"]));
    assert!(
        container
            .instance_dir("work")
            .join(".claude/skills/a")
            .is_file()
    );
}
