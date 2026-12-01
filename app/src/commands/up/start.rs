//! Step 11: `devcontainer up` creates the container, starts a stopped one, and leaves a running one as it is.

use std::ffi::OsStr;
use std::path::Path;

use super::jsonc;
use crate::error::Error;
use crate::name::Name;
use crate::output::{self, Untrusted};
use crate::process;

/// Where the devcontainer CLI is pointed to, which are the same two paths as the ones that wd shows for `devcontainer exec`.
pub(super) struct Place<'a> {
    pub folder: &'a Path,
    pub config: &'a Path,
}

/// The keys of the result of `devcontainer up` that are shown, in this order.
const RESULT_KEYS: [&str; 3] = ["outcome", "message", "description"];

/// Runs `devcontainer up` with the explicit paths, and with the git root not mounted, in the directory that wd wrote the generated files to. Nothing of it is shown unless it fails, and then only the end of its standard error and the fields of its result.
pub(super) fn run(name: &Name, place: &Place) -> Result<(), Error> {
    output::notice(&format!(
        "running devcontainer up for {}; this can take minutes",
        name.as_str()
    ));
    let args = [
        OsStr::new("up"),
        OsStr::new("--workspace-folder"),
        place.folder.as_os_str(),
        OsStr::new("--config"),
        place.config.as_os_str(),
        OsStr::new("--mount-workspace-git-root"),
        OsStr::new("false"),
    ];
    let cwd = place.config.parent().unwrap_or(place.folder);
    let logged = process::devcontainer(&name.project(), &args, cwd).map_err(|err| {
        Error::DevcontainerSpawn {
            command: "devcontainer up",
            reason: err.to_string(),
        }
    })?;
    if logged.status.success() {
        return Ok(());
    }
    Err(Error::DevcontainerUp {
        name: name.as_str().to_owned(),
        status: logged.status.to_string(),
        stderr: logged.stderr.into_iter().map(Untrusted::new).collect(),
        stderr_cut: logged.stderr_cut,
        result: result_lines(&logged.stdout),
    })
}

/// The `outcome`, `message` and `description` that the last line of the standard output holds as strings, one line per line of a value. Nothing when that line is not a JSON object.
fn result_lines(stdout: &[u8]) -> Vec<Untrusted> {
    let text = String::from_utf8_lossy(stdout);
    let Some(last) = text.lines().rev().find(|line| !line.trim().is_empty()) else {
        return Vec::new();
    };
    let Ok(document) = jsonc::parse(last.as_bytes()) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for key in RESULT_KEYS {
        let Some(value) = document
            .members
            .iter()
            .find(|member| member.key == key)
            .and_then(|member| member.value.as_str())
        else {
            continue;
        };
        for (index, line) in value.lines().enumerate() {
            lines.push(Untrusted::new(if index == 0 {
                format!("{key}: {line}")
            } else {
                line.to_owned()
            }));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(stdout: &str) -> Vec<String> {
        result_lines(stdout.as_bytes())
            .iter()
            .map(Untrusted::sanitized)
            .collect()
    }

    #[test]
    fn the_fields_of_the_last_json_line_are_shown_in_a_fixed_order() {
        assert_eq!(
            shown(
                "noise\n{\"description\":\"d1\\nd2\",\"extra\":1,\"message\":\"m\",\"outcome\":\"error\"}\n\n"
            ),
            ["outcome: error", "message: m", "description: d1", "d2"]
        );
        assert_eq!(
            shown("{\"outcome\":\"error\",\"message\":5}"),
            ["outcome: error"]
        );
    }

    #[test]
    fn a_result_that_is_not_a_json_object_shows_nothing() {
        for text in ["", "\n", "not json", "[1]", "{\"outcome\":", "\"error\""] {
            assert!(shown(text).is_empty(), "{text:?}");
        }
    }
}
