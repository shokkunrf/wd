//! The errors of `wd internal open`.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{DETAIL_LINES, Error, more_lines, quote_path};
use crate::output::{escape, fit, fit_lines, quote, shell_word};

/// A worktree that `wd internal open` made and could not remove again.
#[derive(Debug)]
pub struct LeftWorktree {
    /// The bare that the worktree is registered in.
    pub bare: PathBuf,
    pub path: PathBuf,
    /// Why git did not remove it, in one line.
    pub reason: String,
}

#[derive(Debug)]
pub enum InternalOpenError {
    /// An argument of `wd internal open` is missing.
    MissingOpenArgument { what: &'static str },
    /// An argument of `wd internal open` is not in its format.
    BadOpenArgument {
        what: &'static str,
        /// Says what is wrong with the value, without the value when it may be long.
        reason: String,
    },
    /// The repo of a `<repo>=pr:<N>` argument is not in repos[] of workspace.yaml.
    RefRepoUnknown { repo: String },
    /// An instance cannot be opened at a pull request yet.
    RefsUnsupported { refs: Vec<String> },
    /// The instance is open, with other refs than the ones that were asked for.
    RefsDiffer {
        instance: String,
        /// Each as `<repo>=pr:<N>`.
        requested: Vec<String>,
        recorded: Vec<String>,
    },
    /// `instances/<instance>/` was made by another run between the check and the claim.
    InstanceClaimed { instance: String, path: PathBuf },
    /// Several repos stop `wd internal open` before anything is made, each with a message of one line.
    OpenBlocked {
        instance: String,
        problems: Vec<Error>,
    },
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
}

/// The lines of the stop that a failed rollback follows, apart from the line that says how many were left out.
const CAUSE_LINES: usize = 4;

/// The worktrees that a failed rollback lists, which the rest are counted after.
const LEFT_SHOWN: usize = 3;

impl fmt::Display for InternalOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InternalOpenError::MissingOpenArgument { what } => write!(
                f,
                "wd internal open is missing {what}\nit takes <instance> <purpose> [<repo>=pr:<N>...], which wd open on the host gives"
            ),
            InternalOpenError::BadOpenArgument { what, reason } => write!(
                f,
                "the argument {what} of wd internal open is invalid\n{}\nwd open on the host gives it, so run wd open again with a valid one",
                fit_lines("", reason)
            ),
            InternalOpenError::RefRepoUnknown { repo } => write!(
                f,
                "the repo {} of a <repo>=pr:<N> argument is not in repos of workspace.yaml\ngive a repo of the workspace",
                quote(repo)
            ),
            InternalOpenError::RefsUnsupported { refs } => {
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
            InternalOpenError::RefsDiffer {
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
            InternalOpenError::InstanceClaimed { instance, path } => write!(
                f,
                "the directory of the instance was made by another run while this one began, so nothing was changed\n{}\nif no other wd open of the instance {} is running, check what is there and run wd open again",
                fit("the directory: ", &quote_path(path)),
                quote(instance)
            ),
            InternalOpenError::OpenBlocked { instance, problems } => {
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
            InternalOpenError::RollbackFailed {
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, fetch_failure, long_name, long_path};
    use crate::instance::error::InstanceError;
    use crate::output::{CLIP, clip};

    fn left(repo: &str, reason: &str) -> LeftWorktree {
        LeftWorktree {
            bare: PathBuf::from(format!("/ws/repos/{repo}.git")),
            path: PathBuf::from(format!("/ws/instances/work/repos/{repo}")),
            reason: reason.to_owned(),
        }
    }

    #[test]
    fn a_stop_of_internal_open_that_could_not_be_taken_back_stays_well_within_the_detail_lines() {
        let err = InternalOpenError::RollbackFailed {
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
        let err = InternalOpenError::RollbackFailed {
            cause: Box::new(Error::Instance(InstanceError::ClockUnusable)),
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
        let err = InternalOpenError::RollbackFailed {
            cause: Box::new(Error::Instance(InstanceError::ClockUnusable)),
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
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            InternalOpenError::MissingOpenArgument { what: "<instance>" },
            InternalOpenError::BadOpenArgument {
                what: "<instance>",
                reason: "x".repeat(400),
            },
            InternalOpenError::RefRepoUnknown {
                repo: clip(&"r".repeat(150), CLIP),
            },
            InternalOpenError::InstanceClaimed {
                instance: long_name(),
                path: long_path(),
            },
            InternalOpenError::RefsUnsupported {
                refs: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
            },
            InternalOpenError::RefsDiffer {
                instance: long_name(),
                requested: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
                recorded: Vec::new(),
            },
            InternalOpenError::RefsDiffer {
                instance: long_name(),
                requested: Vec::new(),
                recorded: (0..20).map(|n| format!("{}=pr:{n}", long_name())).collect(),
            },
        ] {
            assert_shows_whole(&err);
        }
    }
}
