//! The reading of command line arguments that the commands which point to a workspace share.

use std::ffi::OsString;

use crate::args::error::ArgsError;
use crate::error::Error;
use crate::name::Name;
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
