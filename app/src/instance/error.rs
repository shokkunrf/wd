//! The errors of making an instance and of finding one.

use std::fmt;
use std::path::PathBuf;

use crate::bare::Lack;
use crate::error::{DETAIL_LINES, Error, more_lines, quote_path};
use crate::output::{CLIP, clip, escape, fit, quote};
use crate::workspace::Agent;
use crate::yaml;

#[derive(Debug)]
pub enum InstanceError {
    /// The local branch of a new instance has commits that its base does not have.
    BranchKept {
        repo: String,
        branch: String,
        /// The base as `origin/<branch>`.
        base: String,
        /// The command that the user runs again once the branch is dealt with.
        retry: &'static str,
    },
    /// The branch that `default_ref` names is not in origin.
    BaseMissing {
        repo: String,
        branch: String,
        /// The command that the user runs again, when it is not `wd up` and so reads the workspace.yaml that `wd up` applied.
        retry: Option<&'static str>,
    },
    /// `.wd/workspace.yaml`, which the last `wd internal up` copies, is not there.
    WorkspaceCopyMissing { path: PathBuf },
    /// `.wd/workspace.yaml` does not pass validate. One line per problem.
    WorkspaceCopyInvalid {
        path: PathBuf,
        problems: Vec<yaml::Error>,
    },
    /// `instances/<instance>/` is there, but these repos have no worktree there that can be used.
    InstanceIncomplete {
        instance: String,
        repos: Vec<(String, Lack)>,
        /// The command that the user runs again, when it goes on with the instance.
        retry: Option<&'static str>,
    },
    /// `instances/<instance>/` of a new instance is there already, with every worktree.
    InstanceExists { instance: String, agent: Agent },
    /// The bare of a repo of workspace.yaml is not there.
    BareMissing { repo: String, path: PathBuf },
    /// Several repos stop the making of an instance before anything is made, each with a message of one line.
    InstanceBlocked {
        instance: String,
        problems: Vec<Error>,
    },
    /// There is no instance to run a command in.
    InstanceAbsent { instance: String },
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstanceError::BranchKept {
                repo,
                branch,
                base,
                retry,
            } => write!(
                f,
                "the branch {} of the repo {} has commits that its base lacks\nthose commits are not in {}, so the branch cannot be moved to the base of the new worktree\npush the branch to origin, where it becomes the base, or rename it in repos/{}.git, and run {retry} again",
                quote(&clip(branch, CLIP)),
                quote(repo),
                quote(&clip(base, CLIP)),
                escape(repo)
            ),
            InstanceError::BaseMissing {
                repo,
                branch,
                retry,
            } => {
                writeln!(
                    f,
                    "origin of the repo {} has no branch {}, which default_ref of the repo names",
                    quote(repo),
                    quote(&clip(branch, CLIP))
                )?;
                match retry {
                    Some(retry) => write!(
                        f,
                        "fix default_ref in workspace.yaml and run wd up on the host, or push the branch, and run {retry} again"
                    ),
                    None => write!(f, "fix default_ref in workspace.yaml or push the branch"),
                }
            }
            InstanceError::WorkspaceCopyMissing { path } => write!(
                f,
                "wd up has not finished, since the copy of workspace.yaml is not there\n{}\nrun wd up on the host",
                fit("the file: ", &quote_path(path))
            ),
            InstanceError::WorkspaceCopyInvalid { path, problems } => {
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
            InstanceError::InstanceIncomplete {
                instance,
                repos,
                retry,
            } => {
                write!(
                    f,
                    "the instance {} is there but is not complete, so nothing was changed",
                    quote(instance)
                )?;
                for (repo, lack) in repos.iter().take(DETAIL_LINES - 2) {
                    let lack = match lack {
                        Lack::Absent => "it has no worktree in the instance",
                        Lack::Unfinished => "a run that was making its worktree was killed",
                        Lack::Gone => "its worktree is gone or broken",
                    };
                    write!(f, "\nthe repo {}: {lack}", quote(repo))?;
                }
                if repos.len() > DETAIL_LINES - 2 {
                    write!(f, "\n{}", more_lines(repos.len() - (DETAIL_LINES - 2)))?;
                }
                write!(
                    f,
                    "\nrun wd up on the host, which makes the worktrees{}",
                    retry.map_or_else(String::new, |retry| format!(", and run {retry} again"))
                )
            }
            InstanceError::InstanceExists { instance, agent } => write!(
                f,
                "the instance {} is there already, so nothing was changed\nrun {} on the host to work in it, or give another name",
                quote(instance),
                match agent {
                    Agent::Claude => "wd open",
                    Agent::None => "wd exec",
                }
            ),
            InstanceError::BareMissing { repo, path } => write!(
                f,
                "the bare of the repo {} is not there\n{}\nrun wd up on the host",
                quote(repo),
                fit("it does not exist: ", &quote_path(path))
            ),
            InstanceError::InstanceBlocked { instance, problems } => {
                write!(
                    f,
                    "{} repos stop the making of the instance {}, so nothing was made:",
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
            InstanceError::InstanceAbsent { instance } => write!(
                f,
                "there is no instance {}, so no command was run\nmake it with wd new on the host",
                quote(instance)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::shown::{assert_shows_whole, long_name, long_path};

    #[test]
    fn the_errors_of_internal_open_about_the_instance_end_with_the_next_step_on_a_line_of_its_own()
    {
        let incomplete = InstanceError::InstanceIncomplete {
            instance: "work".to_owned(),
            repos: vec![
                ("app".to_owned(), Lack::Absent),
                ("tool".to_owned(), Lack::Gone),
            ],
            retry: Some("wd open"),
        };
        assert_eq!(
            incomplete.to_string().lines().collect::<Vec<_>>(),
            [
                "the instance \"work\" is there but is not complete, so nothing was changed",
                "the repo \"app\": it has no worktree in the instance",
                "the repo \"tool\": its worktree is gone or broken",
                "run wd up on the host, which makes the worktrees, and run wd open again",
            ]
        );
    }

    #[test]
    fn several_repos_that_stop_an_open_are_named_one_per_line_and_counted_after_fifteen() {
        let problem = |n: usize| InstanceError::BaseMissing {
            repo: format!("r{n}"),
            branch: "gone".to_owned(),
            retry: Some("wd open"),
        };
        let err = InstanceError::InstanceBlocked {
            instance: "work".to_owned(),
            problems: (0..20).map(|n| Error::Instance(problem(n))).collect(),
        };
        let text = err.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 17, "{text}");
        assert!(lines[0].starts_with("20 repos stop the making of the instance \"work\""));
        assert!(lines[1].contains("\"r0\""));
        assert!(lines[2].starts_with("  fix default_ref"), "{text}");
        assert_eq!(lines[16], "and 25 more");
    }

    #[test]
    fn the_errors_fit_in_lines_that_the_host_shows_whole() {
        for err in [
            InstanceError::BaseMissing {
                repo: long_name(),
                branch: "b".repeat(100),
                retry: Some("wd open"),
            },
            InstanceError::WorkspaceCopyMissing {
                path: long_path().join(".wd/workspace.yaml"),
            },
            InstanceError::InstanceIncomplete {
                instance: long_name(),
                repos: (0..20)
                    .map(|n| (format!("{n}{}", long_name()), Lack::Unfinished))
                    .collect(),
                retry: Some("wd open"),
            },
            InstanceError::InstanceExists {
                instance: long_name(),
                agent: Agent::Claude,
            },
            InstanceError::InstanceAbsent {
                instance: long_name(),
            },
            InstanceError::BareMissing {
                repo: long_name(),
                path: long_path(),
            },
            InstanceError::WorkspaceCopyInvalid {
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
        ] {
            assert_shows_whole(&err);
        }
    }
}
