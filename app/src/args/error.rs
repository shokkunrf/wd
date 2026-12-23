//! The errors of the arguments that several commands share.

use std::fmt;

use crate::output::quote;

#[derive(Debug)]
pub enum ArgsError {
    NeitherUrlNorName {
        arg: String,
        url_reason: String,
        name_reason: String,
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
    BadInstanceName {
        reason: String,
    },
}

impl fmt::Display for ArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgsError::NeitherUrlNorName {
                arg,
                url_reason,
                name_reason,
            } => write!(
                f,
                "{} is neither the URL of a control nor the name of a workspace\nas a URL: {url_reason}\nas a name: {name_reason}",
                quote(arg)
            ),
            ArgsError::UrlForName { command, arg } => write!(
                f,
                "wd {command} points to a workspace by its name, and {} is a URL; give the name that the workspace was brought up as",
                quote(arg)
            ),
            ArgsError::MissingName { command, usage } => {
                write!(f, "wd {command} needs the name of a workspace: {usage}")
            }
            ArgsError::OpenNoInstance => write!(
                f,
                "wd open needs the name of an instance or a reference: wd open <name> <instance>"
            ),
            ArgsError::BadInstanceName { reason } => {
                write!(f, "the instance name is invalid: {reason}")
            }
        }
    }
}
