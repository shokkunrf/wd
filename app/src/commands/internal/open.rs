//! `wd internal open <instance> <purpose> [<repo>=pr:<N>...]`: makes the worktrees and the files of an instance in the container.

use std::path::Path;

use crate::args::error::ArgsError;
use crate::commands::internal::open::error::InternalOpenError;
use crate::create;
use crate::error::Error;
use crate::fs;
use crate::instance;
use crate::instance::error::InstanceError;
use crate::location::{self, Runs};
use crate::lock::Lock;
use crate::name::Name;
use crate::output::{self, quote};
use crate::workspace::{Agent, Workspace};

mod claude;
pub mod error;

pub const RUNS: Runs = Runs::Container;

const MAX_PURPOSE: usize = 200;
/// The command that the user runs again after a stop.
const RETRY: &str = "wd open";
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
    let declared = instance::applied(&root, RETRY)?;
    let agent = location::agent();
    if agent != declared.agent() {
        return Err(Error::VerbOpen(InternalOpenError::AgentDiffers {
            container: agent.word(),
            applied: declared.agent().word(),
        }));
    }
    if agent == Agent::None {
        return Err(Error::VerbOpen(
            InternalOpenError::InternalOpenWithoutAgent {
                instance: args.name.as_str().to_owned(),
            },
        ));
    }
    if instance::is_present(&root, &args.name)? {
        return reopen(&root, &declared, &args);
    }
    create::create(&lock, &root, &declared, &args.name, RETRY)?;
    // Something may use the instance from here on, so a stop leaves it, and the next run makes the files that it lacks.
    make_files(&root, &declared, &args)
}

/// Checks that the instance that is there has every worktree, and makes its files when CLAUDE.md, the last of them, is not there.
fn reopen(root: &Path, declared: &Workspace, args: &Args) -> Result<(), Error> {
    let repos = instance::lacking(root, declared, &args.name, RETRY)?;
    if !repos.is_empty() {
        return Err(Error::Instance(InstanceError::InstanceIncomplete {
            instance: args.name.as_str().to_owned(),
            repos,
            retry: Some(RETRY),
        }));
    }
    let outcome = if instance::exists(&instance::dir(root, &args.name).join("CLAUDE.md"))? {
        "nothing was changed"
    } else {
        make_files(root, declared, args)?;
        "only the files that it lacked were made"
    };
    output::notice(&format!(
        "the instance {} is there already, so {outcome}",
        quote(args.name.as_str())
    ));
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
    Error::Arguments(ArgsError::BadInternalArgument {
        verb: "open",
        what,
        reason,
    })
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
        None => Err(Error::Arguments(ArgsError::MissingInternalArgument {
            verb: "open",
            what,
            takes: "<instance> <purpose> [<repo>=pr:<N>...]",
        })),
    }
}
