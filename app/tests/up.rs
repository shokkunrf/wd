// These tests run the built binary and real git as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

const WORKSPACE_YAML: &str = "name: demo
control: control
agent: claude
repos:
  - name: control
    url: https://github.com/me/control.git
    default_ref: branch:develop
";

const LEDGER: &str = "identities:
  me:
    type: github-user
    login: me
    email: me@example.com
  bot:
    type: github-app
    app_id: 1
    installation_id: 2
    pem: /nonexistent/bot.pem
    login: bot[bot]
    email: 1+bot[bot]@users.noreply.github.com
";

const DEVCONTAINER_JSON: &str = "{\"image\": \"ubuntu:24.04\"}\n";

/// A file that keeps `work` from adding a default devcontainer.json.
const NO_DEVCONTAINER: (&str, &str) = ("no-devcontainer", "");

const TOKEN: &str = "tok123";

/// A host in a fresh directory outside any git working tree, with its own HOME, PATH, root and token socket.
struct Host {
    dir: PathBuf,
    /// The lines that the token socket received.
    requests: Arc<Mutex<Vec<String>>>,
    /// The line that the token socket answers.
    answer: Arc<Mutex<String>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        // A leftover in the temporary directory is harmless, so a failure is not reported.
        #[allow(clippy::let_underscore_must_use)]
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[allow(clippy::unwrap_used, clippy::panic)]
impl Host {
    fn new(test: &str) -> Host {
        let dir = std::env::temp_dir().join(format!("wd-up-{}-{test}", std::process::id()));
        let host = Host {
            dir,
            requests: Arc::default(),
            answer: Arc::new(Mutex::new(format!("ok {TOKEN} 2026-01-01T00:00:00Z\n"))),
        };
        for sub in [
            "home",
            "fakebin",
            "origins",
            "root/controls",
            "root/workspaces",
        ] {
            fs::create_dir_all(host.dir.join(sub)).unwrap();
        }
        std::os::unix::fs::symlink(real_git(), host.fakebin().join("git")).unwrap();
        host.devcontainer();
        host.docker();
        host.linger("yes");
        host.serve_tokens();
        fs::create_dir_all(host.ledger().parent().unwrap()).unwrap();
        fs::write(host.ledger(), LEDGER).unwrap();
        let origins = host.origins();
        // github.com in either URL form fetches from origins/ instead.
        fs::write(
            host.home().join(".gitconfig"),
            format!(
                "[url \"{0}/\"]\n\tinsteadOf = https://github.com/\n\tinsteadOf = git@github.com:\n",
                origins.display()
            ),
        )
        .unwrap();
        host
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn fakebin(&self) -> PathBuf {
        self.dir.join("fakebin")
    }

    fn origins(&self) -> PathBuf {
        self.dir.join("origins")
    }

    fn runtime_dir(&self) -> PathBuf {
        self.dir.join("run")
    }

    /// Answers each connection to the token socket, from a thread that outlives the test.
    fn serve_tokens(&self) {
        let socket = self.runtime_dir().join("wd/token.sock");
        fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(socket).unwrap();
        let requests = Arc::clone(&self.requests);
        let answer = Arc::clone(&self.answer);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                requests.lock().unwrap().push(line);
                let answer = answer.lock().unwrap().clone();
                stream.write_all(answer.as_bytes()).unwrap();
            }
        });
    }

    /// Puts a loginctl on PATH that shows `value` as the user's Linger.
    fn linger(&self, value: &str) {
        self.install(
            "loginctl",
            &format!(
                "#!/bin/sh\ntest \"$*\" = 'show-user {} --property=Linger' || exit 2\necho Linger={value}\n",
                uid()
            ),
        );
    }

    /// Puts a docker on PATH that logs `ps` and prints what `containers` has written for it, and prints a version for anything else.
    fn docker(&self) {
        let dir = self.dir.display();
        self.install(
            "docker",
            &format!(
                "#!/bin/sh\nif test \"$1\" = ps; then\n  PATH=/usr/bin:/bin\n  echo \"$*\" >>{dir}/docker.log\n  env | grep -E '^GIT_' | sort >>{dir}/docker-env.log\n  if test -f {dir}/docker-fails; then cat {dir}/docker-fails >&2; exit 3; fi\n  cat {dir}/docker-ps 2>/dev/null\n  exit 0\nfi\necho 1.0\n"
            ),
        );
    }

    /// Puts a devcontainer on PATH that logs each `up` and `exec` and answers them as `devcontainer_answers` and `exec_answers` say, and prints a version for anything else.
    fn devcontainer(&self) {
        let dir = self.dir.display();
        self.install(
            "devcontainer",
            &format!(
                "#!/bin/sh\ncase \"$1\" in up|exec) verb=$1 ;; *) echo 1.0; exit 0 ;; esac\nPATH=/usr/bin:/bin\nlog={dir}/devcontainer.log\ntest \"$verb\" = exec && log={dir}/exec.log\n{{\n  echo \"call: $(pwd)\"\n  echo \"project: ${{COMPOSE_PROJECT_NAME-unset}}\"\n  for arg in \"$@\"; do echo \"arg: $arg\"; done\n  env | grep -E '^GIT_' | sort | sed 's/^/env: /'\n}} >>$log\nif test -f {dir}/$verb-stderr; then cat {dir}/$verb-stderr >&2; fi\nif test -f {dir}/$verb-stdout; then cat {dir}/$verb-stdout; fi\nif test -f {dir}/$verb-status; then exit \"$(cat {dir}/$verb-status)\"; fi\nexit 0\n"
            ),
        );
    }

    /// What the next `devcontainer up` writes to its standard error and standard output, and its exit status.
    fn devcontainer_answers(&self, stderr: &str, stdout: &str, status: i32) {
        self.answers("up", stderr, stdout, status);
    }

    /// What the next `devcontainer exec` writes to its standard error and standard output, and its exit status.
    fn exec_answers(&self, stderr: &str, stdout: &str, status: i32) {
        self.answers("exec", stderr, stdout, status);
    }

    fn answers(&self, verb: &str, stderr: &str, stdout: &str, status: i32) {
        fs::write(self.dir.join(format!("{verb}-stderr")), stderr).unwrap();
        fs::write(self.dir.join(format!("{verb}-stdout")), stdout).unwrap();
        fs::write(self.dir.join(format!("{verb}-status")), status.to_string()).unwrap();
    }

    /// The working directory, the compose project, the arguments and the GIT_ variables of each `devcontainer up`, one string per call.
    fn devcontainer_calls(&self) -> Vec<String> {
        self.calls("devcontainer.log")
    }

    /// The same for each `devcontainer exec`.
    fn exec_calls(&self) -> Vec<String> {
        self.calls("exec.log")
    }

    fn calls(&self, log: &str) -> Vec<String> {
        fs::read_to_string(self.dir.join(log))
            .unwrap_or_default()
            .split("call: ")
            .skip(1)
            .map(str::to_owned)
            .collect()
    }

    /// What `docker ps` prints next: one row per container, from `ps_row`.
    fn containers(&self, rows: &[String]) {
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(self.dir.join("docker-ps"), text).unwrap();
    }

    fn docker_ps_fails(&self, message: &str) {
        fs::write(self.dir.join("docker-fails"), message).unwrap();
    }

    /// The arguments of each `docker ps`, one string per call.
    fn docker_calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("docker.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn answer(&self, line: &str) {
        *self.answer.lock().unwrap() = line.to_owned();
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn ledger(&self) -> PathBuf {
        self.home().join(".config/wd/identities.yaml")
    }

    fn git_log(&self) -> PathBuf {
        self.dir.join("git.log")
    }

    /// Puts a shell script on PATH as `name`.
    fn install(&self, name: &str, script: &str) {
        write_executable(&self.fakebin().join(name), script);
    }

    /// Puts a git on PATH that logs each call, and on fetch the URL of origin and what the credential helpers answer for two hosts. With WD_TEST_STOP_AT_FETCH set, a fetch prints what the helper answers for github.com on its standard output and fails like an unauthorized one instead of running.
    fn log_git(&self) {
        // The injected rule stands in for ~/.gitconfig, which a github-app identity does not read.
        self.install(
            "git",
            &format!(
                "#!/bin/sh\ncase \" $* \" in *\" fetch \"*) fetch=1 ;; esac\n{{\n  echo \"argv: $*\"\n  (PATH=/usr/bin:/bin; env | grep -E '^(GIT_|HOME=|WD_CONTROL_)' | sort)\n  case \" $* \" in *\" --batch \"*) echo 'stdin: not read' ;; *) if IFS= read -r line; then echo \"stdin: $line\"; else echo 'stdin: none'; fi ;; esac\n  if test -n \"$fetch\"; then\n    echo \"url: $({git} \"$1\" ls-remote --get-url origin </dev/null)\"\n    for h in github.com example.com; do printf 'protocol=https\\nhost=%s\\n\\n' $h | {git} credential fill 2>&1; done\n  fi\n}} >>{log}\nif test -n \"$fetch\" && test -n \"$WD_TEST_STOP_AT_FETCH\"; then\n  printf 'protocol=https\\nhost=github.com\\n\\n' | {git} credential fill\n  echo \"fatal: unable to access 'https://github.com/': The requested URL returned error: 401\" >&2\n  exit 128\nfi\nexec {git} -c url.{origins}/.insteadOf=https://github.com/ \"$@\"\n",
                log = self.git_log().display(),
                git = real_git().display(),
                origins = self.origins().display(),
            ),
        );
    }

    /// Puts a git on PATH that prints `line` for --version and runs the real git otherwise.
    fn git_version(&self, line: &str) {
        self.install(
            "git",
            &format!(
                "#!/bin/sh\ntest \"$*\" = --version && {{ echo '{line}'; exit 0; }}\nexec {} \"$@\"\n",
                real_git().display()
            ),
        );
    }

    /// The calls that `log_git` logged, one string per call.
    fn all_git_calls(&self) -> Vec<String> {
        fs::read_to_string(self.git_log())
            .unwrap()
            .split("argv: ")
            .skip(1)
            .map(str::to_owned)
            .collect()
    }

    /// Like `all_git_calls`, without the version check of the prechecks.
    fn git_calls(&self) -> Vec<String> {
        let mut calls = self.all_git_calls();
        calls.retain(|call| !call.starts_with("--version\n"));
        calls
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    /// Where up puts the control copy of `github.com/<owner>/<repo>`.
    fn copy(&self, owner: &str, repo: &str) -> PathBuf {
        self.root()
            .join("controls/github.com")
            .join(owner)
            .join(format!("{repo}.git"))
    }

    /// Creates origins/me/control.git whose default branch has a valid workspace.yaml.
    fn control(&self) -> PathBuf {
        self.origin(
            "me/control.git",
            "develop",
            &[("workspace.yaml", WORKSPACE_YAML)],
        )
    }

    /// Creates the bare origin `origins/<path>` whose default branch `branch` has `files`.
    fn origin(&self, path: &str, branch: &str, files: &[(&str, &str)]) -> PathBuf {
        self.origin_with_head(path, branch, branch, files)
    }

    /// Like `origin`, with origin's HEAD naming `head`, which may differ from the pushed `branch`.
    fn origin_with_head(
        &self,
        path: &str,
        head: &str,
        branch: &str,
        files: &[(&str, &str)],
    ) -> PathBuf {
        let origin = self.origins().join(path);
        fs::create_dir_all(&origin).unwrap();
        self.setup_git(&origin, &["init", "-q", "--bare", "-b", head]);
        self.push(&origin, branch, &self.work(files));
        origin
    }

    /// A fresh working tree with `files` staged.
    fn work(&self, files: &[(&str, &str)]) -> PathBuf {
        let work = self.dir.join("work");
        if work.exists() {
            fs::remove_dir_all(&work).unwrap();
        }
        fs::create_dir_all(&work).unwrap();
        self.setup_git(&work, &["init", "-q"]);
        let mut files = files.to_vec();
        let has_workspace_yaml = files.iter().any(|(name, _)| *name == "workspace.yaml");
        if has_workspace_yaml
            && !files
                .iter()
                .any(|(name, _)| name.starts_with(".devcontainer") || *name == NO_DEVCONTAINER.0)
        {
            files.push((".devcontainer/devcontainer.json", DEVCONTAINER_JSON));
        }
        for (name, content) in files {
            // A name that ends with #x is written executable, and one that ends with #l is a symlink to the content.
            let (name, executable) = match name.strip_suffix("#x") {
                Some(name) => (name, true),
                None => (name, false),
            };
            let (name, link) = match name.strip_suffix("#l") {
                Some(name) => (name, true),
                None => (name, false),
            };
            let path = work.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if link {
                std::os::unix::fs::symlink(content, &path).unwrap();
                continue;
            }
            fs::write(&path, content).unwrap();
            if executable {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        self.setup_git(&work, &["add", "-A"]);
        work
    }

    /// Commits what `work` staged and pushes it to `branch` of `origin`, replacing what was there.
    fn push(&self, origin: &Path, branch: &str, work: &Path) {
        self.setup_git(work, &["commit", "-q", "--allow-empty", "-m", "init"]);
        self.setup_git(
            work,
            &[
                "push",
                "-q",
                "--force",
                origin.to_str().unwrap(),
                &format!("HEAD:refs/heads/{branch}"),
            ],
        );
    }

    /// Runs git for setting up a test, apart from the person's own git configuration.
    fn setup_git(&self, cwd: &Path, args: &[&str]) -> Output {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.dir.join("setup-home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
        out
    }

    /// `wd up` with only HOME, PATH, XDG_RUNTIME_DIR and WD_ROOT set; add or remove variables on the result.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_wd"));
        command
            .arg("up")
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.home())
            .env("PATH", self.fakebin())
            .env("XDG_RUNTIME_DIR", self.runtime_dir())
            .env("WD_ROOT", self.root());
        command
    }

    fn up(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Runs git on a control copy the way a test inspects it.
    fn inspect(&self, copy: &Path, args: &[&str]) -> String {
        let mut all = vec![format!("--git-dir={}", copy.display())];
        all.extend(args.iter().map(|arg| (*arg).to_owned()));
        let out = Command::new("git")
            .args(&all)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.dir.join("setup-home"))
            .output()
            .unwrap();
        assert!(out.status.success(), "git {all:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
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

/// The line of `docker ps` for a running container with the working directory label `working_dir` and none of the labels of a record.
fn ps_row(id: &str, working_dir: &str) -> String {
    ps_full(id, "running", working_dir, [""; 5])
}

/// The line of `docker ps` for a container, with the labels `wd.control`, `wd.name`, `wd.identity`, `wd.repos` and `wd.hash`; an empty label is printed as nothing, and without `wd.agent`.
fn ps_full(id: &str, state: &str, working_dir: &str, labels: [&str; 5]) -> String {
    let labels: Vec<String> = labels.iter().map(|label| urlquery(label)).collect();
    format!(
        "{id} {state} {} {} ",
        urlquery(working_dir),
        labels.join(" ")
    )
}

#[allow(clippy::unwrap_used)]
fn uid() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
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
    let text = stderr(out);
    let other: Vec<&str> = text
        .lines()
        .filter(|line| !is_start_line(line) && !is_apply_line(line))
        .collect();
    assert!(other.is_empty(), "{text}");
}

/// What wd writes before it runs `devcontainer up` for the workspace `demo`.
const START_LINE: &str = "wd: running devcontainer up for demo; this can take minutes\n";

/// What wd writes before it runs `wd internal up` for the workspace `demo`.
const APPLY_LINE: &str =
    "wd: running wd internal up in the container of demo; this can take minutes\n";

fn is_apply_line(line: &str) -> bool {
    line.strip_prefix("wd: running wd internal up in the container of ")
        .and_then(|rest| rest.strip_suffix("; this can take minutes"))
        .is_some_and(|name| !name.is_empty() && !name.contains(' '))
}

/// The one line that wd writes before it runs `devcontainer up`.
fn is_start_line(line: &str) -> bool {
    line.strip_prefix("wd: running devcontainer up for ")
        .and_then(|rest| rest.strip_suffix("; this can take minutes"))
        .is_some_and(|name| !name.is_empty() && !name.contains(' '))
}

fn assert_fails(out: &Output, expected_stderr: &str) {
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(stderr(out), expected_stderr);
}

#[allow(clippy::unwrap_used)]
fn assert_no_file_contains(dir: &Path, text: &str) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::symlink_metadata(&path).unwrap();
        if meta.is_dir() {
            assert_no_file_contains(&path, text);
        } else if meta.is_file() {
            let bytes = fs::read(&path).unwrap();
            assert!(
                !bytes.windows(text.len()).any(|w| w == text.as_bytes()),
                "{text} is in {}",
                path.display()
            );
        }
    }
}

fn assert_no_copy(host: &Host) {
    assert!(!host.root().join("controls/github.com").exists());
}

#[test]
fn up_creates_and_fetches_the_control_copy_silently() {
    let host = Host::new("success");
    host.origin(
        "me/control.git",
        "develop",
        &[("workspace.yaml", WORKSPACE_YAML)],
    );
    let url = "https://github.com/me/control.git";
    assert_passes(&host.up(&[url, "--identity", "me"]));
    assert_eq!(host.requests(), ["token me control\n"]);
    let copy = host.copy("me", "control");
    assert_eq!(
        host.inspect(&copy, &["rev-parse", "--is-bare-repository"]),
        "true"
    );
    assert_eq!(host.inspect(&copy, &["config", "remote.origin.url"]), url);
    assert_eq!(
        host.inspect(&copy, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/develop"
    );
    assert!(!copy.join("hooks").exists());
}

#[test]
fn a_control_made_from_the_templates_of_init_is_brought_up_with_and_without_its_example() {
    for example in [false, true] {
        let host = Host::new(&format!("from_init_{example}"));
        let made = host.dir.join("made");
        fs::create_dir(&made).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_wd"))
            .args(["init", "--workspace", "demo"])
            .current_dir(&made)
            .env_clear()
            .env("HOME", host.home())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let read = |file: &str| fs::read_to_string(made.join(file)).unwrap();
        let yaml = read("workspace.yaml")
            .replace("url: CHANGE_ME", "url: https://github.com/me/control.git")
            .replace("default_ref: CHANGE_ME", "default_ref: branch:develop")
            .replace("CHANGE_ME", "control");
        let mut json = read(".devcontainer/devcontainer.json");
        if example {
            json = json
                .lines()
                .filter(|line| !line.contains("// With "))
                .map(|line| line.replacen("//", "", 1) + "\n")
                .collect();
        }
        host.origin(
            "me/control.git",
            "develop",
            &[
                ("workspace.yaml", &yaml),
                (".devcontainer/devcontainer.json", &json),
                (
                    ".devcontainer/Dockerfile",
                    &read(".devcontainer/Dockerfile"),
                ),
            ],
        );
        let out = host.up(&["https://github.com/me/control.git", "--identity", "me"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let generated = host.root().join("workspaces/demo/.devcontainer");
        let dockerfile = fs::read_to_string(generated.join("Dockerfile")).unwrap();
        for part in [
            " ca-certificates curl gh git \\\n",
            "useradd --create-home --shell /bin/bash developer\n",
        ] {
            assert!(dockerfile.contains(part), "{dockerfile}");
        }
        let json = fs::read_to_string(generated.join("devcontainer.json")).unwrap();
        for part in [
            "devcontainer-features/claude-code:1",
            "/workspaces/demo/.wd/auth/claude",
            "postCreateCommand",
        ] {
            assert_eq!(json.contains(part), example, "{part}: {json}");
        }
        assert!(json.contains("developer"), "{json}");
    }
}

#[test]
fn urls_differing_only_in_case_and_form_share_one_copy_and_keep_the_url_first_given() {
    let host = Host::new("case");
    host.control();
    std::os::unix::fs::symlink(host.origins().join("me"), host.origins().join("Me")).unwrap();
    std::os::unix::fs::symlink(
        host.origins().join("me/control.git"),
        host.origins().join("me/Control"),
    )
    .unwrap();
    let copy = host.copy("me", "control");
    let first = "https://github.com/Me/control.git";
    for url in [first, "git@github.com:me/Control"] {
        assert_passes(&host.up(&[url, "--identity=me"]));
        assert_eq!(host.inspect(&copy, &["config", "remote.origin.url"]), first);
    }
    let owners: Vec<_> = fs::read_dir(host.root().join("controls/github.com"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(owners, ["me"]);
}

#[test]
fn a_name_asks_for_the_token_of_the_repo_as_the_copy_has_it() {
    let host = Host::new("name_case");
    host.control();
    std::os::unix::fs::symlink(
        host.origins().join("me/control.git"),
        host.origins().join("me/Control"),
    )
    .unwrap();
    assert_passes(&host.up(&["https://github.com/me/Control", "--identity=me"]));
    assert_passes(&host.up(&["demo"]));
    assert_eq!(
        host.requests(),
        ["token me Control\n", "token me Control\n"]
    );
}

#[test]
fn an_origin_head_naming_no_branch_stops_up_naming_the_branches_with_workspace_yaml() {
    let host = Host::new("set_head_fails");
    let origin = host.origin_with_head(
        "me/control.git",
        "main",
        "develop",
        &[("workspace.yaml", WORKSPACE_YAML)],
    );
    host.push(&origin, "other", &host.work(&[("README", "")]));
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        "wd: error: origin/HEAD of the control \"https://github.com/me/control.git\" does not lead to a commit, so workspace.yaml cannot be read from the default branch, but the branches \"develop\" have it; merge the pull request that brings it to the default branch\n",
    );
    let copy = host.copy("me", "control");
    assert!(copy.join("refs/remotes/origin/develop").exists());
    assert!(!copy.join("refs/remotes/origin/HEAD").exists());
}

#[test]
fn a_failing_git_command_names_the_copy_and_leaves_it_for_the_next_up_to_replace() {
    let host = Host::new("git_fails");
    host.control();
    host.install(
        "git",
        &format!(
            "#!/bin/sh\ncase \"$*\" in *\"remote add\"*) echo 'error: boom' >&2; exit 3;; esac\nexec {} \"$@\"\n",
            real_git().display()
        ),
    );
    let copy = host.copy("me", "control");
    let url = "https://github.com/me/control.git";
    assert_fails(
        &host.up(&[url, "--identity", "me"]),
        &format!(
            "wd: error: git remote add failed for \"{0}\" with exit status: 3; remove \"{0}\" and run wd up again\nwd: error: error: boom\n",
            copy.display()
        ),
    );
    assert_eq!(
        host.inspect(&copy, &["rev-parse", "--is-bare-repository"]),
        "true"
    );

    fs::remove_file(host.fakebin().join("git")).unwrap();
    std::os::unix::fs::symlink(real_git(), host.fakebin().join("git")).unwrap();
    assert_passes(&host.up(&[url, "--identity", "me"]));
    assert_eq!(host.inspect(&copy, &["config", "remote.origin.url"]), url);
}

#[test]
fn an_old_copy_is_replaced() {
    let host = Host::new("replace");
    host.control();
    let copy = host.copy("me", "control");
    fs::create_dir_all(copy.join("stale/deep")).unwrap();
    fs::write(copy.join("stale/deep/file"), "").unwrap();
    assert_passes(&host.up(&["https://github.com/me/control", "--identity", "me"]));
    assert!(!copy.join("stale").exists());
    assert_eq!(
        host.inspect(&copy, &["config", "remote.origin.url"]),
        "https://github.com/me/control"
    );
}

#[test]
fn a_symlink_or_a_file_above_the_copy_position_stops_up() {
    let host = Host::new("above_copy");
    let url = "https://github.com/me/control.git";
    let controls = host.root().join("controls");
    fs::create_dir_all(host.dir.join("elsewhere")).unwrap();
    for dir in [controls.join("github.com"), controls.join("github.com/me")] {
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(host.dir.join("elsewhere"), &dir).unwrap();
        assert_fails(
            &host.up(&[url, "--identity", "me"]),
            &format!(
                "wd: error: \"{}\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
                dir.display()
            ),
        );
        fs::remove_file(&dir).unwrap();
        fs::write(&dir, "").unwrap();
        assert_fails(
            &host.up(&[url, "--identity", "me"]),
            &format!(
                "wd: error: \"{}\" is not a directory; check what it is and remove it by hand\n",
                dir.display()
            ),
        );
        fs::remove_file(&dir).unwrap();
    }
    assert_eq!(fs::read_dir(host.dir.join("elsewhere")).unwrap().count(), 0);
}

#[test]
fn a_symlink_or_a_file_at_the_copy_position_stops_up() {
    let host = Host::new("copy_position");
    host.control();
    let copy = host.copy("me", "control");
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::create_dir_all(host.dir.join("elsewhere")).unwrap();
    fs::write(host.dir.join("elsewhere/keep"), "").unwrap();
    std::os::unix::fs::symlink(host.dir.join("elsewhere"), &copy).unwrap();
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: \"{}\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
            copy.display()
        ),
    );
    assert!(host.dir.join("elsewhere/keep").exists());

    fs::remove_file(&copy).unwrap();
    fs::write(&copy, "").unwrap();
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: \"{}\" is not a directory; check what it is and remove it by hand\n",
            copy.display()
        ),
    );
}

#[test]
fn git_variables_in_the_environment_of_wd_do_not_reach_git() {
    let host = Host::new("git_env");
    host.control();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "me"])
        .env("GIT_DIR", "/nonexistent")
        .env(
            "GIT_CONFIG_PARAMETERS",
            "'url.https://invalid.example/.insteadof'='https://github.com/'",
        )
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert_passes(&out);
}

#[test]
fn git_variables_in_the_environment_of_wd_do_not_reach_git_for_a_github_app_identity() {
    let host = Host::new("git_env_app");
    host.origin(
        "me/control.git",
        "develop",
        &[("workspace.yaml", WORKSPACE_YAML)],
    );
    host.log_git();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "bot"])
        .env("GIT_DIR", "/nonexistent")
        .env(
            "GIT_CONFIG_PARAMETERS",
            "'url.https://invalid.example/.insteadof'='https://github.com/'",
        )
        .output()
        .unwrap();
    assert_passes(&out);
    for call in host.git_calls() {
        assert!(
            !call.contains("GIT_DIR=") && !call.contains("GIT_CONFIG_PARAMETERS="),
            "{call}"
        );
    }
}

#[test]
fn an_unreachable_control_does_not_show_the_token_of_a_github_app_identity() {
    let host = Host::new("unreachable_app");
    host.log_git();
    let out = host
        .command(&["https://github.com/me/missing.git", "--identity", "bot"])
        .env("WD_TEST_STOP_AT_FETCH", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.starts_with(
            "wd: error: cannot reach the control \"https://github.com/me/missing.git\""
        ),
        "{err}"
    );
    assert!(err.contains("returned error: 401"), "{err}");
    let fetches: Vec<String> = host
        .git_calls()
        .into_iter()
        .filter(|call| call.contains(" fetch "))
        .collect();
    assert_eq!(fetches.len(), 1, "{fetches:?}");
    assert!(
        fetches[0].contains(&format!("password={TOKEN}\n")),
        "{}",
        fetches[0]
    );
    assert!(!err.contains(TOKEN), "{err}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains(TOKEN));
    for dir in [host.root(), host.home()] {
        assert_no_file_contains(&dir, TOKEN);
    }
}

#[test]
fn a_github_app_identity_rewrites_the_ssh_form_of_the_url_to_https() {
    let host = Host::new("app_ssh_url");
    host.log_git();
    let out = host
        .command(&["git@github.com:me/control.git", "--identity", "bot"])
        .env("WD_TEST_STOP_AT_FETCH", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let fetches: Vec<String> = host
        .git_calls()
        .into_iter()
        .filter(|call| call.contains(" fetch "))
        .collect();
    assert_eq!(fetches.len(), 1, "{fetches:?}");
    assert!(
        fetches[0]
            .lines()
            .any(|l| l == "url: https://github.com/me/control.git"),
        "{}",
        fetches[0]
    );
    let copy = host.copy("me", "control");
    assert_eq!(
        host.inspect(&copy, &["config", "remote.origin.url"]),
        "git@github.com:me/control.git"
    );
}

#[test]
fn an_unreachable_control_stops_up_and_leaves_the_copy() {
    let host = Host::new("unreachable");
    let out = host.up(&["https://github.com/me/missing.git", "--identity", "me"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.starts_with(
            "wd: error: cannot reach the control \"https://github.com/me/missing.git\"; check the network and the credentials, and for a github-app identity that the GitHub App is installed on that repository\nwd: error: "
        ),
        "{err}"
    );
    assert_eq!(
        host.inspect(
            &host.copy("me", "missing"),
            &["config", "remote.origin.url"]
        ),
        "https://github.com/me/missing.git"
    );
}

#[test]
fn without_identity_up_stops_before_creating_the_copy() {
    let host = Host::new("no_identity");
    host.control();
    assert_fails(
        &host.up(&["https://github.com/me/control.git"]),
        "wd: error: wd up \"https://github.com/me/control.git\" brings up a new workspace, so it needs --identity <key>; choose a key under `identities` in ~/.config/wd/identities.yaml\n",
    );
    assert_no_copy(&host);
}

#[test]
fn a_bad_or_repeated_identity_stops_up_before_creating_the_copy() {
    let host = Host::new("bad_identity");
    let url = "https://github.com/me/control.git";
    assert_fails(
        &host.up(&[url, "--identity", "Me"]),
        "wd: error: --identity is invalid: \"Me\" is not a canonical name; use 2 to 30 lowercase letters, digits and hyphens, starting with a letter, with no trailing or doubled hyphen\n",
    );
    assert_fails(
        &host.up(&[url, "--identity", "me", "--identity", "me"]),
        "wd: error: --identity is given more than once; give it once\n",
    );
    assert_no_copy(&host);
}

#[test]
fn an_argument_that_is_neither_a_url_nor_a_name_is_named_with_both_reasons() {
    let host = Host::new("neither");
    for (arg, url_reason) in [
        ("ssh://git@github.com/me/control.git", "is an ssh:// URL"),
        ("file:///srv/control.git", "is a file:// URL"),
        ("/srv/control.git", "is a local path"),
        (
            "https://gitlab.com/me/control",
            "is on the host \"gitlab.com\"",
        ),
        ("https://github.com:443/me/control", "has a port"),
        ("https://me@github.com/me/control", "has a user name"),
    ] {
        let out = host.up(&[arg, "--identity", "me"]);
        assert_eq!(out.status.code(), Some(1));
        let lines: Vec<String> = stderr(&out).lines().map(str::to_owned).collect();
        assert_eq!(
            lines[0],
            format!(
                "wd: error: \"{arg}\" is neither the URL of a control nor the name of a workspace"
            )
        );
        assert!(lines[1].starts_with("wd: error: as a URL: ") && lines[1].contains(url_reason));
        assert!(lines[2].starts_with("wd: error: as a name: ") && lines[2].contains("canonical"));
        assert_eq!(lines.len(), 3);
    }
    assert_no_copy(&host);
}

#[test]
fn arguments_up_does_not_accept_are_refused() {
    let host = Host::new("args");
    assert_fails(
        &host.up(&["--identity", "me"]),
        "wd: error: wd up needs the URL of a control or the name of a workspace: wd up <URL> --identity <key>\n",
    );
    assert_fails(
        &host.up(&["demo", "other"]),
        "wd: error: unexpected argument \"other\"\n",
    );
    assert_fails(
        &host.up(&["demo", "--check"]),
        "wd: error: invalid option '--check'\n",
    );
}

#[test]
fn the_root_comes_from_wd_root_before_config_yaml() {
    let host = Host::new("root_order");
    host.control();
    let config = host.home().join(".config/wd");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("config.yaml"), "root: /nonexistent/root\n").unwrap();
    assert_passes(&host.up(&["https://github.com/me/control.git", "--identity", "me"]));
    assert!(host.copy("me", "control").is_dir());

    fs::write(
        config.join("config.yaml"),
        format!("root: {}\n", host.root().display()),
    )
    .unwrap();
    let out = host
        .command(&["https://github.com/me/other.git", "--identity", "me"])
        .env_remove("WD_ROOT")
        .output()
        .unwrap();
    assert!(
        stderr(&out).contains("cannot reach the control"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn an_undecided_missing_or_relative_root_stops_up() {
    let host = Host::new("root_errors");
    let url = "https://github.com/me/control.git";
    let config = host.home().join(".config/wd/config.yaml");
    let out = host
        .command(&[url, "--identity", "me"])
        .env_remove("WD_ROOT")
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: the root is not decided: WD_ROOT is not set and \"{}\" does not exist; run wd init --root <dir>\n",
            config.display()
        ),
    );

    let missing = host.dir.join("missing");
    let out = host
        .command(&[url, "--identity", "me"])
        .env("WD_ROOT", &missing)
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: the root \"{0}\" from WD_ROOT does not exist; run wd init --root \"{0}\"\n",
            missing.display()
        ),
    );

    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, format!("root: {}\n", missing.display())).unwrap();
    let out = host
        .command(&[url, "--identity", "me"])
        .env_remove("WD_ROOT")
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: the root \"{0}\" from `root` in \"{1}\" does not exist; run wd init --root \"{0}\"\n",
            missing.display(),
            config.display()
        ),
    );

    for value in ["", "root"] {
        let out = host
            .command(&[url, "--identity", "me"])
            .env("WD_ROOT", value)
            .output()
            .unwrap();
        assert_fails(
            &out,
            &format!(
                "wd: error: the root \"{value}\" from WD_ROOT is not an absolute path; give a path that starts with \"/\"\n"
            ),
        );
    }
    assert!(!missing.exists());
}

#[test]
fn a_root_with_a_character_that_compose_cannot_hold_stops_up_with_the_code_point() {
    let host = Host::new("root_char");
    let url = "https://github.com/me/control.git";
    for (c, code) in [
        ('\n', "U+000A"),
        ('\u{85}', "U+0085"),
        ('\u{2029}', "U+2029"),
        ('\u{fffe}', "U+FFFE"),
    ] {
        let value = format!("/tmp/a{c}b");
        let out = host
            .command(&[url, "--identity", "me"])
            .env("WD_ROOT", &value)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(
            stderr(&out).contains(&format!(
                "from WD_ROOT has the character {code}, which compose.yaml cannot hold; choose a path without it\n"
            )),
            "{}",
            stderr(&out)
        );
    }
}

#[test]
fn a_root_with_a_dot_dot_component_from_the_environment_or_config_stops_up() {
    let host = Host::new("root_dot_dot");
    let url = "https://github.com/me/control.git";
    let value = format!("{}/missing/../root", host.dir.display());
    let resolved = fs::canonicalize(&host.dir).unwrap().join("root");
    let config = host.home().join(".config/wd/config.yaml");
    let out = host
        .command(&[url, "--identity", "me"])
        .env("WD_ROOT", &value)
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: the root \"{value}\" from WD_ROOT must not contain \"..\"; set it to the resolved path \"{}\" in WD_ROOT or `root` of config.yaml\n",
            resolved.display()
        ),
    );
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, format!("root: {value}\n")).unwrap();
    let out = host
        .command(&[url, "--identity", "me"])
        .env_remove("WD_ROOT")
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: the root \"{value}\" from `root` in \"{}\" must not contain \"..\"; set it to the resolved path \"{}\" in WD_ROOT or `root` of config.yaml\n",
            config.display(),
            resolved.display()
        ),
    );
}

#[test]
fn a_root_that_is_a_file_is_not_a_directory() {
    let host = Host::new("root_file");
    let file = host.dir.join("file");
    fs::write(&file, "").unwrap();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "me"])
        .env("WD_ROOT", &file)
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: \"{}\" is not a directory; check what it is and remove it by hand\n",
            file.display()
        ),
    );
}

#[test]
fn a_root_inside_a_git_working_tree_stops_up() {
    let host = Host::new("root_in_git");
    fs::create_dir_all(host.dir.join(".git")).unwrap();
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: the root \"{}\" is inside a git working tree, since \"{}\" exists; remove that .git or choose a root outside any git working tree\n",
            host.root().display(),
            host.dir.join(".git").display()
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn inside_a_container_up_runs_only_on_the_host() {
    let host = Host::new("container");
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "me"])
        .env("WD_WORKSPACE", "demo")
        .output()
        .unwrap();
    assert_fails(
        &out,
        "wd: error: `wd up` runs only on the host, but WD_WORKSPACE is set, which marks the inside of a container; run it on the host\n",
    );
    assert_no_copy(&host);
}

#[test]
fn without_git_up_says_to_install_it() {
    let host = Host::new("no_git");
    fs::remove_file(host.fakebin().join("git")).unwrap();
    let out = host.up(&["https://github.com/me/control.git", "--identity", "me"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("wd: error: cannot run git: "), "{err}");
    assert!(err.ends_with("; install git 2.32 or newer\n"), "{err}");
    assert_no_copy(&host);
}

#[test]
fn a_missing_git_is_reported_with_the_other_missing_items() {
    let host = Host::new("no_git_and_docker");
    for tool in ["git", "docker"] {
        fs::remove_file(host.fakebin().join(tool)).unwrap();
    }
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "other"]),
        &format!(
            "wd: error: cannot run docker: No such file or directory (os error 2); install docker
wd: error: cannot run git: No such file or directory (os error 2); install git 2.32 or newer
wd: error: {}: line 2, column 3: the identity \"other\" is not in the ledger; the keys present are \"me\", \"bot\"; pick one of them with --identity, or add an entry with that key under `identities`
",
            host.ledger().display()
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn a_git_older_than_2_32_stops_up_before_creating_the_copy_for_every_identity() {
    for identity in ["me", "bot"] {
        let host = Host::new(&format!("old_git_{identity}"));
        host.git_version("git version 2.31.1");
        assert_fails(
            &host.up(&["https://github.com/me/control.git", "--identity", identity]),
            "wd: error: git --version printed \"git version 2.31.1\", which is older than 2.32; install git 2.32 or newer\n",
        );
        assert_eq!(host.requests().len(), 1);
        assert_no_copy(&host);
    }
}

#[test]
fn an_old_git_is_reported_together_with_the_other_missing_items_in_order() {
    let host = Host::new("old_git_and_linger");
    host.git_version("git version 2.20.1 (Apple Git-117)");
    fs::remove_file(host.fakebin().join("docker")).unwrap();
    host.linger("no");
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: cannot run docker: No such file or directory (os error 2); install docker
wd: error: git --version printed \"git version 2.20.1 (Apple Git-117)\", which is older than 2.32; install git 2.32 or newer
wd: error: Linger is not enabled for user {}; run loginctl enable-linger
",
            uid()
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn a_git_version_wd_cannot_read_stops_up_naming_the_output() {
    let host = Host::new("garbled_git");
    host.git_version("git version unknown");
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        "wd: error: cannot read the version of git: git --version printed \"git version unknown\"; install git 2.32 or newer\n",
    );
    assert_no_copy(&host);
}

#[test]
fn a_failing_git_version_is_named_with_its_status() {
    let host = Host::new("failing_git");
    host.install("git", "#!/bin/sh\necho 'git: broken' >&2\nexit 3\n");
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        "wd: error: cannot run git: git --version failed with exit status: 3: git: broken; check the installation of git, which must be 2.32 or newer\n",
    );
    assert_no_copy(&host);
}

#[test]
fn git_2_32_and_newer_pass_with_any_suffix() {
    for (index, line) in [
        "git version 2.32.0",
        "git version 2.32.0.rc1",
        "git version 2.43.0.windows.1",
        "git version 3.0.0",
    ]
    .into_iter()
    .enumerate()
    {
        let host = Host::new(&format!("new_git_{index}"));
        host.control();
        host.git_version(line);
        assert_passes(&host.up(&["https://github.com/me/control.git", "--identity", "me"]));
    }
}

#[test]
fn git_variables_in_the_environment_of_wd_do_not_reach_the_git_version_check() {
    let host = Host::new("git_env_version");
    host.control();
    host.log_git();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "me"])
        .env("GIT_DIR", "/nonexistent")
        .output()
        .unwrap();
    assert_passes(&out);
    let calls = host.all_git_calls();
    assert!(calls[0].starts_with("--version\n"), "{calls:?}");
    assert!(!calls[0].contains("GIT_"), "{}", calls[0]);
}

#[test]
fn a_github_app_identity_fetches_without_the_gitconfig_or_the_terminal() {
    let host = Host::new("github_app");
    host.control();
    // If ~/.gitconfig were read, its longer prefix would win over the logging git's.
    fs::write(
        host.home().join(".gitconfig"),
        "[url \"/nonexistent/\"]\n\tinsteadOf = https://github.com/me/\n",
    )
    .unwrap();
    host.log_git();
    let input = host.dir.join("input");
    fs::write(&input, "typed\n").unwrap();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "bot"])
        .stdin(fs::File::open(&input).unwrap())
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(host.requests(), ["token bot control\n"]);
    let calls = host.git_calls();
    assert_eq!(calls.len(), 10, "{calls:?}");
    for call in &calls {
        let stdin = if call
            .lines()
            .next()
            .is_some_and(|argv| argv.ends_with(" cat-file --batch"))
        {
            "stdin: not read"
        } else {
            "stdin: none"
        };
        for line in [
            "GIT_CONFIG_GLOBAL=/dev/null",
            "GIT_TERMINAL_PROMPT=0",
            "GIT_ASKPASS=",
            "GIT_CONFIG_COUNT=3",
            "GIT_CONFIG_KEY_0=credential.helper",
            "GIT_CONFIG_VALUE_0=",
            "GIT_CONFIG_KEY_2=url.https://github.com/.insteadOf",
            "GIT_CONFIG_VALUE_2=git@github.com:",
            "HOME=/dev/null",
            stdin,
        ] {
            assert!(call.lines().any(|l| l == line), "{line} in {call}");
        }
    }
    for call in &calls {
        let argv = call.lines().next().unwrap();
        assert!(!argv.contains(TOKEN), "{argv}");
    }
    let token_line = format!("WD_CONTROL_TOKEN={TOKEN}");
    let has_token: Vec<bool> = calls
        .iter()
        .map(|call| call.lines().any(|l| l == token_line))
        .collect();
    assert_eq!(
        has_token,
        [
            false, false, true, true, false, false, false, false, false, false
        ]
    );
    let copy = host.copy("me", "control");
    assert!(
        calls[2].starts_with(&format!(
            "--git-dir={} fetch --prune origin\n",
            copy.display()
        )),
        "{}",
        calls[2]
    );
    assert!(
        calls[2].contains(&format!(
            "protocol=https\nhost=github.com\nusername=x-access-token\npassword={TOKEN}\n"
        )),
        "{}",
        calls[2]
    );
    assert_eq!(
        calls[2]
            .lines()
            .filter(|l| l.starts_with("password="))
            .count(),
        1,
        "{}",
        calls[2]
    );
    assert_eq!(
        host.inspect(&copy, &["config", "remote.origin.url"]),
        "https://github.com/me/control.git"
    );
    for dir in [host.root(), host.home()] {
        assert_no_file_contains(&dir, TOKEN);
    }
}

#[test]
fn a_github_user_identity_lets_git_read_the_terminal() {
    let host = Host::new("user_stdin");
    host.control();
    host.log_git();
    let input = host.dir.join("input");
    fs::write(&input, "typed\n").unwrap();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "me"])
        .stdin(fs::File::open(&input).unwrap())
        .output()
        .unwrap();
    assert_passes(&out);
    let calls = host.git_calls();
    assert!(calls[0].lines().any(|l| l == "stdin: typed"), "{calls:?}");
    let home = format!("HOME={}", host.home().display());
    assert!(calls.iter().all(|call| call.lines().any(|l| l == home)));
    assert!(
        !calls.iter().any(|call| call.contains("GIT_CONFIG")),
        "{calls:?}"
    );
}

#[test]
fn an_identity_missing_from_the_ledger_stops_up_before_creating_the_copy() {
    let host = Host::new("ledger_key");
    host.control();
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "other"]),
        &format!(
            "wd: error: {}: line 2, column 3: the identity \"other\" is not in the ledger; the keys present are \"me\", \"bot\"; pick one of them with --identity, or add an entry with that key under `identities`\n",
            host.ledger().display()
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn a_missing_or_symlinked_ledger_stops_up_before_creating_the_copy() {
    let host = Host::new("ledger_file");
    let url = "https://github.com/me/control.git";
    let moved = host.dir.join("identities.yaml");
    fs::rename(host.ledger(), &moved).unwrap();
    assert_fails(
        &host.up(&[url, "--identity", "me"]),
        &format!(
            "wd: error: \"{}\" does not exist; run wd init --root <dir> to write its template, then add an entry for \"me\" under `identities`\n",
            host.ledger().display()
        ),
    );
    std::os::unix::fs::symlink(&moved, host.ledger()).unwrap();
    assert_fails(
        &host.up(&[url, "--identity", "me"]),
        &format!(
            "wd: error: \"{}\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
            host.ledger().display()
        ),
    );
    assert!(host.requests().is_empty());
    assert_no_copy(&host);
}

#[test]
fn every_problem_of_the_selected_entry_is_reported_by_line_and_column() {
    let host = Host::new("ledger_entry");
    fs::write(
        host.ledger(),
        "identities:\n  bot:\n    type: github-app\n    login: -bot\n    app_id: 0\n",
    )
    .unwrap();
    let ledger = host.ledger();
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "bot"]),
        &[
            "line 3, column 5: missing key `identities[bot].email`",
            "line 3, column 5: missing key `identities[bot].installation_id`",
            "line 3, column 5: missing key `identities[bot].pem`",
            "line 4, column 12: `identities[bot].login` is invalid: \"-bot\" is not a GitHub login; use letters, digits and hyphens, starting and ending with a letter or digit, with an optional \"[bot]\"",
            "line 5, column 13: `identities[bot].app_id` is invalid: 0 is not 1 or more; use a positive number",
        ]
        .iter()
        .map(|line| format!("wd: error: {}: {line}\n", ledger.display()))
        .collect::<String>(),
    );
    assert!(host.requests().is_empty());
    assert_no_copy(&host);
}

#[test]
fn entries_other_than_the_selected_one_are_checked_only_for_their_value_types() {
    let host = Host::new("ledger_others");
    host.control();
    let url = "https://github.com/me/control.git";
    fs::write(
        host.ledger(),
        format!("{LEDGER}  odd:\n    type: robot\n    login: '!!'\n"),
    )
    .unwrap();
    assert_passes(&host.up(&[url, "--identity", "me"]));
    fs::write(
        host.ledger(),
        format!("{LEDGER}  odd:\n    type: robot\n    login: true\n"),
    )
    .unwrap();
    assert_fails(
        &host.up(&[url, "--identity", "me"]),
        &format!(
            "wd: error: {}: line 15, column 12: `identities[odd].login` must be a string or an integer, but the plain value \"true\" is read as a boolean; write it in quotes to use it as a string\n",
            host.ledger().display()
        ),
    );
}

#[test]
fn a_github_user_identity_also_tries_issuing_a_token_for_the_repo_as_written() {
    let host = Host::new("trial_user");
    host.answer("err identity is not github-app type: me\n");
    let socket = host.runtime_dir().join("wd/token.sock");
    assert_fails(
        &host.up(&["https://github.com/Me/Control.GIT", "--identity", "me"]),
        &format!(
            "wd: error: the token socket \"{}\" did not issue a token for \"me\" and the repo \"Control\": the issuer answered: identity is not github-app type: me; check that service/install was run and the issuer is running, the permissions of the PEM file and the host clock\n",
            socket.display()
        ),
    );
    assert_eq!(host.requests(), ["token me Control\n"]);
    assert_no_copy(&host);
}

#[test]
fn without_the_token_socket_up_stops_before_creating_the_copy() {
    let host = Host::new("no_socket");
    let runtime_dir = host.dir.join("other-run");
    fs::create_dir_all(&runtime_dir).unwrap();
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "bot"])
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .output()
        .unwrap();
    assert_fails(
        &out,
        &format!(
            "wd: error: the token socket \"{}/wd/token.sock\" did not issue a token for \"bot\" and the repo \"control\": cannot connect: No such file or directory (os error 2); check that service/install was run and the issuer is running, the permissions of the PEM file and the host clock\n",
            runtime_dir.display()
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn an_identity_missing_from_the_ledger_is_not_tried_on_the_token_socket() {
    let host = Host::new("trial_skipped");
    let out = host.up(&["https://github.com/me/control.git", "--identity", "other"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out).lines().count(), 1, "{}", stderr(&out));
    assert!(host.requests().is_empty());
}

#[test]
fn the_prechecks_run_the_host_tools_in_the_root_directory() {
    let host = Host::new("tools_cwd");
    let log = host.dir.join("tool-cwd.log");
    for (tool, answer) in [
        ("docker", "echo 1.0"),
        ("devcontainer", "echo 1.0"),
        ("loginctl", "echo Linger=yes"),
    ] {
        host.install(
            tool,
            &format!(
                "#!/bin/sh\necho \"{tool} $(pwd)\" >>{}\n{answer}\n",
                log.display()
            ),
        );
    }
    let out = host.up(&["https://github.com/me/missing.git", "--identity", "me"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("wd: error: cannot reach the control"),
        "{}",
        stderr(&out)
    );
    let mut calls: Vec<String> = fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    calls.sort();
    assert_eq!(calls, ["devcontainer /", "docker /", "loginctl /"]);
}

#[test]
fn the_prechecks_do_not_run_a_tool_from_a_relative_path_entry() {
    let host = Host::new("tools_relative_path");
    let planted = host.dir.join("planted");
    fs::create_dir_all(&planted).unwrap();
    let marker = host.dir.join("planted-ran");
    for tool in ["docker", "devcontainer", "loginctl"] {
        let file = planted.join(tool);
        fs::write(
            &file,
            format!("#!/bin/sh\necho {tool} >>{}\nexit 1\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    // The first entry names the directory from the working directory of wd, the second from `/`.
    let from_root = planted.strip_prefix("/").unwrap();
    let path = std::env::join_paths([
        PathBuf::new(),
        PathBuf::from("planted"),
        from_root.to_path_buf(),
        PathBuf::from("."),
        host.fakebin(),
    ])
    .unwrap();
    let out = host
        .command(&["https://github.com/me/missing.git", "--identity", "me"])
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("wd: error: cannot reach the control"),
        "{}",
        stderr(&out)
    );
    assert!(!marker.exists());
}

#[test]
fn every_missing_precheck_is_reported_in_order_before_creating_the_copy() {
    let host = Host::new("prechecks");
    for tool in ["devcontainer", "docker"] {
        fs::remove_file(host.fakebin().join(tool)).unwrap();
    }
    host.linger("no");
    let out = host.up(&["https://github.com/me/control.git", "--identity", "other"]);
    assert_fails(
        &out,
        &format!(
            "wd: error: cannot run devcontainer: No such file or directory (os error 2); install the devcontainer CLI
wd: error: cannot run docker: No such file or directory (os error 2); install docker
wd: error: {}: line 2, column 3: the identity \"other\" is not in the ledger; the keys present are \"me\", \"bot\"; pick one of them with --identity, or add an entry with that key under `identities`
wd: error: Linger is not enabled for user {}; run loginctl enable-linger
",
            host.ledger().display(),
            uid()
        ),
    );
    assert!(host.requests().is_empty());
    assert_no_copy(&host);
}

#[test]
fn a_failing_tool_or_loginctl_is_named_with_its_status() {
    let host = Host::new("tools_fail");
    host.install("docker", "#!/bin/sh\necho 'docker: broken' >&2\nexit 4\n");
    host.install(
        "loginctl",
        "#!/bin/sh\necho 'Failed to get user: not logged in or lingering' >&2\nexit 1\n",
    );
    host.answer("err issuer down\n");
    let socket = host.runtime_dir().join("wd/token.sock");
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: cannot run docker: docker --version failed with exit status: 4: docker: broken; check the installation of docker
wd: error: the token socket \"{}\" did not issue a token for \"me\" and the repo \"control\": the issuer answered: issuer down; check that service/install was run and the issuer is running, the permissions of the PEM file and the host clock
wd: error: cannot check Linger for user {}: loginctl show-user failed with exit status: 1: Failed to get user: not logged in or lingering; run loginctl enable-linger
",
            socket.display(),
            uid()
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn without_loginctl_up_says_to_install_it() {
    let host = Host::new("no_loginctl");
    fs::remove_file(host.fakebin().join("loginctl")).unwrap();
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        "wd: error: cannot check Linger: cannot run loginctl: No such file or directory (os error 2); install systemd's loginctl, then run loginctl enable-linger\n",
    );
    assert_no_copy(&host);
}

#[test]
fn without_linger_alone_up_stops_before_creating_the_copy() {
    let host = Host::new("linger");
    host.linger("no");
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: Linger is not enabled for user {}; run loginctl enable-linger\n",
            uid()
        ),
    );
    assert_eq!(host.requests(), ["token me control\n"]);
    assert_no_copy(&host);
}

#[test]
fn up_follows_the_default_branch_of_origin_after_it_is_renamed() {
    let host = Host::new("renamed");
    let origin = host.control();
    let url = "https://github.com/me/control.git";
    assert_passes(&host.up(&[url, "--identity", "me"]));

    host.push(
        &origin,
        "main",
        &host.work(&[("workspace.yaml", WORKSPACE_YAML)]),
    );
    host.push(
        &origin,
        "develop",
        &host.work(&[("workspace.yaml", "name: x\n")]),
    );
    host.setup_git(&origin, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    assert_passes(&host.up(&[url, "--identity", "me"]));
    let copy = host.copy("me", "control");
    assert_eq!(
        host.inspect(&copy, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/main"
    );

    host.setup_git(&origin, &["update-ref", "-d", "refs/heads/develop"]);
    assert_passes(&host.up(&[url, "--identity", "me"]));
    assert!(!copy.join("refs/remotes/origin/develop").exists());
}

#[test]
fn an_empty_origin_stops_up() {
    let host = Host::new("origin_empty");
    let origin = host.origins().join("me/control.git");
    fs::create_dir_all(&origin).unwrap();
    host.setup_git(&origin, &["init", "-q", "--bare"]);
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        "wd: error: origin of the control \"https://github.com/me/control.git\" has no branches; push workspace.yaml and .devcontainer/devcontainer.json to its default branch\n",
    );
}

#[test]
fn workspace_yaml_only_on_another_branch_asks_to_merge_it() {
    let host = Host::new("on_branch");
    let origin = host.origin("me/control.git", "develop", &[("README", "")]);
    let url = "https://github.com/me/control.git";
    let missing = "wd: error: workspace.yaml is not at origin/HEAD of the control \"https://github.com/me/control.git\"";
    assert_fails(
        &host.up(&[url, "--identity", "me"]),
        &format!("{missing}, and no branch has it; add it to the default branch\n"),
    );
    host.push(
        &origin,
        "add-workspace",
        &host.work(&[("workspace.yaml", WORKSPACE_YAML)]),
    );
    assert_fails(
        &host.up(&[url, "--identity", "me"]),
        &format!(
            "{missing}, but the branches \"add-workspace\" have it; merge the pull request that brings it to the default branch\n"
        ),
    );
}

#[test]
fn a_workspace_yaml_that_is_not_a_regular_file_shows_its_mode() {
    let host = Host::new("mode");
    let origin = host.origins().join("me/control.git");
    fs::create_dir_all(&origin).unwrap();
    host.setup_git(&origin, &["init", "-q", "--bare", "-b", "develop"]);
    let work = host.work(&[("workspace.yaml", WORKSPACE_YAML)]);
    host.setup_git(&work, &["update-index", "--chmod=+x", "workspace.yaml"]);
    host.push(&origin, "develop", &work);
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        "wd: error: workspace.yaml at origin/HEAD of the control \"https://github.com/me/control.git\" does not pass validate, since it is not a regular file but has the mode 100755; make it a regular file that is not executable\n",
    );
}

#[test]
fn an_invalid_workspace_yaml_shows_the_problems_that_validate_shows() {
    let host = Host::new("invalid");
    let text = WORKSPACE_YAML
        .replace("name: demo", "name: Demo")
        .replace("agent: claude\n", "");
    host.origin("me/control.git", "develop", &[("workspace.yaml", &text)]);
    let prefix = "wd: error: workspace.yaml at origin/HEAD of the control \"https://github.com/me/control.git\": ";
    let fix = "wd: error: fix workspace.yaml in the control\n";
    let out = host.up(&["https://github.com/me/control.git", "--identity", "me"]);
    fs::write(host.dir.join("workspace.yaml"), &text).unwrap();
    let validate = Command::new(env!("CARGO_BIN_EXE_wd"))
        .args([
            "validate",
            host.dir.join("workspace.yaml").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let problems: String = stderr(&validate)
        .lines()
        .map(|line| {
            let (_, problem) = line.split_once(".yaml: ").unwrap();
            format!("{prefix}{problem}\n")
        })
        .collect();
    assert_eq!(problems.lines().count(), 2, "{problems}");
    assert_fails(&out, &format!("{problems}{fix}"));

    host.push(
        &host.origins().join("me/control.git"),
        "develop",
        &host.work(&[("workspace.yaml", "name: [\n")]),
    );
    let out = host.up(&["https://github.com/me/control.git", "--identity", "me"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with(&format!("{prefix}line ")),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).ends_with(fix), "{}", stderr(&out));
}

#[test]
fn a_workspace_yaml_over_the_size_limit_is_not_read() {
    let host = Host::new("too_large");
    let text = format!("{WORKSPACE_YAML}#{}\n", "x".repeat(1 << 20));
    host.origin("me/control.git", "develop", &[("workspace.yaml", &text)]);
    assert_fails(
        &host.up(&["https://github.com/me/control.git", "--identity", "me"]),
        &format!(
            "wd: error: workspace.yaml at origin/HEAD of the control \"https://github.com/me/control.git\": the file is {} bytes, over the limit of 1048576 bytes (1 MiB)\nwd: error: fix workspace.yaml in the control\n",
            text.len()
        ),
    );
}

#[test]
fn a_control_that_names_another_repo_shows_both_identifiers() {
    let host = Host::new("mismatch");
    host.origin(
        "me/other.git",
        "develop",
        &[("workspace.yaml", WORKSPACE_YAML)],
    );
    assert_fails(
        &host.up(&["https://github.com/me/other.git", "--identity", "me"]),
        "wd: error: `control` of workspace.yaml at origin/HEAD of \"https://github.com/me/other.git\" names \"control\", whose url \"https://github.com/me/control.git\" gives the identifier \"github.com/me/control\", but the URL given to wd up gives \"github.com/me/other\"; fix `control` or that url in workspace.yaml, or give wd up the URL of the control\n",
    );
}

#[test]
fn without_home_the_ledger_is_one_of_the_missing_prechecks() {
    let host = Host::new("no_home");
    for tool in ["devcontainer", "docker"] {
        fs::remove_file(host.fakebin().join(tool)).unwrap();
    }
    host.linger("no");
    let out = host
        .command(&["https://github.com/me/control.git", "--identity", "me"])
        .env_remove("HOME")
        .output()
        .unwrap();
    let lines: Vec<String> = stderr(&out).lines().map(str::to_owned).collect();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(
        lines[2],
        "wd: error: HOME is not set to an absolute path, so wd cannot find ~/.config/wd; set HOME"
    );
    assert!(
        lines[3].starts_with("wd: error: Linger is not enabled"),
        "{lines:?}"
    );
    assert!(host.requests().is_empty());
}

const URL: &str = "https://github.com/me/control.git";

fn tree_error(rest: &str) -> String {
    format!("wd: error: {rest}\n")
}

#[test]
fn a_control_without_devcontainer_json_stops_up_with_the_next_step() {
    for files in [
        vec![("workspace.yaml", WORKSPACE_YAML), NO_DEVCONTAINER],
        vec![
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/Dockerfile", "FROM scratch\n"),
        ],
        vec![
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer-lock.json", "{}\n"),
        ],
    ] {
        let host = Host::new("no_json");
        host.origin("me/control.git", "develop", &files);
        assert_fails(
            &host.up(&[URL, "--identity", "me"]),
            &tree_error(&format!(
                ".devcontainer/devcontainer.json is not at origin/HEAD of the control \"{URL}\"; add it to the default branch of the control with a pull request"
            )),
        );
        assert!(!host.root().join("workspaces/demo").exists());
    }
}

#[test]
fn a_devcontainer_that_is_a_file_shows_its_mode() {
    let host = Host::new("file");
    host.origin(
        "me/control.git",
        "develop",
        &[("workspace.yaml", WORKSPACE_YAML), (".devcontainer", "x")],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            ".devcontainer at origin/HEAD of the control \"{URL}\" is not a directory but has the mode 100644; replace it with a directory that holds devcontainer.json, with a pull request to the default branch of the control"
        )),
    );
}

#[test]
fn entries_that_are_not_regular_files_stop_up_with_path_and_mode() {
    let host = Host::new("symlink");
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", DEVCONTAINER_JSON),
            (".devcontainer/link#l", "devcontainer.json"),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            "\".devcontainer/link\" at origin/HEAD of the control \"{URL}\" has the mode 120000, but wd copies only regular files; make it a regular file or remove it"
        )),
    );
}

#[test]
fn a_bad_path_name_and_a_compose_yaml_stop_up() {
    let host = Host::new("path");
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", DEVCONTAINER_JSON),
            (".devcontainer/sub/a\tb", ""),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            "the path \".devcontainer/sub/a\\tb\" at origin/HEAD of the control \"{URL}\" cannot be copied, since it has a control character; rename it"
        )),
    );
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", DEVCONTAINER_JSON),
            (".devcontainer/compose.yaml", ""),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            "\".devcontainer/compose.yaml\" at origin/HEAD of the control \"{URL}\" overlaps with .devcontainer/compose.yaml, the file that wd writes; remove it or rename it"
        )),
    );
}

#[test]
fn a_directory_named_compose_yaml_stops_up_before_anything_is_written() {
    let host = Host::new("compose_dir");
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", DEVCONTAINER_JSON),
            (".devcontainer/compose.yaml/x", ""),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            "\".devcontainer/compose.yaml/x\" at origin/HEAD of the control \"{URL}\" overlaps with .devcontainer/compose.yaml, the file that wd writes; remove it or rename it"
        )),
    );
    assert!(!host.root().join("workspaces/demo").exists());
}

#[test]
fn something_under_a_directory_named_like_the_lock_stops_up_before_anything_is_written() {
    let host = Host::new("lock_dir");
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", DEVCONTAINER_JSON),
            (".devcontainer/devcontainer-lock.json/x", ""),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            "\".devcontainer/devcontainer-lock.json/x\" at origin/HEAD of the control \"{URL}\" is under a directory named devcontainer-lock.json, but that name is for the lock file, which wd and the devcontainer CLI write; remove the directory or rename it"
        )),
    );
    assert!(!host.root().join("workspaces/demo").exists());
}

#[test]
fn a_symlink_as_the_lock_of_the_control_stops_up_with_path_and_mode() {
    let host = Host::new("lock_symlink");
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", DEVCONTAINER_JSON),
            (
                ".devcontainer/devcontainer-lock.json#l",
                "devcontainer.json",
            ),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            "\".devcontainer/devcontainer-lock.json\" at origin/HEAD of the control \"{URL}\" has the mode 120000, but wd copies only regular files; make it a regular file or remove it"
        )),
    );
    assert!(!host.root().join("workspaces/demo").exists());
}

#[test]
fn a_devcontainer_json_over_1_mib_stops_up_with_its_size() {
    let host = Host::new("big_json");
    let big = format!("{{\"image\": \"{}\"}}", "a".repeat(1 << 20));
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", &big),
        ],
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &tree_error(&format!(
            ".devcontainer/devcontainer.json at origin/HEAD of the control \"{URL}\" is {} bytes, over the limit of 1048576 bytes (1 MiB); reduce it",
            big.len()
        )),
    );
}

fn control_with_devcontainer_json(host: &Host, json: &str) {
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", json),
        ],
    );
}

#[test]
fn a_rejected_key_in_devcontainer_json_stops_up_with_line_and_column() {
    let host = Host::new("rejected_key");
    control_with_devcontainer_json(
        &host,
        "{\n  // wd decides this\n  \"image\": \"ubuntu:24.04\",\n  \"workspaceFolder\": \"/x\",\n}\n",
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "wd: error: .devcontainer/devcontainer.json at origin/HEAD of the control \"{URL}\": line 4, column 3: `workspaceFolder` is decided by wd; remove it\nwd: error: fix .devcontainer/devcontainer.json in the default branch of the control, with a pull request\n"
        ),
    );
    assert!(!host.root().join("workspaces/demo").exists());
}

#[test]
fn a_missing_key_is_placed_at_the_top_level_object_and_json_errors_have_a_place() {
    let host = Host::new("json_errors");
    control_with_devcontainer_json(&host, "\n\n  {\"name\": \"x\"}\n");
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "wd: error: .devcontainer/devcontainer.json at origin/HEAD of the control \"{URL}\": line 3, column 3: neither `image` nor `build` is given; one of them is required\nwd: error: fix .devcontainer/devcontainer.json in the default branch of the control, with a pull request\n"
        ),
    );
    control_with_devcontainer_json(&host, "{\"image\": \"a\",\n \"image\": \"b\"}");
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "wd: error: .devcontainer/devcontainer.json at origin/HEAD of the control \"{URL}\": line 2, column 2: the key \"image\" is repeated; its first place is line 1, column 2\nwd: error: fix .devcontainer/devcontainer.json in the default branch of the control, with a pull request\n"
        ),
    );
}

#[test]
fn devcontainer_json_is_checked_after_workspace_yaml_validates() {
    let host = Host::new("order");
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", "name: demo\n"),
            (".devcontainer/devcontainer.json", "[]"),
        ],
    );
    let out = host.up(&[URL, "--identity", "me"]);
    assert!(
        stderr(&out).contains("workspace.yaml at origin/HEAD"),
        "{}",
        stderr(&out)
    );
    assert!(
        !stderr(&out).contains("devcontainer.json at"),
        "{}",
        stderr(&out)
    );
}

const BUILD_JSON: &str = "{
  // wd adds its own keys
  \"build\": {\"dockerfile\": \"Dockerfile\", \"args\": {\"BASE\": \"24.04\"}},
  \"remoteUser\": \"dev\",
  \"features\": {},
}
";

fn control_with_build(host: &Host, dockerfile: &str) {
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", BUILD_JSON),
            (".devcontainer/Dockerfile", dockerfile),
            (".devcontainer/bin/run.sh#x", "#!/bin/sh\n"),
            (".devcontainer/bin/same.sh#x", "#!/bin/sh\n"),
        ],
    );
}

fn generated(host: &Host, relative: &str) -> PathBuf {
    host.root()
        .join("workspaces/demo/.devcontainer")
        .join(relative)
}

/// An origin of the control whose `.devcontainer/` installs Claude Code itself and whose workspace.yaml names `agent`.
fn control_with_own_claude(host: &Host, agent: &str, variables: &str) {
    host.origin(
        "me/control.git",
        "develop",
        &[
            (
                "workspace.yaml",
                &WORKSPACE_YAML.replace("agent: claude", &format!("agent: {agent}")),
            ),
            (
                ".devcontainer/devcontainer.json",
                &format!("{{\"image\": \"ubuntu\", \"{variables}\": {{\"CLAUDE_CONFIG_DIR\": \"/workspaces/demo/.wd/auth/claude\"}}, \"features\": {{\"ghcr.io/shokkunrf/devcontainer-features/claude-code:1\": {{}}}}}}"),
            ),
        ],
    );
}

#[test]
fn without_an_agent_the_control_installs_its_own_and_up_goes_on_from_its_record() {
    for variables in ["containerEnv", "remoteEnv"] {
        let host = Host::new(&format!("agent_none_{variables}"));
        control_with_own_claude(&host, "none", variables);
        assert_passes(&host.up(&[URL, "--identity", "me"]));
        let compose = fs::read_to_string(generated(&host, "compose.yaml")).unwrap();
        assert_eq!(compose_label(&compose, "wd.agent"), "none");
        assert!(compose.contains("      WD_AGENT: \"none\"\n"), "{compose}");
        assert!(!compose.contains("CLAUDE_CONFIG_DIR"), "{compose}");
        let json = fs::read_to_string(generated(&host, "devcontainer.json")).unwrap();
        assert!(json.contains("/workspaces/demo/.wd/auth/claude"), "{json}");
        assert_eq!(json.matches("claude-code").count(), 1, "{json}");
        assert_passes(&host.up(&["demo"]));
    }
}

#[test]
fn a_workspace_can_go_to_no_agent_and_back_and_keeps_the_directory_of_claude() {
    let host = Host::new("agent_switch");
    let control = |agent: &str| {
        host.origin(
            "me/control.git",
            "develop",
            &[
                (
                    "workspace.yaml",
                    &WORKSPACE_YAML.replace("agent: claude", &format!("agent: {agent}")),
                ),
                (".devcontainer/devcontainer.json", "{\"image\": \"ubuntu\"}"),
            ],
        );
    };
    let read = || {
        ["compose.yaml", "devcontainer.json"]
            .map(|name| fs::read_to_string(generated(&host, name)).unwrap())
    };
    control("claude");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let first = read();
    let kept = PathBuf::from(workdir_of(&host, "demo")).with_file_name(".wd/claude/kept");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::write(&kept, "kept").unwrap();
    control("none");
    assert_passes(&host.up(&["demo"]));
    assert_ne!(read(), first);
    assert!(kept.is_file());
    control("claude");
    assert_passes(&host.up(&["demo"]));
    assert_eq!(read(), first);
    assert!(kept.is_file());
}

#[test]
fn with_claude_the_control_can_neither_install_it_nor_point_its_configuration() {
    let host = Host::new("agent_claude");
    control_with_own_claude(&host, "claude", "containerEnv");
    let out = host.up(&[URL, "--identity", "me"]);
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(&out);
    assert!(
        text.contains("which wd adds itself in any version"),
        "{text}"
    );
    assert!(
        text.contains("\"CLAUDE_CONFIG_DIR\", but wd sets it"),
        "{text}"
    );
}

#[allow(clippy::unwrap_used)]
fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

#[allow(clippy::unwrap_used)]
fn label(host: &Host, name: &str) -> String {
    let compose = fs::read_to_string(generated(host, "compose.yaml")).unwrap();
    compose_label(&compose, name)
}

#[allow(clippy::unwrap_used)]
fn compose_label(compose: &str, name: &str) -> String {
    let prefix = format!("      {name}: \"");
    compose
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap()
        .trim_end_matches('"')
        .to_owned()
}

#[test]
fn up_writes_the_generated_files_with_their_modes() {
    let host = Host::new("generate");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    for (path, mode) in [
        ("compose.yaml", 0o644),
        ("devcontainer.json", 0o644),
        ("Dockerfile", 0o644),
        ("bin/run.sh", 0o755),
        ("bin/same.sh", 0o755),
    ] {
        assert_eq!(mode_of(&generated(&host, path)), mode, "{path}");
    }
    for path in ["bin/run.sh", "bin/same.sh"] {
        assert_eq!(
            fs::read_to_string(generated(&host, path)).unwrap(),
            "#!/bin/sh\n",
            "{path}"
        );
    }
    assert_eq!(
        fs::read_to_string(generated(&host, "Dockerfile")).unwrap(),
        "FROM ubuntu\n"
    );
    let compose = fs::read_to_string(generated(&host, "compose.yaml")).unwrap();
    assert!(compose.starts_with(
        "name: \"wd-demo\"\nservices:\n  dev:\n    build:\n      context: \".\"\n      dockerfile: \"Dockerfile\"\n      args:\n        \"BASE\": \"24.04\"\n    init: true\n"
    ));
    assert!(compose.contains(&format!(
        "      - \"{}:/wd/token.sock\"\n",
        host.runtime_dir().join("wd/token.sock").display()
    )));
    assert!(
        compose.contains(
            "      GIT_AUTHOR_NAME: \"me\"\n      GIT_AUTHOR_EMAIL: \"me@example.com\"\n"
        )
    );
    assert!(compose.contains("      WD_TOKEN_REPOS: \"control\"\n"));
    assert_eq!(label(&host, "wd.control"), "github.com/me/control");
    assert_eq!(label(&host, "wd.name"), "demo");
    assert_eq!(label(&host, "wd.identity"), "me");
    assert_eq!(label(&host, "wd.repos"), "control");
    assert_eq!(label(&host, "wd.hash").len(), 64);
    assert!(compose.contains(&format!(
        "      wd.workdir: \"{}\"\n",
        generated(&host, "").to_str().unwrap().trim_end_matches('/')
    )));
    let json = fs::read_to_string(generated(&host, "devcontainer.json")).unwrap();
    assert_eq!(
        json,
        format!(
            "{{\n  \"dockerComposeFile\": [\n    \"compose.yaml\"\n  ],\n  \"service\": \"dev\",\n  \"workspaceFolder\": \"/workspaces/demo\",\n  \"remoteUser\": \"dev\",\n  \"features\": {{\n    \"ghcr.io/shokkunrf/devcontainer-features/wd:2.0.0\": {{\n      \"version\": \"v{0}\"\n    }},\n    \"ghcr.io/shokkunrf/devcontainer-features/claude-code:1.1.3\": {{}}\n  }}\n}}\n",
            env!("CARGO_PKG_VERSION")
        )
    );
}

#[test]
fn the_workdir_label_is_clean_when_the_root_is_written_with_extra_slashes() {
    let host = Host::new("slashes");
    control_with_build(&host, "FROM ubuntu\n");
    let root = format!("{}//./root//", host.dir.display());
    let out = host
        .command(&[URL, "--identity", "me"])
        .env("WD_ROOT", root)
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(
        label(&host, "wd.workdir"),
        host.root()
            .join("workspaces/demo/.devcontainer")
            .to_str()
            .unwrap()
    );
}

#[test]
fn a_missing_workspaces_directory_is_created_like_controls() {
    let host = Host::new("no_workspaces");
    control_with_build(&host, "FROM ubuntu\n");
    fs::remove_dir(host.root().join("workspaces")).unwrap();
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert!(generated(&host, "compose.yaml").is_file());
}

#[allow(clippy::unwrap_used)]
fn stamp(path: &Path) -> (u64, i64, i64) {
    let meta = fs::symlink_metadata(path).unwrap();
    (meta.ino(), meta.mtime(), meta.mtime_nsec())
}

#[test]
fn a_second_up_writes_nothing_and_leaves_the_lock_alone_when_a_container_is_there() {
    let host = Host::new("second");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    host.containers(&[own(&host, "stop1", "exited", &hash)]);
    fs::write(generated(&host, "devcontainer-lock.json"), "{}\n").unwrap();
    fs::write(generated(&host, "stray"), "x").unwrap();
    fs::create_dir_all(generated(&host, "old/dir")).unwrap();
    let names = [
        "compose.yaml",
        "devcontainer.json",
        "Dockerfile",
        "bin/run.sh",
    ];
    let before: Vec<_> = names.iter().map(|n| stamp(&generated(&host, n))).collect();
    let lock = stamp(&generated(&host, "devcontainer-lock.json"));
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let after: Vec<_> = names.iter().map(|n| stamp(&generated(&host, n))).collect();
    assert_eq!(before, after);
    assert_eq!(lock, stamp(&generated(&host, "devcontainer-lock.json")));
    assert!(!generated(&host, "stray").exists());
    assert!(!generated(&host, "old").exists());
}

fn control_with_lock(host: &Host, dockerfile: &str, lock: Option<(&str, &str)>) {
    let mut files = vec![
        ("workspace.yaml", WORKSPACE_YAML),
        (".devcontainer/devcontainer.json", BUILD_JSON),
        (".devcontainer/Dockerfile", dockerfile),
    ];
    if let Some(lock) = lock {
        files.push(lock);
    }
    host.origin("me/control.git", "develop", &files);
}

const LOCK: &str = ".devcontainer/devcontainer-lock.json";

fn lock_of(host: &Host) -> Option<String> {
    fs::read_to_string(generated(host, "devcontainer-lock.json")).ok()
}

#[test]
fn the_lock_of_the_control_is_copied_with_mode_0644_on_the_first_up() {
    let host = Host::new("lock_first");
    control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "{\"features\":{}}\n")));
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_eq!(lock_of(&host).as_deref(), Some("{\"features\":{}}\n"));
    assert_eq!(mode_of(&generated(&host, "devcontainer-lock.json")), 0o644);
}

#[test]
fn an_executable_lock_of_the_control_is_written_with_mode_0755() {
    let host = Host::new("lock_exec");
    control_with_lock(
        &host,
        "FROM ubuntu\n",
        Some((".devcontainer/devcontainer-lock.json#x", "{}\n")),
    );
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_eq!(lock_of(&host).as_deref(), Some("{}\n"));
    assert_eq!(mode_of(&generated(&host, "devcontainer-lock.json")), 0o755);
}

#[test]
fn the_hash_changes_with_the_lock_of_the_control_its_mode_and_its_absence() {
    let host = Host::new("lock_hash");
    control_with_lock(&host, "FROM ubuntu\n", None);
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let mut seen = vec![label(&host, "wd.hash")];
    for lock in [
        Some((LOCK, "a\n")),
        Some((LOCK, "b\n")),
        Some((".devcontainer/devcontainer-lock.json#x", "b\n")),
    ] {
        control_with_lock(&host, "FROM ubuntu\n", lock);
        assert_passes(&host.up(&["demo"]));
        let hash = label(&host, "wd.hash");
        assert!(!seen.contains(&hash), "{lock:?}");
        seen.push(hash);
    }
    control_with_lock(&host, "FROM ubuntu\n", None);
    assert_passes(&host.up(&["demo"]));
    assert_eq!(label(&host, "wd.hash"), seen[0]);
}

#[test]
fn the_hash_ignores_the_lock_of_the_generated_directory_even_when_the_container_is_there() {
    let host = Host::new("lock_ignored");
    control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "seed\n")));
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    host.containers(&[own(&host, "run1", "running", &hash)]);
    fs::write(
        generated(&host, "devcontainer-lock.json"),
        "written by cli\n",
    )
    .unwrap();
    assert_passes(&host.up(&["demo"]));
    assert_eq!(label(&host, "wd.hash"), hash);
    assert_eq!(lock_of(&host).as_deref(), Some("written by cli\n"));
}

#[test]
fn without_a_container_the_lock_is_made_the_same_as_the_control_s_again() {
    let host = Host::new("lock_reset");
    control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "seed\n")));
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    fs::write(
        generated(&host, "devcontainer-lock.json"),
        "written by cli\n",
    )
    .unwrap();
    fs::set_permissions(
        generated(&host, "devcontainer-lock.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_passes(&host.up(&["demo"]));
    assert_eq!(label(&host, "wd.hash"), hash);
    assert_eq!(lock_of(&host).as_deref(), Some("seed\n"));
    assert_eq!(mode_of(&generated(&host, "devcontainer-lock.json")), 0o644);
}

#[test]
fn without_a_container_and_without_a_lock_in_the_control_the_lock_is_removed() {
    let host = Host::new("lock_removed");
    control_with_lock(&host, "FROM ubuntu\n", None);
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_eq!(lock_of(&host), None);
    fs::write(
        generated(&host, "devcontainer-lock.json"),
        "written by cli\n",
    )
    .unwrap();
    assert_passes(&host.up(&["demo"]));
    assert!(!generated(&host, "devcontainer-lock.json").exists());
    control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "seed\n")));
    assert_passes(&host.up(&["demo"]));
    assert_eq!(lock_of(&host).as_deref(), Some("seed\n"));
    control_with_lock(&host, "FROM ubuntu\n", None);
    assert_passes(&host.up(&["demo"]));
    assert!(!generated(&host, "devcontainer-lock.json").exists());
}

#[test]
fn with_a_container_the_lock_is_left_even_when_the_control_s_differs_and_up_stops_on_the_hash() {
    for state in ["running", "exited"] {
        let host = Host::new(&format!("lock_container_{state}"));
        control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "seed\n")));
        assert_passes(&host.up(&[URL, "--identity", "me"]));
        let old = label(&host, "wd.hash");
        host.containers(&[own(&host, "c1", state, &old)]);
        fs::write(
            generated(&host, "devcontainer-lock.json"),
            "written by cli\n",
        )
        .unwrap();
        let before = stamp(&generated(&host, "devcontainer-lock.json"));
        let calls = host.devcontainer_calls();
        control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "changed\n")));
        let out = host.up(&["demo"]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("differs from the generated files, so it must be recreated"),
            "{}",
            stderr(&out)
        );
        assert_ne!(label(&host, "wd.hash"), old);
        assert_eq!(lock_of(&host).as_deref(), Some("written by cli\n"));
        assert_eq!(before, stamp(&generated(&host, "devcontainer-lock.json")));
        assert_eq!(host.devcontainer_calls(), calls);
    }
}

#[test]
fn with_a_container_a_lock_without_one_in_the_control_is_not_removed() {
    let host = Host::new("lock_container_absent");
    control_with_lock(&host, "FROM ubuntu\n", None);
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let old = label(&host, "wd.hash");
    host.containers(&[own(&host, "c1", "running", &old)]);
    fs::write(
        generated(&host, "devcontainer-lock.json"),
        "written by cli\n",
    )
    .unwrap();
    assert_passes(&host.up(&["demo"]));
    assert_eq!(lock_of(&host).as_deref(), Some("written by cli\n"));
}

#[test]
fn with_a_container_a_lock_that_the_control_dropped_is_not_removed_and_up_stops_on_the_hash() {
    let host = Host::new("lock_container_dropped");
    control_with_lock(&host, "FROM ubuntu\n", Some((LOCK, "seed\n")));
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let old = label(&host, "wd.hash");
    host.containers(&[own(&host, "c1", "running", &old)]);
    fs::write(
        generated(&host, "devcontainer-lock.json"),
        "written by cli\n",
    )
    .unwrap();
    let before = stamp(&generated(&host, "devcontainer-lock.json"));
    let calls = host.devcontainer_calls();
    control_with_lock(&host, "FROM ubuntu\n", None);
    let out = host.up(&["demo"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("differs from the generated files, so it must be recreated"),
        "{}",
        stderr(&out)
    );
    assert_ne!(label(&host, "wd.hash"), old);
    assert_eq!(lock_of(&host).as_deref(), Some("written by cli\n"));
    assert_eq!(before, stamp(&generated(&host, "devcontainer-lock.json")));
    assert_eq!(host.devcontainer_calls(), calls);
}

#[test]
fn a_changed_dockerfile_changes_the_hash_and_only_that_file_is_written() {
    let host = Host::new("hash");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    let compose = stamp(&generated(&host, "devcontainer.json"));
    control_with_build(&host, "FROM debian\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_ne!(label(&host, "wd.hash"), hash);
    assert_eq!(
        fs::read_to_string(generated(&host, "Dockerfile")).unwrap(),
        "FROM debian\n"
    );
    assert_eq!(compose, stamp(&generated(&host, "devcontainer.json")));
}

#[test]
fn a_changed_mode_in_the_control_is_written_to_the_existing_file() {
    let host = Host::new("mode");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    fs::set_permissions(
        generated(&host, "bin/run.sh"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_eq!(mode_of(&generated(&host, "bin/run.sh")), 0o755);
}

#[test]
fn unexpected_entries_of_the_workspace_directory_are_named_and_left() {
    let host = Host::new("unexpected");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let dir = host.root().join("workspaces/demo");
    fs::create_dir_all(dir.join("repos")).unwrap();
    fs::write(dir.join(".devcontainer.json"), "{}").unwrap();
    fs::write(dir.join("notes\u{1b}x"), "").unwrap();
    let out = host.up(&[URL, "--identity", "me"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    assert_eq!(
        stderr(&out),
        format!(
            "wd: the workspace directory \"{}\" has entries that wd does not manage and leaves as they are:\nwd: > .devcontainer.json\nwd: > notesx\n{START_LINE}{APPLY_LINE}",
            dir.display()
        )
    );
    assert!(dir.join(".devcontainer.json").exists());
}

#[test]
fn a_devcontainer_that_became_a_symlink_or_holds_one_leaves_no_usable_record() {
    let host = Host::new("swapped");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let elsewhere = host.dir.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let dir = host.root().join("workspaces/demo/.devcontainer");
    fs::remove_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    let scan_error = |reason: &str| scan_failure("demo", reason);
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &scan_error(".devcontainer is a symlink"),
    );
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    fs::remove_file(&dir).unwrap();
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", dir.join("inner")).unwrap();
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &scan_error("\"inner\" under .devcontainer is a symlink"),
    );
    assert!(!dir.join("compose.yaml").exists());
}

fn scan_line(name: &str, reason: &str) -> String {
    format!(
        "wd: error: the workspace directory \"{name}\" has no usable record: {reason}; run wd down {name}, remove the directory by hand, and run wd up <URL> --identity <key> again\n"
    )
}

const SCAN_END: &str = "wd: error: wd up with a URL stops until these are fixed\n";

fn scan_failure(name: &str, reason: &str) -> String {
    format!("{}{SCAN_END}", scan_line(name, reason))
}

#[test]
fn a_directory_without_a_record_and_a_name_that_is_no_workspace_stop_up_with_their_names() {
    let host = Host::new("scan");
    control_with_build(&host, "FROM ubuntu\n");
    fs::create_dir_all(host.root().join("workspaces/empty")).unwrap();
    fs::create_dir_all(host.root().join("workspaces/Not_A_Name")).unwrap();
    fs::write(host.root().join("workspaces/afile"), "").unwrap();
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "{}{}wd: error: \"Not_A_Name\" in workspaces/ is not named as a workspace; remove it by hand\n{SCAN_END}",
            scan_line("afile", "it is not a directory"),
            scan_line("empty", ".devcontainer is missing")
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn a_symlink_and_a_devcontainer_without_compose_yaml_stop_up_with_their_names() {
    let host = Host::new("scan_more");
    control_with_build(&host, "FROM ubuntu\n");
    let workspaces = host.root().join("workspaces");
    std::os::unix::fs::symlink(&host.dir, workspaces.join("linked")).unwrap();
    fs::create_dir_all(workspaces.join("bare/.devcontainer")).unwrap();
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "{}{}{SCAN_END}",
            scan_line("bare", "compose.yaml is missing"),
            scan_line("linked", "it is a symlink")
        ),
    );
    assert_no_copy(&host);
}

#[test]
fn a_devcontainer_that_cannot_be_listed_stops_up_with_the_reason() {
    if uid() == 0 {
        // root reads any directory.
        return;
    }
    let host = Host::new("scan_locked");
    control_with_build(&host, "FROM ubuntu\n");
    let locked = host.root().join("workspaces/locked/.devcontainer");
    fs::create_dir_all(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let out = host.up(&[URL, "--identity", "me"]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains(
            "the workspace directory \"locked\" has no usable record: cannot read .devcontainer: Permission denied"
        ),
        "{}",
        stderr(&out)
    );
    assert_no_copy(&host);
}

#[test]
fn name_replaces_the_default_call_name_and_only_that() {
    let host = Host::new("name");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me", "--name", "other"]));
    let dir = host.root().join("workspaces/other/.devcontainer");
    assert!(!host.root().join("workspaces/demo").exists());
    let compose = fs::read_to_string(dir.join("compose.yaml")).unwrap();
    assert!(compose.starts_with("name: \"wd-other\"\n"));
    assert!(compose.contains("      wd.name: \"demo\"\n"));
    assert!(compose.contains("      - \"..:/workspaces/demo\"\n"));
    assert!(compose.contains(&format!("      wd.workdir: \"{}\"\n", dir.display())));
}

#[test]
fn a_bad_or_repeated_name_stops_up_before_creating_the_copy() {
    let host = Host::new("bad_name");
    control_with_build(&host, "FROM ubuntu\n");
    let out = host.up(&[URL, "--identity", "me", "--name", "Bad"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("wd: error: --name is invalid: \"Bad\" is not a canonical name")
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me", "--name", "ab", "--name", "cd"]),
        "wd: error: --name is given more than once; give it once\n",
    );
    assert_no_copy(&host);
}

#[test]
fn a_name_used_by_another_control_stops_up_until_name_gives_another() {
    let host = Host::new("taken");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.origin(
        "me/other.git",
        "develop",
        &[(
            "workspace.yaml",
            &WORKSPACE_YAML
                .replace("control\n", "other\n")
                .replace("name: control", "name: other")
                .replace("control.git", "other.git"),
        )],
    );
    let other = "https://github.com/me/other.git";
    assert_fails(
        &host.up(&[other, "--identity", "me"]),
        "wd: error: the workspace name \"demo\" is used by the workspace of the control \"github.com/me/control\"; choose another name with --name <name>\n",
    );
    assert_passes(&host.up(&[other, "--identity", "me", "--name", "second"]));
    assert!(
        host.root()
            .join("workspaces/second/.devcontainer/compose.yaml")
            .exists()
    );
    assert!(
        host.root()
            .join("workspaces/demo/.devcontainer/compose.yaml")
            .exists()
    );
}

#[test]
fn a_brought_up_control_is_found_by_its_identifier_and_keeps_its_call_name() {
    let host = Host::new("existing");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me", "--name", "first"]));
    let compose = host
        .root()
        .join("workspaces/first/.devcontainer/compose.yaml");
    let before = stamp(&compose);
    for url in [URL, "https://github.com/me/control"] {
        assert_passes(&host.up(&[url]));
        assert_passes(&host.up(&[url, "--name", "first"]));
    }
    assert_eq!(before, stamp(&compose));
    assert_fails(
        &host.up(&[URL, "--name", "second"]),
        "wd: error: the control is already brought up as \"first\"; run wd up without --name, or with --name first\n",
    );
    assert!(!host.root().join("workspaces/second").exists());
}

#[test]
fn another_identity_rewrites_the_record_of_a_brought_up_workspace() {
    let host = Host::new("identity");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    host.log_git();
    assert_passes(&host.up(&[URL, "--identity", "bot"]));
    assert_eq!(label(&host, "wd.identity"), "bot");
    assert_ne!(label(&host, "wd.hash"), hash);
    assert_eq!(
        host.requests(),
        ["token me control\n", "token bot control\n"]
    );
}

#[test]
fn a_renamed_workspace_stops_up_with_both_names() {
    let host = Host::new("renamed_name");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me", "--name", "first"]));
    host.origin(
        "me/control.git",
        "develop",
        &[
            (
                "workspace.yaml",
                &WORKSPACE_YAML.replace("name: demo", "name: renamed"),
            ),
            (".devcontainer/devcontainer.json", BUILD_JSON),
            (".devcontainer/Dockerfile", "FROM ubuntu\n"),
        ],
    );
    assert_fails(
        &host.up(&[URL]),
        "wd: error: `name` of workspace.yaml is now \"renamed\" but the workspace \"first\" was brought up as \"demo\"; restore the name with a pull request to the control\n",
    );
}

#[test]
fn a_compose_yaml_written_from_the_largest_devcontainer_json_is_read_back() {
    let host = Host::new("compose_large");
    let json = format!(
        "{{\"build\": {{\"dockerfile\": \"Dockerfile\", \"args\": {{\"BIG\": \"{}\"}}}}}}\n",
        "$".repeat(1_000_000)
    );
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", &json),
            (".devcontainer/Dockerfile", "FROM ubuntu\n"),
        ],
    );
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let compose = generated(&host, "compose.yaml");
    assert!(fs::metadata(&compose).unwrap().len() > 2_000_000);
    assert_passes(&host.up(&[URL]));
}

#[test]
fn the_copy_of_a_brought_up_workspace_is_kept_and_a_missing_one_is_made_again() {
    let host = Host::new("copy_kept");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let copy = host.copy("me", "control");
    fs::write(copy.join("marker"), "").unwrap();
    assert_passes(&host.up(&[URL]));
    assert!(copy.join("marker").exists());
    fs::remove_dir_all(&copy).unwrap();
    assert_passes(&host.up(&[URL]));
    assert!(copy.join("HEAD").exists());
    assert!(!copy.join("marker").exists());
}

#[test]
fn a_copy_that_a_killed_run_left_half_made_is_made_again_for_a_brought_up_workspace() {
    let host = Host::new("copy_half");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let copy = host.copy("me", "control");
    for half in [Vec::new(), vec!["init", "-q", "--bare"]] {
        fs::remove_dir_all(&copy).unwrap();
        fs::create_dir(&copy).unwrap();
        if !half.is_empty() {
            host.setup_git(&copy, &half);
        }
        assert_passes(&host.up(&[URL]));
        let origin = host.setup_git(&copy, &["config", "remote.origin.url"]);
        assert_eq!(String::from_utf8_lossy(&origin.stdout).trim(), URL);
    }
}

#[test]
fn a_copy_that_became_a_symlink_stops_up_for_a_brought_up_workspace() {
    let host = Host::new("copy_symlink");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let copy = host.copy("me", "control");
    let elsewhere = host.dir.join("elsewhere");
    fs::rename(&copy, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &copy).unwrap();
    assert_fails(
        &host.up(&[URL]),
        &format!(
            "wd: error: \"{}\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
            copy.display()
        ),
    );
}

#[test]
fn a_brought_up_workspace_whose_control_lost_workspace_yaml_stops_up() {
    let host = Host::new("lost_yaml");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.origin("me/control.git", "develop", &[("other", "x")]);
    assert_fails(
        &host.up(&[URL]),
        &format!(
            "wd: error: workspace.yaml is not at origin/HEAD of the control \"{URL}\", and no branch has it; add it to the default branch\n"
        ),
    );
}

const NOT_BROUGHT_UP: &str = "wd: error: the workspace \"demo\" is not brought up on this host; run wd up <URL> --identity <key> first\n";

#[test]
fn a_name_without_a_workspace_directory_stops_up_with_the_way_to_bring_it_up() {
    let host = Host::new("name_none");
    assert_fails(&host.up(&["demo"]), NOT_BROUGHT_UP);
    fs::remove_dir_all(host.root().join("workspaces")).unwrap();
    assert_fails(&host.up(&["demo", "--identity", "me"]), NOT_BROUGHT_UP);
    assert_no_copy(&host);
    assert!(host.requests().is_empty());
}

#[test]
fn a_workspace_is_brought_up_again_by_its_name_with_the_identity_of_its_record() {
    let host = Host::new("name_again");
    control_with_build(&host, "FROM ubuntu\n");
    host.log_git();
    assert_passes(&host.up(&[URL, "--identity", "bot"]));
    let compose = generated(&host, "compose.yaml");
    let before = stamp(&compose);
    assert_passes(&host.up(&["demo"]));
    assert_eq!(before, stamp(&compose));
    assert_eq!(
        host.requests(),
        ["token bot control\n", "token bot control\n"]
    );
}

#[test]
fn a_name_with_another_identity_rewrites_the_record_and_fetches_with_it() {
    let host = Host::new("name_identity");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.log_git();
    assert_passes(&host.up(&["demo", "--identity", "bot"]));
    assert_eq!(label(&host, "wd.identity"), "bot");
    assert_eq!(
        host.requests(),
        ["token me control\n", "token bot control\n"]
    );
}

#[test]
fn a_name_with_an_identity_that_is_not_in_the_ledger_stops_up_before_fetching() {
    let host = Host::new("name_ledger");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.log_git();
    let out = host.up(&["demo", "--identity", "nobody"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("nobody"), "{}", stderr(&out));
    assert!(
        host.git_calls()
            .iter()
            .all(|call| call.starts_with("--git-dir=")
                && call.contains(" config --local --get remote.origin.url\n"))
    );
}

#[test]
fn a_name_does_not_take_name_and_creates_nothing() {
    let host = Host::new("name_name");
    assert_fails(
        &host.up(&["demo", "--name", "other", "--identity", "me"]),
        "wd: error: --name is only for wd up with a URL; remove --name\n",
    );
    assert_no_copy(&host);
    assert!(!host.root().join("workspaces/other").exists());
}

#[test]
fn a_name_whose_directory_has_no_usable_record_stops_up_with_the_way_to_make_it_again() {
    let host = Host::new("name_norecord");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let dir = host.root().join("workspaces/demo/.devcontainer");
    let compose = dir.join("compose.yaml");
    let good = fs::read_to_string(&compose).unwrap();
    let hash_line = format!("      wd.hash: \"{}\"\n", label(&host, "wd.hash"));
    fs::write(&compose, good.replace(&hash_line, "")).unwrap();
    assert_fails(
        &host.up(&["demo"]),
        &scan_line("demo", "the label wd.hash is missing"),
    );
    fs::remove_file(&compose).unwrap();
    assert_fails(
        &host.up(&["demo"]),
        &scan_line("demo", "compose.yaml is missing"),
    );
    fs::remove_dir_all(&dir).unwrap();
    assert_fails(
        &host.up(&["demo"]),
        &scan_line("demo", ".devcontainer is missing"),
    );
    let elsewhere = host.dir.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    assert_fails(
        &host.up(&["demo"]),
        &scan_line("demo", ".devcontainer is a symlink"),
    );
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    fs::remove_file(&dir).unwrap();
    let workspace = host.root().join("workspaces/demo");
    fs::remove_dir_all(&workspace).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &workspace).unwrap();
    assert_fails(&host.up(&["demo"]), &scan_line("demo", "it is a symlink"));
    fs::remove_file(&workspace).unwrap();
    fs::write(&workspace, "").unwrap();
    assert_fails(
        &host.up(&["demo"]),
        &scan_line("demo", "it is not a directory"),
    );
}

#[test]
fn a_name_whose_control_copy_is_missing_stops_up_asking_for_the_url() {
    let host = Host::new("name_nocopy");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    fs::remove_dir_all(host.copy("me", "control")).unwrap();
    assert_fails(
        &host.up(&["demo"]),
        "wd: error: the control copy of the workspace \"demo\" is missing, so wd up cannot fetch the control \"github.com/me/control\"; give the control's URL again: wd up <URL>\n",
    );
    assert!(!host.copy("me", "control").exists());
    assert_eq!(host.requests().len(), 1);
    assert_passes(&host.up(&[URL]));
    assert!(host.copy("me", "control").join("HEAD").exists());
    assert_passes(&host.up(&["demo"]));
}

#[test]
fn a_name_is_not_stopped_by_the_other_workspaces_being_broken() {
    let host = Host::new("name_others");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    fs::create_dir_all(host.root().join("workspaces/empty")).unwrap();
    fs::create_dir_all(host.root().join("workspaces/Not_A_Name")).unwrap();
    assert_passes(&host.up(&["demo"]));
    assert_eq!(
        host.up(&[URL]).status.code(),
        Some(1),
        "a URL reads every workspace"
    );
}

#[test]
fn a_name_that_the_control_renamed_stops_up_like_the_url_does() {
    let host = Host::new("name_renamed");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me", "--name", "first"]));
    host.origin(
        "me/control.git",
        "develop",
        &[
            (
                "workspace.yaml",
                &WORKSPACE_YAML.replace("name: demo", "name: renamed"),
            ),
            (".devcontainer/devcontainer.json", BUILD_JSON),
            (".devcontainer/Dockerfile", "FROM ubuntu\n"),
        ],
    );
    let out = host.up(&["first"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).starts_with("wd: error: `name` of workspace.yaml is now \"renamed\" but the workspace \"first\" was brought up as \"demo\";"),
        "{}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("restore the name with a pull request to the control"),
        "{}",
        stderr(&out)
    );
}

const WORKDIR_FORMAT: &str = "ps -a --no-trunc --filter label=com.docker.compose.project=wd-demo --format {{.ID}} {{.State}} {{urlquery (.Label \"com.docker.compose.project.working_dir\")}} {{urlquery (.Label \"wd.control\")}} {{urlquery (.Label \"wd.name\")}} {{urlquery (.Label \"wd.identity\")}} {{urlquery (.Label \"wd.repos\")}} {{urlquery (.Label \"wd.hash\")}} {{urlquery (.Label \"wd.agent\")}}";

fn workdir_of(host: &Host, name: &str) -> String {
    format!("{}/workspaces/{name}/.devcontainer", host.root().display())
}

fn other_place(host: &Host, containers: &str, advice: &str) -> String {
    format!(
        "wd: error: a workspace in another place exists with the same name: the compose project wd-demo has containers whose working directory is not \"{}\"; {containers}wd: error: {advice}\n",
        workdir_of(host, "demo")
    )
}

const NEW_ADVICE: &str = "choose another name for the new workspace with --name <name>";

fn named_advice(host: &Host) -> String {
    format!(
        "check inside those containers that the work is saved, and remove them by their IDs with docker rm -f -v; if the network wd-demo_default does not have the label wd.workdir \"{}\" either, remove it with docker network rm once no container is connected to it; then run wd up again",
        workdir_of(host, "demo")
    )
}

#[test]
fn up_lists_the_containers_of_the_project_with_stopped_ones_and_passes_with_none() {
    let host = Host::new("ps_none");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_eq!(host.docker_calls(), [WORKDIR_FORMAT]);
}

#[test]
fn a_container_of_another_place_stops_a_new_workspace_before_anything_is_written() {
    let host = Host::new("ps_other_new");
    control_with_build(&host, "FROM ubuntu\n");
    host.containers(&[ps_row(
        "abc123",
        "/other/root/workspaces/demo/.devcontainer",
    )]);
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &other_place(
            &host,
            "the containers and their working directories:\nwd: error: > abc123 /other/root/workspaces/demo/.devcontainer\n",
            NEW_ADVICE,
        ),
    );
    assert!(!host.root().join("workspaces/demo").exists());
}

#[test]
fn a_container_of_another_place_stops_a_brought_up_workspace_by_url_or_by_name_and_leaves_its_files()
 {
    let host = Host::new("ps_other_named");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let compose = generated(&host, "compose.yaml");
    let before = stamp(&compose);
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", BUILD_JSON),
            (".devcontainer/Dockerfile", "FROM alpine\n"),
        ],
    );
    host.containers(&[
        ps_row("own1", &workdir_of(&host, "demo")),
        ps_row("abc123", "/other/workspaces/demo/.devcontainer"),
        ps_row("def456", ""),
    ]);
    let expected = other_place(
        &host,
        "the containers and their working directories:\nwd: error: > abc123 /other/workspaces/demo/.devcontainer\nwd: error: the containers without the working directory label:\nwd: error: > def456\n",
        &named_advice(&host),
    );
    assert_fails(&host.up(&[URL]), &expected);
    assert_fails(&host.up(&["demo"]), &expected);
    assert_eq!(before, stamp(&compose));
    assert_eq!(label(&host, "wd.hash").len(), 64);
    assert_eq!(
        fs::read_to_string(generated(&host, "Dockerfile")).unwrap(),
        "FROM ubuntu\n"
    );
}

#[test]
fn the_working_directory_is_compared_as_the_clean_path_and_as_a_whole_string() {
    let host = Host::new("ps_compare");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    let workdir = workdir_of(&host, "demo");
    for different in [
        format!("{workdir}/"),
        format!("{workdir} "),
        workdir.to_uppercase(),
        workdir.replace("/root/", "//root/"),
        format!("{workdir}\n"),
    ] {
        host.containers(&[ps_row("abc123", &different)]);
        let out = host.up(&["demo"]);
        assert_eq!(out.status.code(), Some(1), "{different:?}");
        assert!(
            stderr(&out).contains("a workspace in another place exists with the same name"),
            "{different:?}"
        );
    }
    host.containers(&[own(&host, "abc123", "running", &hash)]);
    let root = format!("{}//./root//", host.dir.display());
    let out = host
        .command(&["demo"])
        .env("WD_ROOT", root)
        .output()
        .unwrap();
    assert_passes(&out);
}

#[test]
fn a_working_directory_from_a_container_is_shown_without_control_characters_and_within_the_block_rules()
 {
    let host = Host::new("ps_hostile");
    control_with_build(&host, "FROM ubuntu\n");
    let hostile = format!(
        "/x\u{1b}[31m\u{202e}\u{2028}\nwd: error: forged{}",
        "y".repeat(300)
    );
    host.containers(&[ps_row("abc123", &hostile)]);
    let out = host.up(&[URL, "--identity", "me"]);
    let text = stderr(&out);
    assert!(!text.contains(['\u{1b}', '\u{202e}', '\u{2028}']));
    let lines: Vec<&str> = text.lines().collect();
    const CUT: &str = " (the rest of the line is omitted)";
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines[1].starts_with("wd: error: > abc123 /xwd: error: forgedyyy"));
    assert_eq!(lines[1].len(), "wd: error: > ".len() + 200 + CUT.len());
    assert!(lines[1].ends_with(CUT));
}

#[test]
fn more_than_twenty_containers_of_another_place_are_cut() {
    let host = Host::new("ps_many");
    control_with_build(&host, "FROM ubuntu\n");
    let rows: Vec<String> = (0..25).map(|n| ps_row(&format!("c{n}"), "/o")).collect();
    host.containers(&rows);
    let out = host.up(&[URL, "--identity", "me"]);
    let text = stderr(&out);
    assert_eq!(text.matches("wd: error: > c").count(), 20, "{text}");
    assert!(text.contains("wd: error: (the rest is omitted)\n"));
}

#[test]
fn docker_failing_or_printing_what_wd_cannot_read_stops_up_before_anything_is_written() {
    let host = Host::new("ps_bad");
    control_with_build(&host, "FROM ubuntu\n");
    host.docker_ps_fails("Cannot connect to the Docker daemon\n");
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        "wd: error: docker ps failed with exit status: 3; check that docker is running and that this user can use it\nwd: error: its message:\nwd: error: > Cannot connect to the Docker daemon\n",
    );
    host.docker_ps_fails("");
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        "wd: error: docker ps failed with exit status: 3; check that docker is running and that this user can use it\n",
    );
    fs::remove_file(host.dir.join("docker-fails")).unwrap();
    host.containers(&["not a row".to_owned()]);
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        "wd: error: docker ps printed lines that wd cannot read; its output:\nwd: error: > not a row\n",
    );
    assert!(!host.root().join("workspaces/demo").exists());
}

#[test]
fn the_git_variables_of_wd_do_not_reach_docker() {
    let host = Host::new("ps_git_env");
    control_with_build(&host, "FROM ubuntu\n");
    let out = host
        .command(&[URL, "--identity", "me"])
        .env("GIT_DIR", "/nonexistent")
        .env("GIT_SSH_COMMAND", "false")
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(
        fs::read_to_string(host.dir.join("docker-env.log")).unwrap(),
        ""
    );
}

/// A container of this root's workspace `demo` that docker lists, made with the identity of the record now and carrying `hash`.
fn own(host: &Host, id: &str, state: &str, hash: &str) -> String {
    own_with(host, id, state, &label(host, "wd.identity"), hash)
}

/// Like `own`, made with the identity `identity`.
fn own_with(host: &Host, id: &str, state: &str, identity: &str, hash: &str) -> String {
    ps_full(
        id,
        state,
        &workdir_of(host, "demo"),
        [
            &label(host, "wd.control"),
            &label(host, "wd.name"),
            identity,
            &label(host, "wd.repos"),
            hash,
        ],
    )
}

fn recreate_lines(host: &Host, headline: &str, containers: &[&str], enter: bool) -> String {
    let mut text = format!("wd: error: {headline}\nwd: error: the containers and their states:\n");
    for container in containers {
        text.push_str(&format!("wd: error: > {container}\n"));
    }
    if enter {
        text.push_str(&format!(
            "wd: error: to look inside a running container first, for example to save work, run: devcontainer exec --workspace-folder {0}/workspaces/demo --config {0}/workspaces/demo/.devcontainer/devcontainer.json -- bash\n",
            host.root().display()
        ));
    }
    text
}

const DOWN_UP: &str = "run wd down demo and then wd up demo";
const CANNOT_ENTER_DOWN_UP: &str = "the container is paused or restarting, so it cannot be entered; make it run with docker and check inside that the work is saved, then run wd down demo --force and then wd up demo";
const CHECK_DOWN_UP: &str = "check inside the container that the work is saved, then run wd down demo --force and then wd up demo";

/// A workspace brought up with the Dockerfile `FROM ubuntu`, whose control then changes to `FROM alpine`.
fn brought_up_then_changed(test: &str) -> Host {
    let host = Host::new(test);
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.origin(
        "me/control.git",
        "develop",
        &[
            ("workspace.yaml", WORKSPACE_YAML),
            (".devcontainer/devcontainer.json", BUILD_JSON),
            (".devcontainer/Dockerfile", "FROM alpine\n"),
        ],
    );
    host
}

#[test]
fn containers_that_carry_the_hash_of_the_generated_files_let_up_go_on_by_url_or_by_name() {
    let host = Host::new("hash_same");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    host.containers(&[
        own(&host, "run1", "running", &hash),
        own(&host, "stop1", "exited", &hash),
    ]);
    assert_passes(&host.up(&[URL]));
    assert_passes(&host.up(&["demo"]));
}

#[test]
fn a_running_container_with_another_hash_stops_up_after_the_files_are_rewritten() {
    let host = brought_up_then_changed("hash_running");
    let old = label(&host, "wd.hash");
    host.containers(&[own(&host, "run1", "running", &old)]);
    let expected = recreate_lines(
        &host,
        &format!(
            "the running container of the workspace \"demo\" differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {CHECK_DOWN_UP}"
        ),
        &["run1 running"],
        true,
    );
    assert_fails(&host.up(&["demo"]), &expected);
    assert_ne!(label(&host, "wd.hash"), old);
    assert_eq!(
        fs::read_to_string(generated(&host, "Dockerfile")).unwrap(),
        "FROM alpine\n"
    );
    let new = label(&host, "wd.hash");
    host.containers(&[own(&host, "run1", "running", &new)]);
    assert_passes(&host.up(&["demo"]));
}

#[test]
fn a_stopped_container_with_another_hash_stops_up_without_the_way_to_enter_it() {
    let host = brought_up_then_changed("hash_stopped");
    let old = label(&host, "wd.hash");
    for state in ["exited", "created"] {
        host.containers(&[own(&host, "stop1", state, &old)]);
        assert_fails(
            &host.up(&[URL]),
            &recreate_lines(
                &host,
                &format!(
                    "the workspace \"demo\" has a stopped container that differs from the generated files, so it must be recreated: {DOWN_UP}"
                ),
                &[&format!("stop1 {state}")],
                false,
            ),
        );
    }
}

#[test]
fn a_paused_or_restarting_container_with_another_hash_is_not_told_to_be_stopped_or_to_be_entered() {
    let host = brought_up_then_changed("hash_paused");
    let old = label(&host, "wd.hash");
    for state in ["paused", "restarting"] {
        host.containers(&[own(&host, "busy1", state, &old)]);
        assert_fails(
            &host.up(&[URL]),
            &recreate_lines(
                &host,
                &format!(
                    "a container of the workspace \"demo\" that is not stopped differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {CANNOT_ENTER_DOWN_UP}"
                ),
                &[&format!("busy1 {state}")],
                false,
            ),
        );
    }
}

#[test]
fn a_running_container_next_to_a_paused_one_with_another_hash_can_be_entered() {
    let host = brought_up_then_changed("hash_running_and_paused");
    let old = label(&host, "wd.hash");
    host.containers(&[
        own(&host, "busy1", "paused", &old),
        own(&host, "busy2", "running", &old),
    ]);
    assert_fails(
        &host.up(&[URL]),
        &recreate_lines(
            &host,
            &format!(
                "the running container of the workspace \"demo\" differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {CHECK_DOWN_UP}"
            ),
            &["busy1 paused", "busy2 running"],
            true,
        ),
    );
}

/// The error for the containers, each with the label that fails, grouped by label in the order of the first container of each.
fn broken_record(containers: &[(&str, &str)]) -> String {
    let mut text = "wd: error: the record on these containers of the workspace \"demo\" is broken; for each, the first label that fails:\n".to_owned();
    let mut labels: Vec<&str> = Vec::new();
    for (_, label) in containers {
        if !labels.contains(label) {
            labels.push(label);
        }
    }
    for label in labels {
        text.push_str(&format!("wd: error: {label} is missing or malformed in:\n"));
        for (id, _) in containers.iter().filter(|(_, own)| *own == label) {
            text.push_str(&format!("wd: error: > {id}\n"));
        }
    }
    text.push_str("wd: error: run wd down demo --force, and then wd up demo\n");
    text
}

#[test]
fn a_container_whose_labels_are_not_a_record_stops_up_naming_the_container_and_the_label() {
    let host = Host::new("record_broken");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let labels = [
        label(&host, "wd.control"),
        label(&host, "wd.name"),
        label(&host, "wd.identity"),
        label(&host, "wd.repos"),
        label(&host, "wd.hash"),
    ];
    let names = [
        "wd.control",
        "wd.name",
        "wd.identity",
        "wd.repos",
        "wd.hash",
    ];
    let workdir = workdir_of(&host, "demo");
    for (index, name) in names.iter().enumerate() {
        for broken in ["", "A", "x\u{1b}[31m"] {
            let mut changed = labels.each_ref().map(String::as_str);
            changed[index] = broken;
            host.containers(&[ps_full("run1", "running", &workdir, changed)]);
            let expected = broken_record(&[("run1", name)]);
            assert_fails(&host.up(&["demo"]), &expected);
        }
    }
    assert_eq!(host.devcontainer_calls().len(), 1);
}

#[test]
fn every_container_with_a_broken_record_is_listed_and_a_container_of_another_place_is_not_judged() {
    let host = Host::new("record_broken_many");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    host.containers(&[
        own(&host, "good1", "running", &hash),
        own(&host, "stop1", "exited", ""),
        own(&host, "run1", "running", "abc"),
    ]);
    assert_fails(
        &host.up(&["demo"]),
        &broken_record(&[("stop1", "wd.hash"), ("run1", "wd.hash")]),
    );
    host.containers(&[
        own_with(&host, "a1", "running", "", &hash),
        own(&host, "b1", "running", ""),
        own_with(&host, "a2", "exited", "", &hash),
    ]);
    assert_fails(
        &host.up(&["demo"]),
        &broken_record(&[
            ("a1", "wd.identity"),
            ("b1", "wd.hash"),
            ("a2", "wd.identity"),
        ]),
    );
    host.containers(&[
        own(&host, "stop1", "exited", ""),
        ps_row("abc123", "/other/workspaces/demo/.devcontainer"),
    ]);
    let out = host.up(&["demo"]);
    assert!(
        stderr(&out).contains("a workspace in another place exists with the same name"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn only_the_containers_that_differ_are_listed_and_a_running_one_shows_the_way_in() {
    let host = brought_up_then_changed("hash_some");
    let old = label(&host, "wd.hash");
    // This up writes the new files, which gives the new hash, and stops at the container.
    host.containers(&[own(&host, "stop1", "exited", &old)]);
    assert_eq!(host.up(&[URL]).status.code(), Some(1));
    let new = label(&host, "wd.hash");
    host.containers(&[
        own(&host, "good1", "running", &new),
        own(&host, "stop1", "exited", &old),
        own(&host, "run1", "running", &old),
    ]);
    assert_fails(
        &host.up(&[URL]),
        &recreate_lines(
            &host,
            &format!(
                "the running container of the workspace \"demo\" differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {CHECK_DOWN_UP}"
            ),
            &["stop1 exited", "run1 running"],
            true,
        ),
    );
}

#[test]
fn another_identity_with_a_container_rewrites_the_record_and_asks_for_recreation() {
    let host = Host::new("identity_container");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.log_git();
    host.containers(&[own_with(
        &host,
        "run1",
        "running",
        "me",
        &label(&host, "wd.hash"),
    )]);
    let expected = recreate_lines(
        &host,
        &format!(
            "the identity of the workspace \"demo\" is now \"bot\" instead of \"me\", and the record is rewritten, but its container was made with \"me\"; it must be recreated: {CHECK_DOWN_UP}"
        ),
        &["run1 running"],
        true,
    );
    assert_fails(&host.up(&[URL, "--identity", "bot"]), &expected);
    assert_eq!(label(&host, "wd.identity"), "bot");
    assert_passes(&host.up(&["demo", "--identity", "me"]));
    assert_eq!(label(&host, "wd.identity"), "me");
}

/// A workspace whose record says "me" while its generated files for "bot" have the hash that is returned.
fn recorded_for_me_with_the_hash_for_bot(test: &str) -> (Host, String) {
    let host = Host::new(test);
    control_with_build(&host, "FROM ubuntu\n");
    host.log_git();
    assert_passes(&host.up(&[URL, "--identity", "bot"]));
    let for_bot = label(&host, "wd.hash");
    assert_passes(&host.up(&["demo", "--identity", "me"]));
    (host, for_bot)
}

#[test]
fn a_container_that_already_has_the_given_identity_goes_on_to_the_hash_comparison() {
    let (host, for_bot) = recorded_for_me_with_the_hash_for_bot("identity_same_container");
    host.containers(&[own_with(&host, "run1", "running", "bot", &for_bot)]);
    assert_passes(&host.up(&["demo", "--identity", "bot"]));
    assert_eq!(label(&host, "wd.identity"), "bot");

    host.containers(&[]);
    assert_passes(&host.up(&["demo", "--identity", "me"]));
    let other_hash = "0".repeat(64);
    host.containers(&[own_with(&host, "run1", "running", "bot", &other_hash)]);
    assert_fails(
        &host.up(&["demo", "--identity", "bot"]),
        &recreate_lines(
            &host,
            &format!(
                "the running container of the workspace \"demo\" differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {CHECK_DOWN_UP}"
            ),
            &["run1 running"],
            true,
        ),
    );
}

#[test]
fn only_the_containers_made_with_another_identity_are_listed_when_the_identity_changes() {
    let (host, for_bot) = recorded_for_me_with_the_hash_for_bot("identity_mixed_containers");
    host.containers(&[
        own_with(&host, "run1", "running", "bot", &for_bot),
        own_with(&host, "run2", "running", "me", &for_bot),
    ]);
    assert_fails(
        &host.up(&["demo", "--identity", "bot"]),
        &recreate_lines(
            &host,
            &format!(
                "the identity of the workspace \"demo\" is now \"bot\" instead of \"me\", and the record is rewritten, but its container was made with \"me\"; it must be recreated: {CHECK_DOWN_UP}"
            ),
            &["run2 running"],
            true,
        ),
    );
}

#[test]
fn another_identity_without_a_container_goes_on() {
    let host = Host::new("identity_nocontainer");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    host.log_git();
    host.containers(&[]);
    assert_passes(&host.up(&["demo", "--identity", "bot"]));
    assert_eq!(label(&host, "wd.identity"), "bot");
}

#[test]
fn a_command_line_with_a_space_in_the_root_is_quoted_for_the_shell() {
    let host = Host::new("hash_quote");
    control_with_build(&host, "FROM ubuntu\n");
    let spaced = host.dir.join("my root");
    fs::create_dir_all(spaced.join("controls")).unwrap();
    fs::create_dir_all(spaced.join("workspaces")).unwrap();
    let run = |args: &[&str]| host.command(args).env("WD_ROOT", &spaced).output().unwrap();
    assert_passes(&run(&[URL, "--identity", "me"]));
    let compose =
        fs::read_to_string(spaced.join("workspaces/demo/.devcontainer/compose.yaml")).unwrap();
    let workdir = format!("{}/workspaces/demo/.devcontainer", spaced.display());
    let other_hash = "0".repeat(64);
    host.containers(&[ps_full(
        "run1",
        "running",
        &workdir,
        [
            &compose_label(&compose, "wd.control"),
            &compose_label(&compose, "wd.name"),
            &compose_label(&compose, "wd.identity"),
            &compose_label(&compose, "wd.repos"),
            &other_hash,
        ],
    )]);
    let out = run(&["demo"]);
    assert!(
        stderr(&out).contains(&format!(
            "--workspace-folder '{0}/workspaces/demo' --config '{0}/workspaces/demo/.devcontainer/devcontainer.json' -- bash",
            spaced.display()
        )),
        "{}",
        stderr(&out)
    );
}

/// What the fake devcontainer logs for one `up` of the workspace `demo`.
fn devcontainer_call(host: &Host) -> String {
    let workspace = format!("{}/workspaces/demo", host.root().display());
    format!(
        "{workspace}/.devcontainer\nproject: wd-demo\narg: up\narg: --workspace-folder\narg: {workspace}\narg: --config\narg: {workspace}/.devcontainer/devcontainer.json\narg: --mount-workspace-git-root\narg: false\n"
    )
}

#[test]
fn up_runs_devcontainer_up_with_the_explicit_paths_and_without_git_variables_and_says_only_that_it_runs()
 {
    let host = Host::new("start_argv");
    control_with_build(&host, "FROM ubuntu\n");
    let out = host
        .command(&[URL, "--identity", "me"])
        .env("GIT_DIR", "/nonexistent")
        .env("GIT_CONFIG_COUNT", "1")
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(stderr(&out), format!("{START_LINE}{APPLY_LINE}"));
    assert_eq!(host.devcontainer_calls(), [devcontainer_call(&host)]);
}

#[test]
fn the_compose_project_of_devcontainer_up_is_the_workspace_whatever_the_environment_or_an_env_file_says()
 {
    let host = Host::new("start_project");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    fs::write(
        host.root().join("workspaces/demo/.env"),
        "COMPOSE_PROJECT_NAME=wd-other\n",
    )
    .unwrap();
    let out = host
        .command(&["demo"])
        .env("COMPOSE_PROJECT_NAME", "wd-exported")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let calls = host.devcontainer_calls();
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert!(call.contains("\nproject: wd-demo\n"), "{call}");
    }
}

#[test]
fn devcontainer_up_gets_only_the_absolute_entries_of_path() {
    let host = Host::new("start_path");
    control_with_build(&host, "FROM ubuntu\n");
    host.install(
        "devcontainer",
        &format!(
            "#!/bin/sh\ncase \"$1\" in up) echo \"$PATH\" >{}/devcontainer-path ;; exec) ;; *) echo 1.0 ;; esac\n",
            host.dir.display()
        ),
    );
    let bin = host.fakebin();
    let path = format!("::relative/bin:{}:.:/usr/bin:", bin.display());
    let out = host
        .command(&[URL, "--identity", "me"])
        .env("PATH", path)
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(
        fs::read_to_string(host.dir.join("devcontainer-path")).unwrap(),
        format!("{}:/usr/bin\n", bin.display())
    );
}

#[test]
fn up_by_name_with_a_container_that_matches_runs_devcontainer_up_again() {
    let host = Host::new("start_again");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    let hash = label(&host, "wd.hash");
    for state in ["running", "exited"] {
        host.containers(&[own(&host, "c1", state, &hash)]);
        assert_passes(&host.up(&["demo"]));
    }
    assert_eq!(
        host.devcontainer_calls(),
        [
            devcontainer_call(&host),
            devcontainer_call(&host),
            devcontainer_call(&host)
        ]
    );
}

const UP_FAILED: &str = "wd: error: devcontainer up failed with exit status: 3, so the container of the workspace \"demo\" may not run; the generated files stay, so fix the cause that its output below shows and run wd up demo again\n";
const UP_FAILED_WITHOUT_OUTPUT: &str = "wd: error: devcontainer up failed with exit status: 3, so the container of the workspace \"demo\" may not run; the generated files stay, so fix the cause and run wd up demo again\n";

#[test]
fn a_failing_devcontainer_up_stops_up_showing_the_end_of_its_standard_error_and_its_result() {
    let host = Host::new("start_fails");
    control_with_build(&host, "FROM ubuntu\n");
    host.devcontainer_answers(
        "building\n\x1b[31mprogress 1\rprogress 2\nboom\n",
        "{\"outcome\":\"error\",\"message\":\"it broke\",\"description\":\"line 1\\nline 2\"}\n",
        3,
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "{START_LINE}{UP_FAILED}wd: error: its standard error:\nwd: error: > building\nwd: error: > progress 1\nwd: error: > progress 2\nwd: error: > boom\nwd: error: its result:\nwd: error: > outcome: error\nwd: error: > message: it broke\nwd: error: > description: line 1\nwd: error: > line 2\n"
        ),
    );
    assert_eq!(label(&host, "wd.hash").len(), 64);
    assert!(generated(&host, "devcontainer.json").is_file());
    host.devcontainer_answers("", "", 0);
    assert_passes(&host.up(&["demo"]));
    assert_eq!(host.devcontainer_calls().len(), 2);
}

#[test]
fn lines_that_show_as_blank_do_not_use_the_twenty_lines_of_the_standard_error() {
    let host = Host::new("start_blank");
    control_with_build(&host, "FROM ubuntu\n");
    let escapes = "\x1b[2K\n\x1b[0m\u{200b}\n".repeat(30);
    host.devcontainer_answers(&format!("first\n{escapes}last\n"), "", 3);
    let text = stderr(&host.up(&[URL, "--identity", "me"]));
    let shown: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("wd: error: > "))
        .collect();
    assert_eq!(shown, ["wd: error: > first", "wd: error: > last"], "{text}");
    assert!(!text.contains("omitted"), "{text}");
}

#[test]
fn only_the_last_twenty_lines_of_the_standard_error_are_shown_with_a_mark_that_more_came_before() {
    let host = Host::new("start_tail");
    control_with_build(&host, "FROM ubuntu\n");
    let lines: Vec<String> = (1..=25).map(|n| format!("l{n}")).collect();
    host.devcontainer_answers(&format!("{}\n\n", lines.join("\n")), "", 3);
    let out = host.up(&[URL, "--identity", "me"]);
    let text = stderr(&out);
    let shown: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("wd: error: > l"))
        .collect();
    assert_eq!(shown.len(), 20, "{text}");
    assert_eq!(shown[0], "wd: error: > l6");
    assert_eq!(shown[19], "wd: error: > l25");
    assert!(text.ends_with("wd: error: > l25\nwd: error: (the lines before these are omitted)\n"));
    host.devcontainer_answers(&format!("{}\n", lines[5..].join("\n")), "", 3);
    let text = stderr(&host.up(&["demo"]));
    assert!(!text.contains("omitted"), "{text}");
}

#[test]
fn what_devcontainer_up_prints_is_cut_like_a_block_and_not_taken_as_a_host_line() {
    let host = Host::new("start_hostile");
    control_with_build(&host, "FROM ubuntu\n");
    let long = "z".repeat(300);
    host.devcontainer_answers(
        &format!("{long}\nwd: error: forged\n\x1b[2K\u{202e}rtl\u{2028}x\n"),
        &format!(
            "{{\"outcome\":\"error\",\"message\":\"{}\\u001b[31m\\u202ex\\nwd: error: forged2\"}}\n",
            "m".repeat(300)
        ),
        1,
    );
    let out = host.up(&[URL, "--identity", "me"]);
    let text = stderr(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], START_LINE.trim_end());
    assert_eq!(lines[2], "wd: error: its standard error:");
    const CUT: &str = " (the rest of the line is omitted)";
    assert_eq!(
        lines[3].len(),
        "wd: error: > ".len() + 200 + CUT.len(),
        "{text}"
    );
    assert!(lines[3].ends_with(CUT), "{text}");
    assert_eq!(lines[4], "wd: error: > wd: error: forged");
    assert_eq!(lines[5], "wd: error: > rtlx");
    assert_eq!(
        lines[8].len(),
        "wd: error: > ".len() + 200 + CUT.len(),
        "{text}"
    );
    assert!(lines[8].ends_with(CUT), "{text}");
    assert_eq!(lines[9], "wd: error: > wd: error: forged2");
    assert!(!text.contains(['\u{1b}', '\u{202e}', '\u{2028}']));
    assert_eq!(out.stdout, b"");
}

#[test]
fn a_failing_devcontainer_up_without_a_readable_result_or_standard_error_shows_only_the_failure() {
    let host = Host::new("start_bare");
    control_with_build(&host, "FROM ubuntu\n");
    host.devcontainer_answers("", "not json\n", 3);
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!("{START_LINE}{UP_FAILED_WITHOUT_OUTPUT}"),
    );
}

#[test]
fn devcontainer_up_does_not_run_when_up_stops_before_it() {
    let host = brought_up_then_changed("start_not_run");
    assert_eq!(host.devcontainer_calls().len(), 1);
    let old = label(&host, "wd.hash");
    host.containers(&[own(&host, "run1", "running", &old)]);
    assert_eq!(host.up(&["demo"]).status.code(), Some(1));
    host.containers(&[ps_row("abc123", "/other/workspaces/demo/.devcontainer")]);
    assert_eq!(host.up(&["demo"]).status.code(), Some(1));
    assert_eq!(host.devcontainer_calls().len(), 1);
}

/// What the fake devcontainer logs for one `exec` of `wd internal up` for the workspace `demo`, whose control is `me/control` at `sha`.
fn exec_call(host: &Host, project: &str, workspace_dir: &str, sha: &str) -> String {
    let workspace = format!("{}/workspaces/{workspace_dir}", host.root().display());
    format!(
        "{workspace}/.devcontainer\nproject: {project}\narg: exec\narg: --workspace-folder\narg: {workspace}\narg: --config\narg: {workspace}/.devcontainer/devcontainer.json\narg: --\narg: /usr/local/wd/wd\narg: internal\narg: up\narg: demo\narg: {sha}\narg: control\narg: https://github.com/me/control.git\n"
    )
}

#[test]
fn up_runs_wd_internal_up_after_devcontainer_up_with_the_commit_that_it_read_and_the_control() {
    let host = Host::new("apply_argv");
    control_with_build(&host, "FROM ubuntu\n");
    let out = host
        .command(&[URL, "--identity", "me"])
        .env("GIT_DIR", "/nonexistent")
        .env("GIT_CONFIG_COUNT", "1")
        .output()
        .unwrap();
    assert_passes(&out);
    assert_eq!(stderr(&out), format!("{START_LINE}{APPLY_LINE}"));
    let sha = host.inspect(&host.copy("me", "control"), &["rev-parse", "origin/HEAD"]);
    assert_eq!(sha.len(), 40);
    assert_eq!(
        host.exec_calls(),
        [exec_call(&host, "wd-demo", "demo", &sha)]
    );
}

#[test]
fn wd_internal_up_gets_the_name_of_workspace_yaml_when_the_workspace_has_another_call_name() {
    let host = Host::new("apply_name");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me", "--name", "other"]));
    let sha = host.inspect(&host.copy("me", "control"), &["rev-parse", "origin/HEAD"]);
    assert_eq!(
        host.exec_calls(),
        [exec_call(&host, "wd-other", "other", &sha)]
    );
}

#[test]
fn the_compose_project_of_devcontainer_exec_is_the_workspace_and_its_path_has_only_absolute_entries()
 {
    let host = Host::new("apply_env");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    fs::write(
        host.root().join("workspaces/demo/.env"),
        "COMPOSE_PROJECT_NAME=wd-other\n",
    )
    .unwrap();
    host.install(
        "devcontainer",
        &format!(
            "#!/bin/sh\ncase \"$1\" in exec) echo \"$COMPOSE_PROJECT_NAME $PATH\" >{}/exec-env; env | grep '^GIT_' >{}/exec-git; exit 0 ;; up) ;; *) echo 1.0 ;; esac\n",
            host.dir.display(),
            host.dir.display()
        ),
    );
    let bin = host.fakebin();
    let out = host
        .command(&["demo"])
        .env(
            "PATH",
            format!("::relative/bin:{}:.:/usr/bin:", bin.display()),
        )
        .env("COMPOSE_PROJECT_NAME", "wd-exported")
        .env("GIT_DIR", "/nonexistent")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        fs::read_to_string(host.dir.join("exec-env")).unwrap(),
        format!("wd-demo {}:/usr/bin\n", bin.display())
    );
    assert_eq!(fs::read_to_string(host.dir.join("exec-git")).unwrap(), "");
}

#[test]
fn up_by_name_runs_wd_internal_up_every_time() {
    let host = Host::new("apply_again");
    control_with_build(&host, "FROM ubuntu\n");
    assert_passes(&host.up(&[URL, "--identity", "me"]));
    assert_passes(&host.up(&["demo"]));
    let calls = host.exec_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], calls[1]);
}

#[test]
fn what_wd_internal_up_writes_is_shown_behind_quotes_when_it_passes() {
    let host = Host::new("apply_shown");
    control_with_build(&host, "FROM ubuntu\n");
    let long = "z".repeat(300);
    host.exec_answers(
        &format!("left alone: \"Notes\"\n\x1b[2K\n{long}\nwd: error: forged\n"),
        "data 1\n\ndata 2\x1b[31m\n",
        0,
    );
    let out = host.up(&[URL, "--identity", "me"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    let text = stderr(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], START_LINE.trim_end());
    assert_eq!(lines[1], APPLY_LINE.trim_end());
    assert_eq!(lines[2], "wd: what it wrote to its standard error:");
    assert_eq!(lines[3], "wd: > left alone: \"Notes\"");
    const CUT: &str = " (the rest of the line is omitted)";
    assert_eq!(lines[4].len(), "wd: > ".len() + 200 + CUT.len());
    assert!(lines[4].ends_with(CUT));
    assert_eq!(lines[5], "wd: > wd: error: forged");
    assert_eq!(lines[6], "wd: what it wrote to its standard output:");
    assert_eq!(lines[7], "wd: > data 1");
    assert_eq!(lines[8], "wd: > data 2");
    assert_eq!(lines.len(), 9, "{text}");
}

#[test]
fn a_failing_wd_internal_up_stops_up_showing_what_it_wrote() {
    let host = Host::new("apply_fails");
    control_with_build(&host, "FROM ubuntu\n");
    host.exec_answers(
        "wd: error: no executable tmux is in PATH\n\x1b[31mnext line\n",
        "data\n",
        1,
    );
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "{START_LINE}{APPLY_LINE}wd: error: wd internal up failed with exit status: 1 in the container of the workspace \"demo\", so the repos in it are not set up; the container keeps running, so fix the cause that its output below shows and run wd up demo again\nwd: error: its standard error:\nwd: error: > wd: error: no executable tmux is in PATH\nwd: error: > next line\nwd: error: its standard output:\nwd: error: > data\n"
        ),
    );
    assert!(generated(&host, "devcontainer.json").is_file());
    host.exec_answers("", "", 0);
    assert_passes(&host.up(&["demo"]));
    assert_eq!(host.exec_calls().len(), 2);
}

#[test]
fn a_failing_wd_internal_up_without_output_shows_only_the_failure() {
    let host = Host::new("apply_bare");
    control_with_build(&host, "FROM ubuntu\n");
    host.exec_answers("", "", 255);
    assert_fails(
        &host.up(&[URL, "--identity", "me"]),
        &format!(
            "{START_LINE}{APPLY_LINE}wd: error: wd internal up failed with exit status: 255 in the container of the workspace \"demo\", so the repos in it are not set up; the container keeps running, so fix the cause and run wd up demo again\n"
        ),
    );
}

#[test]
fn only_the_last_twenty_lines_of_what_wd_internal_up_writes_are_shown_with_a_mark() {
    let host = Host::new("apply_tail");
    control_with_build(&host, "FROM ubuntu\n");
    let lines: Vec<String> = (1..=25).map(|n| format!("l{n}")).collect();
    host.exec_answers(&format!("{}\n", lines.join("\n")), "", 1);
    let text = stderr(&host.up(&[URL, "--identity", "me"]));
    let shown: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("wd: error: > l"))
        .collect();
    assert_eq!(shown.len(), 20, "{text}");
    assert_eq!(shown[0], "wd: error: > l6");
    assert!(text.ends_with("wd: error: > l25\nwd: error: (the lines before these are omitted)\n"));
}

#[test]
fn wd_internal_up_does_not_run_when_devcontainer_up_fails_or_up_stops_before_it() {
    let host = Host::new("apply_not_run");
    control_with_build(&host, "FROM ubuntu\n");
    host.devcontainer_answers("boom\n", "", 3);
    assert_eq!(host.up(&[URL, "--identity", "me"]).status.code(), Some(1));
    assert!(host.exec_calls().is_empty());
    host.devcontainer_answers("", "", 0);
    let old = label(&host, "wd.hash");
    host.containers(&[
        own(&host, "run1", "running", &old),
        ps_row("abc123", "/other"),
    ]);
    assert_eq!(host.up(&["demo"]).status.code(), Some(1));
    assert!(host.exec_calls().is_empty());
}

/// Removes the containers that a docker test created, however the test ends.
struct Created(Vec<String>);

impl Drop for Created {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        // A leftover container is harmless to the next run, which uses another name.
        #[allow(clippy::let_underscore_must_use)]
        let _ = Command::new("docker")
            .arg("rm")
            .arg("-f")
            .args(&self.0)
            .output();
    }
}

/// Creates, without starting, a container with `labels` and returns its ID.
#[allow(clippy::unwrap_used)]
fn create_container(created: &mut Created, name: &str, labels: &[(String, String)]) -> String {
    let mut command = Command::new("docker");
    command.args(["create", "--name", name]);
    for (key, value) in labels {
        command.arg("--label").arg(format!("{key}={value}"));
    }
    command.args([
        "alpine:3.24.3@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a",
        "true",
    ]);
    let out = command.output().unwrap();
    assert!(out.status.success(), "docker create: {}", stderr(&out));
    created.0.push(name.to_owned());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
#[ignore = "needs docker"]
#[allow(clippy::unwrap_used)]
fn real_docker_lists_the_containers_of_the_project_and_up_judges_them() {
    let host = Host::new("real_docker");
    control_with_build(&host, "FROM ubuntu\n");
    fs::remove_file(host.fakebin().join("docker")).unwrap();
    let docker = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("docker"))
        .find(|docker| docker.is_file())
        .unwrap();
    std::os::unix::fs::symlink(docker, host.fakebin().join("docker")).unwrap();
    let name = format!("t{}", std::process::id());
    let run = |args: &[&str]| {
        let mut command = host.command(args);
        if let Some(socket) = std::env::var_os("DOCKER_HOST") {
            command.env("DOCKER_HOST", socket);
        }
        command.output().unwrap()
    };
    assert_passes(&run(&[URL, "--identity", "me", "--name", &name]));
    let compose = fs::read_to_string(
        host.root()
            .join(format!("workspaces/{name}/.devcontainer/compose.yaml")),
    )
    .unwrap();
    let hash = compose_label(&compose, "wd.hash");
    let record: Vec<(String, String)> = ["wd.control", "wd.name", "wd.identity", "wd.repos"]
        .iter()
        .map(|key| ((*key).to_owned(), compose_label(&compose, key)))
        .collect();
    let workdir = format!("{}/workspaces/{name}/.devcontainer", host.root().display());
    let project = format!("wd-{name}");
    let record_labels = |hash: &str| -> Vec<(String, String)> {
        let mut labels = record.clone();
        labels.push(("wd.hash".to_owned(), hash.to_owned()));
        labels.push(("com.docker.compose.project".to_owned(), project.clone()));
        labels.push((
            "com.docker.compose.project.working_dir".to_owned(),
            workdir.clone(),
        ));
        labels
    };
    let mut created = Created(Vec::new());
    create_container(
        &mut created,
        &format!("{project}-same"),
        &record_labels(&hash),
    );
    assert_passes(&run(&[&name]));
    create_container(
        &mut created,
        &format!("{project}-old"),
        &record_labels(&"0".repeat(64)),
    );
    let out = run(&[&name]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("> "), "{}", stderr(&out));
    assert!(stderr(&out).contains(" created\n"), "{}", stderr(&out));
    let elsewhere = create_container(
        &mut created,
        &format!("{project}-elsewhere"),
        &[
            ("com.docker.compose.project".to_owned(), project.clone()),
            (
                "com.docker.compose.project.working_dir".to_owned(),
                "/other root/\u{fc}n\u{ef}".to_owned(),
            ),
        ],
    );
    let out = run(&[&name]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains(&format!("> {} /other root/\u{fc}n\u{ef}\n", elsewhere)),
        "{}",
        stderr(&out)
    );
}
