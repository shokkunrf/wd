// These tests run the built binary as a child process, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh directory outside any git working tree, since the root must not be inside one.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        // A leftover in the temporary directory is harmless, so a failure is not reported.
        #[allow(clippy::let_underscore_must_use)]
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Dir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

#[allow(clippy::unwrap_used)]
fn dir(test: &str) -> Dir {
    let dir = std::env::temp_dir().join(format!("wd-init-{}-{test}", std::process::id()));
    fs::create_dir_all(dir.join("home")).unwrap();
    Dir(dir)
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wd"));
    command
        .arg("init")
        .args(args)
        .env_clear()
        .env("HOME", dir.join("home"));
    command
}

#[allow(clippy::unwrap_used)]
fn init(dir: &Path, args: &[&str]) -> Output {
    command(dir, args).output().unwrap()
}

#[allow(clippy::unwrap_used)]
fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

fn assert_passes(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(out));
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

fn assert_fails(out: &Output, expected_stderr: &str) {
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(stderr(out), expected_stderr);
}

#[allow(clippy::unwrap_used)]
fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn config_dir(dir: &Path) -> PathBuf {
    dir.join("home/.config/wd")
}

fn config_yaml(dir: &Path) -> PathBuf {
    config_dir(dir).join("config.yaml")
}

fn identities_yaml(dir: &Path) -> PathBuf {
    config_dir(dir).join("identities.yaml")
}

#[allow(clippy::unwrap_used)]
fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn it_creates_the_root_its_directories_and_config_yaml() {
    let dir = dir("creates");
    let root = dir.join("a/b/root");
    assert_passes(&init(&dir, &["--root", text(&root)]));
    assert!(root.join("controls").is_dir());
    assert!(root.join("workspaces").is_dir());
    assert_eq!(
        fs::read_to_string(config_yaml(&dir)).unwrap(),
        format!("root: {}\n", text(&root))
    );
    assert_eq!(mode(&config_dir(&dir)), 0o700);
    assert_eq!(mode(&config_yaml(&dir)), 0o600);
    let ledger = fs::read_to_string(identities_yaml(&dir)).unwrap();
    assert!(ledger.contains("# identities:\n"), "{ledger}");
    assert!(ledger.lines().all(|line| line.starts_with('#')), "{ledger}");
    assert_eq!(mode(&identities_yaml(&dir)), 0o600);
}

#[test]
fn an_existing_ledger_is_left_untouched() {
    let dir = dir("ledger_kept");
    let root = dir.join("root");
    fs::create_dir_all(config_dir(&dir)).unwrap();
    fs::write(identities_yaml(&dir), "identities: {}\n").unwrap();
    fs::set_permissions(identities_yaml(&dir), fs::Permissions::from_mode(0o640)).unwrap();
    assert_passes(&init(&dir, &["--root", text(&root)]));
    assert_eq!(
        fs::read_to_string(identities_yaml(&dir)).unwrap(),
        "identities: {}\n"
    );
    assert_eq!(mode(&identities_yaml(&dir)), 0o640);
}

#[test]
fn a_symlink_in_place_of_the_ledger_is_refused() {
    let dir = dir("ledger_symlink");
    let root = dir.join("root");
    fs::create_dir_all(config_dir(&dir)).unwrap();
    std::os::unix::fs::symlink(dir.join("nowhere.yaml"), identities_yaml(&dir)).unwrap();
    assert_fails(
        &init(&dir, &["--root", text(&root)]),
        &format!(
            "wd: error: \"{}\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
            text(&identities_yaml(&dir))
        ),
    );
    assert!(!dir.join("nowhere.yaml").exists());
    assert!(!root.exists());
    assert!(!config_yaml(&dir).exists());
}

#[test]
fn a_second_run_with_the_same_root_passes_and_changes_nothing() {
    let dir = dir("again");
    let root = dir.join("root");
    assert_passes(&init(&dir, &["--root", text(&root)]));
    fs::write(root.join("workspaces/marker"), "").unwrap();
    let before = fs::read(config_yaml(&dir)).unwrap();
    assert_passes(&init(&dir, &[&format!("--root={}", text(&root))]));
    assert_passes(&init(&dir, &["--root", &format!("{}/", text(&root))]));
    assert!(root.join("workspaces/marker").is_file());
    assert_eq!(fs::read(config_yaml(&dir)).unwrap(), before);
}

#[test]
fn a_different_root_is_refused_showing_both_and_nothing_changes() {
    let dir = dir("conflict");
    let root = dir.join("root");
    let other = dir.join("other");
    assert_passes(&init(&dir, &["--root", text(&root)]));
    let before = fs::read(config_yaml(&dir)).unwrap();
    let config = text(&config_yaml(&dir)).to_owned();
    assert_fails(
        &init(&dir, &["--root", text(&other)]),
        &format!(
            "wd: error: \"{config}\" records the root \"{}\", but --root gives \"{}\"; nothing was written; to change the root, edit \"{config}\" yourself\n",
            text(&root),
            text(&other)
        ),
    );
    assert!(!other.exists());
    assert_eq!(fs::read(config_yaml(&dir)).unwrap(), before);
}

#[test]
fn a_different_root_given_with_dot_dot_is_refused_showing_the_value_and_what_it_resolves_to() {
    let dir = dir("conflict_dot_dot");
    let root = dir.join("root");
    assert_passes(&init(&dir, &["--root", text(&root)]));
    let before = fs::read(config_yaml(&dir)).unwrap();
    let config = text(&config_yaml(&dir)).to_owned();
    let given = format!("{}/missing/../other", text(&dir));
    let resolved = fs::canonicalize(&*dir).unwrap().join("other");
    assert_fails(
        &init(&dir, &["--root", &given]),
        &format!(
            "wd: error: \"{config}\" records the root \"{}\", but --root gives \"{given}\", which resolves to \"{}\"; nothing was written; to change the root, edit \"{config}\" yourself\n",
            text(&root),
            text(&resolved)
        ),
    );
    assert!(!resolved.exists());
    assert_eq!(fs::read(config_yaml(&dir)).unwrap(), before);
}

#[test]
fn a_root_that_needs_quotes_is_written_quoted() {
    let dir = dir("quoted");
    let root = dir.join("a #b");
    assert_passes(&init(&dir, &["--root", text(&root)]));
    assert_eq!(
        fs::read_to_string(config_yaml(&dir)).unwrap(),
        format!("root: \"{}\"\n", text(&root))
    );
    assert_passes(&init(&dir, &["--root", text(&root)]));
}

#[test]
fn a_symlink_in_place_of_config_yaml_is_refused_and_nothing_is_written() {
    let dir = dir("config_symlink");
    let root = dir.join("root");
    fs::create_dir_all(config_dir(&dir)).unwrap();
    fs::write(dir.join("target.yaml"), format!("root: {}\n", text(&root))).unwrap();
    std::os::unix::fs::symlink(dir.join("target.yaml"), config_yaml(&dir)).unwrap();
    assert_fails(
        &init(&dir, &["--root", text(&root)]),
        &format!(
            "wd: error: \"{}\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
            text(&config_yaml(&dir))
        ),
    );
    assert!(!root.exists());
}

#[test]
fn an_invalid_config_yaml_is_reported_by_line_and_column() {
    let dir = dir("config_invalid");
    let root = dir.join("root");
    fs::create_dir_all(config_dir(&dir)).unwrap();
    fs::write(config_yaml(&dir), "rot: /a\nroot: true\n").unwrap();
    let config = text(&config_yaml(&dir)).to_owned();
    assert_fails(
        &init(&dir, &["--root", text(&root)]),
        &format!(
            "wd: error: {config}: line 1, column 1: unknown key `rot`\n\
             wd: error: {config}: line 2, column 7: `root` must be a string, but the plain value \"true\" is read as a boolean; write it in quotes to use it as a string\n"
        ),
    );
    assert!(!root.exists());
}

#[test]
fn without_home_nothing_is_created() {
    let dir = dir("no_home");
    let root = dir.join("root");
    for home in [None, Some(""), Some("home")] {
        let mut command = command(&dir, &["--root", text(&root)]);
        command.env_remove("HOME");
        if let Some(home) = home {
            command.env("HOME", home);
        }
        assert_fails(
            &command.output().unwrap(),
            "wd: error: HOME is not set to an absolute path, so wd cannot find ~/.config/wd; set HOME\n",
        );
        assert!(!root.exists());
    }
}

#[test]
fn a_relative_root_is_refused_and_nothing_is_created() {
    let dir = dir("relative");
    let out = command(&dir, &["--root", "root"])
        .current_dir(&*dir)
        .output()
        .unwrap();
    assert_fails(
        &out,
        "wd: error: the root \"root\" from --root is not an absolute path; give a path that starts with \"/\"\n",
    );
    assert!(!dir.join("root").exists());
    assert!(!config_dir(&dir).exists());
}

#[test]
fn a_root_with_a_character_that_compose_cannot_hold_is_refused() {
    let dir = dir("control_char");
    for (c, code) in [
        ('\n', "U+000A"),
        ('\u{2028}', "U+2028"),
        ('\u{ffff}', "U+FFFF"),
    ] {
        let root = format!("{}/a{c}b", text(&dir));
        let out = init(&dir, &["--root", &root]);
        assert_eq!(out.status.code(), Some(1));
        assert!(
            stderr(&out).contains(&format!(
                "has the character {code}, which compose.yaml cannot hold"
            )),
            "{}",
            stderr(&out)
        );
        assert_eq!(fs::read_dir(&*dir).unwrap().count(), 1);
    }
}

#[test]
fn a_git_directory_or_file_above_the_root_is_refused_and_nothing_is_created() {
    let dir = dir("git_above");
    fs::create_dir_all(dir.join("repo/.git")).unwrap();
    fs::create_dir_all(dir.join("worktree")).unwrap();
    fs::write(dir.join("worktree/.git"), "gitdir: /elsewhere\n").unwrap();
    for parent in ["repo", "worktree"] {
        let root = dir.join(parent).join("sub/root");
        let out = init(&dir, &["--root", text(&root)]);
        assert_fails(
            &out,
            &format!(
                "wd: error: the root \"{}\" is inside a git working tree, since \"{}/{parent}/.git\" exists; remove that .git or choose a root outside any git working tree\n",
                text(&root),
                text(&dir)
            ),
        );
        assert!(!dir.join(parent).join("sub").exists());
        assert!(!config_dir(&dir).exists());
    }
}

#[test]
fn a_git_directory_above_the_realpath_of_the_root_is_refused() {
    let dir = dir("git_above_realpath");
    fs::create_dir_all(dir.join("repo/.git")).unwrap();
    fs::create_dir_all(dir.join("repo/deep/target")).unwrap();
    std::os::unix::fs::symlink(dir.join("repo/deep/target"), dir.join("link")).unwrap();
    let root = dir.join("link/root");
    let out = init(&dir, &["--root", text(&root)]);
    let found = fs::canonicalize(dir.join("repo")).unwrap().join(".git");
    assert_fails(
        &out,
        &format!(
            "wd: error: the root \"{}\" is inside a git working tree, since \"{}\" exists; remove that .git or choose a root outside any git working tree\n",
            text(&root),
            text(&found)
        ),
    );
    assert!(!dir.join("repo/deep/target/root").exists());
}

#[test]
fn a_git_directory_reached_through_a_missing_component_and_dot_dot_is_refused() {
    let dir = dir("git_after_dot_dot");
    fs::create_dir_all(dir.join("g/.git")).unwrap();
    let root = format!("{}/nonexist/../g", text(&dir));
    let out = init(&dir, &["--root", &root]);
    let found = fs::canonicalize(dir.join("g")).unwrap().join(".git");
    assert_fails(
        &out,
        &format!(
            "wd: error: the root \"{root}\" is inside a git working tree, since \"{}\" exists; remove that .git or choose a root outside any git working tree\n",
            text(&found)
        ),
    );
    assert!(!dir.join("nonexist").exists());
    assert!(!dir.join("g/controls").exists());
    assert!(!config_dir(&dir).exists());
}

#[test]
fn a_root_with_dot_dot_is_accepted_and_written_as_the_path_it_resolves_to() {
    let dir = dir("dot_dot");
    let given = format!("{}/nonexist/../root", text(&dir));
    assert_passes(&init(&dir, &["--root", &given]));
    let resolved = fs::canonicalize(&*dir).unwrap().join("root");
    assert!(resolved.join("controls").is_dir());
    assert!(resolved.join("workspaces").is_dir());
    assert!(!dir.join("nonexist").exists());
    assert_eq!(
        fs::read_to_string(config_yaml(&dir)).unwrap(),
        format!("root: {}\n", text(&resolved))
    );
    assert_passes(&init(&dir, &["--root", &given]));
}

#[test]
fn the_same_root_with_dot_dot_as_recorded_writes_nothing_and_passes() {
    let dir = dir("same_dot_dot");
    let given = format!("{}/nonexist/../root", text(&dir));
    fs::create_dir_all(config_dir(&dir)).unwrap();
    let recorded = format!("root: {given}\n");
    fs::write(config_yaml(&dir), &recorded).unwrap();
    assert_passes(&init(&dir, &["--root", &given]));
    assert_eq!(fs::read_to_string(config_yaml(&dir)).unwrap(), recorded);
    let resolved = fs::canonicalize(&*dir).unwrap().join("root");
    assert!(resolved.join("controls").is_dir());
}

#[test]
fn a_symlink_in_place_of_controls_is_refused() {
    let dir = dir("controls_symlink");
    let root = dir.join("root");
    fs::create_dir_all(dir.join("elsewhere")).unwrap();
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(dir.join("elsewhere"), root.join("controls")).unwrap();
    assert_fails(
        &init(&dir, &["--root", text(&root)]),
        &format!(
            "wd: error: \"{}/controls\" is a symlink, which wd does not follow; check where it points and remove it by hand\n",
            text(&root)
        ),
    );
}

#[test]
fn a_file_in_place_of_workspaces_is_refused() {
    let dir = dir("workspaces_file");
    let root = dir.join("root");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("workspaces"), "").unwrap();
    assert_fails(
        &init(&dir, &["--root", text(&root)]),
        &format!(
            "wd: error: \"{}/workspaces\" is not a directory; check what it is and remove it by hand\n",
            text(&root)
        ),
    );
}

const USAGE: &str = "\
wd: error: wd init needs one of --root and --workspace, so nothing was created
wd: error: wd init --root <dir> makes the directory where wd keeps controls/ and workspaces/ on this host; give its absolute path
wd: error: wd init --workspace <name> makes the templates of workspace.yaml and .devcontainer/ in the current directory, which is to be the worktree of the control
";

#[test]
fn the_root_flag_is_required_once_and_nothing_else_is_accepted() {
    let dir = dir("args");
    let root = dir.join("root");
    assert_fails(&init(&dir, &[]), USAGE);
    assert_fails(
        &init(&dir, &["--root", text(&root), "--root", text(&root)]),
        "wd: error: --root is given more than once; give it once\n",
    );
    assert_fails(
        &init(&dir, &["--root", text(&root), "--workspace", "demo"]),
        USAGE,
    );
    assert_fails(
        &init(&dir, &["extra"]),
        "wd: error: unexpected argument \"extra\"\n",
    );
    assert_fails(
        &init(&dir, &["--name", "x"]),
        "wd: error: invalid option '--name'\n",
    );
    assert!(!root.exists());
}

#[test]
fn a_root_is_made_only_on_the_host() {
    let dir = dir("container");
    let root = dir.join("root");
    let out = command(&dir, &["--root", text(&root)])
        .env("WD_WORKSPACE", "x")
        .output()
        .unwrap();
    assert_fails(
        &out,
        "wd: error: `wd init --root` runs only on the host, but WD_WORKSPACE is set, which marks the inside of a container; run it on the host\n",
    );
    assert!(!root.exists());
}

/// Runs `wd init --workspace <name>` in `control/` of the test, which is made.
#[allow(clippy::unwrap_used)]
fn init_workspace(dir: &Path, name: &str) -> Output {
    fs::create_dir_all(dir.join("control")).unwrap();
    command(dir, &["--workspace", name])
        .current_dir(dir.join("control"))
        .output()
        .unwrap()
}

fn validate(dir: &Path) -> Output {
    #[allow(clippy::unwrap_used)]
    Command::new(env!("CARGO_BIN_EXE_wd"))
        .arg("validate")
        .current_dir(dir.join("control"))
        .output()
        .unwrap()
}

#[allow(clippy::unwrap_used)]
fn read(dir: &Path, file: &str) -> String {
    fs::read_to_string(dir.join("control").join(file)).unwrap()
}

const FILES: [&str; 3] = [
    "workspace.yaml",
    ".devcontainer/devcontainer.json",
    ".devcontainer/Dockerfile",
];

const CREATED: &str = "\
wd: created workspace.yaml
wd: created .devcontainer/devcontainer.json
wd: created .devcontainer/Dockerfile
wd: replace every CHANGE_ME in workspace.yaml, check it with wd validate, and merge the files into the default branch of the control, from which wd up reads them
";

#[test]
fn the_templates_fail_validate_at_every_value_to_replace_and_pass_once_they_are_replaced() {
    for name in ["demo", "true", "null"] {
        let dir = dir(&format!("templates_{name}"));
        let out = init_workspace(&dir, name);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
        assert_eq!(stderr(&out), CREATED);
        let yaml = read(&dir, "workspace.yaml");
        let places: Vec<usize> = (1..)
            .zip(yaml.lines())
            .filter(|(_, line)| line.contains(": CHANGE_ME"))
            .map(|(number, _)| number)
            .collect();
        assert_eq!(places.len(), 4);
        let out = validate(&dir);
        assert_eq!(out.status.code(), Some(1));
        let told = stderr(&out);
        for line in places {
            assert!(told.contains(&format!("line {line}, ")), "{line}: {told}");
        }
        let filled = yaml
            .replace("control: CHANGE_ME", "control: sandbox")
            .replace("name: CHANGE_ME", "name: sandbox")
            .replace("url: CHANGE_ME", "url: https://github.com/me/sandbox.git")
            .replace("default_ref: CHANGE_ME", "default_ref: branch:main");
        fs::write(dir.join("control/workspace.yaml"), filled).unwrap();
        assert_passes(&validate(&dir));
    }
}

#[test]
fn a_file_or_a_dangling_symlink_in_place_of_one_of_the_templates_stops_before_anything_is_made() {
    for (at, file) in FILES.into_iter().enumerate() {
        for link in [false, true] {
            let dir = dir(&format!("there_{at}_{link}"));
            let control = dir.join("control");
            fs::create_dir_all(control.join(".devcontainer")).unwrap();
            if link {
                symlink("gone", control.join(file)).unwrap();
            } else {
                fs::write(control.join(file), "mine").unwrap();
            }
            assert_fails(
                &init_workspace(&dir, "demo"),
                &format!(
                    "wd: error: wd init writes over no file, and there is already: {file}; remove or edit by hand what is there\n"
                ),
            );
            for other in FILES {
                let there = fs::symlink_metadata(control.join(other)).is_ok();
                assert_eq!(there, other == file, "{other}");
            }
            if !link {
                assert_eq!(read(&dir, file), "mine");
            }
        }
    }
}

#[test]
fn a_symlink_in_place_of_devcontainer_is_not_followed() {
    let dir = dir("link");
    fs::create_dir_all(dir.join("control")).unwrap();
    fs::create_dir(dir.join("elsewhere")).unwrap();
    symlink("../elsewhere", dir.join("control/.devcontainer")).unwrap();
    let out = init_workspace(&dir, "demo");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("symlink"), "{}", stderr(&out));
    assert!(!dir.join("control/workspace.yaml").exists());
    assert_eq!(fs::read_dir(dir.join("elsewhere")).unwrap().count(), 0);
}

#[test]
fn a_stop_in_the_middle_leaves_no_file_that_would_stop_the_next_run() {
    let dir = dir("middle");
    let devcontainer = dir.join("control/.devcontainer");
    fs::create_dir_all(&devcontainer).unwrap();
    fs::set_permissions(&devcontainer, fs::Permissions::from_mode(0o555)).unwrap();
    let out = init_workspace(&dir, "demo");
    fs::set_permissions(&devcontainer, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(!dir.join("control/workspace.yaml").exists());
    assert_eq!(init_workspace(&dir, "demo").status.code(), Some(0));
}

#[test]
fn a_bad_or_repeated_workspace_name_makes_nothing() {
    let dir = dir("bad_name");
    for name in ["Demo", "", "a", "../x"] {
        let out = init_workspace(&dir, name);
        assert_eq!(out.status.code(), Some(1));
        let text = stderr(&out);
        assert!(
            text.starts_with("wd: error: --workspace is invalid: "),
            "{text}"
        );
    }
    let repeated = command(&dir, &["--workspace", "demo", "--workspace", "demo"])
        .current_dir(dir.join("control"))
        .output()
        .unwrap();
    assert_fails(
        &repeated,
        "wd: error: --workspace is given more than once; give it once\n",
    );
    assert_eq!(fs::read_dir(dir.join("control")).unwrap().count(), 0);
}

#[test]
fn the_templates_are_not_written_in_the_root_on_the_host_but_are_inside_a_container() {
    let dir = dir("in_root");
    let root = dir.join("root");
    assert_passes(&init(&dir, &["--root", text(&root)]));
    symlink("root", dir.join("link")).unwrap();
    let inside = root.join("workspaces/demo");
    fs::create_dir(&inside).unwrap();
    let run = |cwd: &Path, root: &Path, container: bool| {
        let mut command = command(&dir, &["--workspace", "demo"]);
        command.current_dir(cwd).env("WD_ROOT", root);
        if container {
            command.env("WD_WORKSPACE", "demo");
        }
        command.output().unwrap()
    };
    for (cwd, root) in [
        (&inside, &root),
        (&root, &root),
        (&inside, &dir.join("link")),
    ] {
        let out = run(cwd, root, false);
        assert_eq!(out.status.code(), Some(1));
        assert!(
            stderr(&out).contains("which only wd writes to"),
            "{}",
            stderr(&out)
        );
        assert!(!cwd.join("workspace.yaml").exists());
        assert!(!cwd.join(".devcontainer").exists());
    }
    let control = dir.join("control");
    fs::create_dir(&control).unwrap();
    let out = run(&control, &dir.join("gone"), false);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("gone"), "{}", stderr(&out));
    assert_eq!(fs::read_dir(&control).unwrap().count(), 0);
    assert_eq!(run(&inside, &root, true).status.code(), Some(0));
    assert!(inside.join("workspace.yaml").exists());
}
