use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::control::devcontainer::{self, Problem};
use crate::fs::{DirError, ReadError, WriteError};
use crate::output::{TAIL_CUT, Untrusted, escape, quote, quote_block, shell_word};
use crate::root;
use crate::yaml;

/// The containers that must be recreated, and how to look inside the running ones first.
#[derive(Debug)]
pub struct Recreate {
    pub name: String,
    pub running: bool,
    /// The ID and the state of each container.
    pub containers: Vec<(Untrusted, Untrusted)>,
    /// The `--workspace-folder` and the `--config` of the devcontainer CLI for the workspace.
    pub folder: String,
    pub config: String,
}

/// A worktree that `wd internal open` made and could not remove again.
#[derive(Debug)]
pub struct LeftWorktree {
    /// The bare that the worktree is registered in.
    pub bare: PathBuf,
    pub path: PathBuf,
    /// Why git did not remove it, in one line.
    pub reason: String,
}

/// A label of a network that is not the record's, with the network's value and the record's.
#[derive(Debug)]
pub struct LabelDiff {
    pub id: Untrusted,
    pub label: &'static str,
    pub network: Untrusted,
    pub record: String,
}

#[derive(Debug)]
pub enum Error {
    NoCommand,
    UnknownCommand(OsString),
    /// `wd internal` without a verb.
    NoVerb,
    UnknownVerb(OsString),
    Args(lexopt::Error),
    Stdout(io::Error),
    /// A file cannot be read.
    Unreadable {
        path: PathBuf,
        reason: String,
    },
    /// A file is not in the YAML format wd accepts.
    Yaml {
        path: PathBuf,
        error: yaml::Error,
    },
    /// A file is valid YAML but has keys or values wd does not accept. One line per problem.
    Invalid {
        path: PathBuf,
        problems: Vec<yaml::Error>,
    },
    WrongPlace {
        command: &'static str,
    },
    /// A command of the container was run on the host.
    NotInContainer {
        command: &'static str,
    },
    /// The value of WD_WORKSPACE is not a canonical name, which says why.
    BadWorkspaceVar {
        reason: String,
    },
    /// Standard input cannot be read.
    Stdin(io::Error),
    /// An environment variable that the generated compose.yaml gives the container is missing or has a value that cannot be used.
    ContainerEnv {
        name: &'static str,
        reason: String,
    },
    /// The token socket in the container did not issue a token.
    TokenSocket {
        socket: PathBuf,
        reason: String,
    },
    /// No executable of this name is in PATH outside the directory of the shims of wd.
    NoExecutable {
        name: &'static str,
        skipped: &'static str,
    },
    /// The executable that wd replaces itself with cannot be run.
    Exec {
        program: PathBuf,
        reason: String,
    },
    /// The operation of the credential helper is missing.
    NoOperation,
    /// An argument of `wd internal up` is missing.
    MissingArgument {
        what: &'static str,
    },
    /// An argument of `wd internal up` is not in its format.
    BadArgument {
        what: &'static str,
        /// Names the value and says what is wrong with it.
        reason: String,
    },
    /// The name that the host gave is not the workspace of the container.
    NameDiffers {
        given: String,
        workspace: String,
    },
    /// Tools that the image must have are not in PATH.
    ToolsMissing {
        workspace: String,
        names: Vec<&'static str>,
    },
    /// The git of the container is older than the oldest that wd runs.
    GitTooOld {
        workspace: String,
        /// The first line that `git --version` printed.
        printed: String,
        minimum: (u32, u32),
    },
    /// What `git --version` of the container gave cannot be read as a version.
    GitVersionUnreadable {
        workspace: String,
        reason: String,
        minimum: (u32, u32),
    },
    /// The `remote.origin.url` of the bare of the control gives another identifier than the URL of the host.
    ControlOriginDiffers {
        workspace: String,
        expected: String,
        found: String,
    },
    /// The bare of a repo that is not the control gives another identifier than workspace.yaml.
    RepoOriginDiffers {
        repo: String,
        expected: String,
        found: String,
    },
    /// A local branch of an instance has commits that the default branch of origin does not have.
    BranchKept {
        repo: String,
        branch: String,
        /// The base as `origin/<branch>`.
        base: String,
        /// Whether pushing the branch to origin makes it the base, which is so when the base is the instance's own branch of origin and not the default branch.
        push_makes_base: bool,
        /// The command that the user runs again once the branch is dealt with.
        retry: &'static str,
    },
    /// The local branch of an instance could not be moved to the base, since it is not at the commit that was checked.
    BranchMoved {
        repo: String,
        branch: String,
        /// What git said, which tells it apart from another failure.
        stderr: Vec<u8>,
        retry: &'static str,
    },
    /// The local branch of an instance is checked out in a worktree somewhere else.
    BranchCheckedOut {
        repo: String,
        branch: String,
        path: PathBuf,
        retry: &'static str,
    },
    /// The path for the worktree of a repo in an instance is taken by something that wd cannot take over.
    WorktreeInTheWay {
        repo: String,
        path: PathBuf,
        reason: String,
        /// The command that the user runs again once the path is clear.
        retry: &'static str,
    },
    /// The branch that `default_ref` names is not in origin.
    BaseMissing {
        repo: String,
        branch: String,
    },
    /// An argument of `wd internal open` is missing.
    MissingOpenArgument {
        what: &'static str,
    },
    /// An argument of `wd internal open` is not in its format.
    BadOpenArgument {
        what: &'static str,
        /// Says what is wrong with the value, without the value when it may be long.
        reason: String,
    },
    /// `.wd/workspace.yaml`, which the last `wd internal up` copies, is not there.
    WorkspaceCopyMissing {
        path: PathBuf,
    },
    /// `.wd/workspace.yaml` does not pass validate. One line per problem.
    WorkspaceCopyInvalid {
        path: PathBuf,
        problems: Vec<yaml::Error>,
    },
    /// The repo of a `<repo>=pr:<N>` argument is not in repos[] of workspace.yaml.
    RefRepoUnknown {
        repo: String,
    },
    /// An instance cannot be opened at a pull request yet.
    RefsUnsupported {
        refs: Vec<String>,
    },
    /// `instances/<instance>/` is there, but its instance.lock cannot be had.
    InstanceUnreadable {
        instance: String,
        path: PathBuf,
        reason: String,
    },
    /// The instance is open, with other refs than the ones that were asked for.
    RefsDiffer {
        instance: String,
        /// Each as `<repo>=pr:<N>`.
        requested: Vec<String>,
        recorded: Vec<String>,
    },
    /// `instances/<instance>/` was made by another run between the check and the claim.
    InstanceClaimed {
        instance: String,
        path: PathBuf,
    },
    /// The bare of a repo of workspace.yaml is not there.
    BareMissing {
        repo: String,
        path: PathBuf,
    },
    /// Several repos stop `wd internal open` before anything is made, each with a message of one line.
    OpenBlocked {
        instance: String,
        problems: Vec<Error>,
    },
    /// The kit has no `templates/CLAUDE.md`.
    TemplatesMissing {
        path: PathBuf,
    },
    /// An entry of the templates or the skills is neither a regular file nor a directory.
    KitEntry {
        path: PathBuf,
        what: &'static str,
    },
    /// A file of the templates or the skills is over the limit.
    KitFileTooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    /// The templates have `.claude/skills`, which the skills fill.
    KitConflict {
        path: PathBuf,
    },
    /// A file of `templates/.claude/` has the placeholder of the purpose.
    KitPurposePlaceholder {
        path: PathBuf,
    },
    /// The system clock gives no time that instance.lock can hold.
    ClockUnusable,
    /// `wd internal open` stopped and could not take everything it made back.
    RollbackFailed {
        cause: Box<Error>,
        /// The worktrees of this run that stay, the last made first.
        worktrees: Vec<LeftWorktree>,
        /// `instances/<instance>/`, which stays while a worktree is in it, and when it could not be removed.
        dir: PathBuf,
        /// Why the directory could not be removed, when it was tried.
        dir_failure: Option<String>,
    },
    /// The repos that workspace.yaml no longer has hold work that is not saved.
    UnsavedWork {
        /// A repo and an instance whose worktree has a change.
        dirty: Vec<(String, String)>,
        /// The repos whose bare has a commit that is nowhere else.
        unpushed: Vec<String>,
        /// A repo and a worktree of its bare that wd does not remove, which holds the bare.
        worktrees: Vec<(String, PathBuf)>,
        /// This run has taken worktrees of these repos out of the instances before it stopped.
        worktrees_removed: bool,
    },
    /// The commit that the host read is not in the bare of the control after the fetch.
    CommitMissing {
        workspace: String,
        sha: String,
    },
    /// origin of a bare cannot be fetched from.
    FetchFailed {
        repo: String,
        url: String,
        stderr: Vec<u8>,
    },
    /// git failed on a bare.
    BareGit {
        command: &'static str,
        path: PathBuf,
        status: String,
        stderr: Vec<u8>,
        /// The command that the user runs again, which is the one that ran git.
        retry: &'static str,
    },
    /// workspace.yaml of the commit cannot be read.
    WorkspaceYamlUnreadable {
        sha: String,
        reason: String,
    },
    /// workspace.yaml of the commit does not pass validate. One line per problem.
    WorkspaceInvalid {
        sha: String,
        problems: Vec<yaml::Error>,
    },
    /// workspace.yaml of the commit is not the one that the arguments of wd internal up describe.
    WorkspaceDiffers {
        sha: String,
        reason: String,
    },
    /// The token socket cannot be connected to from the container.
    SocketGone {
        workspace: String,
        socket: PathBuf,
        reason: String,
    },
    /// The push is to the branch that origin/HEAD points to.
    ProtectedPush {
        remote: String,
        branch: String,
    },
    /// The protected branch cannot be told, so no push can be judged.
    ProtectedUnknown {
        reason: String,
    },
    /// A line that git gave to the pre-push hook is not `<local ref> <local SHA> <remote ref> <remote SHA>`.
    PushLine {
        line: String,
    },
    Repeated {
        option: &'static str,
    },
    NotUtf8 {
        what: &'static str,
        value: OsString,
    },
    MissingRootFlag,
    RootNotAbsolute {
        from: root::Source,
        value: String,
    },
    RootControlChar {
        from: root::Source,
        value: String,
    },
    RootDotDot {
        from: root::Source,
        value: String,
        resolved: PathBuf,
    },
    RootInGit {
        root: PathBuf,
        found: PathBuf,
    },
    Filesystem {
        /// A verb such as "create" that reads "cannot create <path>".
        action: &'static str,
        path: PathBuf,
        reason: String,
    },
    Symlink {
        path: PathBuf,
    },
    NotDir {
        path: PathBuf,
    },
    HomeUnset,
    RootConflict {
        config: PathBuf,
        recorded: String,
        given: String,
        resolved: Option<String>,
    },
    RootUndecided {
        config: PathBuf,
    },
    RootMissing {
        root: PathBuf,
        from: root::Source,
    },
    MissingTarget,
    NeitherUrlNorName {
        arg: String,
        url_reason: String,
        name_reason: String,
    },
    IdentityRequired {
        url: String,
    },
    BadIdentity {
        reason: String,
    },
    /// The missing items of the prechecks, one line each.
    Precheck(Vec<String>),
    GitSpawn {
        reason: String,
    },
    GitFailed {
        command: &'static str,
        path: PathBuf,
        status: String,
        stderr: Vec<u8>,
    },
    Unreachable {
        url: String,
        stderr: Vec<u8>,
    },
    OriginEmpty {
        url: String,
    },
    NoWorkspaceYaml {
        url: String,
        /// Whether origin/HEAD led to a commit.
        head_resolved: bool,
        /// The branches of origin that have workspace.yaml.
        branches: Vec<String>,
        /// The name of the workspace that was brought up from the control, if there is one.
        brought_up_as: Option<String>,
    },
    WorkspaceYamlMode {
        url: String,
        mode: String,
    },
    /// workspace.yaml of the control does not pass validate. One line per problem.
    ControlWorkspace {
        url: String,
        problems: Vec<yaml::Error>,
    },
    /// `workspaces/` has entries that are not usable workspaces.
    WorkspaceScan {
        /// Directories without a record that passes, with why.
        broken: Vec<(String, String)>,
        /// Entries that are not named as a workspace.
        bad_names: Vec<String>,
    },
    BadName {
        reason: String,
    },
    /// `--name` was given with a workspace name instead of a URL.
    NameWithName,
    /// `wd up <name>` found no workspace directory of that name.
    NotMaterialized {
        name: String,
    },
    /// The directory of the workspace has no record that passes.
    NoRecord {
        name: String,
        reason: String,
    },
    /// `--identity` differs from the record, which was rewritten, and a container was made with the recorded one.
    IdentityChanged {
        recorded: String,
        given: String,
        /// The `wd.identity` of the containers, each once.
        made_with: Vec<String>,
        recreate: Box<Recreate>,
    },
    /// The labels of a container of the workspace do not form a record.
    ContainerRecordBroken {
        name: String,
        /// The ID of each container and the first label that fails.
        containers: Vec<(Untrusted, &'static str)>,
    },
    /// A container of the workspace does not carry the hash of the generated files.
    Differs {
        recreate: Box<Recreate>,
    },
    /// devcontainer cannot be run.
    DevcontainerSpawn {
        /// What it was to run, such as `devcontainer up`.
        command: &'static str,
        reason: String,
    },
    /// `devcontainer up` ended without success.
    DevcontainerUp {
        name: String,
        status: String,
        /// The last lines that it wrote to its standard error.
        stderr: Vec<Untrusted>,
        /// Whether it wrote lines before those.
        stderr_cut: bool,
        /// The fields of its result, which it wrote to its standard output as one line of JSON.
        result: Vec<Untrusted>,
    },
    /// `wd internal up` in the container ended without success.
    InternalUp {
        name: String,
        status: String,
        /// The last lines that `devcontainer exec` wrote to its standard error, which hold what `wd internal up` wrote.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        /// The start of what it wrote to its standard output.
        stdout: Vec<Untrusted>,
    },
    /// docker cannot be run to list the containers of a project.
    DockerSpawn {
        reason: String,
    },
    DockerFailed {
        status: String,
        stderr: Vec<Untrusted>,
    },
    /// docker listed containers in a form that wd cannot read.
    DockerOutput {
        /// The docker command that printed the lines, such as `ps`.
        command: &'static str,
        lines: Vec<Untrusted>,
    },
    /// Containers of the compose project of the workspace belong to a workspace in another place.
    OtherPlace {
        name: String,
        /// `.devcontainer/` of the workspace in this root, which is what their working directory should be.
        expected: String,
        /// The ID and the working directory of each container that is not of this root.
        containers: Vec<(Untrusted, Untrusted)>,
        /// Whether the workspace is new, so that `--name` can give it another name.
        new: bool,
    },
    /// A command that takes the name of a workspace was given a URL.
    UrlForName {
        command: &'static str,
        arg: String,
    },
    /// A command that takes the name of a workspace was given none.
    MissingName {
        command: &'static str,
        usage: &'static str,
    },
    /// `wd open` has no instance name or reference.
    OpenNoInstance,
    /// `wd open` was given a `<repo>#<N>` reference.
    OpenReference {
        arg: String,
    },
    /// `wd open` was given several names.
    OpenManyNames {
        names: Vec<String>,
    },
    BadInstanceName {
        reason: String,
    },
    /// The project of the workspace has no running container of this root.
    NoRunningContainer {
        name: String,
    },
    /// `claude auth status` in the container ended without success, and nothing in its output says that the command could not run.
    NotLoggedIn {
        name: String,
        status: String,
        /// The command line that logs in.
        login: String,
        /// The last lines that `devcontainer exec` wrote to its standard error.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
    /// `claude auth status` could not run in the container, so whether Claude is logged in is unknown.
    ClaudeCheckFailed {
        name: String,
        status: String,
        stderr: Vec<Untrusted>,
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
    /// `wd internal open` in the container ended without success.
    InternalOpen {
        workspace: String,
        instance: String,
        status: String,
        /// The last lines that `devcontainer exec` wrote to its standard error, which hold what `wd internal open` wrote.
        stderr: Vec<Untrusted>,
        /// Whether more lines came before those.
        stderr_cut: bool,
        stdout: Vec<Untrusted>,
    },
    /// A tmux command in the container ended without success.
    TmuxFailed {
        what: &'static str,
        session: String,
        status: String,
        stderr: Vec<Untrusted>,
        stderr_cut: bool,
    },
    /// The session ended while the host waited for Claude Code to start.
    ClaudeExited {
        session: String,
        /// The end of the last screen that was seen.
        tail: Vec<Untrusted>,
        cut: bool,
    },
    /// Claude Code asks whether to trust the folder, and the host could not answer.
    TrustNotApproved {
        session: String,
        attach: String,
    },
    /// A screen that the host does not answer or cannot get past, so that the session is not connected when the polls run out.
    FirstRunStuck {
        session: String,
        tail: Vec<Untrusted>,
        cut: bool,
        attach: String,
    },
    /// `docker stop` or `docker rm` of a container did not succeed.
    DockerRemove {
        command: &'static str,
        id: Untrusted,
        reason: String,
        stderr: Vec<Untrusted>,
    },
    /// `wd down` found a container that is not stopped and was made from other generated files than the current ones.
    DownChanged {
        name: String,
        containers: Vec<Untrusted>,
        /// The command line that enters the container.
        enter: String,
    },
    /// A docker call for the network of the workspace did not succeed.
    DockerNetwork {
        command: &'static str,
        reason: String,
        stderr: Vec<Untrusted>,
    },
    /// The network of the workspace is this root's by its `wd.workdir`, but its `wd.control` or `wd.name` is not the record's.
    NetworkDiffers {
        name: String,
        workspace: String,
        labels: Vec<LabelDiff>,
    },
    /// Containers are connected to the network of the workspace.
    NetworkInUse {
        name: String,
        containers: Vec<Untrusted>,
    },
    /// `wd up <name>` found that the control copy of the record is not there.
    ControlCopyMissing {
        name: String,
        /// `<host>/<owner>/<repo>` of the control.
        control: String,
    },
    /// `--name` differs from the name that the workspace already has.
    AlreadyMaterialized {
        name: String,
    },
    /// The name of workspace.yaml differs from the one in the record.
    NameChanged {
        recorded: String,
        current: String,
    },
    /// The name for the new workspace directory is used by the workspace of another control.
    NameTaken {
        name: String,
        control: String,
    },
    /// `.devcontainer/` of a workspace directory, or something under it, is not a real directory or a regular file.
    DevcontainerEntry {
        /// The name of the workspace directory.
        workspace: String,
        path: PathBuf,
        what: String,
    },
    /// The path of the token socket cannot be written to compose.yaml.
    SocketPath {
        path: String,
    },
    /// devcontainer.json of the control breaks the rules for the items that wd decides. One line per problem.
    ControlDevcontainerJson {
        url: String,
        problems: Vec<yaml::Error>,
    },
    /// `.devcontainer/` of the control cannot be copied.
    DevcontainerTree {
        url: String,
        problem: Problem,
    },
    /// The `url` that `control` names is not the control that wd up was given.
    ControlMismatch {
        url: String,
        url_id: String,
        control: String,
        control_url: String,
        control_id: String,
    },
}

impl Error {
    pub fn read(path: &Path, err: ReadError) -> Error {
        let path = path.to_owned();
        match err {
            ReadError::Symlink => Error::Symlink { path },
            ReadError::TooLarge(size) => Error::Yaml {
                path,
                error: yaml::Error::too_large(size),
            },
            err => Error::Unreadable {
                path,
                reason: err.to_string(),
            },
        }
    }

    pub fn write(path: &Path, err: WriteError) -> Error {
        let path = path.to_owned();
        match err {
            WriteError::Io(err) => Error::Filesystem {
                action: "write",
                path,
                reason: err.to_string(),
            },
            WriteError::Symlink => Error::Symlink { path },
            WriteError::NotRegular => Error::Filesystem {
                action: "write",
                path,
                reason: "something other than a regular file is there".to_owned(),
            },
        }
    }

    /// The first line of the message.
    pub fn first_line(&self) -> String {
        self.to_string()
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    /// Why a git call failed, in one line: the first line of its standard error, trimmed, and for another error the first line of the message.
    pub fn reason(&self) -> String {
        if let Error::BareGit { stderr, status, .. } = self {
            let line = String::from_utf8_lossy(stderr)
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(|line| line.chars().take(REASON_CHARS).collect::<String>());
            return line.unwrap_or_else(|| status.clone());
        }
        self.first_line()
    }

    /// The stop for a stale entry of a worktree at `path` that is detached at `head`, which `base` does not have.
    pub fn stale_detached(
        repo: &str,
        path: &Path,
        head: &str,
        base: &str,
        retry: &'static str,
    ) -> Error {
        Error::WorktreeInTheWay {
            repo: repo.to_owned(),
            path: path.to_owned(),
            reason: format!(
                "the stale entry of a worktree there is detached at the commit {}, which {base} does not have, and forgetting the entry would leave the commit without a ref",
                quote(head)
            ),
            retry,
        }
    }

    /// Names the workspace that was brought up from the control when workspace.yaml is not at origin/HEAD.
    pub fn brought_up_as(self, workspace: &str) -> Error {
        match self {
            Error::NoWorkspaceYaml {
                url,
                head_resolved,
                branches,
                ..
            } => Error::NoWorkspaceYaml {
                url,
                head_resolved,
                branches,
                brought_up_as: Some(workspace.to_owned()),
            },
            err => err,
        }
    }

    /// `action` is the verb of the operation that met `err` at `path`.
    pub fn dir(action: &'static str, path: &Path, err: DirError) -> Error {
        let path = path.to_owned();
        match err {
            DirError::Io(err) => Error::Filesystem {
                action,
                path,
                reason: err.to_string(),
            },
            DirError::Symlink => Error::Symlink { path },
            DirError::NotDir => Error::NotDir { path },
        }
    }
}

fn show(path: &Path) -> String {
    escape(&path.to_string_lossy())
}

fn quote_path(path: &Path) -> String {
    quote(&path.to_string_lossy())
}

impl Recreate {
    /// The containers, and the command line that enters a running one, which comes before they are removed.
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<Untrusted> = self
            .containers
            .iter()
            .map(|(id, state)| Untrusted::new(format!("{} {}", id.sanitized(), state.sanitized())))
            .collect();
        write!(f, "\nthe containers and their states:\n{}", block(&lines))?;
        if self.running {
            write!(
                f,
                "\nto look inside a running container first, for example to save work, run: devcontainer exec --workspace-folder {} --config {} -- bash",
                shell_word(&self.folder),
                shell_word(&self.config)
            )?;
        }
        Ok(())
    }
}

/// What a command in the container wrote, as the quote blocks of its standard error and its standard output, each only when it wrote something.
fn write_output(
    f: &mut fmt::Formatter<'_>,
    stderr: &[Untrusted],
    stderr_cut: bool,
    stdout: &[Untrusted],
) -> fmt::Result {
    if !stderr.is_empty() {
        write!(f, "\nits standard error:\n{}", block(stderr))?;
        if stderr_cut {
            write!(f, "\n{TAIL_CUT}")?;
        }
    }
    if !stdout.is_empty() {
        write!(f, "\nits standard output:\n{}", block(stdout))?;
    }
    Ok(())
}

/// Lines that came from docker as a quote block, which ends with a newline.
fn block(lines: &[Untrusted]) -> String {
    let lines: Vec<String> = lines.iter().map(Untrusted::sanitized).collect();
    quote_block(&lines).trim_end().to_owned()
}

/// The line for a workspace directory that has no record that passes.
fn no_record(name: &str, reason: &str) -> String {
    format!(
        "the workspace directory {} has no usable record: {reason}; run wd down {}, remove the directory by hand, and run wd up <URL> --identity <key> again",
        quote(name),
        escape(name)
    )
}

/// How to close a workspace whose control no longer says what it was brought up from, for the workspace named `name`.
fn closing_guidance(name: &str) -> String {
    let name = escape(name);
    format!(
        "while its container is running, run wd close {name} <instance> for each instance, then wd down {name}, neither with --force, and remove the workspace directory by hand; once the container is gone, remove the directory by hand (unpushed work is then not checked)"
    )
}

/// The lines of git's stderr with control characters escaped, since a remote can put any byte in them.
fn git_lines(f: &mut fmt::Formatter<'_>, stderr: &[u8]) -> fmt::Result {
    git_lines_up_to(f, stderr, usize::MAX)
}

/// The most detail lines that an error of `wd internal` has after its first line. The host shows the last 20 lines of what the container wrote, so the first line stays within them.
const DETAIL_LINES: usize = 15;

/// The lines of the stop that a failed rollback follows, apart from the line that says how many were left out.
const CAUSE_LINES: usize = 4;
/// The worktrees that a failed rollback lists, which the rest are counted after.
const LEFT_SHOWN: usize = 5;
/// The most characters of the line of git that says why it failed.
const REASON_CHARS: usize = 160;

/// The line that says how many detail lines were left out.
fn more_lines(hidden: usize) -> String {
    format!("and {hidden} more")
}

/// Like `git_lines`, with at most `DETAIL_LINES` lines and a line after them for the rest.
fn git_lines_capped(f: &mut fmt::Formatter<'_>, stderr: &[u8]) -> fmt::Result {
    git_lines_up_to(f, stderr, DETAIL_LINES)
}

fn git_lines_up_to(f: &mut fmt::Formatter<'_>, stderr: &[u8], limit: usize) -> fmt::Result {
    let mut shown = 0;
    let mut hidden = 0;
    for line in String::from_utf8_lossy(stderr).lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if shown == limit {
            hidden += 1;
            continue;
        }
        shown += 1;
        writeln!(f)?;
        for c in line.chars() {
            if c.is_control() {
                write!(f, "{}", c.escape_debug())?;
            } else {
                write!(f, "{c}")?;
            }
        }
    }
    if hidden > 0 {
        write!(f, "\n{}", more_lines(hidden))?;
    }
    Ok(())
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoCommand => write!(f, "missing command"),
            Error::UnknownCommand(command) => write!(f, "unknown command {command:?}"),
            Error::NoVerb => write!(f, "missing verb of wd internal"),
            Error::UnknownVerb(verb) => write!(f, "unknown verb {verb:?} of wd internal"),
            Error::Args(err) => write!(f, "{err}"),
            Error::Stdout(err) => write!(f, "cannot write to stdout: {err}"),
            Error::Unreadable { path, reason } => {
                write!(f, "cannot read {}: {reason}", show(path))
            }
            Error::Yaml { path, error } => write!(f, "{}: {error}", show(path)),
            Error::Invalid { path, problems } => {
                for (index, problem) in problems.iter().enumerate() {
                    if index > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "{}: {problem}", show(path))?;
                }
                Ok(())
            }
            Error::WrongPlace { command } => write!(
                f,
                "`wd {command}` runs only on the host, but WD_WORKSPACE is set, which marks the inside of a container; run it on the host, or unset WD_WORKSPACE if this is the host"
            ),
            Error::NotInContainer { command } => write!(
                f,
                "`wd {command}` runs only inside the container, but WD_WORKSPACE is not set, which marks the host; do not run it on the host"
            ),
            Error::BadWorkspaceVar { reason } => write!(
                f,
                "WD_WORKSPACE is not usable: {reason}; run wd down and then wd up on the host to write the generated files again"
            ),
            Error::ContainerEnv { name, reason } => write!(
                f,
                "{name} {reason}; the container was not made by wd up or its environment was changed; run wd down and then wd up on the host"
            ),
            Error::TokenSocket { socket, reason } => write!(
                f,
                "the token socket {} did not issue a token: {reason}; if the socket is gone, run wd down and then wd up on the host, otherwise check the issuer on the host",
                quote_path(socket)
            ),
            Error::NoExecutable { name, skipped } => write!(
                f,
                "no executable {name} is in PATH outside {skipped}; install it in the image of the control"
            ),
            Error::Exec { program, reason } => {
                write!(
                    f,
                    "cannot run {}: {reason}; check that it is installed in the image of the control and that this user may run it",
                    quote_path(program)
                )
            }
            Error::NoOperation => write!(
                f,
                "missing operation of the credential helper; git gives get, store or erase"
            ),
            Error::MissingArgument { what } => write!(
                f,
                "wd internal up is missing {what}; it takes <name> <SHA> <control repo> <control URL>, which wd up on the host gives"
            ),
            Error::BadArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal up is invalid: {reason}; wd up on the host gives it from workspace.yaml and the control, so run wd up again"
            ),
            Error::NameDiffers { given, workspace } => write!(
                f,
                "wd internal up was given the name {} but this container is of the workspace {} (WD_WORKSPACE); run wd down {} and then wd up {} on the host",
                quote(given),
                quote(workspace),
                escape(workspace),
                escape(workspace)
            ),
            Error::ToolsMissing { workspace, names } => {
                let names: Vec<&str> = names.to_vec();
                write!(
                    f,
                    "the tools that the image needs are missing: {}; no executable of each name is in PATH, and for gh none outside /usr/local/wd; install them in the Dockerfile or the image of the control, then run wd down {} and wd up {} on the host",
                    names.join(", "),
                    escape(workspace),
                    escape(workspace)
                )
            }
            Error::GitTooOld {
                workspace,
                printed,
                minimum,
            } => write!(
                f,
                "the container's git is too old: git --version printed {}, but wd needs git {}.{} or newer, since git worktree list --porcelain -z needs it; install a newer git in the Dockerfile or the image of the control, then run wd down {} and wd up {} on the host",
                quote(printed),
                minimum.0,
                minimum.1,
                escape(workspace),
                escape(workspace)
            ),
            Error::GitVersionUnreadable {
                workspace,
                reason,
                minimum,
            } => write!(
                f,
                "cannot read the version of the container's git: git --version {reason}; wd needs git {}.{} or newer; check the git in the Dockerfile or the image of the control, then run wd down {} and wd up {} on the host",
                minimum.0,
                minimum.1,
                escape(workspace),
                escape(workspace)
            ),
            Error::ControlOriginDiffers {
                workspace,
                expected,
                found,
            } => write!(
                f,
                "origin and the control copy on the host differ: the bare of the control has the origin {found}, but the URL that the host gave has the identifier {}; run wd up {} on the host again",
                quote(expected),
                escape(workspace)
            ),
            Error::RepoOriginDiffers {
                repo,
                expected,
                found,
            } => write!(
                f,
                "the bare repos/{}.git has the origin {found}, but the url of the repo in workspace.yaml has the identifier {}; point the url back to that repo, or save the work in the bare and remove it, and run wd up again",
                escape(repo),
                quote(expected)
            ),
            Error::BranchKept {
                repo,
                branch,
                base,
                push_makes_base,
                retry,
            } => {
                write!(
                    f,
                    "the branch {} of the repo {} is not contained in {}, so it cannot be moved to the base of the new worktree; ",
                    quote(branch),
                    quote(repo),
                    escape(base)
                )?;
                if *push_makes_base {
                    write!(
                        f,
                        "push it to origin, where it becomes the base, or rename it in repos/{}.git",
                        escape(repo)
                    )?;
                } else {
                    write!(
                        f,
                        "merge its commits into {} through a pull request, or rename it with git branch -m in repos/{}.git",
                        escape(base),
                        escape(repo)
                    )?;
                }
                write!(
                    f,
                    ", and run {retry} again; do not remove it while its commits are needed, since they are not on origin, the bare keeps no reflog, and they are lost for good"
                )
            }
            Error::BranchMoved {
                repo,
                branch,
                stderr,
                retry,
            } => {
                write!(
                    f,
                    "the branch {} of the repo {} moved while {retry} ran, so it was not moved to the base; run {retry} again",
                    quote(branch),
                    quote(repo)
                )?;
                git_lines_capped(f, stderr)
            }
            Error::BranchCheckedOut {
                repo,
                branch,
                path,
                retry,
            } => write!(
                f,
                "the branch {} of the repo {} is checked out in the worktree {}, so the new worktree cannot take it; remove or move that worktree with git worktree remove or git worktree move on repos/{}.git, and run {retry} again",
                quote(branch),
                quote(repo),
                quote_path(path),
                escape(repo)
            ),
            Error::WorktreeInTheWay {
                repo,
                path,
                reason,
                retry,
            } => write!(
                f,
                "the worktree of the repo {} cannot be made at {}, since {reason}; move what is there with git worktree move, or remove it with git worktree remove, on repos/{}.git (git worktree unlock first if it is locked), push or merge the commits that stay on its branch, and run {retry} again",
                quote(repo),
                quote_path(path),
                escape(repo)
            ),
            Error::BaseMissing { repo, branch } => write!(
                f,
                "origin of the repo {} has no branch {}, which `default_ref` of the repo names; fix `default_ref` in workspace.yaml or push the branch",
                quote(repo),
                quote(branch)
            ),
            Error::MissingOpenArgument { what } => write!(
                f,
                "wd internal open is missing {what}; it takes <instance> <purpose> [<repo>=pr:<N>...], which wd open on the host gives"
            ),
            Error::BadOpenArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal open is invalid: {reason}; wd open on the host gives it, so run wd open again with a valid one"
            ),
            Error::WorkspaceCopyMissing { path } => write!(
                f,
                "wd up has not finished, since {} is not there; run wd up on the host",
                quote_path(path)
            ),
            Error::WorkspaceCopyInvalid { path, problems } => {
                for problem in problems.iter().take(DETAIL_LINES) {
                    writeln!(f, "{}: {problem}", show(path))?;
                }
                if problems.len() > DETAIL_LINES {
                    writeln!(f, "{}", more_lines(problems.len() - DETAIL_LINES))?;
                }
                write!(f, "run wd up on the host to write it again")
            }
            Error::RefRepoUnknown { repo } => write!(
                f,
                "the repo {} of a <repo>=pr:<N> argument is not in repos of workspace.yaml; give a repo of the workspace",
                quote(repo)
            ),
            Error::RefsUnsupported { refs } => write!(
                f,
                "opening an instance at a pull request is not supported yet, but {} was given; open the instance by its name alone",
                refs.iter()
                    .take(DETAIL_LINES)
                    .map(|text| quote(text))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Error::InstanceUnreadable {
                instance,
                path,
                reason,
            } => write!(
                f,
                "the instance {} is there, but {} cannot be used: {reason}; nothing was changed, so check the instance by hand: a wd open of it may still be running, and a stopped one leaves worktrees that git worktree remove takes back on each repos/<repo>.git, before you remove instances/{} when it holds nothing that you need",
                quote(instance),
                quote_path(path),
                escape(instance)
            ),
            Error::RefsDiffer {
                instance,
                requested,
                recorded,
            } => {
                let show = |refs: &[String]| {
                    if refs.is_empty() {
                        "none".to_owned()
                    } else {
                        refs.iter()
                            .take(DETAIL_LINES)
                            .map(|text| quote(text))
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                };
                write!(
                    f,
                    "the instance {} is open with other refs than the ones that were asked for; asked for: {}; recorded in instance.lock: {}; open it with the recorded refs, or close it first",
                    quote(instance),
                    show(requested),
                    show(recorded)
                )
            }
            Error::InstanceClaimed { instance, path } => write!(
                f,
                "{} was made by another run while this one began, so nothing was changed; if no other wd open of the instance {} is running, check what is there and run wd open again",
                quote_path(path),
                quote(instance)
            ),
            Error::BareMissing { repo, path } => write!(
                f,
                "the bare of the repo {} is not there, since {} does not exist; run wd up on the host",
                quote(repo),
                quote_path(path)
            ),
            Error::OpenBlocked { instance, problems } => {
                write!(
                    f,
                    "{} repos stop opening the instance {}, so nothing was made:",
                    problems.len(),
                    quote(instance)
                )?;
                for problem in problems.iter().take(DETAIL_LINES) {
                    write!(f, "\n{}", problem.first_line())?;
                }
                if problems.len() > DETAIL_LINES {
                    write!(f, "\n{}", more_lines(problems.len() - DETAIL_LINES))?;
                }
                Ok(())
            }
            Error::TemplatesMissing { path } => write!(
                f,
                "the feature's templates are missing, since {} does not exist; install the wd feature in the image again",
                quote_path(path)
            ),
            Error::KitEntry { path, what } => write!(
                f,
                "{} is {what}, but wd copies only regular files and directories from the kit; fix the files of the wd feature in the image",
                quote_path(path)
            ),
            Error::KitFileTooLarge { path, size, limit } => write!(
                f,
                "{} is {size} bytes, over the limit of {limit} bytes of a file of the kit; fix the files of the wd feature in the image",
                quote_path(path)
            ),
            Error::KitConflict { path } => write!(
                f,
                "{} is in the templates, but .claude/skills is made from the skills of the kit; fix the files of the wd feature in the image",
                quote_path(path)
            ),
            Error::KitPurposePlaceholder { path } => write!(
                f,
                "{} has the placeholder {{{{purpose}}}}, but the purpose is written only to CLAUDE.md, since the purpose can come from a title that anyone writes and the files of .claude/ are settings and scripts; fix the files of the wd feature in the image",
                quote_path(path)
            ),
            Error::ClockUnusable => write!(
                f,
                "the clock of the container gives no time between 1970 and 9999 for instance.lock; set the clock"
            ),
            Error::RollbackFailed {
                cause,
                worktrees,
                dir,
                dir_failure,
            } => {
                let text = cause.to_string();
                let lines: Vec<&str> = text.lines().collect();
                let shown: Vec<&str> = lines.iter().take(CAUSE_LINES).copied().collect();
                write!(f, "{}", shown.join("\n"))?;
                if lines.len() > CAUSE_LINES {
                    write!(f, "\n{}", more_lines(lines.len() - CAUSE_LINES))?;
                }
                write!(
                    f,
                    "\nthe instance could not be taken back completely, so remove what is left by hand:"
                )?;
                for left in worktrees.iter().take(LEFT_SHOWN) {
                    write!(
                        f,
                        "\ngit -C {} worktree remove --force {}  # it failed: {}",
                        shell_word(&left.bare.to_string_lossy()),
                        shell_word(&left.path.to_string_lossy()),
                        escape(&left.reason)
                    )?;
                }
                if worktrees.len() > LEFT_SHOWN {
                    write!(f, "\n{}", more_lines(worktrees.len() - LEFT_SHOWN))?;
                }
                write!(
                    f,
                    "\nthen, when nothing in it is needed, rm -r {}",
                    shell_word(&dir.to_string_lossy())
                )?;
                if let Some(reason) = dir_failure {
                    write!(f, "  # it could not be removed: {}", escape(reason))?;
                }
                Ok(())
            }
            Error::UnsavedWork {
                dirty,
                unpushed,
                worktrees,
                worktrees_removed,
            } => {
                let outcome = if *worktrees_removed {
                    "so the bares of them are not removed, although the worktrees of the instances that had no change are removed already"
                } else {
                    "so they are not removed"
                };
                write!(
                    f,
                    "there is work that is not saved, or a worktree that wd does not remove, in repos that workspace.yaml does not have any more, {outcome}; save the work or push it, remove the worktrees, and run wd up again"
                )?;
                let lines = dirty
                    .iter()
                    .map(|(repo, instance)| {
                        format!(
                            "the worktree of the repo {} in the instance {} has changes",
                            quote(repo),
                            quote(instance)
                        )
                    })
                    .chain(unpushed.iter().map(|repo| {
                        format!(
                            "the repo {} has commits that origin does not have",
                            quote(repo)
                        )
                    }))
                    .chain(worktrees.iter().map(|(repo, path)| {
                        format!(
                            "the repo {} has the worktree {}, which wd does not remove",
                            quote(repo),
                            quote_path(path)
                        )
                    }));
                for line in lines.clone().take(DETAIL_LINES) {
                    write!(f, "\n{line}")?;
                }
                let hidden = lines.count().saturating_sub(DETAIL_LINES);
                if hidden > 0 {
                    write!(f, "\n{}", more_lines(hidden))?;
                }
                Ok(())
            }
            Error::CommitMissing { workspace, sha } => write!(
                f,
                "origin and the control copy on the host differ: the commit {} is not in the bare of the control after the fetch; run wd up {} on the host again",
                quote(sha),
                escape(workspace)
            ),
            Error::FetchFailed { repo, url, stderr } => {
                write!(
                    f,
                    "cannot reach origin of the repo {}, {}; check the network and the credentials",
                    quote(repo),
                    quote(url)
                )?;
                git_lines_capped(f, stderr)
            }
            Error::BareGit {
                command,
                path,
                status,
                stderr,
                retry,
            } => {
                write!(
                    f,
                    "git {command} failed in {} with {status}; check the repo and run {retry} again",
                    quote_path(path)
                )?;
                git_lines_capped(f, stderr)
            }
            Error::WorkspaceYamlUnreadable { sha, reason } => write!(
                f,
                "workspace.yaml at the commit {} of the control cannot be used: {reason}; fix it in the control, merge it, and run wd up on the host",
                quote(sha)
            ),
            Error::WorkspaceInvalid { sha, problems } => {
                for problem in problems.iter().take(DETAIL_LINES) {
                    writeln!(
                        f,
                        "workspace.yaml at the commit {} of the control: {problem}",
                        quote(sha)
                    )?;
                }
                if problems.len() > DETAIL_LINES {
                    writeln!(f, "{}", more_lines(problems.len() - DETAIL_LINES))?;
                }
                write!(
                    f,
                    "fix workspace.yaml in the control, merge it, and run wd up on the host"
                )
            }
            Error::WorkspaceDiffers { sha, reason } => write!(
                f,
                "workspace.yaml at the commit {} of the control is not the one that wd internal up was given: {reason}; run wd up on the host again",
                quote(sha)
            ),
            Error::SocketGone {
                workspace,
                socket,
                reason,
            } => write!(
                f,
                "the token socket {} is no longer valid: {reason}; run wd down {} and then wd up {} on the host",
                quote_path(socket),
                escape(workspace),
                escape(workspace)
            ),
            Error::Stdin(err) => write!(f, "cannot read standard input: {err}"),
            Error::ProtectedPush { remote, branch } => write!(
                f,
                "refusing to push to the branch {} of {}, which origin/HEAD points to; push a branch of your own and open a pull request",
                quote(branch),
                quote(remote)
            ),
            Error::ProtectedUnknown { reason } => write!(
                f,
                "cannot tell the protected branch, so no push is allowed: {reason}"
            ),
            Error::PushLine { line } => write!(
                f,
                "git gave the pre-push hook the line {}, which is not <local ref> <local SHA> <remote ref> <remote SHA>",
                quote(line)
            ),
            Error::Repeated { option } => {
                write!(f, "{option} is given more than once; give it once")
            }
            Error::NotUtf8 { what, value } => write!(
                f,
                "{what} {} is not valid UTF-8",
                quote(&value.to_string_lossy())
            ),
            Error::MissingRootFlag => write!(
                f,
                "wd init needs --root <dir>; give the absolute path of the directory where wd keeps controls/ and workspaces/"
            ),
            Error::RootNotAbsolute { from, value } => write!(
                f,
                "the root {} from {from} is not an absolute path; give a path that starts with \"/\"",
                quote(value)
            ),
            Error::RootControlChar { from, value } => write!(
                f,
                "the root {} from {from} has a control character; choose a path without one",
                quote(value)
            ),
            Error::RootDotDot {
                from,
                value,
                resolved,
            } => write!(
                f,
                "the root {} from {from} must not contain \"..\"; set it to the resolved path {} in WD_ROOT or `root` of config.yaml",
                quote(value),
                quote_path(resolved)
            ),
            Error::RootInGit { root, found } => write!(
                f,
                "the root {} is inside a git working tree, since {} exists; remove that .git or choose a root outside any git working tree",
                quote_path(root),
                quote_path(found)
            ),
            Error::Filesystem {
                action,
                path,
                reason,
            } => write!(f, "cannot {action} {}: {reason}", quote_path(path)),
            Error::Symlink { path } => write!(
                f,
                "{} is a symlink, which wd does not follow; check where it points and remove it by hand",
                quote_path(path)
            ),
            Error::NotDir { path } => write!(
                f,
                "{} is not a directory; check what it is and remove it by hand",
                quote_path(path)
            ),
            Error::HomeUnset => write!(
                f,
                "HOME is not set to an absolute path, so wd cannot find ~/.config/wd; set HOME"
            ),
            Error::RootConflict {
                config,
                recorded,
                given,
                resolved,
            } => {
                write!(
                    f,
                    "{} records the root {}, but --root gives {}",
                    quote_path(config),
                    quote(recorded),
                    quote(given)
                )?;
                if let Some(resolved) = resolved {
                    write!(f, ", which resolves to {}", quote(resolved))?;
                }
                write!(
                    f,
                    "; nothing was written; to change the root, edit {} yourself",
                    quote_path(config)
                )
            }
            Error::RootUndecided { config } => write!(
                f,
                "the root is not decided: WD_ROOT is not set and {} does not exist; run wd init --root <dir>",
                quote_path(config)
            ),
            Error::RootMissing { root, from } => write!(
                f,
                "the root {} from {from} does not exist; run wd init --root {}",
                quote_path(root),
                quote_path(root)
            ),
            Error::MissingTarget => write!(
                f,
                "wd up needs the URL of a control or the name of a workspace: wd up <URL> --identity <key>"
            ),
            Error::NeitherUrlNorName {
                arg,
                url_reason,
                name_reason,
            } => write!(
                f,
                "{} is neither the URL of a control nor the name of a workspace\nas a URL: {url_reason}\nas a name: {name_reason}",
                quote(arg)
            ),
            Error::IdentityRequired { url } => write!(
                f,
                "wd up {} brings up a new workspace, so it needs --identity <key>; choose a key under `identities` in ~/.config/wd/identities.yaml",
                quote(url)
            ),
            Error::BadIdentity { reason } => write!(f, "--identity is invalid: {reason}"),
            Error::Precheck(lines) => write!(f, "{}", lines.join("\n")),
            Error::GitSpawn { reason } => {
                write!(f, "cannot run git: {reason}; install git 2.32 or newer")
            }
            Error::GitFailed {
                command,
                path,
                status,
                stderr,
            } => {
                write!(
                    f,
                    "git {command} failed for {} with {status}; remove {} and run wd up again",
                    quote_path(path),
                    quote_path(path)
                )?;
                git_lines(f, stderr)
            }
            Error::Unreachable { url, stderr } => {
                write!(
                    f,
                    "cannot reach the control {}; check the network and the credentials, and for a github-app identity that the GitHub App is installed on that repository",
                    quote(url)
                )?;
                git_lines(f, stderr)
            }
            Error::OriginEmpty { url } => write!(
                f,
                "origin of the control {} has no branches; in your clone of the control, write workspace.yaml with wd set, then commit and push it",
                quote(url)
            ),
            Error::NoWorkspaceYaml {
                url,
                head_resolved,
                branches,
                brought_up_as,
            } => {
                if *head_resolved {
                    write!(
                        f,
                        "workspace.yaml is not at origin/HEAD of the control {}",
                        quote(url)
                    )?;
                } else {
                    write!(
                        f,
                        "origin/HEAD of the control {} does not lead to a commit, so workspace.yaml cannot be read from the default branch",
                        quote(url)
                    )?;
                }
                if branches.is_empty() {
                    write!(
                        f,
                        ", and no branch has it; in your clone of the control, write workspace.yaml with wd set, then commit and push it to the default branch"
                    )?;
                } else {
                    let names: Vec<String> = branches.iter().map(|b| quote(b)).collect();
                    write!(
                        f,
                        ", but the branches {} have it; merge the pull request that brings it to the default branch",
                        names.join(", ")
                    )?;
                }
                if let Some(workspace) = brought_up_as {
                    write!(
                        f,
                        "\nto close the workspace {} that was brought up from this control instead: {}",
                        quote(workspace),
                        closing_guidance(workspace)
                    )?;
                }
                Ok(())
            }
            Error::WorkspaceYamlMode { url, mode } => write!(
                f,
                "workspace.yaml at origin/HEAD of the control {} does not pass validate, since it is not a regular file but has the mode {}; in your clone of the control, make it a regular file that is not executable, then commit and push it",
                quote(url),
                escape(mode)
            ),
            Error::ControlWorkspace { url, problems } => {
                for problem in problems {
                    writeln!(
                        f,
                        "workspace.yaml at origin/HEAD of the control {}: {problem}",
                        quote(url)
                    )?;
                }
                write!(
                    f,
                    "fix workspace.yaml in your clone of the control, then commit and push it"
                )
            }
            Error::WorkspaceScan { broken, bad_names } => {
                for (name, reason) in broken {
                    writeln!(f, "{}", no_record(name, reason))?;
                }
                for name in bad_names {
                    writeln!(
                        f,
                        "{} in workspaces/ is not named as a workspace; remove it by hand",
                        quote(name)
                    )?;
                }
                write!(
                    f,
                    "wd up with a URL stops until these are fixed, since it must read every workspace to know whether the control is already brought up"
                )
            }
            Error::BadName { reason } => write!(f, "--name is invalid: {reason}"),
            Error::NameWithName => write!(
                f,
                "--name is only for wd up with a URL, since a workspace that wd up names already has its name; remove --name"
            ),
            Error::NotMaterialized { name } => write!(
                f,
                "the workspace {} is not brought up on this host; run wd up <URL> --identity <key> first",
                quote(name)
            ),
            Error::NoRecord { name, reason } => write!(f, "{}", no_record(name, reason)),
            Error::IdentityChanged {
                recorded,
                given,
                made_with,
                recreate,
            } => {
                let made_with: Vec<String> = made_with.iter().map(|name| quote(name)).collect();
                write!(
                    f,
                    "the identity of the workspace {} is now {} instead of {}, and the record is rewritten, but its container was made with {}; it must be recreated: run wd down {} and then wd up {}",
                    quote(&recreate.name),
                    quote(given),
                    quote(recorded),
                    made_with.join(" and "),
                    escape(&recreate.name),
                    escape(&recreate.name)
                )?;
                recreate.show(f)
            }
            Error::Differs { recreate } => {
                if recreate.running {
                    write!(
                        f,
                        "the running container of the workspace {} differs from the generated files, so it must be recreated: run wd down {} and then wd up {}",
                        quote(&recreate.name),
                        escape(&recreate.name),
                        escape(&recreate.name)
                    )?;
                } else {
                    write!(
                        f,
                        "the workspace {} has a stopped container that differs from the generated files, so it must be recreated: run wd down {} and then wd up {}",
                        quote(&recreate.name),
                        escape(&recreate.name),
                        escape(&recreate.name)
                    )?;
                }
                recreate.show(f)
            }
            Error::ContainerRecordBroken { name, containers } => {
                let mut labels: Vec<&str> = Vec::new();
                for (_, label) in containers {
                    if !labels.contains(label) {
                        labels.push(label);
                    }
                }
                write!(
                    f,
                    "the record on these containers of the workspace {} is broken; for each, the first label that fails:",
                    quote(name)
                )?;
                for label in labels {
                    let ids: Vec<Untrusted> = containers
                        .iter()
                        .filter(|(_, own)| *own == label)
                        .map(|(id, _)| id.clone())
                        .collect();
                    write!(f, "\n{label} is missing or malformed in:\n{}", block(&ids))?;
                }
                write!(
                    f,
                    "\nrun wd down {} --force, and then wd up {}",
                    escape(name),
                    escape(name)
                )
            }
            Error::DevcontainerSpawn { command, reason } => write!(
                f,
                "cannot run {command}: {reason}; check the installation of the devcontainer CLI"
            ),
            Error::DevcontainerUp {
                name,
                status,
                stderr,
                stderr_cut,
                result,
            } => {
                let shows = if stderr.is_empty() && result.is_empty() {
                    ""
                } else {
                    " that its output below shows"
                };
                write!(
                    f,
                    "devcontainer up failed with {status}, so the container of the workspace {} may not run; the generated files stay, so fix the cause{shows} and run wd up {} again",
                    quote(name),
                    escape(name)
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits standard error:\n{}", block(stderr))?;
                    if *stderr_cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                if !result.is_empty() {
                    write!(f, "\nits result:\n{}", block(result))?;
                }
                Ok(())
            }
            Error::InternalUp {
                name,
                status,
                stderr,
                stderr_cut,
                stdout,
            } => {
                let shows = if stderr.is_empty() && stdout.is_empty() {
                    ""
                } else {
                    " that its output below shows"
                };
                write!(
                    f,
                    "wd internal up failed with {status} in the container of the workspace {}, so the repos in it are not set up; the container keeps running, so fix the cause{shows} and run wd up {} again",
                    quote(name),
                    escape(name)
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits standard error:\n{}", block(stderr))?;
                    if *stderr_cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                if !stdout.is_empty() {
                    write!(f, "\nits standard output:\n{}", block(stdout))?;
                }
                Ok(())
            }
            Error::DockerSpawn { reason } => write!(
                f,
                "cannot run docker to list the containers: {reason}; install docker"
            ),
            Error::DockerFailed { status, stderr } => {
                write!(
                    f,
                    "docker ps failed with {status}; check that docker is running and that this user can use it"
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits message:\n{}", block(stderr))?;
                }
                Ok(())
            }
            Error::DockerOutput { command, lines } => write!(
                f,
                "docker {command} printed lines that wd cannot read; its output:\n{}",
                block(lines)
            ),
            Error::OtherPlace {
                name,
                expected,
                containers,
                new,
            } => {
                let (with_dir, without_dir): (Vec<_>, Vec<_>) =
                    containers.iter().partition(|(_, dir)| !dir.is(""));
                let with_dir: Vec<Untrusted> = with_dir
                    .into_iter()
                    .map(|(id, dir)| {
                        Untrusted::new(format!("{} {}", id.sanitized(), dir.sanitized()))
                    })
                    .collect();
                let without_dir: Vec<Untrusted> =
                    without_dir.into_iter().map(|(id, _)| id.clone()).collect();
                let mut sections = Vec::new();
                if !with_dir.is_empty() {
                    sections.push(format!(
                        "the containers and their working directories:\n{}",
                        block(&with_dir)
                    ));
                }
                if !without_dir.is_empty() {
                    sections.push(format!(
                        "the containers without the working directory label:\n{}",
                        block(&without_dir)
                    ));
                }
                writeln!(
                    f,
                    "a workspace in another place exists with the same name: the compose project wd-{} has containers whose working directory is not {}; {}",
                    escape(name),
                    quote(expected),
                    sections.join("\n")
                )?;
                if *new {
                    write!(
                        f,
                        "choose another name for the new workspace with --name <name>"
                    )
                } else {
                    write!(
                        f,
                        "run wd down {} in the root of that workspace, and remove its directory by hand",
                        escape(name)
                    )
                }
            }
            Error::UrlForName { command, arg } => write!(
                f,
                "wd {command} points to a workspace by its name, and {} is a URL; give the name that the workspace was brought up as",
                quote(arg)
            ),
            Error::MissingName { command, usage } => {
                write!(f, "wd {command} needs the name of a workspace: {usage}")
            }
            Error::OpenNoInstance => write!(
                f,
                "wd open needs the name of an instance or a reference: wd open <name> <instance>"
            ),
            Error::OpenReference { arg } => write!(
                f,
                "{} is a reference to an issue or a pull request, which wd open does not support yet; give the name of the instance instead: wd open <name> <instance>",
                quote(arg)
            ),
            Error::OpenManyNames { names } => {
                let names: Vec<String> = names.iter().map(|name| quote(name)).collect();
                write!(
                    f,
                    "wd open takes one instance name, but it was given {}; give one: wd open <name> <instance>",
                    names.join(", ")
                )
            }
            Error::BadInstanceName { reason } => {
                write!(f, "the instance name is invalid: {reason}")
            }
            Error::NoRunningContainer { name } => write!(
                f,
                "the workspace {} has no running container of this root; run wd up {} first, which wd open does not do for you",
                quote(name),
                escape(name)
            ),
            Error::NotLoggedIn {
                name,
                status,
                login,
                stderr,
                stderr_cut,
                stdout,
            } => {
                write!(
                    f,
                    "Claude is not logged in in the container of the workspace {}: claude auth status ended with {status}; log in by hand with: {login}",
                    quote(name)
                )?;
                write_output(f, stderr, *stderr_cut, stdout)
            }
            Error::ClaudeCheckFailed {
                name,
                status,
                stderr,
                stderr_cut,
                stdout,
            } => {
                write!(
                    f,
                    "claude auth status could not run in the container of the workspace {} and ended with {status}, so it is unknown whether Claude is logged in; fix the cause that its output shows and run wd open again",
                    quote(name)
                )?;
                write_output(f, stderr, *stderr_cut, stdout)
            }
            Error::InternalOpen {
                workspace,
                instance,
                status,
                stderr,
                stderr_cut,
                stdout,
            } => {
                let shows = if stderr.is_empty() && stdout.is_empty() {
                    ""
                } else {
                    " that its output below shows"
                };
                write!(
                    f,
                    "wd internal open failed with {status} in the container of the workspace {}, so the instance {} is not opened; fix the cause{shows} and run wd open {} {} again",
                    quote(workspace),
                    quote(instance),
                    escape(workspace),
                    escape(instance)
                )?;
                write_output(f, stderr, *stderr_cut, stdout)
            }
            Error::TmuxFailed {
                what,
                session,
                status,
                stderr,
                stderr_cut,
            } => {
                write!(
                    f,
                    "tmux {what} for the session {} failed with {status} in the container",
                    quote(session)
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits standard error:\n{}", block(stderr))?;
                    if *stderr_cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                Ok(())
            }
            Error::ClaudeExited { session, tail, cut } => {
                write!(
                    f,
                    "claude exited right after starting, so the session {} is gone; run wd open again",
                    quote(session)
                )?;
                if !tail.is_empty() {
                    write!(f, "\nthe end of the last screen:\n{}", block(tail))?;
                    if *cut {
                        write!(f, "\n{TAIL_CUT}")?;
                    }
                }
                Ok(())
            }
            Error::TrustNotApproved { session, attach } => write!(
                f,
                "Claude Code asks whether to trust the folder in the session {} and wd could not approve it; approve it by hand in the session: {attach}",
                quote(session)
            ),
            Error::FirstRunStuck {
                session,
                tail,
                cut,
                attach,
            } => {
                write!(
                    f,
                    "Claude Code shows a screen in the session {} that wd cannot get past; go through it by hand in the session: {attach}",
                    quote(session)
                )?;
                write!(f, "\nthe end of the screen:\n{}", block(tail))?;
                if *cut {
                    write!(f, "\n{TAIL_CUT}")?;
                }
                Ok(())
            }
            Error::DockerRemove {
                command,
                id,
                reason,
                stderr,
            } => {
                write!(
                    f,
                    "docker {command} of the container {} failed: {reason}; the containers before it are removed, so fix the cause and run wd down again",
                    id.sanitized()
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits message:\n{}", block(stderr))?;
                }
                Ok(())
            }
            Error::DownChanged {
                name,
                containers,
                enter,
            } => write!(
                f,
                "the containers of the workspace {} that are not stopped were made from other generated files than the current ones, and without asking the container wd cannot tell whether the repos that the new files drop hold work that is not saved; check in the container that the work is saved, with: {enter}, then run wd down {} again, or with --force to remove them without that check; the containers:\n{}",
                quote(name),
                escape(name),
                block(containers)
            ),
            Error::DockerNetwork {
                command,
                reason,
                stderr,
            } => {
                write!(
                    f,
                    "docker {command} failed: {reason}; what wd down removed before stays removed, so fix the cause and run wd down again"
                )?;
                if !stderr.is_empty() {
                    write!(f, "\nits message:\n{}", block(stderr))?;
                }
                Ok(())
            }
            Error::NetworkDiffers {
                name,
                workspace,
                labels,
            } => {
                let lines: Vec<String> = labels
                    .iter()
                    .map(|diff| {
                        format!(
                            "{} {}: the network has {}, the record has {}",
                            diff.id.sanitized(),
                            diff.label,
                            quote(&diff.network.sanitized()),
                            quote(&diff.record)
                        )
                    })
                    .collect();
                write!(
                    f,
                    "the network {} differs from the record, so down stops and leaves it; make sure that no container is connected to it, remove it by hand with docker network rm, and run wd up {} again; the labels that differ:\n{}",
                    quote(name),
                    escape(workspace),
                    quote_block(&lines).trim_end()
                )
            }
            Error::NetworkInUse { name, containers } => write!(
                f,
                "containers are connected to the network {}, so it stays; stop and remove them, and run wd down again; the containers:\n{}",
                quote(name),
                block(containers)
            ),
            Error::ControlCopyMissing { name, control } => write!(
                f,
                "the control copy of the workspace {} is missing, so wd up cannot fetch the control {}; give the control's URL again: wd up <URL>",
                quote(name),
                quote(control)
            ),
            Error::AlreadyMaterialized { name } => write!(
                f,
                "the control is already brought up as {}; run wd up without --name, or with --name {}",
                quote(name),
                escape(name)
            ),
            Error::NameChanged { recorded, current } => write!(
                f,
                "`name` of workspace.yaml is now {} but the workspace was brought up as {}; restore the name with a pull request to the control, or close the workspace and bring it up again: {}, and then run wd up <URL> --identity <key>",
                quote(current),
                quote(recorded),
                closing_guidance(recorded)
            ),
            Error::NameTaken { name, control } => write!(
                f,
                "the workspace name {} is used by the workspace of the control {}; choose another name with --name <name>",
                quote(name),
                quote(control)
            ),
            Error::DevcontainerEntry {
                workspace,
                path,
                what,
            } => write!(
                f,
                "{} is {what}, so wd neither reads nor writes under .devcontainer/ of the workspace {}; check what is in it, run wd down {}, remove the workspace directory by hand and run wd up <URL> --identity <key> again",
                quote_path(path),
                quote(workspace),
                escape(workspace)
            ),
            Error::SocketPath { path } => write!(
                f,
                "the token socket path {} has a control character, a line separator or a colon, which compose.yaml cannot hold in the source of a volume; set XDG_RUNTIME_DIR to a directory whose path has neither",
                quote(path)
            ),
            Error::ControlDevcontainerJson { url, problems } => {
                for problem in problems {
                    writeln!(
                        f,
                        ".devcontainer/devcontainer.json at origin/HEAD of the control {}: {problem}",
                        quote(url)
                    )?;
                }
                write!(
                    f,
                    "fix .devcontainer/devcontainer.json in the default branch of the control, with a pull request"
                )
            }
            Error::DevcontainerTree { url, problem } => {
                let url = quote(url);
                match problem {
                    Problem::Missing => write!(
                        f,
                        ".devcontainer/devcontainer.json is not at origin/HEAD of the control {url}; add it to the default branch of the control with a pull request"
                    ),
                    Problem::NotDirectory { mode } => write!(
                        f,
                        ".devcontainer at origin/HEAD of the control {url} is not a directory but has the mode {}; replace it with a directory that holds devcontainer.json, with a pull request to the default branch of the control",
                        escape(mode)
                    ),
                    Problem::Mode { path, mode } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} has the mode {}, but wd copies only regular files, whose modes are 100644 and 100755 (120000 is a symlink and 160000 a submodule); make it a regular file or remove it",
                        quote(path),
                        escape(mode)
                    ),
                    Problem::Path { path, reason } => write!(
                        f,
                        "the path {} at origin/HEAD of the control {url} cannot be copied, since {reason}; a path has no empty component, no \".\" or \"..\" component, no \".git\" component in any case, only UTF-8 and no control character; rename it",
                        quote(path)
                    ),
                    Problem::TooManyFiles { path } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} is the file after the limit of {} files under .devcontainer; reduce the files, without counting devcontainer-lock.json",
                        quote(path),
                        devcontainer::MAX_FILES
                    ),
                    Problem::TooLarge { path, total } => write!(
                        f,
                        "the files under .devcontainer at origin/HEAD of the control {url} come to {total} bytes with {}, over the limit of {} bytes (16 MiB); reduce them, without counting devcontainer-lock.json",
                        quote(path),
                        devcontainer::MAX_TOTAL
                    ),
                    Problem::JsonTooLarge { size } => write!(
                        f,
                        ".devcontainer/devcontainer.json at origin/HEAD of the control {url} is {size} bytes, over the limit of {} bytes (1 MiB); reduce it",
                        devcontainer::MAX_JSON
                    ),
                    Problem::ComposeYaml { path } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} overlaps with .devcontainer/compose.yaml, the file that wd writes; remove it or rename it",
                        quote(path)
                    ),
                    Problem::LockDirectory { path } => write!(
                        f,
                        "{} at origin/HEAD of the control {url} is under a directory named devcontainer-lock.json, but that name is for the file that the devcontainer CLI writes; remove the directory or rename it",
                        quote(path)
                    ),
                }
            }
            Error::ControlMismatch {
                url,
                url_id,
                control,
                control_url,
                control_id,
            } => write!(
                f,
                "`control` of workspace.yaml at origin/HEAD of {} names {}, whose url {} gives the identifier {}, but the URL given to wd up gives {}; fix `control` or that url in your clone of the control, or give wd up the URL of the control",
                quote(url),
                quote(control),
                quote(control_url),
                quote(control_id),
                quote(url_id)
            ),
        }
    }
}

impl From<lexopt::Error> for Error {
    fn from(err: lexopt::Error) -> Self {
        Error::Args(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_lines_keep_quotes_and_escape_control_characters() {
        let err = Error::Unreachable {
            url: "https://github.com/o/r".to_owned(),
            stderr: b"fatal: 'x' \x1b[31mred\n\nremote: done  \n".to_vec(),
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(lines, ["fatal: 'x' \\u{1b}[31mred", "remote: done"]);
    }

    #[test]
    fn the_git_lines_of_an_error_of_internal_up_are_cut_to_fifteen_and_the_rest_is_counted() {
        let many: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let fifteen: String = (0..15).map(|n| format!("line {n}\n")).collect();
        let fetch = |stderr: &str| Error::FetchFailed {
            repo: "app".to_owned(),
            url: "https://github.com/o/r".to_owned(),
            stderr: stderr.as_bytes().to_vec(),
        };
        let git = |stderr: &str| Error::BareGit {
            command: "fetch",
            path: PathBuf::from("/r"),
            status: "exit status: 1".to_owned(),
            stderr: stderr.as_bytes().to_vec(),
            retry: "wd up",
        };
        for make in [fetch, git] {
            let text = make(&many).to_string();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 17, "{text}");
            assert_eq!(&lines[1..3], ["line 0", "line 1"]);
            assert_eq!(&lines[15..], ["line 14", "and 25 more"]);
            let text = make(&fifteen).to_string();
            assert_eq!(text.lines().count(), 16, "{text}");
            assert!(!text.contains("more"), "{text}");
        }
    }

    fn left(repo: &str, reason: &str) -> LeftWorktree {
        LeftWorktree {
            bare: PathBuf::from(format!("/ws/repos/{repo}.git")),
            path: PathBuf::from(format!("/ws/instances/work/repos/{repo}")),
            reason: reason.to_owned(),
        }
    }

    fn fetch_failure(lines: usize) -> Error {
        let stderr: String = (0..lines).map(|n| format!("line {n}\n")).collect();
        Error::FetchFailed {
            repo: "app".to_owned(),
            url: "https://github.com/o/r".to_owned(),
            stderr: stderr.into_bytes(),
        }
    }

    #[test]
    fn a_stop_of_internal_open_that_could_not_be_taken_back_stays_well_within_the_detail_lines() {
        let err = Error::RollbackFailed {
            cause: Box::new(fetch_failure(40)),
            worktrees: (0..9)
                .map(|n| left(&format!("r{n}"), "fatal: no"))
                .collect(),
            dir: PathBuf::from("/ws/instances/work"),
            dir_failure: None,
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() <= 13, "{text}");
        assert!(lines[0].starts_with("cannot reach origin of the repo"));
        assert_eq!(&lines[1..4], ["line 0", "line 1", "line 2"]);
        assert_eq!(lines[4], "and 13 more");
        assert!(lines[5].contains("taken back"), "{text}");
        assert_eq!(
            lines[6],
            "git -C /ws/repos/r0.git worktree remove --force /ws/instances/work/repos/r0  # it failed: fatal: no"
        );
        assert_eq!(
            lines[10],
            "git -C /ws/repos/r4.git worktree remove --force /ws/instances/work/repos/r4  # it failed: fatal: no"
        );
        assert_eq!(
            &lines[11..],
            [
                "and 4 more",
                "then, when nothing in it is needed, rm -r /ws/instances/work"
            ]
        );
    }

    #[test]
    fn a_rollback_that_could_only_not_remove_the_directory_says_why_and_how() {
        let err = Error::RollbackFailed {
            cause: Box::new(Error::ClockUnusable),
            worktrees: Vec::new(),
            dir: PathBuf::from("/ws/instances/my work"),
            dir_failure: Some("permission denied".to_owned()),
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!(
            lines[2],
            "then, when nothing in it is needed, rm -r '/ws/instances/my work'  # it could not be removed: permission denied"
        );
    }

    #[test]
    fn the_reason_of_a_failed_git_call_is_its_first_line_trimmed() {
        let git = |stderr: &str| Error::BareGit {
            command: "worktree remove",
            path: PathBuf::from("/r"),
            status: "exit status: 128".to_owned(),
            stderr: stderr.as_bytes().to_vec(),
            retry: "wd open",
        };
        assert_eq!(git("\n  fatal: locked  \nmore\n").reason(), "fatal: locked");
        assert_eq!(git("").reason(), "exit status: 128");
        assert!(Error::ClockUnusable.reason().starts_with("the clock"));
    }

    #[test]
    fn several_repos_that_stop_an_open_are_named_one_per_line_and_counted_after_fifteen() {
        let problem = |n: usize| Error::BaseMissing {
            repo: format!("r{n}"),
            branch: "gone".to_owned(),
        };
        let err = Error::OpenBlocked {
            instance: "work".to_owned(),
            problems: (0..20).map(problem).collect(),
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 17, "{text}");
        assert!(lines[0].starts_with("20 repos stop opening the instance \"work\""));
        assert!(lines[1].contains("\"r0\""));
        assert_eq!(lines[16], "and 5 more");
    }

    #[test]
    fn the_two_messages_that_say_how_to_close_a_workspace_give_the_same_steps() {
        let steps = closing_guidance("demo");
        let renamed = Error::NameChanged {
            recorded: "demo".to_owned(),
            current: "other".to_owned(),
        };
        let no_yaml = Error::NoWorkspaceYaml {
            url: "https://github.com/o/r".to_owned(),
            head_resolved: true,
            branches: Vec::new(),
            brought_up_as: Some("demo".to_owned()),
        };
        for err in [renamed, no_yaml] {
            assert!(err.to_string().contains(&steps), "{err}");
        }
    }
}
