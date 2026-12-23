use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub const WD: &str = env!("CARGO_BIN_EXE_wd");

pub const CONTROL_URL: &str = "https://github.com/me/control.git";

pub fn workspace_yaml(repos: &[(&str, &str)]) -> String {
    let mut text = "name: demo\ncontrol: control\nagent: claude\nrepos:\n".to_owned();
    for (name, branch) in repos {
        text.push_str(&format!(
            "  - name: {name}\n    url: https://github.com/me/{name}.git\n    default_ref: branch:{branch}\n"
        ));
    }
    text
}

/// A container in a fresh directory: the workspace `demo` at `workspaces/demo` standing for `/workspaces/demo`, a PATH with the three tools, a token socket that something listens on, and origins that the GitHub URLs are rewritten to, as the generated compose.yaml does with GIT_CONFIG_*. Nothing here reaches the network or a token socket of the machine.
pub struct Container {
    pub dir: PathBuf,
    pub _socket: UnixListener,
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
    pub fn new(test: &str) -> Container {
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

    pub fn path(&self, sub: &str) -> PathBuf {
        self.dir.join(sub)
    }

    /// The workspace directory, which is `/workspaces/demo` to wd.
    pub fn root(&self) -> PathBuf {
        self.path("workspaces/demo")
    }

    pub fn bare(&self, repo: &str) -> PathBuf {
        self.root().join(format!("repos/{repo}.git"))
    }

    pub fn tool(&self, name: &str) {
        write_executable(&self.path("bin").join(name), "#!/bin/sh\n");
    }

    /// A bare origin `origins/me/<repo>.git` with HEAD at `branch`, which holds `files`, and the ID of its commit.
    pub fn origin(&self, repo: &str, branch: &str, files: &[(&str, &str)]) -> String {
        let origin = self.path("origins/me").join(format!("{repo}.git"));
        if !origin.exists() {
            fs::create_dir_all(&origin).unwrap();
            self.setup_git(&origin, &["init", "-q", "--bare", "-b", branch]);
        }
        self.push(&origin, branch, files)
    }

    /// Commits `files` as the whole tree on `branch` of `origin`, and returns the ID of the commit.
    pub fn push(&self, origin: &Path, branch: &str, files: &[(&str, &str)]) -> String {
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
    pub fn advance(&self, repo: &str, branch: &str, file: &str, content: &str) -> String {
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
    pub fn control(&self, repos: &[(&str, &str)]) -> String {
        self.origin(
            "control",
            "develop",
            &[("workspace.yaml", &workspace_yaml(repos))],
        )
    }

    /// Runs git for setting up a test, apart from any configuration of the machine.
    pub fn setup_git(&self, cwd: &Path, args: &[&str]) -> String {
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
    pub fn inspect(&self, repo: &str, args: &[&str]) -> String {
        let bare = self.bare(repo);
        self.setup_git(
            &self.dir,
            &[&["--git-dir", bare.to_str().unwrap()], args].concat(),
        )
        .trim_end()
        .to_owned()
    }

    /// The configuration that the generated compose.yaml gives the container, with the GitHub URLs rewritten to `origins/`, and with every transport but a local path refused, so that no test reaches the network whatever URL a bare has.
    pub fn git_config(&self) -> Vec<(String, String)> {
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

    pub fn worktree(&self, instance: &str, repo: &str) -> PathBuf {
        self.root()
            .join("instances")
            .join(instance)
            .join("repos")
            .join(repo)
    }

    /// `wd internal <verb>` in the environment of the container, with only the variables that the generated compose.yaml gives and the seams for the tests; change them on the result.
    pub fn command(&self, verb: &str, args: &[&str]) -> Command {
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
            .envs(self.git_config());
        command
    }

    /// Puts a git on PATH that runs the real git and then `after`, a piece of shell that looks at `$*`.
    pub fn wrap_git(&self, after: &str) {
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
    pub fn up(&self, sha: &str) -> Output {
        self.command("up", &["demo", sha, "control", CONTROL_URL])
            .output()
            .unwrap()
    }

    pub fn new_instance(&self, args: &[&str]) -> Output {
        self.command("new", args).output().unwrap()
    }

    /// `wd internal open` as the host gives its arguments.
    pub fn open(&self, args: &[&str]) -> Output {
        self.command("open", args).output().unwrap()
    }
}

/// Writes an executable file through a child process, since a file that this process holds open for writing can be inherited by a child that another thread forks, and running it then fails with "Text file busy".
#[allow(clippy::unwrap_used)]
pub fn write_executable(path: &Path, content: &str) {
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
pub fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

#[allow(clippy::unwrap_used)]
pub fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

pub fn assert_passes(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(out));
    assert!(out.stdout.is_empty());
}

/// Asserts that wd stopped with exit 1 and wrote one `wd: error: ` message that contains each of `parts`, and nothing to standard output.
pub fn assert_stops(out: &Output, parts: &[&str]) -> String {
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
pub fn ready(test: &str) -> Container {
    let container = Container::new(test);
    container.origin("app", "main", &[("app.txt", "a")]);
    container.origin("tool", "develop", &[("tool.txt", "t")]);
    let sha = container.control(&[("control", "develop"), ("app", "main"), ("tool", "develop")]);
    assert_passes(&container.up(&sha));
    container
}

pub const REPOS: [(&str, &str); 3] = [("control", "develop"), ("app", "main"), ("tool", "develop")];

#[allow(clippy::unwrap_used)]
impl Container {
    pub fn instance_dir(&self, name: &str) -> PathBuf {
        self.root().join("instances").join(name)
    }

    /// The names that `git worktree list` shows for the bare of `repo`, apart from the bare.
    pub fn worktrees(&self, repo: &str) -> Vec<String> {
        self.inspect(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .skip(1)
            .map(str::to_owned)
            .collect()
    }

    /// The commit that `rev` is in the worktree of `repo` in the instance.
    pub fn head(&self, instance: &str, repo: &str, rev: &str) -> String {
        self.setup_git(&self.worktree(instance, repo), &["rev-parse", rev])
            .trim()
            .to_owned()
    }

    /// Makes git of the container fail with `message` when its arguments contain `pattern`, and run the real git otherwise.
    pub fn fail_git_on(&self, pattern: &str, message: &str) {
        self.fail_git_when(&[(pattern, message)]);
    }

    /// Like `fail_git_on` for several patterns, of which the first that matches counts.
    pub fn fail_git_when(&self, rules: &[(&str, &str)]) {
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
    pub fn use_real_git(&self) {
        let git = self.path("bin/git");
        fs::remove_file(&git).unwrap();
        std::os::unix::fs::symlink(real_git(), git).unwrap();
    }

    /// The pattern of the arguments of the git call that makes the worktree of `repo` in the instance `work`.
    pub fn adding(&self, repo: &str) -> String {
        format!(
            "worktree add --no-track -b wt/work {}",
            self.worktree("work", repo).display()
        )
    }

    /// Makes git of the container stop after it made the worktree of `repo`, with `paused` made, until `go` is there.
    pub fn pause_after_adding(&self, repo: &str) {
        self.wrap_git(&format!(
            "case \"$*\" in\n*'worktree add'*'repos/{repo}'*) : > {}; i=0; until [ -e {} ] || [ $i -ge 6000 ]; do /bin/sleep 0.01; i=$((i + 1)); done;;\nesac",
            self.path("paused").display(),
            self.path("go").display()
        ));
    }

    #[allow(clippy::panic)]
    pub fn wait_for_the_pause(&self) {
        for _ in 0..12000 {
            if self.path("paused").exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("git was not paused");
    }

    pub fn go_on(&self) {
        fs::write(self.path("go"), "").unwrap();
    }

    /// Leaves the worktree as a git that was killed while it made it does: with the lock of git and an empty `.git` file, and without any other file.
    pub fn unfinish(&self, instance: &str, repo: &str) {
        let worktree = self.worktree(instance, repo);
        let link = fs::read_to_string(worktree.join(".git")).unwrap();
        let admin = PathBuf::from(link.trim().strip_prefix("gitdir: ").unwrap());
        fs::write(admin.join("locked"), "initializing").unwrap();
        fs::remove_dir_all(&worktree).unwrap();
        fs::create_dir(&worktree).unwrap();
        fs::write(worktree.join(".git"), "").unwrap();
    }

    /// Makes git of the container run the real git and then log its arguments to `git.log`.
    pub fn log_git(&self) {
        let log = self.path("git.log");
        self.wrap_git(&format!("echo \"$*\" >> {}", log.display()));
    }

    pub fn git_log(&self) -> String {
        fs::read_to_string(self.path("git.log")).unwrap_or_default()
    }

    /// An origin commit that is not in any branch, on top of `branch` of `repo`, as a commit that only a local branch could have.
    pub fn local_commit(&self, repo: &str, branch: &str) -> String {
        let tree = self.inspect(repo, &["rev-parse", &format!("origin/{branch}^{{tree}}")]);
        let parent = self.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        self.inspect(repo, &["commit-tree", &tree, "-p", &parent, "-m", "mine"])
    }
}

/// The names in a directory, sorted.
#[allow(clippy::unwrap_used)]
pub fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Starts `command` and returns it with the first line that it writes to its standard error.
#[allow(clippy::unwrap_used, clippy::panic)]
pub fn start(command: &mut Command) -> (std::process::Child, String) {
    use std::io::BufRead;

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut written = child.stderr.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        std::io::BufReader::with_capacity(1, &mut written)
            .read_line(&mut line)
            .unwrap();
        sender.send((line, written))
    });
    let Ok((line, written)) = receiver.recv_timeout(std::time::Duration::from_secs(60)) else {
        child.kill().unwrap();
        panic!("it wrote no line");
    };
    child.stderr = Some(written);
    (child, line)
}

pub const WAITING: &str =
    "wd: another operation of wd is running in this workspace; waiting for it to end\n";

/// Runs `verb` while the test holds the lock, and lets it go on after `change`.
#[allow(clippy::unwrap_used)]
pub fn run_after(container: &Container, verb: &str, args: &[&str], change: impl Fn()) -> Output {
    let lock = fs::File::create(container.root().join(".wd/lock")).unwrap();
    lock.lock().unwrap();
    let (child, line) = start(&mut container.command(verb, args));
    assert_eq!(line, WAITING);
    change();
    drop(lock);
    child.wait_with_output().unwrap()
}

/// Makes the default branch of `app` in the copy of workspace.yaml one that origin does not have.
#[allow(clippy::unwrap_used)]
pub fn point_app_to_a_missing_branch(container: &Container) {
    let copy = container.root().join(".wd/workspace.yaml");
    let text = fs::read_to_string(&copy).unwrap();
    fs::write(&copy, text.replace("branch:main", "branch:gone")).unwrap();
}

/// The files under `dir` with their paths relative to it, and the directories apart from `dir` itself.
#[allow(clippy::unwrap_used)]
pub fn tree(dir: &Path) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        for entry in fs::read_dir(dir.join(&rel)).unwrap() {
            let path = rel.join(entry.unwrap().file_name());
            let name = path.to_str().unwrap().to_owned();
            if dir.join(&path).is_dir() {
                dirs.push(name);
                pending.push(path);
            } else {
                files.push((name, fs::read(dir.join(&path)).unwrap()));
            }
        }
    }
    files.sort();
    dirs.sort();
    (files, dirs)
}

/// Asserts that `wd internal new` made the instance `work` and wrote only its name to standard output.
#[allow(clippy::unwrap_used)]
pub fn assert_made(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(out));
    assert_eq!(String::from_utf8(out.stdout.clone()).unwrap(), "work\n");
}
