//! `wd internal open <instance> <purpose> [<repo>=pr:<N>...]`: makes the worktrees and the files of an instance in the container.

use std::path::{Path, PathBuf};

use crate::bare::error::BareError;
use crate::bare::{self, Bare, Listed, Local};
use crate::commands::internal::open::error::InternalOpenError;
use crate::error::Error;
use crate::fs;
use crate::instance::error::InstanceError;
use crate::instance::{self, Start};
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, quote};
use crate::workspace::{self, Repo, Workspace};
use crate::yaml;

mod claude;
pub mod error;

pub const RUNS: Runs = Runs::Container;

/// The copy of workspace.yaml that `internal up` leaves, below the root.
const WORKSPACE_COPY: [&str; 2] = [".wd", "workspace.yaml"];
const MAX_PURPOSE: usize = 200;
/// The command that the user runs again after a stop.
const RETRY: &str = "wd open";
/// The command that makes the worktrees that an instance lacks.
const REST: &str = "wd up";
const DIR_MODE: u32 = 0o755;
const FILE_MODE: u32 = 0o644;

/// The arguments, each checked in its format.
struct Args {
    name: Name,
    purpose: Purpose,
    /// The `pr:<N>` of each repo, in the order given.
    refs: Vec<(Name, String)>,
}

impl Args {
    /// Each ref as `<repo>=pr:<N>`, sorted.
    fn ref_texts(&self) -> Vec<String> {
        let mut texts: Vec<String> = self
            .refs
            .iter()
            .map(|(repo, value)| format!("{}={value}", repo.as_str()))
            .collect();
        texts.sort();
        texts
    }
}

/// The purpose of an instance, which has 1 to `MAX_PURPOSE` characters and no control character and no line break.
struct Purpose(String);

impl Purpose {
    fn parse(text: String) -> Result<Purpose, Error> {
        let count = text.chars().count();
        if count == 0 || count > MAX_PURPOSE {
            return Err(bad(
                "<purpose>",
                format!("it has {count} characters, but it takes 1 to {MAX_PURPOSE}"),
            ));
        }
        if text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(bad(
                "<purpose>",
                "it has a control character or a line break".to_owned(),
            ));
        }
        Ok(Purpose(text))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a repo of the instance is made from, and where.
struct Based {
    repo: Name,
    start: Start,
    path: PathBuf,
    /// What the local branch of the instance is, which is not `Kept`.
    local: Local,
}

/// What the check of a repo finds.
enum Checked {
    Ready(Based),
    /// What stops the open of the instance, as an error of one line.
    Blocked(Error),
}

/// `parser` has consumed the verb.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let args = parse(parser)?;
    if !args.refs.is_empty() {
        return Err(Error::VerbOpen(InternalOpenError::RefsUnsupported {
            refs: args.ref_texts(),
        }));
    }
    let workspace = location::workspace()?;
    let root = location::container_root(&workspace);
    // The lock comes before the reads, so that what they find is not what a run in progress has made so far.
    let lock = Lock::take(&root)?;
    let declared = read_workspace_copy(&root)?;
    let present = instance::is_present(&root, &args.name)?;
    for repo in declared.repos() {
        let bare = Bare::new(&root, repo.name(), RETRY);
        if !bare.is_present()? {
            return Err(Error::Instance(InstanceError::BareMissing {
                repo: repo.name().as_str().to_owned(),
                path: bare.path().to_owned(),
            }));
        }
    }
    if present {
        return reopen(&root, &declared, &args);
    }
    // The check of every repo comes before the claim, so that it leaves nothing behind and names every repo that stops the open.
    for repo in declared.repos() {
        Bare::new(&root, repo.name(), RETRY).fetch_only(repo.url())?;
    }
    let based = check(&root, &declared, &args.name)?;
    claim(&root, &args.name)?;
    add_worktrees(&lock, &root, &args.name, &based).inspect_err(|_| {
        output::notice(&format!(
            "the instance {} is left without some of its worktrees; {REST} on the host makes the rest",
            quote(args.name.as_str())
        ));
    })?;
    // Something may use the instance from here on, so a stop leaves it, and the next run makes the files that it lacks.
    make_files(&root, &declared, &args)
}

/// Checks that the instance that is there has every worktree, and makes its files when CLAUDE.md, the last of them, is not there.
fn reopen(root: &Path, declared: &Workspace, args: &Args) -> Result<(), Error> {
    let mut incomplete = Vec::new();
    for repo in declared.repos() {
        let listed = Bare::new(root, repo.name(), RETRY).worktrees()?;
        let path = instance::worktree(root, &args.name, repo.name());
        if let Some(lack) = bare::lack_at(&listed, &path) {
            incomplete.push((repo.name().as_str().to_owned(), lack));
        }
    }
    let instance = args.name.as_str();
    if !incomplete.is_empty() {
        return Err(Error::Instance(InstanceError::InstanceIncomplete {
            instance: instance.to_owned(),
            repos: incomplete,
        }));
    }
    let outcome = if instance::exists(&instance::dir(root, &args.name).join("CLAUDE.md"))? {
        "nothing was changed"
    } else {
        make_files(root, declared, args)?;
        "only the files that it lacked were made"
    };
    output::notice(&format!(
        "the instance {} is open already, so {outcome}",
        quote(instance)
    ));
    Ok(())
}

/// Makes `instances/<instance>/`, which must not be there, so that two runs never make one instance.
fn claim(root: &Path, name: &Name) -> Result<(), Error> {
    let instances = root.join("instances");
    fs::ensure_dir(&instances).map_err(|err| Error::dir("create", &instances, err))?;
    let dir = instance::dir(root, name);
    fs::make_dir(&dir, DIR_MODE).map_err(|err| Error::Filesystem {
        action: "create",
        path: dir,
        reason: err.to_string(),
    })
}

/// The base and the state of the branch and of the path of each repo, read and not changed. Every repo that stops the open is named in the error.
fn check(root: &Path, declared: &Workspace, instance: &Name) -> Result<Vec<Based>, Error> {
    let mut based = Vec::new();
    let mut problems = Vec::new();
    for repo in declared.repos() {
        match check_repo(root, repo, instance)? {
            Checked::Ready(one) => based.push(one),
            Checked::Blocked(problem) => problems.push(problem),
        }
    }
    match problems.len() {
        0 => Ok(based),
        1 => Err(problems.remove(0)),
        _ => Err(Error::VerbOpen(InternalOpenError::OpenBlocked {
            instance: instance.as_str().to_owned(),
            problems,
        })),
    }
}

/// What one repo starts from, up to the point where something is changed.
fn check_repo(root: &Path, repo: &Repo, instance: &Name) -> Result<Checked, Error> {
    let bare = Bare::new(root, repo.name(), RETRY);
    let Some(start) = instance::start(&bare, repo, instance)? else {
        return Ok(Checked::Blocked(Error::Instance(
            InstanceError::BaseMissing {
                repo: repo.name().as_str().to_owned(),
                branch: repo.default_branch().to_owned(),
                open: true,
            },
        )));
    };
    let branch = instance::branch(instance);
    let mut one = Based {
        repo: repo.name().clone(),
        start,
        path: instance::worktree(root, instance, repo.name()),
        local: Local::Absent,
    };
    let sha = one.start.sha.as_str();
    if let Some(problem) = one.in_the_way(bare.check_stale_at(&one.path, sha)?, RETRY) {
        return Ok(Checked::Blocked(problem));
    }
    if let Some(other) = bare.branch_worktree(&branch, &one.path)? {
        return Ok(Checked::Blocked(Error::Bare(BareError::BranchCheckedOut {
            repo: repo.name().as_str().to_owned(),
            branch,
            path: other.path,
            retry: RETRY,
        })));
    }
    let local = bare.local_branch(&branch, sha)?;
    if let Local::Kept = local {
        return Ok(Checked::Blocked(Error::Instance(
            InstanceError::BranchKept {
                repo: repo.name().as_str().to_owned(),
                branch,
                base: one.start.origin_ref,
                retry: RETRY,
            },
        )));
    }
    one.local = local;
    Ok(Checked::Ready(one))
}

impl Based {
    /// The stop that what git lists at the path of the worktree makes, if it makes one.
    fn in_the_way(&self, listed: Listed, retry: &'static str) -> Option<Error> {
        match listed {
            Listed::Free => None,
            Listed::StaleDetached(head) => Some(Error::Bare(BareError::stale_detached(
                self.repo.as_str(),
                &self.path,
                head.as_str(),
                &self.start.origin_ref,
                retry,
            ))),
            Listed::Live => Some(Error::Bare(BareError::WorktreeInTheWay {
                repo: self.repo.as_str().to_owned(),
                path: self.path.clone(),
                reason: format!(
                    "repos/{}.git lists a worktree there that git does not prune, for example because it is locked",
                    self.repo.as_str()
                ),
                retry,
            })),
        }
    }
}

fn add_worktrees(lock: &Lock, root: &Path, instance: &Name, based: &[Based]) -> Result<(), Error> {
    let branch = instance::branch(instance);
    for one in based {
        let bare = Bare::new(root, &one.repo, REST);
        // Forgetting the stale entry is the first change, and the listing is read again, since a moment has passed.
        let listed = bare.forget_stale_at(lock, &one.path, one.start.sha.as_str())?;
        if let Some(problem) = one.in_the_way(listed, REST) {
            return Err(problem);
        }
        bare.add_worktree(lock, &one.path, &branch, &one.start.sha, &one.local)?;
    }
    Ok(())
}

/// Makes the files of the instance that are not there, with CLAUDE.md last, so that an instance that has it has all of them. What is there is left as it is.
fn make_files(root: &Path, declared: &Workspace, args: &Args) -> Result<(), Error> {
    let dir = instance::dir(root, &args.name);
    make_file(&dir.join("NOTES.md"), b"")?;
    make_dir(&dir.join("artifacts"))?;
    claude::make_skills(&dir)?;
    let branch = instance::branch(&args.name);
    let repos: Vec<String> = declared
        .repos()
        .iter()
        .map(|repo| format!("- `repos/{}/` \u{2014} `{branch}`", repo.name().as_str()))
        .collect();
    let values = [
        ("instance", args.name.as_str().to_owned()),
        ("purpose", args.purpose.as_str().to_owned()),
        ("workspace", declared.name().as_str().to_owned()),
        ("control", declared.control().as_str().to_owned()),
        ("repos", repos.join("\n")),
    ];
    claude::make_claude_md(&dir, &values)
}

/// Writes the file whole, unless something is at `path`.
fn make_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    if instance::exists(path)? {
        return Ok(());
    }
    fs::write_replace(path, bytes, FILE_MODE).map_err(|err| Error::write(path, err))
}

/// Makes the directory, unless something is at `path`.
fn make_dir(path: &Path) -> Result<(), Error> {
    match fs::make_dir(path, DIR_MODE) {
        Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => Err(Error::Filesystem {
            action: "create",
            path: path.to_owned(),
            reason: err.to_string(),
        }),
        _ => Ok(()),
    }
}

/// The workspace.yaml that `internal up` applied last.
fn read_workspace_copy(root: &Path) -> Result<Workspace, Error> {
    let path = WORKSPACE_COPY
        .iter()
        .fold(root.to_owned(), |path, part| path.join(part));
    let bytes = match fs::read_nofollow(&path, yaml::MAX_BYTES as u64) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err(Error::Instance(InstanceError::WorkspaceCopyMissing {
                path,
            }));
        }
        Err(err) => return Err(Error::read(&path, err)),
    };
    workspace::read(&bytes)
        .map_err(|problems| Error::Instance(InstanceError::WorkspaceCopyInvalid { path, problems }))
}

fn parse(parser: &mut lexopt::Parser) -> Result<Args, Error> {
    // A purpose may start with a hyphen, so the arguments are not read as options.
    let mut raw = parser.raw_args()?;
    let name = text(raw.next(), "<instance>")?;
    let purpose = text(raw.next(), "<purpose>")?;
    let name = name_of(&name, "<instance>")?;
    let purpose = Purpose::parse(purpose)?;
    let mut refs: Vec<(Name, String)> = Vec::new();
    for arg in raw {
        let arg = arg.into_string().map_err(|value| {
            bad(
                "<repo>=pr:<N>",
                format!("{} is not valid UTF-8", quote(&value.to_string_lossy())),
            )
        })?;
        let (repo, number) = parse_ref(&arg)?;
        if refs.iter().any(|(own, _)| *own == repo) {
            return Err(bad(
                "<repo>=pr:<N>",
                format!("the repo {} is given twice", quote(repo.as_str())),
            ));
        }
        refs.push((repo, number));
    }
    Ok(Args {
        name,
        purpose,
        refs,
    })
}

/// `<repo>=pr:<N>` as the repo and `pr:<N>`.
fn parse_ref(arg: &str) -> Result<(Name, String), Error> {
    let shown: String = arg.chars().take(60).collect();
    let wrong = |reason: String| bad("<repo>=pr:<N>", format!("{} {reason}", quote(&shown)));
    let Some((repo, value)) = arg.split_once('=') else {
        return Err(wrong("has no \"=\"".to_owned()));
    };
    let repo = name_of(repo, "<repo>=pr:<N>")?;
    let valid = value.strip_prefix("pr:").is_some_and(|number| {
        !number.starts_with('0')
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
    });
    if !valid {
        return Err(wrong(
            "does not have pr:<N> after \"=\", where <N> is a number without a leading zero"
                .to_owned(),
        ));
    }
    Ok((repo, value.to_owned()))
}

/// The name, whose error shows no more than `output::CLIP` characters of an invalid one, and so never the whole of a long one. A clipped text is never a name, since it ends with `...`.
fn name_of(text: &str, what: &'static str) -> Result<Name, Error> {
    Name::parse(&output::clip(text, output::CLIP)).map_err(|reason| bad(what, reason))
}

fn bad(what: &'static str, reason: String) -> Error {
    Error::VerbOpen(InternalOpenError::BadOpenArgument { what, reason })
}

/// The argument, which must be UTF-8.
fn text(arg: Option<std::ffi::OsString>, what: &'static str) -> Result<String, Error> {
    match arg {
        Some(value) => value.into_string().map_err(|value| {
            bad(
                what,
                format!("{} is not valid UTF-8", quote(&value.to_string_lossy())),
            )
        }),
        None => Err(Error::VerbOpen(InternalOpenError::MissingOpenArgument {
            what,
        })),
    }
}
