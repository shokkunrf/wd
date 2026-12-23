//! The errors of the arguments that several commands share.

use std::ffi::OsString;
use std::fmt;

use crate::output::{fit_lines, quote};

#[derive(Debug)]
pub enum ArgsError {
    /// An argument of a verb of `wd internal` that makes an instance is missing.
    MissingInternalArgument {
        verb: &'static str,
        what: &'static str,
        /// All the arguments that the verb takes.
        takes: &'static str,
    },
    /// An argument of a verb of `wd internal` that makes an instance is not in its format.
    BadInternalArgument {
        verb: &'static str,
        what: &'static str,
        /// Says what is wrong with the value, without the value when it may be long.
        reason: String,
    },
    /// An argument of a command that takes only names.
    ArgumentNotUtf8 {
        command: &'static str,
        value: OsString,
    },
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
    /// A command that takes `<name> <instance>` was given nothing.
    MissingInstanceTarget {
        command: &'static str,
    },
    /// A command that takes `<name> <instance>` has no name of an instance.
    NoInstance {
        command: &'static str,
    },
    /// A command that takes the name of an instance was given several.
    ManyInstances {
        command: &'static str,
        names: Vec<String>,
    },
    BadInstanceName {
        reason: String,
    },
    /// `exec` was given no command after `--`.
    MissingCommand {
        command: &'static str,
        takes: &'static str,
    },
}

impl fmt::Display for ArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgsError::MissingInternalArgument { verb, what, takes } => write!(
                f,
                "wd internal {verb} is missing {what}: wd internal {verb} {takes}"
            ),
            ArgsError::BadInternalArgument { verb, what, reason } => write!(
                f,
                "the argument {what} of wd internal {verb} is invalid\n{}",
                fit_lines("", reason)
            ),
            ArgsError::ArgumentNotUtf8 { command, value } => write!(
                f,
                "the argument of wd {command} {} is not valid UTF-8",
                quote(&value.to_string_lossy())
            ),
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
            ArgsError::MissingInstanceTarget { command } => write!(
                f,
                "wd {command} needs the name of a workspace: wd {command} <name> <instance>"
            ),
            ArgsError::NoInstance { command } => write!(
                f,
                "wd {command} needs the name of an instance: wd {command} <name> <instance>"
            ),
            ArgsError::ManyInstances { command, names } => {
                let names: Vec<String> = names.iter().map(|name| quote(name)).collect();
                write!(
                    f,
                    "wd {command} takes one instance name, but it was given {}; give one: wd {command} <name> <instance>",
                    names.join(", ")
                )
            }
            ArgsError::BadInstanceName { reason } => {
                write!(f, "the instance name is invalid: {reason}")
            }
            ArgsError::MissingCommand { command, takes } => write!(
                f,
                "wd {command} needs a command after --: wd {command} {takes} -- <command>"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::assert_shows_whole;

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            ArgsError::MissingInternalArgument {
                verb: "open",
                what: "<instance>",
                takes: "<instance> <purpose> [<repo>=pr:<N>...]",
            },
            ArgsError::BadInternalArgument {
                verb: "open",
                what: "<instance>",
                reason: "x".repeat(400),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
