use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::container::{
    CONTROL_URL, Container, REPOS, WAITING, assert_made, assert_passes, assert_stops, names,
    point_app_to_a_missing_branch, ready, real_git, start, stderr, tree, workspace_yaml,
};

/// Like `assert_stops`, for a stop that leaves an instance and tells so.
fn assert_leaves(out: &Output, parts: &[&str]) -> String {
    let text = stderr(out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(" is left without some of its worktrees; wd up on the host makes the rest\n"),
        "{text}"
    );
    for part in parts {
        assert!(text.contains(part), "{part:?} is not in {text}");
    }
    text
}

/// Runs `verb` while the test holds the lock, and lets it go on after `change`.
#[allow(clippy::unwrap_used)]
fn run_after(container: &Container, verb: &str, args: &[&str], change: impl Fn()) -> Output {
    let lock = fs::File::create(container.root().join(".wd/lock")).unwrap();
    lock.lock().unwrap();
    let (child, line) = start(&mut container.command(verb, args));
    assert_eq!(line, WAITING);
    change();
    drop(lock);
    child.wait_with_output().unwrap()
}

/// A container like that of `ready` whose workspace.yaml has `agent: none`, brought up without tmux.
#[allow(clippy::unwrap_used)]
fn ready_without_agent(test: &str) -> Container {
    let container = Container::new(test);
    container.origin("app", "main", &[("app.txt", "a")]);
    container.origin("tool", "develop", &[("tool.txt", "t")]);
    let sha = container.origin(
        "control",
        "develop",
        &[(
            "workspace.yaml",
            &workspace_yaml(&REPOS).replace("agent: claude", "agent: none"),
        )],
    );
    fs::remove_file(container.path("bin/tmux")).unwrap();
    let args = ["demo", &sha, "control", CONTROL_URL];
    let out = container
        .command("up", &args)
        .env("WD_AGENT", "none")
        .output()
        .unwrap();
    assert_passes(&out);
    container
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
fn an_instance_gets_a_worktree_of_every_repo_on_its_branch_at_origin_and_its_files() {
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
        [".claude", "CLAUDE.md", "NOTES.md", "artifacts", "repos"]
    );
    assert_eq!(fs::read(dir.join("NOTES.md")).unwrap(), b"");
    assert_eq!(names(&dir.join("artifacts")), Vec::<String>::new());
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
fn a_local_branch_with_commits_that_origin_lacks_stops_naming_it_before_anything_is_made() {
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
            "run wd open again",
        ],
    );
    assert!(!text.contains("pull request"), "{text}");
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(!container.instance_dir("work").exists());
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo), Vec::<String>::new());
    }
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
}

#[test]
fn an_instance_that_is_open_is_not_touched_and_nothing_is_fetched() {
    let container = ready("again");
    assert_passes(&container.open(&["work", "first"]));
    let claude_md = fs::read(container.instance_dir("work").join("CLAUDE.md")).unwrap();
    fs::remove_file(container.instance_dir("work").join("NOTES.md")).unwrap();
    let file = container.worktree("work", "app").join("app.txt");
    fs::write(&file, "mine").unwrap();
    container.advance("app", "main", "next.txt", "n");
    container.log_git();
    let out = container.open(&["work", "another purpose"]);
    assert_passes(&out);
    assert_eq!(
        stderr(&out),
        "wd: the instance \"work\" is there already, so nothing was changed\n"
    );
    let log = container.git_log();
    assert_eq!(log.lines().count(), REPOS.len(), "{log}");
    assert_eq!(log.matches("worktree list").count(), REPOS.len(), "{log}");
    assert_eq!(
        fs::read(container.instance_dir("work").join("CLAUDE.md")).unwrap(),
        claude_md
    );
    assert!(!container.instance_dir("work").join("NOTES.md").exists());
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
fn an_instance_of_an_older_wd_is_open_whatever_its_lock_has_and_its_worktrees_are_on() {
    let container = ready("older");
    assert_passes(&container.open(&["work", "first"]));
    let lock = container.instance_dir("work").join("instance.lock");
    let app = container.worktree("work", "app");
    container.setup_git(&app, &["switch", "-q", "-c", "mine"]);
    container.setup_git(
        &container.worktree("work", "tool"),
        &["checkout", "-q", "--detach"],
    );
    container.inspect("app", &["worktree", "lock", app.to_str().unwrap()]);
    for text in ["created_at: 2026-09-30T12:34:56Z\nrefs:\n  app: pr:7\n", ""] {
        fs::write(&lock, text).unwrap();
        let out = container.open(&["work", "p"]);
        assert_passes(&out);
        assert!(stderr(&out).contains("nothing was changed"));
        assert_eq!(fs::read_to_string(&lock).unwrap(), text);
    }
    assert_eq!(
        container
            .setup_git(&app, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        "mine"
    );
}

#[test]
fn an_instance_that_lacks_worktrees_stops_naming_each_repo_and_is_whole_again_after_up() {
    let container = ready("incomplete");
    assert_passes(&container.open(&["work", "p"]));
    let dir = container.instance_dir("work");
    fs::remove_file(dir.join("CLAUDE.md")).unwrap();
    container.unfinish("work", "control");
    fs::remove_dir_all(container.worktree("work", "app")).unwrap();
    container.inspect(
        "tool",
        &[
            "worktree",
            "remove",
            container.worktree("work", "tool").to_str().unwrap(),
        ],
    );
    container.log_git();
    let text = assert_stops(
        &container.open(&["work", "p"]),
        &[
            "the instance \"work\" is there but is not complete",
            "the repo \"control\": a run that was making its worktree was killed",
            "the repo \"app\": its worktree is gone or broken",
            "the repo \"tool\": it has no worktree in the instance",
            "run wd up on the host",
        ],
    );
    assert_eq!(text.lines().count(), 5, "{text}");
    let log = container.git_log();
    assert_eq!(
        log.lines().count(),
        log.matches("worktree list").count(),
        "{log}"
    );
    assert!(!dir.join("CLAUDE.md").exists());
    container.use_real_git();
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    let out = container.up(&sha);
    assert_passes(&out);
    let text = stderr(&out);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(
        text.contains("worktree of the repo \"control\" unfinished"),
        "{text}"
    );
    assert_passes(&container.open(&["work", "p"]));
    assert!(dir.join("CLAUDE.md").is_file());
    for (repo, file) in [
        ("control", "workspace.yaml"),
        ("app", "app.txt"),
        ("tool", "tool.txt"),
    ] {
        assert!(container.worktree("work", repo).join(file).is_file());
        assert_eq!(container.worktrees(repo).len(), 1);
    }
}

#[test]
fn a_worktree_with_a_missing_directory_is_missing_even_when_a_person_locked_it() {
    let container = ready("gone_locked");
    assert_passes(&container.open(&["work", "p"]));
    let app = container.worktree("work", "app");
    container.inspect("app", &["worktree", "lock", app.to_str().unwrap()]);
    fs::remove_dir_all(&app).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["the repo \"app\": its worktree is gone or broken"],
    );
}

#[test]
fn an_instance_that_is_not_a_directory_stops_and_is_not_followed() {
    let container = ready("not_dir");
    let dir = container.instance_dir("work");
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    fs::write(&dir, "x").unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["instances/work", "not a directory"],
    );
    fs::remove_file(&dir).unwrap();
    std::os::unix::fs::symlink(container.path("home"), &dir).unwrap();
    assert_stops(
        &container.open(&["work", "p"]),
        &["instances/work", "symlink"],
    );
    assert!(names(&container.path("home")).is_empty());
}

#[test]
fn a_stop_while_the_files_are_made_keeps_the_instance_and_the_next_open_makes_only_the_missing_ones()
 {
    let container = ready("files_stop");
    let dir = container.instance_dir("work");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'worktree add'*'repos/tool'*) : > {};;\nesac",
        dir.join(".claude").display()
    ));
    assert_stops(&container.open(&["work", "first"]), &[".claude"]);
    container.use_real_git();
    assert_eq!(names(&dir), [".claude", "NOTES.md", "artifacts", "repos"]);
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo).len(), 1);
    }
    fs::remove_file(dir.join(".claude")).unwrap();
    fs::write(dir.join("NOTES.md"), "mine").unwrap();
    fs::create_dir_all(dir.join(".claude/skills/adr")).unwrap();
    fs::write(dir.join(".claude/skills/adr/SKILL.md"), "mine").unwrap();
    fs::write(dir.join("artifacts/kept"), "mine").unwrap();
    let out = container.open(&["work", "second"]);
    assert_passes(&out);
    assert_eq!(
        stderr(&out),
        "wd: the instance \"work\" is there already, so only the files that it lacked were made\n"
    );
    for path in ["NOTES.md", ".claude/skills/adr/SKILL.md", "artifacts/kept"] {
        assert_eq!(fs::read_to_string(dir.join(path)).unwrap(), "mine");
    }
    assert!(dir.join(".claude/skills/grill/SKILL.md").is_file());
    assert!(
        fs::read_to_string(dir.join("CLAUDE.md"))
            .unwrap()
            .starts_with("# work\n\nsecond\n")
    );
}

#[test]
fn an_open_of_an_instance_that_another_run_is_making_waits_and_finds_it_complete() {
    let container = ready("wait_open");
    container.pause_after_adding("app");
    let first = container
        .command("open", &["work", "p"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    container.wait_for_the_pause();
    let (second, line) = start(&mut container.command("open", &["work", "p"]));
    assert_eq!(line, WAITING);
    container.go_on();
    assert_passes(&first.wait_with_output().unwrap());
    let second = second.wait_with_output().unwrap();
    assert_passes(&second);
    assert!(stderr(&second).contains("nothing was changed"));
}

#[test]
fn up_waits_for_an_instance_that_is_being_made_and_neither_takes_a_worktree_of_the_other_away() {
    let container = ready("wait_up");
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    container.pause_after_adding("app");
    let open = container
        .command("open", &["work", "p"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    container.wait_for_the_pause();
    let (up, line) = start(&mut container.command("up", &["demo", &sha, "control", CONTROL_URL]));
    assert_eq!(line, WAITING);
    container.go_on();
    assert_passes(&open.wait_with_output().unwrap());
    let up = up.wait_with_output().unwrap();
    assert_passes(&up);
    assert_eq!(stderr(&up), "");
    for (repo, _) in REPOS {
        assert_eq!(container.worktrees(repo).len(), 1);
        assert!(container.worktree("work", repo).join(".git").exists());
    }
}

#[test]
fn the_lock_is_kept_by_a_git_that_makes_a_worktree_after_wd_is_killed_and_up_makes_the_rest() {
    let container = ready("killed");
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    container.pause_after_adding("app");
    let mut first = container
        .command("open", &["work", "p"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    container.wait_for_the_pause();
    first.kill().unwrap();
    first.wait().unwrap();
    let (second, line) = start(&mut container.command("open", &["work", "p"]));
    assert_eq!(line, WAITING);
    container.go_on();
    let second = second.wait_with_output().unwrap();
    let text = assert_stops(&second, &["the repo \"tool\": it has no worktree"]);
    assert!(!text.contains("the repo \"app\""), "{text}");
    assert_passes(&container.up(&sha));
    assert_passes(&container.open(&["work", "p"]));
    let dir = container.instance_dir("work");
    assert_eq!(
        names(&dir),
        [".claude", "CLAUDE.md", "NOTES.md", "artifacts", "repos"]
    );
}

#[test]
fn what_changes_while_a_run_waits_for_the_lock_is_what_it_reads() {
    let container = ready("reads_after");
    let applied = container.root().join(".wd/workspace.yaml");
    let whole = fs::read_to_string(&applied).unwrap();
    let out = run_after(&container, "open", &["work", "p"], || {
        fs::write(
            &applied,
            workspace_yaml(&[("control", "develop"), ("app", "main")]),
        )
        .unwrap();
    });
    assert_passes(&out);
    assert_eq!(
        names(&container.instance_dir("work").join("repos")),
        ["app", "control"]
    );
    fs::write(&applied, whole).unwrap();
    let out = run_after(&container, "open", &["other", "p"], || {
        fs::create_dir(container.instance_dir("other")).unwrap();
    });
    assert_stops(
        &out,
        &["the instance \"other\" is there but is not complete"],
    );
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    let args = ["demo", &sha, "control", CONTROL_URL];
    let out = run_after(&container, "up", &args, || {
        fs::create_dir(container.instance_dir("late")).unwrap();
    });
    assert_passes(&out);
    assert!(container.worktree("late", "app").join("app.txt").is_file());
}

#[test]
fn an_instance_that_was_deleted_after_its_making_was_killed_can_be_made_again() {
    let container = ready("unfinished_deleted");
    assert_passes(&container.open(&["work", "p"]));
    container.unfinish("work", "app");
    fs::remove_dir_all(container.instance_dir("work")).unwrap();
    assert_passes(&container.open(&["work", "p"]));
    assert_eq!(container.worktrees("app").len(), 1);
    assert!(container.worktree("work", "app").join("app.txt").is_file());
}

#[test]
fn an_instance_that_was_renamed_opens_after_the_repair_that_up_tells() {
    let container = ready("renamed");
    assert_passes(&container.open(&["work", "p"]));
    fs::rename(
        container.instance_dir("work"),
        container.instance_dir("new"),
    )
    .unwrap();
    assert_stops(&container.open(&["new", "p"]), &["it has no worktree"]);
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    let out = container.up(&sha);
    assert_passes(&out);
    for (repo, _) in REPOS {
        let worktree = container.worktree("new", repo);
        let command = format!(
            "cd {} && git worktree repair ../../instances/new/repos/{repo}",
            container.bare(repo).display()
        );
        let text = stderr(&out);
        assert!(text.contains(&format!("wd:   {command}\n")), "{text}");
        let ran = Command::new("sh").args(["-c", &command]).output().unwrap();
        assert!(ran.status.success(), "{}", stderr(&ran));
        assert!(container.worktrees(repo)[0].contains(worktree.to_str().unwrap()));
    }
    assert_passes(&container.open(&["new", "p"]));
}

#[test]
fn only_a_git_that_changes_the_worktrees_gets_the_lock_and_every_git_writes_untranslated_words() {
    let container = ready("inherited");
    let log = container.path("git.log");
    container.wrap_git(&format!(
        "echo \"$LC_ALL $(/bin/readlink /proc/$$/fd/0) $*\" >> {}",
        log.display()
    ));
    let out = container
        .command("open", &["work", "p"])
        .env("LC_ALL", "ja_JP.UTF-8")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_passes(&out);
    fs::remove_dir_all(container.worktree("work", "app")).unwrap();
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    let out = container
        .command("up", &["demo", &sha, "control", CONTROL_URL])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_passes(&out);
    let lock = container.root().join(".wd/lock");
    let log = container.git_log();
    for command in ["worktree add", "worktree remove", "fetch"] {
        assert!(log.contains(command), "{command}\n{log}");
    }
    for line in log.lines() {
        let stdin = if line.contains("worktree add") || line.contains("worktree remove") {
            lock.to_str().unwrap()
        } else {
            "/dev/null"
        };
        assert!(line.starts_with(&format!("C {stdin} ")), "{line}");
    }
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
    assert!(!container.root().join("instances").exists());
    assert_passes(&container.open(&["work", "p"]));
    assert_stops(
        &container.open(&["work", "p", "app=pr:7"]),
        &["not supported yet"],
    );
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
        assert_eq!(text.lines().count(), 3, "{text}");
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
            "3 repos stop the making of the instance \"work\"",
            "the branch \"wt/work\" of the repo \"control\" is checked out in another worktree",
            "elsewhere",
            "the branch \"wt/work\" of the repo \"app\" has commits that its base lacks",
            "origin of the repo \"tool\" has no branch \"gone\"",
        ],
    );
    assert_eq!(text.lines().count(), 9, "{text}");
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
fn a_branch_that_moves_after_it_was_checked_is_not_reset() {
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
    let text = assert_leaves(
        &container.open(&["work", "p"]),
        &[
            "the branch \"wt/work\" of the repo \"app\" moved after it was checked",
            "run wd up again",
        ],
    );
    assert!(!text.contains("wd open"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), mine);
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
    let text = assert_leaves(
        &container.open(&["work", "p"]),
        &["git update-ref failed", "run wd up again"],
    );
    assert!(!text.contains("moved after"), "{text}");
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), tip);
}

#[test]
fn a_stop_after_a_worktree_is_made_leaves_the_instance_and_up_makes_the_rest() {
    let container = ready("stop_in_the_middle");
    container.fail_git_on(&container.adding("app"), "fatal: simulated failure");
    let text = assert_leaves(
        &container.open(&["work", "p"]),
        &[
            "git worktree add failed",
            "run wd up again",
            "fatal: simulated failure",
        ],
    );
    assert!(!text.contains("wd open"), "{text}");
    assert_eq!(container.worktrees("control").len(), 1);
    container.use_real_git();
    assert_stops(&container.open(&["work", "p"]), &["is not complete"]);
    let sha = container.inspect("control", &["rev-parse", "origin/develop"]);
    assert_passes(&container.up(&sha));
    assert_passes(&container.open(&["work", "p"]));
}

#[test]
fn an_instance_that_something_else_makes_after_the_check_is_not_touched_and_the_run_stops() {
    let container = ready("claimed");
    let dir = container.instance_dir("work");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'fetch --prune'*) /bin/mkdir -p {0} && echo theirs > {0}/mark;;\nesac",
        dir.display()
    ));
    assert_stops(
        &container.open(&["work", "p"]),
        &["cannot create", "instances/work", "File exists"],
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
            "remove that worktree from repos/app.git",
            "run wd open again",
        ],
    );
    assert!(!container.instance_dir("work").exists());
    assert_eq!(container.worktrees("app").len(), 1);
}

#[test]
fn up_adds_the_worktree_of_a_new_repo_to_an_instance_that_open_made() {
    let container = ready("then_up");
    assert_passes(&container.open(&["work", "p"]));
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
    assert_eq!(container.head("work", "extra", "HEAD"), extra);
    let out = container.open(&["work", "p"]);
    assert_passes(&out);
    assert!(stderr(&out).contains("there already"));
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
    for (repo, _) in REPOS {
        assert!(
            text.contains(&format!("- `repos/{repo}/` — `wt/work`\n")),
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
    assert_eq!(fs::read(dir.join("NOTES.md")).unwrap(), b"");
}

#[test]
fn the_skills_of_the_repo_are_written_to_the_claude_directory_as_they_are() {
    let container = ready("skills");
    assert_passes(&container.open(&["work", "p"]));
    let dir = container.instance_dir("work");
    assert_eq!(
        names(&dir),
        [".claude", "CLAUDE.md", "NOTES.md", "artifacts", "repos"]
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

#[test]
fn without_an_agent_up_needs_no_tmux_and_open_makes_nothing_and_tells_of_new_and_exec() {
    let container = ready_without_agent("no_agent");
    let run = |verb: &str, args: &[&str]| {
        container
            .command(verb, args)
            .env("WD_AGENT", "none")
            .output()
            .unwrap()
    };
    assert_stops(
        &run("open", &["work", "p"]),
        &[
            "this workspace has agent: none",
            "make the instance with wd internal new work",
            "run a command in it with wd internal exec work -- <command>",
        ],
    );
    assert!(!container.root().join("instances").exists());
    assert_made(&run("new", &["work"]));
    assert_eq!(names(&container.instance_dir("work")), ["repos"]);
    assert_stops(
        &run("new", &["work"]),
        &["is there already", "run wd exec on the host to work in it"],
    );
}

#[test]
fn an_open_in_a_container_made_for_another_agent_than_the_applied_one_tells_to_run_up() {
    let container = ready_without_agent("agent_differs");
    assert_stops(
        &container.open(&["work", "p"]),
        &[
            "this container was made for agent: claude, but workspace.yaml that wd up applied has agent: none",
            "run wd up for this workspace on the host",
        ],
    );
    let claude = ready("agent_differs_too");
    let out = claude
        .command("open", &["work", "p"])
        .env("WD_AGENT", "none")
        .output()
        .unwrap();
    assert_stops(&out, &["made for agent: none", "has agent: claude"]);
    assert!(!claude.root().join("instances").exists());
}
