//! `wd internal open <instance> <purpose> [<repo>=pr:<N>...]`: makes the worktrees and the files of an instance in the container.

use std::path::{Path, PathBuf};

use crate::bare::error::BareError;
use crate::bare::{Bare, Listed, Local};
use crate::commands::internal::open::error::InternalOpenError;
use crate::commands::internal::open::error::LeftWorktree;
use crate::commit_id::CommitId;
use crate::error::Error;
use crate::fs;
use crate::instance::error::InstanceError;
use crate::instance::{self, Instance, Lock};
use crate::location::{self, Runs};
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
/// The digits of a commit ID that the template shows.
const SHORT_SHA: usize = 12;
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
    /// Each ref as `<repo>=pr:<N>`, sorted, so that two sets of refs compare whatever the order.
    fn ref_texts(&self) -> Vec<String> {
        texts(&self.refs)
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

fn texts(refs: &[(Name, String)]) -> Vec<String> {
    let mut texts: Vec<String> = refs
        .iter()
        .map(|(repo, value)| format!("{}={value}", repo.as_str()))
        .collect();
    texts.sort();
    texts
}

/// What a repo of the instance is made from, and where.
struct Based {
    repo: Name,
    /// The ref of origin that the worktree starts at, as `origin/<branch>`.
    origin_ref: String,
    sha: CommitId,
    path: PathBuf,
    /// The commit that the local branch of the instance is at, when it is there and `sha` has all of it.
    tip: Option<CommitId>,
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
    let workspace = location::workspace()?;
    let root = location::container_root(&workspace);
    // Step 1: `internal up` has finished, and the repos that the arguments name are the repos of the workspace.
    let declared = read_workspace_copy(&root)?;
    for (repo, _) in &args.refs {
        if !declared.repos().iter().any(|own| own.name() == repo) {
            return Err(Error::VerbOpen(InternalOpenError::RefRepoUnknown {
                repo: repo.as_str().to_owned(),
            }));
        }
    }
    // Step 2: an instance that is open is not touched.
    if let Some(open) = instance::find(&root, &args.name)? {
        let recorded = texts(open.lock.refs());
        if recorded != args.ref_texts() {
            return Err(Error::VerbOpen(InternalOpenError::RefsDiffer {
                instance: args.name.as_str().to_owned(),
                requested: args.ref_texts(),
                recorded,
            }));
        }
        output::notice(&format!(
            "the instance {} is open already, so nothing was changed",
            quote(args.name.as_str())
        ));
        return Ok(());
    }
    if !args.refs.is_empty() {
        return Err(Error::VerbOpen(InternalOpenError::RefsUnsupported {
            refs: args.ref_texts(),
        }));
    }
    for repo in declared.repos() {
        let bare = Bare::new(&root, repo.name(), RETRY);
        if !bare.is_present()? {
            return Err(Error::Instance(InstanceError::BareMissing {
                repo: repo.name().as_str().to_owned(),
                path: bare.path().to_owned(),
            }));
        }
    }
    // Step 3, and the check of every repo, come before the claim, so that a stop that nothing of this run causes leaves nothing to take back, and names every repo that stops the open.
    for repo in declared.repos() {
        Bare::new(&root, repo.name(), RETRY).fetch_only(repo.url())?;
    }
    let based = check(&root, &declared, &args.name)?;
    let dir = claim(&root, &args.name)?;
    let mut made = Vec::new();
    build(&root, &declared, &args, based, &mut made)
        .map_err(|cause| roll_back(&root, &dir, &made, cause))
}

/// Makes `instances/<instance>/`, which only one of the runs that try to make it can do.
fn claim(root: &Path, name: &Name) -> Result<PathBuf, Error> {
    let instances = root.join("instances");
    fs::ensure_dir(&instances).map_err(|err| Error::dir("create", &instances, err))?;
    let dir = instance::dir(root, name);
    match fs::make_dir(&dir, DIR_MODE) {
        Ok(()) => Ok(dir),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(Error::VerbOpen(InternalOpenError::InstanceClaimed {
                instance: name.as_str().to_owned(),
                path: dir,
            }))
        }
        Err(err) => Err(Error::Filesystem {
            action: "create",
            path: dir,
            reason: err.to_string(),
        }),
    }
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

/// Step 4 for one repo, up to the point where something is changed: the base is `origin/wt/<instance>` when origin has that, and the default branch otherwise.
fn check_repo(root: &Path, repo: &Repo, instance: &Name) -> Result<Checked, Error> {
    let bare = Bare::new(root, repo.name(), RETRY);
    let branch = format!("wt/{}", instance.as_str());
    let own = format!("origin/{branch}");
    let (origin_ref, sha) = match bare.resolve(&format!("refs/remotes/{own}"))? {
        Some(sha) => (own, sha),
        None => {
            let default = format!("origin/{}", repo.default_branch());
            let Some(sha) = bare.resolve(&format!("refs/remotes/{default}"))? else {
                return Ok(Checked::Blocked(Error::Instance(
                    InstanceError::BaseMissing {
                        repo: repo.name().as_str().to_owned(),
                        branch: repo.default_branch().to_owned(),
                        open: true,
                    },
                )));
            };
            (default, sha)
        }
    };
    let path = instance::dir(root, instance)
        .join("repos")
        .join(repo.name().as_str());
    let mut one = Based {
        repo: repo.name().clone(),
        origin_ref,
        sha,
        path,
        tip: None,
    };
    if let Some(problem) = one.in_the_way(bare.check_stale_at(&one.path, one.sha.as_str())?) {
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
    // The base is the commit that was read, so that the lock records what the worktree starts at whatever a fetch does meanwhile.
    match bare.local_branch(&branch, one.sha.as_str())? {
        Local::Absent => {}
        Local::Contained(tip) => one.tip = Some(tip),
        Local::Kept => {
            return Ok(Checked::Blocked(Error::Instance(
                InstanceError::BranchKept {
                    repo: repo.name().as_str().to_owned(),
                    branch,
                    base: one.origin_ref,
                    push_makes_base: true,
                    retry: RETRY,
                },
            )));
        }
    }
    Ok(Checked::Ready(one))
}

impl Based {
    /// The stop that what git lists at the path of the worktree makes, if it makes one.
    fn in_the_way(&self, listed: Listed) -> Option<Error> {
        match listed {
            Listed::Free => None,
            Listed::StaleDetached(head) => Some(Error::Bare(BareError::stale_detached(
                self.repo.as_str(),
                &self.path,
                head.as_str(),
                &self.origin_ref,
                RETRY,
            ))),
            Listed::Live(_) => Some(Error::Bare(BareError::WorktreeInTheWay {
                repo: self.repo.as_str().to_owned(),
                path: self.path.clone(),
                reason: format!(
                    "repos/{}.git lists a worktree there that git does not prune, for example because it is locked",
                    self.repo.as_str()
                ),
                retry: RETRY,
            })),
        }
    }
}

/// Steps 4 and 6. `made` gets each worktree that this run adds, for the rollback.
fn build(
    root: &Path,
    declared: &Workspace,
    args: &Args,
    based: Vec<Based>,
    made: &mut Vec<(Name, PathBuf)>,
) -> Result<(), Error> {
    let branch = format!("wt/{}", args.name.as_str());
    for one in &based {
        let bare = Bare::new(root, &one.repo, RETRY);
        // Forgetting the stale entry is the first change, and the listing is read again, since a moment has passed.
        let listed = bare.forget_stale_at(&one.path, one.sha.as_str())?;
        if let Some(problem) = one.in_the_way(listed) {
            return Err(problem);
        }
        let added = bare.add_worktree_over(&one.path, &branch, one.sha.as_str(), one.tip.as_ref());
        // git keeps the worktree and still fails when only a hook of the checkout fails, so a listed one is this run's to take back.
        if added.is_ok() || matches!(bare.worktree_at(&one.path), Ok(Some(_))) {
            made.push((one.repo.clone(), one.path.clone()));
        }
        added?;
    }
    write_files(root, declared, args, based)
}

/// Step 6: the files of the instance, with instance.lock last, so that an instance whose lock reads is complete.
fn write_files(
    root: &Path,
    declared: &Workspace,
    args: &Args,
    based: Vec<Based>,
) -> Result<(), Error> {
    let dir = instance::dir(root, &args.name);
    let notes = dir.join("NOTES.md");
    fs::write_replace(&notes, b"", FILE_MODE).map_err(|err| Error::write(&notes, err))?;
    let artifacts = dir.join("artifacts");
    fs::make_dir(&artifacts, DIR_MODE).map_err(|err| Error::Filesystem {
        action: "create",
        path: artifacts,
        reason: err.to_string(),
    })?;
    let branch = format!("wt/{}", args.name.as_str());
    let repos: Vec<String> = based
        .iter()
        .map(|made| {
            // The words are Japanese like the template: em dash, fullwidth parentheses, and the words for "base" and "of".
            format!(
                "- `repos/{}/` \u{2014} `{branch}`\u{ff08}\u{57fa}\u{70b9} `{}` \u{306e} `{}`\u{ff09}",
                made.repo.as_str(),
                made.origin_ref,
                made.sha.as_str().get(..SHORT_SHA).unwrap_or_default()
            )
        })
        .collect();
    let values = [
        ("instance", args.name.as_str().to_owned()),
        ("purpose", args.purpose.as_str().to_owned()),
        ("workspace", declared.name().as_str().to_owned()),
        ("control", declared.control().as_str().to_owned()),
        ("repos", repos.join("\n")),
    ];
    claude::write(&dir, &values)?;
    let shas = based
        .into_iter()
        .map(|made| (made.repo, made.sha))
        .collect();
    Instance::new(args.name.clone(), Lock::create(shas)?).save(root)
}

/// What a stop after the claim takes back: the worktrees that this run added, then `instances/<instance>/`, which this run made and nothing else writes in. Nothing is removed when a worktree stays, since the directory is where it lives. The branches stay. The error of the stop is returned, with what could not be taken back.
fn roll_back(root: &Path, dir: &Path, made: &[(Name, PathBuf)], cause: Error) -> Error {
    let mut worktrees = Vec::new();
    for (repo, path) in made.iter().rev() {
        let bare = Bare::new(root, repo, RETRY);
        if let Err(err) = bare.remove_new_worktree(path) {
            worktrees.push(LeftWorktree {
                bare: bare.path().to_owned(),
                path: path.clone(),
                reason: err.reason(),
            });
        }
    }
    let mut dir_failure = None;
    if worktrees.is_empty()
        && let Err(err) = fs::remove_dir_tree(dir)
    {
        dir_failure = Some(Error::dir("remove", dir, err).reason());
    }
    if worktrees.is_empty() && dir_failure.is_none() {
        cause
    } else {
        Error::VerbOpen(InternalOpenError::RollbackFailed {
            cause: Box::new(cause),
            root: root.to_owned(),
            worktrees,
            dir: dir.to_owned(),
            dir_failure,
        })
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
