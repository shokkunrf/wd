//! Step 12: `wd internal up` in the container sets up the repos of the workspace from the commit that step 3 read.

use std::ffi::OsStr;

use super::start::Place;
use crate::error::Error;
use crate::name::Name;
use crate::output::{self, TAIL_CUT, Untrusted};
use crate::process;
use crate::repo_url::RepoUrl;

/// Where the container has the executable of wd, which the host calls by this path and not through PATH.
const CONTAINER_WD: &str = "/usr/local/wd/wd";

/// The data that `wd internal up` gets, which the container checks again.
pub(super) struct Call<'a> {
    /// The `name` of workspace.yaml, which is the `WD_WORKSPACE` of the container.
    pub name: &'a Name,
    /// The commit of `origin/HEAD` of the control that step 3 read.
    pub sha: &'a str,
    pub control: &'a Name,
    pub control_url: &'a RepoUrl,
}

/// Runs `devcontainer exec` with the same paths as `devcontainer up`, in the directory that wd wrote the generated files to. What the container writes is shown behind `> `, on success too, since `wd internal up` reports what it left alone there.
pub(super) fn run(workspace: &Name, place: &Place, call: &Call) -> Result<(), Error> {
    output::notice(&format!(
        "running wd internal up in the container of {}; this can take minutes",
        workspace.as_str()
    ));
    let args = [
        OsStr::new("exec"),
        OsStr::new("--workspace-folder"),
        place.folder.as_os_str(),
        OsStr::new("--config"),
        place.config.as_os_str(),
        OsStr::new("--"),
        OsStr::new(CONTAINER_WD),
        OsStr::new("internal"),
        OsStr::new("up"),
        OsStr::new(call.name.as_str()),
        OsStr::new(call.sha),
        OsStr::new(call.control.as_str()),
        OsStr::new(call.control_url.as_str()),
    ];
    let cwd = place.config.parent().unwrap_or(place.folder);
    let logged = process::devcontainer(&workspace.project(), &args, cwd).map_err(|err| {
        Error::DevcontainerSpawn {
            command: "devcontainer exec",
            reason: err.to_string(),
        }
    })?;
    let stdout: Vec<Untrusted> = String::from_utf8_lossy(&logged.stdout)
        .lines()
        .map(|line| Untrusted::new(line.to_owned()))
        .collect();
    let stderr: Vec<Untrusted> = logged.stderr.into_iter().map(Untrusted::new).collect();
    if logged.status.success() {
        show(
            "what it wrote to its standard error",
            &stderr,
            logged.stderr_cut,
        );
        show("what it wrote to its standard output", &stdout, false);
        return Ok(());
    }
    Err(Error::InternalUp {
        name: workspace.as_str().to_owned(),
        status: logged.status.to_string(),
        stderr,
        stderr_cut: logged.stderr_cut,
        stdout,
    })
}

/// Writes `lines` as a block under `heading`, or nothing when there is none.
fn show(heading: &str, lines: &[Untrusted], cut: bool) {
    let lines: Vec<String> = lines
        .iter()
        .map(Untrusted::sanitized)
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return;
    }
    let mut text = format!("{heading}:\n{}", output::quote_block(&lines));
    if cut {
        text.push_str(TAIL_CUT);
    }
    output::notice(text.trim_end());
}
