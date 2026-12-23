//! The reading of command line arguments that several commands share.

use std::ffi::OsString;

use crate::args::error::ArgsError;
use crate::error::Error;
use crate::name::Name;
use crate::output;
use crate::repo_url::RepoUrl;

pub mod error;

/// What a command was given to point at a workspace.
pub enum Target {
    Url(RepoUrl),
    Name(Name),
}

/// Tells a URL from a name, and stops at what is neither.
pub fn target(arg: &str) -> Result<Target, Error> {
    let url_reason = match RepoUrl::parse(arg) {
        Ok(url) => return Ok(Target::Url(url)),
        Err(reason) => reason,
    };
    match Name::parse(arg) {
        Ok(name) => Ok(Target::Name(name)),
        Err(name_reason) => Err(Error::Arguments(ArgsError::NeitherUrlNorName {
            arg: arg.to_owned(),
            url_reason,
            name_reason,
        })),
    }
}

/// The name of a workspace for a command that takes no URL, which stops at a URL.
pub fn name_only(command: &'static str, arg: &str) -> Result<Name, Error> {
    match target(arg)? {
        Target::Name(name) => Ok(name),
        Target::Url(_) => Err(Error::Arguments(ArgsError::UrlForName {
            command,
            arg: arg.to_owned(),
        })),
    }
}

pub fn utf8(value: OsString, what: &'static str) -> Result<String, Error> {
    value
        .into_string()
        .map_err(|value| Error::NotUtf8 { what, value })
}

/// The option, without its dashes, that skips the checks before something is removed.
pub const FORCE: &str = "force";

/// The arguments that are left, for a command that takes no option.
pub fn values(command: &'static str, parser: &mut lexopt::Parser) -> Result<Vec<String>, Error> {
    let (values, force) = values_and_force(command, parser)?;
    if force {
        return Err(lexopt::Arg::Long(FORCE).unexpected().into());
    }
    Ok(values)
}

/// The arguments that are left and whether `--force` is one of them, for a command that takes no other option.
pub fn values_and_force(
    command: &'static str,
    parser: &mut lexopt::Parser,
) -> Result<(Vec<String>, bool), Error> {
    use lexopt::prelude::*;

    let mut values = Vec::new();
    let mut force = false;
    while let Some(arg) = parser.next()? {
        match arg {
            Long(FORCE) => force = true,
            Value(value) => values.push(value.into_string().map_err(|value| {
                Error::Arguments(ArgsError::ArgumentNotUtf8 { command, value })
            })?),
            _ => return Err(arg.unexpected().into()),
        }
    }
    Ok((values, force))
}

/// The arguments before the first `--`, and the command after it, which is empty when there is none.
pub fn command(parser: &mut lexopt::Parser) -> Result<(Vec<OsString>, Vec<OsString>), Error> {
    let mut before: Vec<OsString> = parser.raw_args()?.collect();
    let Some(split) = before.iter().position(|arg| arg == "--") else {
        return Ok((before, Vec::new()));
    };
    let after = before.split_off(split).split_off(1);
    Ok((before, after))
}

/// The workspace and the instance that `values`, which are `<name> <instance>`, point to.
pub fn instance(command: &'static str, values: Vec<String>) -> Result<(Name, Name), Error> {
    let mut values = values.into_iter();
    let first = values
        .next()
        .ok_or(Error::Arguments(ArgsError::MissingInstanceTarget {
            command,
        }))?;
    let workspace = name_only(command, &first)?;
    let rest: Vec<String> = values.collect();
    let instance = match rest.as_slice() {
        [] => return Err(Error::Arguments(ArgsError::NoInstance { command })),
        [one] => Name::parse(one)
            .map_err(|reason| Error::Arguments(ArgsError::BadInstanceName { reason }))?,
        _ => {
            return Err(Error::Arguments(ArgsError::ManyInstances {
                command,
                names: rest,
            }));
        }
    };
    Ok((workspace, instance))
}

/// The one argument of a verb of `wd internal`, which is the name of an instance.
pub fn internal_instance(verb: &'static str, parser: &mut lexopt::Parser) -> Result<Name, Error> {
    use lexopt::prelude::*;

    const WHAT: &str = "<instance>";
    let mut name = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Value(value) if name.is_none() => {
                name = Some(utf8(value, "the argument of wd internal")?);
            }
            _ => return Err(arg.unexpected().into()),
        }
    }
    let name = name.ok_or(Error::Arguments(ArgsError::MissingInternalArgument {
        verb,
        what: WHAT,
        takes: WHAT,
    }))?;
    // A clipped text is never a name, since it ends with `...`.
    Name::parse(&output::clip(&name, output::CLIP)).map_err(|reason| {
        Error::Arguments(ArgsError::BadInternalArgument {
            verb,
            what: WHAT,
            reason,
        })
    })
}
