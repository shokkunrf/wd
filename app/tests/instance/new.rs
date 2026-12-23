use std::fs;
use std::process::{Output, Stdio};

use crate::container::{
    REPOS, WAITING, assert_passes, assert_stops, names, point_app_to_a_missing_branch, ready,
    start, stderr,
};

/// Asserts that `wd internal new` made the instance `work` and wrote only its name to standard output.
#[allow(clippy::unwrap_used)]
fn assert_made(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(out));
    assert_eq!(String::from_utf8(out.stdout.clone()).unwrap(), "work\n");
}

#[test]
fn new_makes_only_the_worktrees_and_prints_the_name_and_an_open_makes_the_files() {
    let container = ready("new");
    let out = container.new_instance(&["work"]);
    assert_made(&out);
    assert_eq!(stderr(&out), "");
    let dir = container.instance_dir("work");
    assert_eq!(names(&dir), ["repos"]);
    assert_eq!(names(&dir.join("repos")), ["app", "control", "tool"]);
    for (repo, branch) in REPOS {
        let base = container.inspect(repo, &["rev-parse", &format!("origin/{branch}")]);
        assert_eq!(container.head("work", repo, "HEAD"), base);
        assert_eq!(container.head("work", repo, "wt/work"), base);
    }
    assert_passes(&container.open(&["work", "p"]));
    assert_eq!(
        names(&dir),
        [".claude", "CLAUDE.md", "NOTES.md", "artifacts", "repos"]
    );
}

#[test]
fn new_of_an_instance_that_is_there_changes_nothing_and_stops() {
    let container = ready("new_again");
    assert_made(&container.new_instance(&["work"]));
    container.advance("app", "main", "next.txt", "n");
    container.log_git();
    assert_stops(
        &container.new_instance(&["work"]),
        &[
            "the instance \"work\" is there already, so nothing was changed",
            "run wd open on the host to work in it",
        ],
    );
    fs::remove_dir_all(container.worktree("work", "app")).unwrap();
    let text = assert_stops(
        &container.new_instance(&["work"]),
        &[
            "the instance \"work\" is there but is not complete",
            "the repo \"app\": its worktree is gone or broken",
        ],
    );
    assert!(
        text.ends_with("run wd up on the host, which makes the worktrees\n"),
        "{text}"
    );
    assert_eq!(names(&container.instance_dir("work")), ["repos"]);
    let log = container.git_log();
    assert_eq!(
        log.lines().count(),
        log.matches("worktree list").count(),
        "{log}"
    );
}

#[test]
fn only_one_of_two_runs_of_new_makes_the_instance() {
    let container = ready("new_twice");
    container.pause_after_adding("app");
    let first = container
        .command("new", &["work"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    container.wait_for_the_pause();
    let (second, line) = start(&mut container.command("new", &["work"]));
    assert_eq!(line, WAITING);
    container.go_on();
    assert_made(&first.wait_with_output().unwrap());
    assert_stops(
        &second.wait_with_output().unwrap(),
        &["the instance \"work\" is there already"],
    );
}

#[test]
fn a_repo_that_goes_on_from_the_branch_of_origin_is_told_by_new_and_by_open() {
    let container = ready("goes_on");
    let origin = container.path("origins/me/app.git");
    container.setup_git(&origin, &["branch", "wt/work", "main"]);
    let next = container.advance("app", "wt/work", "next.txt", "n");
    container.setup_git(&origin, &["branch", "wt/other", "main"]);
    let out = container.new_instance(&["work"]);
    assert_made(&out);
    assert_eq!(
        stderr(&out),
        "wd: the repo \"app\" goes on from the branch wt/work that origin has\n"
    );
    assert_eq!(container.head("work", "app", "HEAD"), next);
    let out = container.open(&["other", "p"]);
    assert_passes(&out);
    assert_eq!(
        stderr(&out),
        "wd: the repo \"app\" goes on from the branch wt/other that origin has\n"
    );
}

#[test]
fn a_stop_of_new_names_new_as_the_command_to_run_again_and_leaves_no_instance() {
    let container = ready("new_stops");
    let mine = container.local_commit("app", "main");
    container.inspect("app", &["branch", "wt/work", &mine]);
    let text = assert_stops(
        &container.new_instance(&["work"]),
        &["has commits that its base lacks", "run wd new again"],
    );
    assert!(!text.contains("wd open"), "{text}");
    container.inspect("app", &["branch", "-D", "wt/work"]);
    point_app_to_a_missing_branch(&container);
    let text = assert_stops(
        &container.new_instance(&["work"]),
        &["has no branch \"gone\"", "run wd new again"],
    );
    assert!(!text.contains("wd open"), "{text}");
    assert!(!container.root().join("instances").exists());
}

#[test]
fn new_takes_exactly_one_canonical_name() {
    let container = ready("new_arguments");
    for (args, part) in [
        (vec![], "wd internal new is missing <instance>"),
        (vec!["Work"], "\"Work\" is not a canonical name"),
        (vec!["work", "more"], "unexpected argument \"more\""),
        (vec!["--work"], "invalid option '--work'"),
    ] {
        assert_stops(&container.new_instance(&args), &[part]);
    }
    assert!(!container.root().join("instances").exists());
}
