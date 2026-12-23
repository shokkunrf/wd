//! `wd internal pre-push <remote> <url>`: the pre-push hook, which refuses a push to the branch that origin/HEAD points to.

use std::ffi::OsStr;
use std::io::{self, BufRead, Read};
use std::path::Path;

use crate::commands::internal::pre_push::error::PrePushError;
use crate::error::Error;
use crate::location::Runs;
use crate::output::escape;
use crate::process::{self, Stdin};

pub mod error;

pub const RUNS: Runs = Runs::Container;

const ORIGIN_HEAD: &str = "refs/remotes/origin/HEAD";
const REMOTE_PREFIX: &[u8] = b"refs/remotes/origin/";
const HEADS_PREFIX: &[u8] = b"refs/heads/";
const RUN_UP: &str =
    "; run wd up on the host, which sets origin/HEAD of each repo in the container";
/// The most bytes of one line of the hook's input read at once, so that a line without an end cannot fill the memory.
const LINE_LIMIT: u64 = 64 << 10;

/// `parser` has consumed the verb. The repo is the one that git names in `GIT_DIR` for the hook, which is not the repo of the working directory when the push uses `--git-dir`.
pub fn run(parser: &mut lexopt::Parser) -> Result<(), Error> {
    let remote = parser.value()?;
    parser.value()?;
    if let Some(arg) = parser.next()? {
        return Err(arg.unexpected().into());
    }
    let refs = remote_refs(io::stdin().lock())?;
    if refs.is_empty() {
        return Ok(());
    }
    let protected = protected_branch()?;
    if pushes_to(&refs, &protected) {
        return Err(Error::PrePush(PrePushError::ProtectedPush {
            remote: remote.to_string_lossy().into_owned(),
            branch: String::from_utf8_lossy(&protected).into_owned(),
        }));
    }
    Ok(())
}

/// The remote ref of each line `<local ref> <local SHA> <remote ref> <remote SHA>`, where only the local ref may have spaces.
fn remote_refs(mut input: impl BufRead) -> Result<Vec<Vec<u8>>, Error> {
    let mut refs = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut input)
            .take(LINE_LIMIT)
            .read_until(b'\n', &mut line)
            .map_err(Error::Stdin)?;
        if read == 0 {
            return Ok(refs);
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let fields: Vec<&[u8]> = text.rsplitn(4, |byte| *byte == b' ').collect();
        match fields[..] {
            [_, remote_ref, _, _] if !fields.contains(&&b""[..]) => refs.push(remote_ref.to_vec()),
            _ => {
                return Err(Error::PrePush(PrePushError::PushLine {
                    line: String::from_utf8_lossy(text).into_owned(),
                }));
            }
        }
    }
}

/// The branch that `refs/remotes/origin/HEAD` points to in the repo of the hook.
fn protected_branch() -> Result<Vec<u8>, Error> {
    let unknown = |reason: String| Error::PrePush(PrePushError::ProtectedUnknown { reason });
    // The git wrapper drops the GIT_ variables, so the repo is named here and not found from the working directory.
    let git_dir = std::env::var_os("GIT_DIR")
        .filter(|dir| !dir.is_empty())
        .ok_or_else(|| {
            unknown("GIT_DIR is not set, which git sets for a hook; run this only as the pre-push hook of git".to_owned())
        })?;
    let args = [
        OsStr::new("--git-dir"),
        git_dir.as_os_str(),
        OsStr::new("symbolic-ref"),
        OsStr::new("--quiet"),
        OsStr::new(ORIGIN_HEAD),
    ];
    let output =
        process::git(Path::new("."), &args, &[], Stdin::Null).map_err(|err| Error::GitSpawn {
            reason: err.to_string(),
        })?;
    match output.status.code() {
        Some(0) => {}
        Some(1) => return Err(unknown(format!("{ORIGIN_HEAD} is not set{RUN_UP}"))),
        _ => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(unknown(format!(
                "git failed to read {ORIGIN_HEAD} ({}): {}; check that the repo of the hook is intact",
                output.status,
                escape(stderr.trim_end())
            )));
        }
    }
    let target = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    match target.strip_prefix(REMOTE_PREFIX) {
        Some(branch) if !branch.is_empty() => Ok(branch.to_vec()),
        _ => Err(unknown(format!(
            "{ORIGIN_HEAD} does not point to a branch of origin{RUN_UP}"
        ))),
    }
}

fn pushes_to(remote_refs: &[Vec<u8>], branch: &[u8]) -> bool {
    remote_refs.iter().any(|remote_ref| {
        remote_ref
            .strip_prefix(HEADS_PREFIX)
            .is_some_and(|name| name == branch)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_remote_ref_is_the_third_field_of_each_line() {
        let input = b"refs/heads/a 1111 refs/heads/main 0000\n(delete) 0000 refs/heads/x 2222\n";
        assert_eq!(
            remote_refs(&input[..]).unwrap(),
            [b"refs/heads/main".to_vec(), b"refs/heads/x".to_vec()]
        );
        assert!(remote_refs(&b""[..]).unwrap().is_empty());
    }

    #[test]
    fn the_local_ref_may_have_spaces() {
        let input = b"HEAD@{1 minute ago} 1111 refs/heads/feature 0000\n";
        assert_eq!(
            remote_refs(&input[..]).unwrap(),
            [b"refs/heads/feature".to_vec()]
        );
    }

    #[test]
    fn a_line_without_four_fields_is_refused() {
        for input in [
            &b"a b c\n"[..],
            b"\n",
            b"a  c d\n",
            b" b c d\n",
            b"a b c \n",
        ] {
            let err = remote_refs(input).unwrap_err();
            assert!(
                matches!(err, Error::PrePush(PrePushError::PushLine { .. })),
                "{input:?}"
            );
        }
    }

    #[test]
    fn only_the_branch_of_that_name_is_pushed_to() {
        let refs = |names: &[&str]| -> Vec<Vec<u8>> {
            names.iter().map(|name| name.as_bytes().to_vec()).collect()
        };
        assert!(pushes_to(&refs(&["refs/heads/main"]), b"main"));
        assert!(pushes_to(
            &refs(&["refs/heads/x", "refs/heads/main"]),
            b"main"
        ));
        assert!(!pushes_to(
            &refs(&["refs/heads/main2", "refs/heads/x/main"]),
            b"main"
        ));
        assert!(!pushes_to(&refs(&["refs/tags/main", "main"]), b"main"));
        assert!(pushes_to(&refs(&["refs/heads/feat/a"]), b"feat/a"));
    }
}
