use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::control::devcontainer::{self, Problem};
use crate::fs::{DirError, ReadError, WriteError};
use crate::output::{
    CLIP, TAIL_CUT, Untrusted, clip, escape, fit, fit_lines, quote, quote_block, shell_word,
};
use crate::root;
use crate::yaml;

/// The containers that must be recreated, and how to look inside the running ones first.
#[derive(Debug)]
pub struct Recreate {
    pub name: String,
    /// Whether a container is not stopped, which `paused` and `restarting` are not either.
    pub running: bool,
    /// Whether a container is in the state `running`, so that `devcontainer exec` can enter it.
    pub enter: bool,
    /// The ID and the state of each container.
    pub containers: Vec<(Untrusted, Untrusted)>,
    /// The `--workspace-folder` and the `--config` of the devcontainer CLI for the workspace.
    pub folder: String,
    pub config: String,
}

/// What a stop of a tmux command in the container says to do next.
#[derive(Debug)]
pub struct TmuxNext {
    pub workspace: String,
    pub instance: String,
    /// The command lines that attach to the session and that end it, when the session may still run.
    pub running: Option<(String, String)>,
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

/// A workspace whose control no longer says what it was brought up from, which a message tells how to close by hand.
#[derive(Debug)]
pub struct Closing {
    /// The call name, which `wd down` takes.
    pub name: String,
    /// The directory of the generated files, which compose records on the containers as their working directory.
    pub workdir: String,
    /// The command line that enters the container of the workspace.
    pub enter: String,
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
        names: Vec<&'static str>,
    },
    /// The git of the container is older than the oldest that wd runs.
    GitTooOld {
        /// The first line that `git --version` printed.
        printed: String,
        minimum: (u32, u32),
    },
    /// What `git --version` of the container gave cannot be read as a version.
    GitVersionUnreadable {
        reason: String,
        minimum: (u32, u32),
    },
    /// The `remote.origin.url` of the bare of the control gives another identifier than the URL of the host.
    ControlOriginDiffers {
        /// The repo of the control, whose bare it is.
        repo: String,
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
        /// Whether `wd internal open` stops, which reads the workspace.yaml that `wd up` applied.
        open: bool,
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
    /// The system clock gives no time that instance.lock can hold.
    ClockUnusable,
    /// `wd internal open` stopped and could not take everything it made back.
    RollbackFailed {
        cause: Box<Error>,
        /// The workspace directory, from which the printed commands are run.
        root: PathBuf,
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
    RootUnwritableChar {
        from: root::Source,
        value: String,
        found: char,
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
        /// The workspace that was brought up from the control, if there is one.
        brought_up_as: Option<Closing>,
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
        next: Box<TmuxNext>,
    },
    /// The session ended while the host waited for Claude Code to start.
    ClaudeExited {
        session: String,
        /// The end of the last screen that was seen.
        tail: Vec<Untrusted>,
        cut: bool,
        /// Whether Claude Code also ended when it was started again without `--continue`.
        without_continue: bool,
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
        /// The command line that enters a container, when one of them is in the state `running`, which a paused or restarting one is not.
        enter: Option<String>,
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
        closing: Closing,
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
        /// The first character that compose.yaml cannot hold, or none when the path is not UTF-8.
        found: Option<char>,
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
                "a stale entry there is detached at the commit {}\nthe base {} does not have it, so forgetting the entry would lose the commit",
                quote(head),
                quote(&clip(base, CLIP))
            ),
            retry,
        }
    }

    /// Names the workspace that was brought up from the control when workspace.yaml is not at origin/HEAD.
    pub fn brought_up_as(self, workspace: Closing) -> Error {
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
                brought_up_as: Some(workspace),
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
    /// What to do to recreate the containers. Work in a container that is not stopped is not known to be saved, since wd does not ask the container, so the person checks first and `down` is told to go on.
    fn steps(&self) -> String {
        let name = escape(&self.name);
        if !self.running {
            format!("run wd down {name} and then wd up {name}")
        } else if self.enter {
            format!(
                "check inside the container that the work is saved, then run wd down {name} --force and then wd up {name}"
            )
        } else {
            format!(
                "the container is paused or restarting, so it cannot be entered; make it run with docker and check inside that the work is saved, then run wd down {name} --force and then wd up {name}"
            )
        }
    }

    /// The containers, and the command line that enters a running one, which comes before they are removed.
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<Untrusted> = self
            .containers
            .iter()
            .map(|(id, state)| Untrusted::new(format!("{} {}", id.sanitized(), state.sanitized())))
            .collect();
        write!(f, "\nthe containers and their states:\n{}", block(&lines))?;
        if self.enter {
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

impl Closing {
    /// The steps for a running, a stopped and a removed container, then the command line that enters a running one on a line of its own.
    fn steps(&self) -> String {
        let name = escape(&self.name);
        let filter = shell_word(&format!(
            "label=com.docker.compose.project.working_dir={}",
            self.workdir
        ));
        format!(
            "while its container is running, check inside it that the work of each instance is pushed, then run wd down {name} and remove the workspace directory by hand; docker ps -a --filter {filter} shows the ID of a stopped container, and docker start <ID> starts it first; once the container is gone, remove the directory by hand, though the work can then no longer be checked inside the container\nto enter the running container: {}",
            self.enter
        )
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

/// The lines of git's stderr with control characters escaped, since a remote can put any byte in them.
fn git_lines(f: &mut fmt::Formatter<'_>, stderr: &[u8]) -> fmt::Result {
    git_lines_up_to(f, stderr, usize::MAX)
}

/// The most detail lines that an error of `wd internal` has after its first line. The host shows the last 20 lines of what the container wrote, so the first line stays within them.
const DETAIL_LINES: usize = 15;

/// The lines of the stop that a failed rollback follows, apart from the line that says how many were left out.
const CAUSE_LINES: usize = 4;
/// The worktrees that a failed rollback lists, which the rest are counted after.
const LEFT_SHOWN: usize = 3;
/// The most characters of the line of git that says why it failed.
const REASON_CHARS: usize = 160;
/// The most characters of a URL that a line of an error of `wd internal` holds.
const URL_CLIP: usize = 100;
/// The most characters of a reason that a line of an error of `wd internal` holds.
const REASON_CLIP: usize = 150;

/// The line that says how many detail lines were left out.
fn more_lines(hidden: usize) -> String {
    format!("and {hidden} more")
}

/// Like `git_lines`, with at most `limit` lines and a line after them for the rest.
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
                "{}\nrun wd down and then wd up on the host to write the generated files again",
                fit_lines("WD_WORKSPACE is not usable: ", reason)
            ),
            Error::ContainerEnv { name, reason } => write!(
                f,
                "{}\nthe container was not made by wd up or its environment was changed\nrun wd down and then wd up on the host",
                fit_lines(&format!("{name} "), reason)
            ),
            Error::TokenSocket { socket, reason } => write!(
                f,
                "{}\nif the socket is gone, run wd down and then wd up on the host, otherwise check the issuer on the host",
                fit(
                    &format!(
                        "the token socket {} did not issue a token: ",
                        quote(&clip(&socket.to_string_lossy(), CLIP))
                    ),
                    reason
                )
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
                "wd internal up is missing {what}\nit takes <name> <SHA> <control repo> <control URL>, which wd up on the host gives; run wd up on the host"
            ),
            Error::BadArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal up is invalid\n{}\nwd up on the host gives it from workspace.yaml and the control, so run wd up again",
                clip(reason, REASON_CLIP)
            ),
            Error::NameDiffers { given, workspace } => write!(
                f,
                "wd internal up was given the name {}, but this container is of the workspace {}\nrun wd down and then wd up for this workspace on the host",
                quote(given),
                quote(workspace)
            ),
            Error::ToolsMissing { names } => {
                let names: Vec<&str> = names.to_vec();
                write!(
                    f,
                    "the tools that the image needs are missing: {}\nno executable of each name is in PATH, and for gh none outside /usr/local/wd\ninstall them in the Dockerfile or the image of the control, then run wd down and then wd up for this workspace on the host",
                    names.join(", ")
                )
            }
            Error::GitTooOld { printed, minimum } => write!(
                f,
                "the container's git is too old: git --version printed {}\nwd needs git {}.{} or newer, since git worktree list --porcelain -z needs it\ninstall a newer git in the Dockerfile or the image of the control, then run wd down and then wd up for this workspace on the host",
                quote(&clip(printed, CLIP)),
                minimum.0,
                minimum.1
            ),
            Error::GitVersionUnreadable { reason, minimum } => write!(
                f,
                "cannot read the version of the container's git: git --version {reason}\nwd needs git {}.{} or newer\ncheck the git in the Dockerfile or the image of the control, then run wd down and then wd up for this workspace on the host",
                minimum.0, minimum.1
            ),
            Error::ControlOriginDiffers {
                repo,
                expected,
                found,
            } => write!(
                f,
                "the bare of the control repo {} has another origin than the URL that the host gave\nthe bare has the origin:\n{}\nthe URL that the host gave has the identifier:\n{}\nsave the work of the worktrees of repos/{}.git in this container, remove the bare, and run wd up on the host\nrunning wd up alone stops here again",
                quote(repo),
                fit("  ", found),
                fit("  ", &quote(expected)),
                escape(repo)
            ),
            Error::RepoOriginDiffers {
                repo,
                expected,
                found,
            } => write!(
                f,
                "the bare of the repo {} has another origin than workspace.yaml gives the repo\nthe bare has the origin:\n{}\nthe url of the repo in workspace.yaml has the identifier:\n{}\nsave the work of the worktrees of repos/{}.git in this container, remove the bare, and run wd up on the host\nrunning wd up alone stops here again",
                quote(repo),
                fit("  ", found),
                fit("  ", &quote(expected)),
                escape(repo)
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
                    "the branch {} of the repo {} has commits that its base lacks\nthose commits are not in {}, so the branch cannot be moved to the base of the new worktree\n",
                    quote(&clip(branch, CLIP)),
                    quote(repo),
                    quote(&clip(base, CLIP))
                )?;
                if *push_makes_base {
                    write!(
                        f,
                        "push the branch to origin, where it becomes the base, or rename it in repos/{}.git",
                        escape(repo)
                    )?;
                } else {
                    write!(
                        f,
                        "merge them into the base through a pull request, or rename the branch with git branch -m in repos/{}.git",
                        escape(repo)
                    )?;
                }
                write!(
                    f,
                    ", and run {retry} again\ndo not remove the branch while its commits are needed, since they are not on origin, the bare keeps no reflog, and they are lost for good"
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
                    "the branch {} of the repo {} moved while {retry} ran, so it was not moved to the base\nrun {retry} again",
                    quote(&clip(branch, CLIP)),
                    quote(repo)
                )?;
                git_lines_up_to(f, stderr, DETAIL_LINES - 1)
            }
            Error::BranchCheckedOut {
                repo,
                branch,
                path,
                retry,
            } => write!(
                f,
                "the branch {} of the repo {} is checked out in another worktree, so the new worktree cannot take it\nthe other worktree is {}\nremove or move it with git worktree remove or git worktree move on repos/{}.git, and run {retry} again",
                quote(&clip(branch, CLIP)),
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
                "the worktree of the repo {} cannot be made at its path\nthe path is {}\n{reason}\nmove what is there with git worktree move, or remove it with git worktree remove, on repos/{}.git\nunlock it first with git worktree unlock if it is locked, push or merge the commits that stay on its branch, and run {retry} again",
                quote(repo),
                quote_path(path),
                escape(repo)
            ),
            Error::BaseMissing { repo, branch, open } => write!(
                f,
                "origin of the repo {} has no branch {}, which default_ref of the repo names\n{}",
                quote(repo),
                quote(&clip(branch, CLIP)),
                if *open {
                    "fix default_ref in workspace.yaml and run wd up on the host, or push the branch, and run wd open again"
                } else {
                    "fix default_ref in workspace.yaml or push the branch"
                }
            ),
            Error::MissingOpenArgument { what } => write!(
                f,
                "wd internal open is missing {what}\nit takes <instance> <purpose> [<repo>=pr:<N>...], which wd open on the host gives"
            ),
            Error::BadOpenArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal open is invalid\n{}\nwd open on the host gives it, so run wd open again with a valid one",
                fit_lines("", reason)
            ),
            Error::WorkspaceCopyMissing { path } => write!(
                f,
                "wd up has not finished, since the copy of workspace.yaml is not there\n{}\nrun wd up on the host",
                fit("the file: ", &quote_path(path))
            ),
            Error::WorkspaceCopyInvalid { path, problems } => {
                write!(
                    f,
                    "the copy of workspace.yaml does not pass validate\n{}",
                    fit("the file: ", &quote_path(path))
                )?;
                for problem in problems.iter().take(DETAIL_LINES - 3) {
                    write!(f, "\n{}", fit("", &problem.to_string()))?;
                }
                if problems.len() > DETAIL_LINES - 3 {
                    write!(f, "\n{}", more_lines(problems.len() - (DETAIL_LINES - 3)))?;
                }
                write!(f, "\nrun wd up on the host to write it again")
            }
            Error::RefRepoUnknown { repo } => write!(
                f,
                "the repo {} of a <repo>=pr:<N> argument is not in repos of workspace.yaml\ngive a repo of the workspace",
                quote(repo)
            ),
            Error::RefsUnsupported { refs } => {
                write!(
                    f,
                    "opening an instance at a pull request is not supported yet, but these were given:"
                )?;
                for text in refs.iter().take(DETAIL_LINES - 2) {
                    write!(f, "\n{}", fit("", &quote(text)))?;
                }
                if refs.len() > DETAIL_LINES - 2 {
                    write!(f, "\n{}", more_lines(refs.len() - (DETAIL_LINES - 2)))?;
                }
                write!(f, "\nopen the instance by its name alone")
            }
            Error::InstanceUnreadable {
                instance,
                path,
                reason,
            } => write!(
                f,
                "the instance {} is there, but its instance.lock cannot be used\n{}\n{}\nnothing was changed, so check the instance by hand: a wd open of it may still be running\na stopped one leaves worktrees, which git worktree remove takes back on each repos/<repo>.git\nthen remove instances/{} when it holds nothing that you need",
                quote(instance),
                fit("the file: ", &quote_path(path)),
                fit("the reason: ", reason),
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
                    "the instance {} is open with other refs than the ones that were asked for\n{}\n{}",
                    quote(instance),
                    fit("asked for: ", &show(requested)),
                    fit("recorded in instance.lock: ", &show(recorded))
                )?;
                if recorded.is_empty() {
                    write!(f, "\nopen it by its name alone")
                } else {
                    write!(
                        f,
                        "\nwd open opens an instance by its name alone, so close this one by hand: check that its work is pushed\nremove its worktrees with git worktree remove and its branch wt/{} with git branch -D on each repos/<repo>.git\nthen remove instances/{} once what you need from it, such as artifacts/ and NOTES.md, is moved out, and run wd open again",
                        escape(instance),
                        escape(instance)
                    )
                }
            }
            Error::InstanceClaimed { instance, path } => write!(
                f,
                "the directory of the instance was made by another run while this one began, so nothing was changed\n{}\nif no other wd open of the instance {} is running, check what is there and run wd open again",
                fit("the directory: ", &quote_path(path)),
                quote(instance)
            ),
            Error::BareMissing { repo, path } => write!(
                f,
                "the bare of the repo {} is not there\n{}\nrun wd up on the host",
                quote(repo),
                fit("it does not exist: ", &quote_path(path))
            ),
            Error::OpenBlocked { instance, problems } => {
                write!(
                    f,
                    "{} repos stop opening the instance {}, so nothing was made:",
                    problems.len(),
                    quote(instance)
                )?;
                // Each problem is its own lines, the first at the margin and the rest set in.
                let lines: Vec<String> = problems
                    .iter()
                    .flat_map(|problem| {
                        problem
                            .to_string()
                            .lines()
                            .enumerate()
                            .map(|(at, line)| {
                                if at == 0 {
                                    line.to_owned()
                                } else {
                                    format!("  {line}")
                                }
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                for line in lines.iter().take(DETAIL_LINES) {
                    write!(f, "\n{line}")?;
                }
                if lines.len() > DETAIL_LINES {
                    write!(f, "\n{}", more_lines(lines.len() - DETAIL_LINES))?;
                }
                Ok(())
            }
            Error::ClockUnusable => write!(
                f,
                "the clock of the container gives no time between 1970 and 9999 for instance.lock; set the clock"
            ),
            Error::RollbackFailed {
                cause,
                root,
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
                let inside = |path: &Path| {
                    let path = path.strip_prefix(root).unwrap_or(path);
                    shell_word(&path.to_string_lossy())
                };
                write!(
                    f,
                    "\nthe instance could not be taken back completely, so remove what is left by hand:\ncd {}",
                    shell_word(&root.to_string_lossy())
                )?;
                for left in worktrees.iter().take(LEFT_SHOWN) {
                    write!(
                        f,
                        "\ngit -C {} worktree remove --force {}\n{}",
                        inside(&left.bare),
                        inside(&left.path),
                        fit("  # it failed: ", &escape(&left.reason))
                    )?;
                }
                if worktrees.len() > LEFT_SHOWN {
                    write!(f, "\n{}", more_lines(worktrees.len() - LEFT_SHOWN))?;
                }
                write!(
                    f,
                    "\nthen, when nothing in it is needed, rm -r {}",
                    inside(dir)
                )?;
                if let Some(reason) = dir_failure {
                    write!(
                        f,
                        "\n{}",
                        fit("  # it could not be removed: ", &escape(reason))
                    )?;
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
                    "the bares of them are not removed, although the worktrees of the instances that had no change are removed already"
                } else {
                    "they are not removed"
                };
                write!(
                    f,
                    "there is work that is not saved, or a worktree that wd does not remove, in repos that workspace.yaml does not have any more\n{outcome}\nsave the work or push it, remove the worktrees, and run wd up again"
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
                            "the repo {} has the worktree {}",
                            quote(repo),
                            quote_path(path)
                        )
                    }));
                let room = DETAIL_LINES - 2;
                for line in lines.clone().take(room) {
                    write!(f, "\n{line}")?;
                }
                let hidden = lines.count().saturating_sub(room);
                if hidden > 0 {
                    write!(f, "\n{}", more_lines(hidden))?;
                }
                Ok(())
            }
            Error::CommitMissing { sha } => write!(
                f,
                "origin and the control copy on the host differ\nthe commit {} is not in the bare of the control after the fetch\nrun wd up on the host again",
                quote(sha)
            ),
            Error::FetchFailed { repo, url, stderr } => {
                write!(
                    f,
                    "cannot reach origin of the repo {}\ncheck the network and the credentials; the URL is {}",
                    quote(repo),
                    quote(&clip(url, URL_CLIP))
                )?;
                git_lines_up_to(f, stderr, DETAIL_LINES - 1)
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
                    "git {command} failed with {status}\ncheck the repo and run {retry} again\nit ran for {}",
                    quote_path(path)
                )?;
                git_lines_up_to(f, stderr, DETAIL_LINES - 2)
            }
            Error::WorkspaceYamlUnreadable { sha, reason } => write!(
                f,
                "workspace.yaml at the commit {} of the control cannot be used\n{}\nfix it in the control, merge it, and run wd up on the host",
                quote(sha),
                clip(reason, REASON_CLIP)
            ),
            Error::WorkspaceInvalid { sha, problems } => {
                write!(
                    f,
                    "workspace.yaml at the commit {} of the control is invalid\nfix workspace.yaml in the control, merge it, and run wd up on the host",
                    quote(sha)
                )?;
                for problem in problems.iter().take(DETAIL_LINES - 1) {
                    write!(f, "\n{problem}")?;
                }
                if problems.len() > DETAIL_LINES - 1 {
                    write!(f, "\n{}", more_lines(problems.len() - (DETAIL_LINES - 1)))?;
                }
                Ok(())
            }
            Error::WorkspaceDiffers { sha, reason } => write!(
                f,
                "workspace.yaml at the commit {} of the control is not the one that wd internal up was given\n{}\nrun wd up on the host again",
                quote(sha),
                clip(reason, REASON_CLIP)
            ),
            Error::SocketGone { socket, reason } => write!(
                f,
                "the token socket is no longer valid\nit is {}: {}\nrun wd down and then wd up for this workspace on the host",
                quote_path(socket),
                clip(reason, REASON_CLIP)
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
            Error::RootUnwritableChar { from, value, found } => write!(
                f,
                "the root {} from {from} has the character U+{:04X}, which compose.yaml cannot hold; choose a path without it",
                quote(value),
                u32::from(*found)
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
                "origin of the control {} has no branches; in your clone of the control, write workspace.yaml and .devcontainer/devcontainer.json at its top level, check workspace.yaml with wd validate, then commit and push them",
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
                        ", and no branch has it; in your clone of the control, write workspace.yaml at its top level and check it with wd validate, then commit and push it to the default branch"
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
                        quote(&workspace.name),
                        workspace.steps()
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
                    "the identity of the workspace {} is now {} instead of {}, and the record is rewritten, but its container was made with {}; it must be recreated: {}",
                    quote(&recreate.name),
                    quote(given),
                    quote(recorded),
                    made_with.join(" and "),
                    recreate.steps()
                )?;
                recreate.show(f)
            }
            Error::Differs { recreate } => {
                if recreate.running {
                    let name = quote(&recreate.name);
                    let which = if recreate.enter {
                        format!("the running container of the workspace {name}")
                    } else {
                        format!("a container of the workspace {name} that is not stopped")
                    };
                    write!(
                        f,
                        "{which} differs from the generated files, so it must be recreated, and wd cannot tell whether it holds work that is not saved: {}",
                        recreate.steps()
                    )?;
                } else {
                    write!(
                        f,
                        "the workspace {} has a stopped container that differs from the generated files, so it must be recreated: {}",
                        quote(&recreate.name),
                        recreate.steps()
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
                        "check inside those containers that the work is saved, and remove them by their IDs with docker rm -f -v; if the network wd-{}_default does not have the label wd.workdir {} either, remove it with docker network rm once no container is connected to it; then run wd up again",
                        escape(name),
                        quote(expected)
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
                next,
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
                let again = format!(
                    "wd open {} {} again",
                    escape(&next.workspace),
                    escape(&next.instance)
                );
                match &next.running {
                    Some((attach, kill)) => write!(
                        f,
                        "\nthe session may still run; to look at it, run: {attach}\nto end it, run: {kill}\nthen fix the cause and run {again}"
                    ),
                    None => write!(
                        f,
                        "\ncheck that tmux is in the image of the container and works there, then run {again}"
                    ),
                }
            }
            Error::ClaudeExited {
                session,
                tail,
                cut,
                without_continue,
            } => {
                let again = if *without_continue {
                    " and again without --continue"
                } else {
                    ""
                };
                write!(
                    f,
                    "claude exited right after starting{again}, so the session {} is gone; run wd open again",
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
            } => {
                writeln!(
                    f,
                    "the containers of the workspace {} that are not stopped were made from other generated files than the current ones\nwd cannot tell whether the repos that the new files drop hold work that is not saved, since it does not ask the container",
                    quote(name)
                )?;
                match enter {
                    Some(enter) => writeln!(
                        f,
                        "check inside a container that the work is saved, with: {enter}"
                    )?,
                    None => writeln!(
                        f,
                        "the containers are paused or restarting, so they cannot be entered; make one run with docker and check inside it that the work is saved"
                    )?,
                }
                write!(
                    f,
                    "then run wd down {} --force, since running it again stops the same way\nthe containers:\n{}",
                    escape(name),
                    block(containers)
                )
            }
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
            Error::NameChanged {
                recorded,
                current,
                closing,
            } => write!(
                f,
                "`name` of workspace.yaml is now {} but the workspace {} was brought up as {}; restore the name with a pull request to the control, or bring it up again with wd up <URL> --identity <key> once the workspace is closed: {}",
                quote(current),
                quote(&closing.name),
                quote(recorded),
                closing.steps()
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
            Error::SocketPath { path, found } => {
                write!(f, "the token socket path {} ", quote(path))?;
                match found {
                    Some(':') => write!(
                        f,
                        "has a colon, which compose.yaml cannot hold in the source of a volume"
                    )?,
                    Some(c) => write!(
                        f,
                        "has the character U+{:04X}, which compose.yaml cannot hold",
                        u32::from(*c)
                    )?,
                    None => write!(f, "is not valid UTF-8, which compose.yaml cannot hold")?,
                }
                write!(
                    f,
                    "; set XDG_RUNTIME_DIR to a directory whose path has no such character"
                )
            }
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
                        "{} at origin/HEAD of the control {url} is the file after the limit of {} files under .devcontainer; reduce the files",
                        quote(path),
                        devcontainer::MAX_FILES
                    ),
                    Problem::TooLarge { path, total } => write!(
                        f,
                        "the files under .devcontainer at origin/HEAD of the control {url} come to {total} bytes with {}, over the limit of {} bytes (16 MiB); reduce them",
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
                        "{} at origin/HEAD of the control {url} is under a directory named devcontainer-lock.json, but that name is for the lock file, which wd and the devcontainer CLI write; remove the directory or rename it",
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

    /// Checks that every line of the error with the prefix that wd writes before it is within 190 characters, since the host cuts a line at 200.
    fn assert_lines_shown(err: &Error) -> String {
        let text = err.to_string();
        for line in text.lines() {
            assert!("wd: error: ".len() + line.chars().count() <= 190, "{line}");
        }
        text
    }

    #[test]
    fn a_workspace_variable_that_is_long_gives_lines_that_the_host_shows_whole() {
        for reason in [
            format!(
                "\"{}\" is not a canonical name; use 2 to 30 lowercase letters, digits and hyphens, starting with a letter, with no trailing or doubled hyphen",
                "x".repeat(60)
            ),
            format!("\"{}\" is not valid UTF-8", "x".repeat(400)),
        ] {
            let text = assert_lines_shown(&Error::BadWorkspaceVar { reason });
            assert!(text.starts_with("WD_WORKSPACE is not usable: "), "{text}");
            let last = text.lines().last().unwrap();
            assert_eq!(
                last,
                "run wd down and then wd up on the host to write the generated files again"
            );
        }
    }

    #[test]
    fn the_errors_of_the_container_environment_and_the_token_socket_give_lines_that_the_host_shows_whole()
     {
        let rule = format!(
            "\"{}\" is not a canonical name; use 2 to 30 lowercase letters, digits and hyphens, starting with a letter, with no trailing or doubled hyphen",
            "x".repeat(60)
        );
        let repo = format!(
            "has \"{}\", which is not a repo name of letters, digits, \".\", \"_\" and \"-\"",
            "r".repeat(60)
        );
        for reason in [rule, repo, "is not set".to_owned()] {
            let text = assert_lines_shown(&Error::ContainerEnv {
                name: "WD_REPOS",
                reason,
            });
            assert!(text.starts_with("WD_REPOS "), "{text}");
            assert!(
                text.ends_with("\nrun wd down and then wd up on the host"),
                "{text}"
            );
        }
        let socket = PathBuf::from(format!("/{}/token.sock", "s".repeat(300)));
        for reason in [
            "cannot connect: No such file or directory (os error 2)".to_owned(),
            format!("the issuer answered: {}", "e".repeat(8000)),
        ] {
            let text = assert_lines_shown(&Error::TokenSocket {
                socket: socket.clone(),
                reason,
            });
            assert!(text.contains("did not issue a token: "), "{text}");
            assert!(
                text.ends_with("otherwise check the issuer on the host"),
                "{text}"
            );
            assert_eq!(text.lines().count(), 2, "{text}");
        }
    }

    #[test]
    fn the_stop_for_a_claude_that_exited_says_when_it_also_exited_without_continue() {
        for (without_continue, said) in [(false, ""), (true, " and again without --continue")] {
            let text = assert_lines_shown(&Error::ClaudeExited {
                session: format!("wd-{}", "n".repeat(30)),
                tail: Vec::new(),
                cut: false,
                without_continue,
            });
            assert!(
                text.starts_with(&format!("claude exited right after starting{said}, so ")),
                "{text}"
            );
        }
    }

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
    fn the_detail_lines_of_an_error_of_internal_up_are_cut_to_fifteen_with_the_git_lines_after_its_own()
     {
        let many: String = (0..40).map(|n| format!("line {n}\n")).collect();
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
        // Each has its own detail lines, which the git lines follow.
        for own in [1, 2] {
            let make = |stderr: &str| if own == 1 { fetch(stderr) } else { git(stderr) };
            let room = DETAIL_LINES - own;
            let text = make(&many).to_string();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 1 + DETAIL_LINES + 1, "{text}");
            assert_eq!(&lines[1 + own..3 + own], ["line 0", "line 1"]);
            assert_eq!(
                &lines[lines.len() - 2..],
                [
                    format!("line {}", room - 1),
                    format!("and {} more", 40 - room)
                ]
            );
            let fits: String = (0..room).map(|n| format!("line {n}\n")).collect();
            let text = make(&fits).to_string();
            assert_eq!(text.lines().count(), 1 + DETAIL_LINES, "{text}");
            assert!(!text.contains("more"), "{text}");
        }
    }

    /// The most characters of a line with the prefix that wd writes before it. The host cuts a line at 200, so this leaves a margin.
    const MOST_LINE: usize = 190;

    /// Checks that every line of the error of `wd internal up` fits within what the host shows, that the detail stays within its cap, and that the container names no workspace in its guidance.
    fn assert_shows_whole(err: &Error) {
        let text = err.to_string();
        assert!(text.lines().count() <= DETAIL_LINES + 2, "{text}");
        for line in text.lines() {
            assert!(
                "wd: error: ".len() + line.chars().count() <= MOST_LINE,
                "{line}"
            );
        }
        assert!(!text.contains("WD_WORKSPACE"), "{text}");
    }

    fn long_name() -> String {
        "n".repeat(30)
    }

    fn long_identifier() -> String {
        format!("github.com/{}/{}", "o".repeat(39), "r".repeat(100))
    }

    #[test]
    fn the_errors_of_internal_up_that_the_host_quotes_fit_in_lines_that_it_shows_whole() {
        let sha = "a".repeat(40);
        let errors = [
            Error::MissingArgument {
                what: "<control URL>",
            },
            Error::BadArgument {
                what: "<control URL>",
                reason: "x".repeat(400),
            },
            Error::NameDiffers {
                given: long_name(),
                workspace: long_name(),
            },
            Error::ToolsMissing {
                names: vec!["git", "gh", "tmux"],
            },
            Error::GitTooOld {
                printed: "git version 2.35.0 ".repeat(20),
                minimum: (2, 36),
            },
            Error::GitVersionUnreadable {
                reason: format!("printed {}", quote(&clip(&"y".repeat(300), CLIP))),
                minimum: (2, 36),
            },
            Error::ControlOriginDiffers {
                repo: long_name(),
                expected: long_identifier(),
                found: quote(&long_identifier()),
            },
            Error::CommitMissing { sha: sha.clone() },
            fetch_failure(40),
            Error::BareGit {
                command: "worktree list",
                path: PathBuf::from(format!("/workspaces/{0}/repos/{0}.git", long_name())),
                status: "exit status: 128".to_owned(),
                stderr: "fatal: no\n".repeat(40).into_bytes(),
                retry: "wd up",
            },
            Error::WorkspaceYamlUnreadable {
                sha: sha.clone(),
                reason: "it has no workspace.yaml".to_owned(),
            },
            Error::WorkspaceInvalid {
                sha: sha.clone(),
                problems: Vec::new(),
            },
            Error::WorkspaceDiffers {
                sha,
                reason: format!(
                    "its name is {}, not {}",
                    quote(&long_name()),
                    quote(&long_name())
                ),
            },
            Error::SocketGone {
                socket: PathBuf::from("/wd/token.sock"),
                reason: "cannot connect: Connection refused (os error 111)".to_owned(),
            },
        ];
        for err in &errors {
            assert_shows_whole(err);
        }
    }

    fn long_path() -> PathBuf {
        PathBuf::from(format!(
            "/workspaces/{0}/instances/{0}/repos/{0}",
            "w".repeat(20)
        ))
    }

    #[test]
    fn the_error_of_a_bare_with_another_origin_than_workspace_yaml_fits_in_lines_that_the_host_shows_whole()
     {
        assert_shows_whole(&Error::RepoOriginDiffers {
            repo: long_name(),
            expected: long_identifier(),
            found: quote(&long_identifier()),
        });
    }

    #[test]
    fn the_errors_of_a_branch_and_a_worktree_of_internal_up_fit_in_lines_that_the_host_shows_whole()
    {
        let base = format!("origin/{}", "b".repeat(100));
        let mut errors = vec![
            Error::WorktreeInTheWay {
                repo: long_name(),
                path: long_path(),
                reason: "git lists a worktree there, but its directory is missing or not a plain directory, and git keeps the entry, for example because it is locked".to_owned(),
                retry: "wd up",
            },
            Error::stale_detached(&long_name(), &long_path(), &"a".repeat(40), &base, "wd up"),
            Error::BaseMissing {
                repo: long_name(),
                branch: "b".repeat(100),
                open: true,
            },
        ];
        for push_makes_base in [false, true] {
            errors.push(Error::BranchKept {
                repo: long_name(),
                branch: format!("wt/{}", long_name()),
                base: base.clone(),
                push_makes_base,
                retry: "wd up",
            });
        }
        for err in &errors {
            assert_shows_whole(err);
        }
    }

    #[test]
    fn the_error_of_work_that_is_not_saved_fits_in_lines_that_the_host_shows_whole() {
        for worktrees_removed in [false, true] {
            let err = Error::UnsavedWork {
                dirty: (0..9)
                    .map(|n| (long_name(), format!("{n}{}", long_name())))
                    .collect(),
                unpushed: vec![long_name(), long_name()],
                worktrees: (0..9).map(|_| (long_name(), long_path())).collect(),
                worktrees_removed,
            };
            assert_shows_whole(&err);
            let text = err.to_string();
            assert!(
                text.lines()
                    .nth(2)
                    .is_some_and(|line| line.contains("run wd up again")),
                "{text}"
            );
            assert!(
                text.lines()
                    .last()
                    .is_some_and(|line| line.starts_with("and ")),
                "{text}"
            );
        }
    }

    #[test]
    fn the_errors_of_internal_open_about_a_branch_fit_in_lines_that_the_host_shows_whole() {
        let moved = Error::BranchMoved {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            stderr: "fatal: no\n".repeat(40).into_bytes(),
            retry: "wd open",
        };
        let checked_out = Error::BranchCheckedOut {
            repo: long_name(),
            branch: format!("wt/{}", long_name()),
            path: long_path(),
            retry: "wd open",
        };
        for err in [moved, checked_out] {
            assert_shows_whole(&err);
            assert!(err.to_string().contains("run wd open again"), "{err}");
        }
    }

    #[test]
    fn the_errors_of_internal_open_about_the_instance_fit_in_lines_that_the_host_shows_whole() {
        let instance_lock = long_path().join("instance.lock");
        let errors = [
            Error::MissingOpenArgument { what: "<instance>" },
            Error::BadOpenArgument {
                what: "<instance>",
                reason: "x".repeat(400),
            },
            Error::WorkspaceCopyMissing {
                path: long_path().join(".wd/workspace.yaml"),
            },
            Error::RefRepoUnknown {
                repo: clip(&"r".repeat(150), CLIP),
            },
            Error::InstanceUnreadable {
                instance: long_name(),
                path: instance_lock.clone(),
                reason: "it has no instance.lock".to_owned(),
            },
            Error::InstanceUnreadable {
                instance: long_name(),
                path: instance_lock.clone(),
                reason: format!("its instance.lock cannot be read: {}", "x".repeat(300)),
            },
            Error::InstanceClaimed {
                instance: long_name(),
                path: long_path(),
            },
            Error::BareMissing {
                repo: long_name(),
                path: long_path(),
            },
            Error::ClockUnusable,
            Error::WorkspaceCopyInvalid {
                path: long_path().join(".wd/workspace.yaml"),
                problems: (0..20)
                    .map(|n| {
                        yaml::Error::new(
                            yaml::Pos {
                                line: n + 1,
                                column: 1,
                            },
                            "x".repeat(300),
                        )
                    })
                    .collect(),
            },
            Error::RefsUnsupported {
                refs: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
            },
            Error::RefsDiffer {
                instance: long_name(),
                requested: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
                recorded: Vec::new(),
            },
            Error::RefsDiffer {
                instance: long_name(),
                requested: Vec::new(),
                recorded: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
            },
        ];
        for err in &errors {
            assert_shows_whole(err);
        }
    }

    #[test]
    fn the_errors_of_internal_open_about_the_instance_end_with_the_next_step_on_a_line_of_its_own()
    {
        let path = long_path().join("instance.lock");
        let unreadable = Error::InstanceUnreadable {
            instance: "work".to_owned(),
            path,
            reason: "it has no instance.lock".to_owned(),
        };
        let text = unreadable.to_string();
        assert_eq!(text.lines().count(), 6, "{text}");
        assert_eq!(
            text.lines().next(),
            Some("the instance \"work\" is there, but its instance.lock cannot be used")
        );
        assert!(
            text.lines()
                .last()
                .is_some_and(|line| line.starts_with("then remove instances/work")),
            "{text}"
        );
        let differ = |requested: &[&str], recorded: &[&str]| {
            let refs = |list: &[&str]| list.iter().map(|text| (*text).to_owned()).collect();
            Error::RefsDiffer {
                instance: "work".to_owned(),
                requested: refs(requested),
                recorded: refs(recorded),
            }
            .to_string()
        };
        let reopen = differ(&[], &["app=pr:7"]);
        assert_eq!(
            reopen.lines().skip(3).collect::<Vec<_>>(),
            [
                "wd open opens an instance by its name alone, so close this one by hand: check that its work is pushed",
                "remove its worktrees with git worktree remove and its branch wt/work with git branch -D on each repos/<repo>.git",
                "then remove instances/work once what you need from it, such as artifacts/ and NOTES.md, is moved out, and run wd open again",
            ],
            "{reopen}"
        );
        assert_eq!(
            differ(&["app=pr:7"], &[]).lines().last(),
            Some("open it by its name alone")
        );
        let claimed = Error::InstanceClaimed {
            instance: "work".to_owned(),
            path: PathBuf::from("/workspaces/demo/instances/work"),
        }
        .to_string();
        assert!(
            claimed
                .lines()
                .last()
                .is_some_and(|line| line.ends_with("run wd open again")),
            "{claimed}"
        );
    }

    #[test]
    fn the_errors_of_internal_up_that_ask_for_a_new_container_leave_the_call_name_to_the_host() {
        let errors = [
            Error::NameDiffers {
                given: "one".to_owned(),
                workspace: "two".to_owned(),
            },
            Error::ToolsMissing {
                names: vec!["tmux"],
            },
            Error::GitTooOld {
                printed: "git version 2.35.0".to_owned(),
                minimum: (2, 36),
            },
            Error::GitVersionUnreadable {
                reason: "failed with exit status: 1".to_owned(),
                minimum: (2, 36),
            },
            Error::SocketGone {
                socket: PathBuf::from("/wd/token.sock"),
                reason: "cannot connect".to_owned(),
            },
        ];
        for err in &errors {
            let text = err.to_string();
            let last = text.lines().last().unwrap_or_default();
            assert_eq!(
                last.rsplit(", then ")
                    .next()
                    .unwrap_or(last)
                    .trim_start_matches("run "),
                "wd down and then wd up for this workspace on the host",
                "{text}"
            );
            assert!(
                !text.contains("wd down one") && !text.contains("wd down two"),
                "{text}"
            );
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
            root: PathBuf::from("/ws"),
            worktrees: (0..9)
                .map(|n| left(&format!("r{n}"), "fatal: no"))
                .collect(),
            dir: PathBuf::from("/ws/instances/work"),
            dir_failure: None,
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() <= DETAIL_LINES + 1, "{text}");
        assert!(lines[0].starts_with("cannot reach origin of the repo"));
        assert!(lines[1].starts_with("check the network"), "{text}");
        assert_eq!(&lines[2..4], ["line 0", "line 1"]);
        assert_eq!(lines[4], "and 13 more");
        assert!(lines[5].contains("taken back"), "{text}");
        assert_eq!(lines[6], "cd /ws");
        assert_eq!(
            &lines[7..9],
            [
                "git -C repos/r0.git worktree remove --force instances/work/repos/r0",
                "  # it failed: fatal: no"
            ]
        );
        assert_eq!(
            &lines[11..13],
            [
                "git -C repos/r2.git worktree remove --force instances/work/repos/r2",
                "  # it failed: fatal: no"
            ]
        );
        assert_eq!(
            &lines[13..],
            [
                "and 6 more",
                "then, when nothing in it is needed, rm -r instances/work"
            ]
        );
    }

    #[test]
    fn a_rollback_that_could_only_not_remove_the_directory_says_why_and_how() {
        let err = Error::RollbackFailed {
            cause: Box::new(Error::ClockUnusable),
            root: PathBuf::from("/ws"),
            worktrees: Vec::new(),
            dir: PathBuf::from("/ws/instances/my work"),
            dir_failure: Some("permission denied".to_owned()),
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 5, "{text}");
        assert_eq!(
            lines[3],
            "then, when nothing in it is needed, rm -r 'instances/my work'"
        );
        assert_eq!(lines[4], "  # it could not be removed: permission denied");
    }

    #[test]
    fn the_commands_of_a_failed_rollback_fit_in_the_lines_that_the_host_shows_with_long_names() {
        let name = long_name();
        let root = PathBuf::from(format!("/workspaces/{name}"));
        let err = Error::RollbackFailed {
            cause: Box::new(Error::ClockUnusable),
            root: root.clone(),
            worktrees: (0..4)
                .map(|n| LeftWorktree {
                    bare: root.join("repos").join(format!("{}{n}.git", &name[..29])),
                    path: root
                        .join("instances")
                        .join(&name)
                        .join("repos")
                        .join(format!("{}{n}", &name[..29])),
                    reason: "f".repeat(400),
                })
                .collect(),
            dir: root.join("instances").join(&name),
            dir_failure: Some("d".repeat(400)),
        };
        assert_shows_whole(&err);
        let text = err.to_string();
        assert!(
            text.contains(&format!("\ncd /workspaces/{name}\n")),
            "{text}"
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
            open: true,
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
        assert!(lines[2].starts_with("  fix default_ref"), "{text}");
        assert_eq!(lines[16], "and 25 more");
    }

    #[test]
    fn the_two_messages_that_say_how_to_close_a_workspace_give_the_same_steps() {
        let closing = || Closing {
            name: "demo".to_owned(),
            workdir: "/root/workspaces/demo/.devcontainer".to_owned(),
            enter: "enter demo".to_owned(),
        };
        let steps = closing().steps();
        let renamed = Error::NameChanged {
            recorded: "other-name".to_owned(),
            current: "other".to_owned(),
            closing: closing(),
        };
        let no_yaml = Error::NoWorkspaceYaml {
            url: "https://github.com/o/r".to_owned(),
            head_resolved: true,
            branches: Vec::new(),
            brought_up_as: Some(closing()),
        };
        for err in [renamed, no_yaml] {
            assert!(err.to_string().contains(&steps), "{err}");
        }
    }
}
