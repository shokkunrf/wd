use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::container::{
    Container, REPOS, assert_passes, assert_stops, names, ready, real_git, stderr, workspace_yaml,
    write_executable,
};

/// Makes the default branch of `app` in the copy of workspace.yaml one that origin does not have.
#[allow(clippy::unwrap_used)]
fn point_app_to_a_missing_branch(container: &Container) {
    let copy = container.root().join(".wd/workspace.yaml");
    let text = fs::read_to_string(&copy).unwrap();
    fs::write(&copy, text.replace("branch:main", "branch:gone")).unwrap();
}

/// The line that the template gets for a repo of the instance `work`.
fn repo_line(container: &Container, repo: &str, branch: &str) -> String {
    let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
    format!(
        "- `repos/{repo}/` — `wt/work`（基点 `origin/{branch}` の `{}`）",
        &base[..12]
    )
}

/// The files under `dir` with their paths relative to it, and the directories apart from `dir` itself.
#[allow(clippy::unwrap_used)]
fn tree(dir: &Path) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        for entry in fs::read_dir(dir.join(&rel)).unwrap() {
            let path = rel.join(entry.unwrap().file_name());
            let name = path.to_str().unwrap().to_owned();
            if dir.join(&path).is_dir() {
                dirs.push(name);
                pending.push(path);
            } else {
                files.push((name, fs::read(dir.join(&path)).unwrap()));
            }
        }
    }
    files.sort();
    dirs.sort();
    (files, dirs)
}

#[test]
fn it_runs_only_in_the_container() {
    let container = ready("place");
    let out = container
        .command("open", &["work", "purpose"])
        .env_remove("WD_WORKSPACE")
        .output()
        .unwrap();
    assert_eq!(
        stderr(&out),
        "wd: error: `wd internal open` runs only inside the container, but WD_WORKSPACE is not set, which marks the host; do not run it on the host\n"
    );
    assert!(!container.instance_dir("work").exists());
    let out = container
        .command("open", &["work", "purpose"])
        .env("WD_WORKSPACE", "Demo")
        .output()
        .unwrap();
    assert_stops(&out, &["WD_WORKSPACE is not usable"]);
}

#[test]
fn an_instance_gets_a_worktree_of_every_repo_on_its_branch_at_origin_and_its_files_and_lock() {
    let container = ready("happy");
    let out = container.open(&["work", "fix the thing"]);
    assert_passes(&out);
    assert_eq!(stderr(&out), "");
    for (repo, branch) in REPOS {
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(container.head("work", repo, "HEAD"), base);
        assert_eq!(
            container
                .setup_git(
                    &container.worktree("work", repo),
                    &["rev-parse", "--abbrev-ref", "HEAD"]
                )
                .trim(),
            "wt/work"
        );
        assert_eq!(
            container.inspect(
                repo,
                &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
            ),
            ""
        );
    }
    let dir = container.instance_dir("work");
    assert_eq!(
        names(&dir),
        [
            ".claude",
            "CLAUDE.md",
            "NOTES.md",
            "artifacts",
            "instance.lock",
            "repos"
        ]
    );
    assert_eq!(fs::read(dir.join("NOTES.md")).unwrap(), b"");
    assert_eq!(names(&dir.join("artifacts")), Vec::<String>::new());
    let lock = container.read_lock("work");
    let lines: Vec<&str> = lock.lines().collect();
    assert_eq!(lines.len(), 5, "{lock}");
    let time = lines[0].strip_prefix("created_at: ").unwrap();
    assert_eq!(time.len(), 20, "{lock}");
    assert!(time.ends_with('Z') && time.as_bytes()[10] == b'T', "{lock}");
    assert_eq!(lines[1], "sha:");
    for (line, (repo, branch)) in lines[2..].iter().zip(REPOS) {
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(*line, format!("  {repo}: {base}"));
    }
    assert_eq!(
        fs::metadata(dir.join("instance.lock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(dir.join("artifacts"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
}

#[test]
fn a_purpose_that_starts_with_a_hyphen_or_has_two_hundred_multibyte_characters_is_taken() {
    let container = ready("purposes");
    assert_passes(&container.open(&["one", "-fix"]));
    assert_passes(&container.open(&["two", "--version"]));
    assert_passes(&container.open(&["three", &"あ".repeat(200)]));
}

#[test]
fn the_branch_of_origin_with_the_name_of_the_instance_is_the_base_of_a_repo_that_has_it() {
    let container = ready("own_branch");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    let next = container.advance("app", "wt/work", "next.txt", "n");
    assert_passes(&container.open(&["work", "continue"]));
    assert_eq!(container.head("work", "app", "HEAD"), next);
    assert!(container.worktree("work", "app").join("next.txt").is_file());
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    assert_eq!(container.head("work", "control", "HEAD"), control);
    let lock = container.read_lock("work");
    assert!(lock.contains(&format!("  app: {next}\n")), "{lock}");
    assert!(lock.contains(&format!("  control: {control}\n")), "{lock}");
}

#[test]
fn an_open_fetches_every_bare_and_does_not_point_origin_head_anywhere() {
    let container = ready("fetch_only");
    container.inspect(
        "app",
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ],
    );
    container.log_git();
    assert_passes(&container.open(&["work", "p"]));
    let log = container.git_log();
    assert_eq!(
        log.matches("fetch --prune origin").count(),
        REPOS.len(),
        "{log}"
    );
    assert!(!log.contains("set-head"), "{log}");
    assert_eq!(
        container.inspect("app", &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/develop"
    );
}

#[test]
fn a_local_branch_that_origin_has_all_of_is_moved_to_the_base_and_keeps_no_upstream() {
    let container = ready("branch_moved");
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    assert_eq!(
        container.inspect(
            "app",
            &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
        ),
        "refs/remotes/origin/main"
    );
    let next = container.advance("app", "main", "next.txt", "n");
    assert_passes(&container.open(&["work", "again"]));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), next);
    assert_eq!(container.head("work", "app", "HEAD"), next);
    assert_eq!(
        container.inspect(
            "app",
            &["for-each-ref", "--format=%(upstream)", "refs/heads/wt/work"]
        ),
        ""
    );
}

#[test]
fn a_local_branch_with_commits_that_origin_lacks_stops_naming_it_and_everything_is_taken_back() {
    let container = ready("branch_kept");
    let mine = container.local_commit("app", "main");
    container.inspect("app", &["branch", "wt/work", &mine]);
    let out = container.open(&["work", "again"]);
    let text = assert_stops(
        &out,
        &[
            "has commits that its base lacks",
            "those commits are not in \"origin/main\"",
            "\"wt/work\"",
            "\"app\"",
            "push the branch to origin, where it becomes the base",
            "lost for good",
            "run wd open again",
        ],
    );
    assert!(!text.contains("pull request"), "{text}");
    assert_eq!(text.lines().count(), 4, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
}

#[test]
fn an_instance_that_is_open_with_the_same_refs_is_not_touched_and_nothing_is_fetched() {
    let container = ready("again");
    assert_passes(&container.open(&["work", "first"]));
    let lock = container.read_lock("work");
    let file = container.worktree("work", "app").join("app.txt");
    fs::write(&file, "mine").unwrap();
    container.advance("app", "main", "next.txt", "n");
    container.log_git();
    let out = container.open(&["work", "another purpose"]);
    assert_passes(&out);
    assert_eq!(
        stderr(&out),
        "wd: the instance \"work\" is open already, so nothing was changed\n"
    );
    assert_eq!(container.git_log(), "");
    assert_eq!(container.read_lock("work"), lock);
    assert_eq!(fs::read_to_string(file).unwrap(), "mine");
    assert!(!container.worktree("work", "app").join("next.txt").exists());
    // The log does see the fetches of a run that opens an instance.
    assert_passes(&container.open(&["second", "p"]));
    assert!(container.git_log().contains("fetch --prune origin"));
    assert!(
        container
            .worktree("second", "app")
            .join("next.txt")
            .exists()
    );
}

#[test]
fn an_instance_whose_lock_has_the_refs_that_were_asked_for_is_open_and_other_refs_stop_showing_both()
 {
    let container = ready("refs");
    assert_passes(&container.open(&["work", "first"]));
    let lock = container.read_lock("work");
    let with_refs = lock.replace("sha:\n", "refs:\n  app: pr:7\n  control: pr:3\nsha:\n");
    container.lock("work", &with_refs);
    container.log_git();
    let out = container.open(&["work", "p", "control=pr:3", "app=pr:7"]);
    assert_passes(&out);
    assert!(stderr(&out).contains("open already"));
    assert_eq!(container.git_log(), "");
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "\"work\"",
            "asked for: none",
            "recorded in instance.lock: \"app=pr:7\", \"control=pr:3\"",
        ],
    );
    assert_eq!(text.lines().count(), 6, "{text}");
    assert_stops(
        &container.open(&["work", "p", "app=pr:7"]),
        &[
            "asked for: \"app=pr:7\"",
            "recorded in instance.lock: \"app=pr:7\", \"control=pr:3\"",
        ],
    );
    assert_eq!(container.read_lock("work"), with_refs);
    assert_eq!(container.git_log(), "");
}

#[test]
fn an_instance_whose_lock_cannot_be_read_stops_naming_it_and_nothing_is_changed() {
    let container = ready("unreadable");
    let dir = container.instance_dir("work");
    fs::create_dir_all(dir.join("repos")).unwrap();
    fs::write(dir.join("keep.txt"), "mine").unwrap();
    container.log_git();
    let named = [
        "the instance \"work\" is there",
        "instance.lock",
        "nothing was changed",
    ];
    assert_stops(
        &container.open(&["work", "p"]),
        &[&named[..], &["it has no instance.lock"]].concat(),
    );
    fs::write(dir.join("instance.lock"), "port_base: 1\n").unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[&named[..], &["`port_base` is 1"]].concat(),
    );
    fs::remove_file(dir.join("instance.lock")).unwrap();
    std::os::unix::fs::symlink("/nonexistent", dir.join("instance.lock")).unwrap();
    assert_stops(&container.open(&["work", "p"]), &named);
    assert_eq!(fs::read_to_string(dir.join("keep.txt")).unwrap(), "mine");
    assert_eq!(container.git_log(), "");
    fs::remove_dir_all(&dir).unwrap();
    fs::write(&dir, "x").unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["the instance \"work\" is there", "not a directory"],
    );
    fs::remove_file(&dir).unwrap();
    std::os::unix::fs::symlink(container.path("home"), &dir).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["the instance \"work\" is there", "symlink"],
    );
    assert!(container.path("home").read_dir().unwrap().next().is_none());
}

#[test]
fn a_pull_request_argument_stops_as_not_supported_after_it_is_checked() {
    let container = ready("pr");
    let text = assert_stops(
        &container.open(&["work", "p", "app=pr:7"]),
        &["not supported yet", "\"app=pr:7\""],
    );
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(!container.instance_dir("work").exists());
    assert_stops(
        &container.open(&["work", "p", "nope=pr:7"]),
        &["the repo \"nope\"", "not in repos of workspace.yaml"],
    );
    assert!(!container.root().join("instances").exists());
}

#[test]
fn an_argument_that_is_not_in_its_format_stops_naming_it_before_anything_is_made() {
    let container = ready("args");
    let long = "x".repeat(201);
    let cases: [(&[&str], &str); 13] = [
        (&[], "wd internal open is missing <instance>"),
        (&["work"], "wd internal open is missing <purpose>"),
        (
            &["Work", "p"],
            "the argument <instance> of wd internal open is invalid",
        ),
        (&["w", "p"], "the argument <instance>"),
        (
            &["work", ""],
            "the argument <purpose> of wd internal open is invalid\nwd: error: it has 0 characters",
        ),
        (
            &["work", &long],
            "it has 201 characters, but it takes 1 to 200",
        ),
        (
            &["work", "a\nb"],
            "it has a control character or a line break",
        ),
        (
            &["work", "a\tb"],
            "it has a control character or a line break",
        ),
        (
            &["work", "a\u{7f}b"],
            "it has a control character or a line break",
        ),
        (
            &["work", "a\u{2028}b"],
            "it has a control character or a line break",
        ),
        (
            &["work", "p", "app"],
            "the argument <repo>=pr:<N> of wd internal open is invalid\nwd: error: \"app\" has no \"=\"",
        ),
        (&["work", "p", "app=pr:0"], "<repo>=pr:<N>"),
        (
            &["work", "p", "app=pr:7", "app=pr:8"],
            "the repo \"app\" is given twice",
        ),
    ];
    for (args, part) in cases {
        let text = assert_stops(&container.open(args), &[part]);
        assert!(!text.contains("xxxxxxxxxx"), "{text}");
    }
    for bad in [
        "app=pr:01",
        "app=pr:",
        "app=pr:1x",
        "app=branch:x",
        "App=pr:1",
        "app=PR:1",
        "=pr:1",
    ] {
        assert_stops(&container.open(&["work", "p", bad]), &["<repo>=pr:<N>"]);
    }
    let out = container
        .command("open", &["work", "p"])
        .arg(std::ffi::OsStr::from_bytes(b"app=pr:\xff"))
        .output()
        .unwrap();
    assert_stops(&out, &["is not valid UTF-8"]);
    assert!(!container.root().join("instances").exists());
}

#[test]
fn a_long_invalid_instance_or_repo_name_is_shown_cut() {
    let container = ready("long_names");
    let long = "X".repeat(150);
    let repo_ref = format!("{long}=pr:7");
    for args in [vec!["work", "p", &repo_ref], vec![&long, "p"]] {
        let text = assert_stops(&container.open(&args), &["is not a canonical name"]);
        assert!(text.contains(&format!("{}...", "X".repeat(60))), "{text}");
        assert!(!text.contains(&"X".repeat(61)), "{text}");
        assert_eq!(text.lines().count(), 4, "{text}");
    }
    assert!(!container.root().join("instances").exists());
}

#[test]
fn a_workspace_that_up_has_not_finished_or_wrote_wrongly_stops_before_anything_is_made() {
    let container = ready("copy");
    let copy = container.root().join(".wd/workspace.yaml");
    let good = fs::read(&copy).unwrap();
    fs::remove_file(&copy).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "wd up has not finished",
            "workspace.yaml",
            "run wd up on the host",
        ],
    );
    fs::write(&copy, "name: demo\n").unwrap();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["workspace.yaml", "run wd up on the host to write it again"],
    );
    assert!(text.contains("missing key"), "{text}");
    fs::write(&copy, good).unwrap();
    assert!(!container.root().join("instances").exists());
}

#[test]
fn a_bare_that_is_missing_stops_telling_to_run_up_before_anything_is_made() {
    let container = ready("no_bare");
    fs::remove_dir_all(container.bare("tool")).unwrap();
    container.log_git();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the bare of the repo \"tool\" is not there",
            "run wd up on the host",
        ],
    );
    assert!(!container.root().join("instances").exists());
    assert_eq!(container.git_log(), "");
}

#[test]
fn an_origin_that_cannot_be_fetched_stops_naming_the_repo_and_leaves_no_instance() {
    let container = ready("fetch_fails");
    fs::rename(
        container.path("origins/me/app.git"),
        container.path("origins/me/app.git.moved"),
    )
    .unwrap();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["cannot reach origin of the repo \"app\""],
    );
    assert!(text.lines().count() <= 17, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn a_missing_base_stops_before_anything_is_made() {
    let container = ready("base_missing");
    point_app_to_a_missing_branch(&container);
    container.log_git();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "origin of the repo \"app\" has no branch \"gone\"",
            "fix default_ref in workspace.yaml and run wd up on the host, or push the branch, and run wd open again",
        ],
    );
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(!container.root().join("instances").exists());
    assert!(!container.git_log().contains("worktree add"));
    assert!(!container.git_log().contains("update-ref"));
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn every_repo_that_stops_the_open_is_named_at_once_and_nothing_is_made() {
    let container = ready("blocked");
    let mine = container.local_commit("app", "main");
    container.inspect("app", &["branch", "wt/work", &mine]);
    let elsewhere = container.path("elsewhere");
    container.inspect(
        "control",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt/work",
            elsewhere.to_str().unwrap(),
            "origin/develop",
        ],
    );
    fs::write(
        container.root().join(".wd/workspace.yaml"),
        workspace_yaml(&[("control", "develop"), ("app", "main"), ("tool", "gone")]),
    )
    .unwrap();
    container.log_git();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "3 repos stop opening the instance \"work\"",
            "the branch \"wt/work\" of the repo \"control\" is checked out in another worktree",
            "elsewhere",
            "the branch \"wt/work\" of the repo \"app\" has commits that its base lacks",
            "origin of the repo \"tool\" has no branch \"gone\"",
        ],
    );
    assert_eq!(text.lines().count(), 10, "{text}");
    assert!(!container.root().join("instances").exists());
    assert!(!container.git_log().contains("worktree add"));
    assert!(!container.git_log().contains("worktree remove"));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
    assert_eq!(container.worktrees("control").len(), 1);
}

#[test]
fn a_branch_that_is_checked_out_in_another_worktree_stops_and_is_not_moved() {
    let container = ready("checked_out");
    let elsewhere = container.path("elsewhere");
    container.inspect(
        "app",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt/work",
            elsewhere.to_str().unwrap(),
            "origin/main",
        ],
    );
    let next = container.advance("app", "main", "next.txt", "n");
    let old = container.inspect("app", &["rev-parse", "wt/work"]);
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the branch \"wt/work\" of the repo \"app\" is checked out in another worktree",
            "elsewhere",
            "run wd open again",
        ],
    );
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(!container.instance_dir("work").exists());
    assert_ne!(old, next);
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), old);
    assert_eq!(container.worktrees("app").len(), 1);
}

#[test]
fn a_local_branch_behind_the_branch_of_origin_is_moved_to_it_and_one_ahead_of_it_stops() {
    let container = ready("local_and_origin");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    let next = container.advance("app", "wt/work", "next.txt", "n");
    container.inspect("app", &["fetch", "-q", "origin"]);
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    assert_passes(&container.open(&["work", "p"]));
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), next);
    assert_eq!(container.head("work", "app", "HEAD"), next);
    let container = ready("local_ahead_of_origin");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    container.inspect("app", &["fetch", "-q", "origin"]);
    let mine = container.local_commit("app", "wt/work");
    container.inspect("app", &["branch", "wt/work", &mine]);
    assert_stops(
        &container.open(&["work", "p"]),
        &["those commits are not in \"origin/wt/work\"", "\"app\""],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
}

#[test]
fn a_branch_that_moves_after_it_was_checked_is_not_reset_and_the_instance_is_taken_back() {
    let container = ready("moved");
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    let mine = container.local_commit("app", "main");
    let bare = container.bare("app");
    let marker = container.path("moved.marker");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'merge-base'*) [ -e {marker} ] || {{ : > {marker}; {git} --git-dir {bare} update-ref refs/heads/wt/work {mine}; }};;\nesac",
        marker = marker.display(),
        git = real_git().display(),
        bare = bare.display()
    ));
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the branch \"wt/work\" of the repo \"app\" moved while wd open ran",
            "run wd open again",
        ],
    );
    assert!(!text.contains("wd up"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn a_branch_that_cannot_be_updated_without_moving_is_a_git_failure_and_not_a_move() {
    let container = ready("locked_ref");
    container.inspect("app", &["branch", "wt/work", "origin/main"]);
    let tip = container.inspect("app", &["rev-parse", "wt/work"]);
    let bare = container.bare("app");
    let stale_lock = bare.join("refs/heads/wt/work.lock");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'merge-base'*) : > {lock};;\nesac",
        lock = stale_lock.display()
    ));
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["git update-ref failed", "run wd open again"],
    );
    assert!(!text.contains("moved while"), "{text}");
    assert!(!text.contains("wd up"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), tip);
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn a_stop_after_a_worktree_is_made_removes_the_worktree_and_the_instance_and_keeps_the_branch() {
    let container = ready("rollback");
    container.fail_git_on(&container.adding("app"), "fatal: simulated failure");
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "git worktree add failed",
            "run wd open again",
            "fatal: simulated failure",
        ],
    );
    assert!(!text.contains("wd up"), "{text}");
    assert!(text.lines().count() <= 4, "{text}");
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("control"), Vec::<String>::new());
    // The branch that the run made stays, and the next run moves it.
    let control = container.inspect("control", &["rev-parse", "origin/develop"]);
    assert_eq!(
        container.inspect("control", &["rev-parse", "wt/work"]),
        control
    );
    container.use_real_git();
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn a_worktree_that_git_keeps_when_a_checkout_hook_fails_is_removed_with_the_instance() {
    let container = ready("rollback_hook");
    let hooks = container.path("hooks");
    fs::create_dir_all(&hooks).unwrap();
    write_executable(&hooks.join("post-checkout"), "#!/bin/sh\nexit 1\n");
    container.inspect(
        "app",
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &["git worktree add failed"],
    );
    assert!(!text.contains("rm -rf"), "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
    container.inspect("app", &["config", "--unset", "core.hooksPath"]);
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn a_stop_after_every_worktree_is_made_removes_all_of_them_and_the_instance_and_keeps_the_branches()
{
    let container = ready("rollback_all");
    container.stop_after_the_last_worktree();
    let text = assert_stops(&container.open(&["work", "p"]), &["artifacts"]);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, branch) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(container.inspect(repo, &["rev-parse", "wt/work"]), base);
    }
    container.use_real_git();
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn a_rollback_leaves_another_instance_as_it_was() {
    let container = ready("rollback_beside");
    assert_passes(&container.open(&["other", "first"]));
    let dir = container.instance_dir("other");
    let kept = container.worktree("other", "app").join("mine.txt");
    fs::write(&kept, "mine").unwrap();
    let lock = container.read_lock("other");
    let files = names(&dir);
    let worktrees: Vec<Vec<String>> = REPOS
        .iter()
        .map(|(repo, _)| container.worktrees(repo))
        .collect();
    let heads: Vec<String> = REPOS
        .iter()
        .map(|(repo, _)| container.inspect(repo, &["rev-parse", "wt/other"]))
        .collect();
    container.stop_after_the_last_worktree();
    assert_stops(&container.open(&["work", "second"]), &["artifacts"]);
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.read_lock("other"), lock);
    assert_eq!(names(&dir), files);
    assert_eq!(fs::read_to_string(&kept).unwrap(), "mine");
    for (index, (repo, _)) in REPOS.iter().enumerate() {
        assert_eq!(container.worktrees(repo), worktrees[index]);
        assert_eq!(
            container.inspect(repo, &["rev-parse", "wt/other"]),
            heads[index]
        );
        assert!(container.worktree("other", repo).join(".git").exists());
    }
}

#[test]
fn a_rollback_that_cannot_remove_the_worktrees_lists_each_with_the_command_that_removes_it() {
    let container = ready("rollback_fails");
    let artifacts = container.instance_dir("work").join("artifacts");
    let real = real_git();
    let git = container.path("bin/git");
    fs::remove_file(&git).unwrap();
    write_executable(
        &git,
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n*'worktree remove --force'*) echo '  fatal: simulated failure  ' >&2; exit 1;;\nesac\n{} \"$@\"\nstatus=$?\ncase \"$*\" in\n*'worktree add'*'repos/tool'*) /bin/mkdir -p {};;\nesac\nexit $status\n",
            real.display(),
            artifacts.display()
        ),
    );
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "artifacts",
            "could not be taken back completely",
            "worktree remove --force",
            "# it failed: fatal: simulated failure",
            "then, when nothing in it is needed, rm -r",
        ],
    );
    assert!(text.lines().count() <= 16, "{text}");
    assert!(
        text.contains(&format!("wd: error: cd {}\n", container.root().display())),
        "{text}"
    );
    for repo in ["control", "app", "tool"] {
        let line = format!(
            "git -C repos/{repo}.git worktree remove --force instances/work/repos/{repo}\nwd: error:   # it failed"
        );
        assert!(text.contains(&line), "{line}\n{text}");
        assert!(container.worktree("work", repo).is_dir());
    }
    assert!(text.contains("rm -r instances/work"), "{text}");
    // What is left is not an instance, and a later run does not touch it.
    assert_stops(
        &container.open(&["work", "p"]),
        &["the instance \"work\" is there", "it has no instance.lock"],
    );
    assert!(container.worktree("work", "control").is_dir());
    // The commands in the message take it back.
    container.use_real_git();
    for repo in ["tool", "app", "control"] {
        container.inspect(
            repo,
            &[
                "worktree",
                "remove",
                "--force",
                container.worktree("work", repo).to_str().unwrap(),
            ],
        );
    }
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn an_instance_that_another_run_makes_after_the_check_is_not_touched_and_the_run_stops() {
    let container = ready("claimed");
    let dir = container.instance_dir("work");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'fetch --prune'*) /bin/mkdir -p {0} && echo theirs > {0}/mark;;\nesac",
        dir.display()
    ));
    assert_stops(
        &container.open(&["work", "p"]),
        &["was made by another run", "\"work\""],
    );
    assert_eq!(fs::read_to_string(dir.join("mark")).unwrap(), "theirs\n");
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn an_instances_directory_that_is_a_symlink_stops_the_open_and_nothing_is_made_through_it() {
    let container = ready("symlinked_instances");
    let target = container.path("elsewhere");
    fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(&target, container.root().join("instances")).unwrap();
    assert_stops(&container.open(&["work", "p"]), &["symlink"]);
    assert!(names(&target).is_empty());
    fs::create_dir_all(target.join("work")).unwrap();
    fs::write(target.join("work/instance.lock"), "created_at: x\n").unwrap();
    assert_stops(&container.open(&["work", "p"]), &["symlink"]);
    assert_eq!(names(&target), ["work"]);
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
}

#[test]
fn the_stale_entry_at_the_path_is_forgotten_and_another_one_stays() {
    let container = ready("stale");
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    for name in ["work", "other"] {
        let path = container.worktree(name, "app");
        container.inspect(
            "app",
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("wt/{name}"),
                path.to_str().unwrap(),
                &base,
            ],
        );
        fs::remove_dir_all(container.instance_dir(name)).unwrap();
    }
    assert_passes(&container.open(&["work", "p"]));
    assert!(container.worktree("work", "app").join("app.txt").is_file());
    let listed = container.inspect("app", &["worktree", "list", "--porcelain"]);
    let other = container.worktree("other", "app");
    assert!(listed.contains(other.to_str().unwrap()), "{listed}");
    assert_eq!(listed.matches("prunable").count(), 1, "{listed}");
}

#[test]
fn a_stale_entry_detached_at_a_commit_that_origin_lacks_stops_and_stays() {
    let container = ready("stale_detached");
    let mine = container.local_commit("app", "main");
    let path = container.worktree("work", "app");
    container.inspect(
        "app",
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            path.to_str().unwrap(),
            &mine,
        ],
    );
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "detached at the commit",
            &mine,
            "would lose the commit",
            "run wd open again",
        ],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("app").len(), 1);
    assert_eq!(container.worktrees("control"), Vec::<String>::new());
}

#[test]
fn a_locked_entry_at_the_path_is_in_the_way_and_is_not_removed() {
    let container = ready("locked");
    let base = container.inspect("app", &["rev-parse", "origin/main"]);
    let path = container.worktree("work", "app");
    let shown = path.to_str().unwrap();
    container.inspect(
        "app",
        &["worktree", "add", "-q", "-b", "wt/work", shown, &base],
    );
    container.inspect("app", &["worktree", "lock", shown]);
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            shown,
            "does not prune",
            "git worktree unlock",
            "run wd open again",
        ],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("app").len(), 1);
}

#[test]
fn up_reads_the_lock_that_open_wrote_and_adds_the_worktree_of_a_new_repo_without_a_port_band() {
    let container = ready("then_up");
    assert_passes(&container.open(&["work", "p"]));
    let before = container.read_lock("work");
    container.origin("extra", "main", &[("extra.txt", "e")]);
    let sha = container.control(&[
        ("control", "develop"),
        ("app", "main"),
        ("tool", "develop"),
        ("extra", "main"),
    ]);
    let out = container.up(&sha);
    assert_passes(&out);
    assert_eq!(stderr(&out), "");
    let extra = container.inspect("extra", &["rev-parse", "origin/main"]);
    assert_eq!(
        container.read_lock("work"),
        format!("{before}  extra: {extra}\n")
    );
    assert_eq!(container.head("work", "extra", "HEAD"), extra);
    let out = container.open(&["work", "p"]);
    assert_passes(&out);
    assert!(stderr(&out).contains("open already"));
}

#[test]
fn claude_md_comes_from_the_template_of_the_executable_with_every_placeholder_filled() {
    let container = ready("template");
    let out = container
        .command("open", &["work", "fix {{repos}} & {{instance}}"])
        .output()
        .unwrap();
    assert_passes(&out);
    let dir = container.instance_dir("work");
    let text = fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
    assert!(
        text.starts_with("# work\n\nfix {{repos}} & {{instance}}\n"),
        "{text}"
    );
    assert_eq!(text.matches("{{").count(), 2, "{text}");
    assert!(text.contains("workspace `demo`"), "{text}");
    assert!(text.contains("`repos/control/`"), "{text}");
    for (repo, branch) in REPOS {
        assert!(
            text.contains(&repo_line(&container, repo, branch)),
            "{text}"
        );
    }
    assert!(
        text.contains("既定ブランチへのpushはpre-push hookが拒む"),
        "{text}"
    );
    assert!(text.contains("`.claude/skills/`"), "{text}");
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir.join("CLAUDE.md")), 0o644);
    // The purpose is in CLAUDE.md and nowhere else of the instance.
    assert!(!container.read_lock("work").contains("fix"));
    assert_eq!(fs::read(dir.join("NOTES.md")).unwrap(), b"");
}

#[test]
fn the_skills_of_the_repo_are_written_to_the_claude_directory_as_they_are() {
    let container = ready("skills");
    assert_passes(&container.open(&["work", "p"]));
    let dir = container.instance_dir("work");
    assert_eq!(
        names(&dir),
        [
            ".claude",
            "CLAUDE.md",
            "NOTES.md",
            "artifacts",
            "instance.lock",
            "repos"
        ]
    );
    assert_eq!(names(&dir.join(".claude")), ["skills"]);
    let repo_skills = tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../skills"));
    assert!(!repo_skills.0.is_empty());
    assert_eq!(tree(&dir.join(".claude/skills")), repo_skills);
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    for path in [".claude", ".claude/skills", ".claude/skills/grill"] {
        assert_eq!(mode(dir.join(path)), 0o755, "{path}");
    }
    for path in [
        ".claude/skills/grill/SKILL.md",
        ".claude/skills/adr/SKILL.md",
    ] {
        assert_eq!(mode(dir.join(path)), 0o644, "{path}");
    }
}
