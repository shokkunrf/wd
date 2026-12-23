use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use crate::container::{
    Container, REPOS, assert_made, assert_passes, assert_stops, ready, real_git, run_after, stderr,
    write_executable,
};

/// The fake gh of the container. It logs its arguments, and answers for a commit with the file `gh/<commit>`, which is what it writes to its standard error after a status, or as GitHub does for a commit that it does not have.
const GH: &str = r#"#!/bin/sh
dir=@DIR@
echo "$*" >>"$dir/gh.log"
for last in "$@"; do :; done
answer="$dir/gh/${last##*/}"
if ! test -e "$answer"; then
  echo 'gh: No commit found for SHA (HTTP 422)' >&2
  exit 1
fi
{ read -r status; /bin/cat >&2; } <"$answer"
exit "$status"
"#;

/// The fake tmux of the container, in which the session is there while the file `session` is, which holds its panes.
const TMUX: &str = r#"#!/bin/sh
dir=@DIR@
echo "$*" >>"$dir/tmux.log"
test -z "$TMUX" || exit 1
test -e "$dir/session" || exit 1
if test "$1" = list-panes; then /bin/cat "$dir/session"; fi
if test "$1" = kill-session; then
  if test -e "$dir/session-stays"; then echo 'not this one' >&2; exit 1; fi
  /bin/rm "$dir/session"
  if test -e "$dir/last-words"; then echo late >"$(/bin/cat "$dir/last-words")"; fi
fi
"#;

#[allow(clippy::unwrap_used)]
impl Container {
    /// `wd internal delete`, with the fake gh and tmux and without a token socket.
    fn delete(&self, args: &[&str]) -> Output {
        let dir = self.dir.display().to_string();
        fs::create_dir_all(self.path("gh")).unwrap();
        write_executable(&self.path("bin/gh"), &GH.replace("@DIR@", &dir));
        write_executable(&self.path("bin/tmux"), &TMUX.replace("@DIR@", &dir));
        self.command("delete", args)
            .env("WD_TEST_TOKEN_SOCKET", self.path("run/none.sock"))
            .output()
            .unwrap()
    }

    /// Makes GitHub answer for `commit` with a status of gh and what it writes.
    fn github(&self, commit: &str, status: i32, stderr: &str) {
        fs::create_dir_all(self.path("gh")).unwrap();
        fs::write(
            self.path("gh").join(commit),
            format!("{status}\n{stderr}\n"),
        )
        .unwrap();
    }

    fn log(&self, tool: &str) -> String {
        fs::read_to_string(self.path(&format!("{tool}.log"))).unwrap_or_default()
    }

    /// Commits everything in the worktree of `repo` in the instance `work`, and returns the ID of the commit.
    fn commit(&self, repo: &str) -> String {
        let worktree = self.worktree("work", repo);
        self.setup_git(&worktree, &["add", "-A"]);
        self.setup_git(&worktree, &["commit", "-q", "--allow-empty", "-m", "mine"]);
        self.head("work", repo, "HEAD")
    }

    /// Asserts that nothing of the instance `work` is left in the workspace.
    fn assert_deleted(&self) {
        assert!(!self.instance_dir("work").exists());
        for (repo, _) in REPOS {
            assert!(self.worktrees(repo).is_empty(), "{repo}");
            assert_eq!(self.inspect(repo, &["branch", "--list", "wt/work"]), "");
        }
    }

    /// Every path below the workspace that a delete may change, and the refs and worktrees of the bares.
    fn state(&self) -> String {
        let find = Command::new("find")
            .arg(self.root().join("instances"))
            .output()
            .unwrap();
        let mut state = String::from_utf8(find.stdout).unwrap();
        for (repo, _) in REPOS {
            state.push_str(&self.inspect(repo, &["for-each-ref"]));
            state.push_str(&self.inspect(repo, &["worktree", "list", "--porcelain"]));
        }
        state
    }
}

/// Like `assert_passes` for a run with `--force`, which writes to its standard output.
fn assert_passes_with_output(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(out));
}

fn assert_stops_after_the_session(out: &Output) {
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(out);
    assert!(
        text.starts_with("wd: the tmux session \"wd-work\" is ended\n"),
        "{text}"
    );
    assert!(
        text.ends_with("wd: error: NOTES.md is not empty\n"),
        "{text}"
    );
}

const DELETED: &str = "wd: the instance \"work\" is deleted\n";

#[test]
fn an_instance_of_new_or_open_without_work_is_deleted_and_can_be_made_again() {
    let container = ready("delete");
    for verb in ["new", "open"] {
        match verb {
            "new" => assert_made(&container.new_instance(&["work"])),
            _ => assert_passes(&container.open(&["work", "a purpose of {{purpose}}"])),
        }
        let out = container.delete(&["work"]);
        assert_passes(&out);
        assert_eq!(stderr(&out), DELETED, "{verb}");
        container.assert_deleted();
    }
    assert_eq!(container.log("gh"), "");
}

#[test]
fn what_would_be_lost_stops_a_delete_that_changes_nothing_and_force_deletes_it() {
    let container = ready("delete_unsaved");
    type Change = fn(&Container, &Path);
    let changes: [(&str, Change); 19] = [
        ("the worktree of the repo \"app\" has changes", |_, dir| {
            fs::write(dir.join("repos/app/app.txt"), "b").unwrap();
        }),
        ("the worktree of the repo \"tool\" has changes", |_, dir| {
            fs::write(dir.join("repos/tool/new"), "b").unwrap();
        }),
        (
            "the branch \"wt/work\" of the repo \"app\" has commits that were not pushed",
            |container, _| {
                container.commit("app");
            },
        ),
        (
            "the worktree of the repo \"app\" is locked",
            |container, dir| {
                let path = dir.join("repos/app");
                container.inspect("app", &["worktree", "lock", path.to_str().unwrap()]);
            },
        ),
        (
            "the worktree of the repo \"app\" has submodules",
            |container, dir| {
                let admin = container
                    .setup_git(&dir.join("repos/app"), &["rev-parse", "--absolute-git-dir"]);
                fs::create_dir(Path::new(admin.trim()).join("modules")).unwrap();
            },
        ),
        (
            "the worktree of the repo \"app\" cannot be used",
            |_, dir| {
                fs::remove_file(dir.join("repos/app/.git")).unwrap();
            },
        ),
        (
            "the worktree of the repo \"tool\" cannot be used",
            |container, dir| {
                let path = dir.join("repos/tool");
                let origin = container.path("origins/me/tool.git");
                fs::remove_dir_all(&path).unwrap();
                container.setup_git(
                    dir,
                    &[
                        "clone",
                        "-q",
                        origin.to_str().unwrap(),
                        path.to_str().unwrap(),
                    ],
                );
            },
        ),
        (
            "the worktree of the repo \"app\" cannot be used",
            |container, dir| {
                assert_passes(&container.open(&["other", "p"]));
                let path = dir.join("repos/app");
                fs::remove_dir_all(&path).unwrap();
                let copied = Command::new("cp")
                    .arg("-a")
                    .args([&container.worktree("other", "app"), &path])
                    .status()
                    .unwrap();
                assert!(copied.success());
            },
        ),
        (
            "are marked skip-worktree or assume-unchanged",
            |container, dir| {
                let app = dir.join("repos/app");
                container.setup_git(&app, &["update-index", "--skip-worktree", "app.txt"]);
                fs::write(app.join("app.txt"), "b").unwrap();
            },
        ),
        (
            "are marked skip-worktree or assume-unchanged",
            |container, dir| {
                let app = dir.join("repos/app");
                container.setup_git(&app, &["update-index", "--assume-unchanged", "app.txt"]);
                fs::write(app.join("app.txt"), "b").unwrap();
            },
        ),
        (
            "the worktree of the repo \"app\" is in the middle of a rebase",
            |container, dir| {
                let app = dir.join("repos/app");
                let admin = container.setup_git(&app, &["rev-parse", "--absolute-git-dir"]);
                let rebase = Path::new(admin.trim()).join("rebase-merge");
                fs::create_dir(&rebase).unwrap();
                fs::write(rebase.join("autostash"), "").unwrap();
            },
        ),
        (
            "repos/app has files but is no worktree",
            |container, dir| {
                let path = dir.join("repos/app");
                container.inspect("app", &["worktree", "remove", path.to_str().unwrap()]);
                fs::create_dir(&path).unwrap();
                fs::write(path.join("mine"), "").unwrap();
            },
        ),
        ("NOTES.md is not empty", |_, dir| {
            fs::write(dir.join("NOTES.md"), "a").unwrap();
        }),
        ("artifacts/ is not empty", |_, dir| {
            fs::write(dir.join("artifacts/a"), "").unwrap();
        }),
        ("\"mine\" was not made by wd", |_, dir| {
            fs::create_dir(dir.join("mine")).unwrap();
        }),
        ("\"repos/mine\" was not made by wd", |_, dir| {
            fs::write(dir.join("repos/mine"), "").unwrap();
        }),
        ("\"CLAUDE.md\" was not made by wd", |_, dir| {
            fs::write(dir.join("CLAUDE.md"), "# work\n\nmine\n").unwrap();
        }),
        (
            "\".claude/settings.local.json\" was not made by wd",
            |_, dir| {
                fs::write(dir.join(".claude/settings.local.json"), "{}").unwrap();
            },
        ),
        (
            "\".claude/skills/adr/SKILL.md\" was not made by wd",
            |_, dir| {
                fs::write(dir.join(".claude/skills/adr/SKILL.md"), "mine\n").unwrap();
            },
        ),
    ];
    for (part, change) in changes {
        assert_passes(&container.open(&["work", "p"]));
        change(&container, &container.instance_dir("work"));
        let before = container.state();
        let text = assert_stops(
            &container.delete(&["work"]),
            &[
                "the instance \"work\" has something that would be lost with it, so nothing was deleted",
                "--force",
                part,
            ],
        );
        assert_eq!(text.lines().count(), 3, "{text}");
        assert_eq!(container.state(), before, "{part}");
        assert_passes_with_output(&container.delete(&["work", "--force"]));
        if container.instance_dir("other").exists() {
            assert!(container.worktree("other", "app").join(".git").exists());
            assert_passes(&container.delete(&["other"]));
        }
        container.assert_deleted();
    }
}

#[test]
fn everything_that_would_be_lost_is_told_at_once() {
    let container = ready("delete_all");
    assert_passes(&container.open(&["work", "p"]));
    let dir = container.instance_dir("work");
    fs::write(dir.join("NOTES.md"), "a").unwrap();
    fs::write(dir.join("repos/app/new"), "").unwrap();
    container.commit("tool");
    assert_stops(
        &container.delete(&["work"]),
        &[
            "\"app\" has changes",
            "\"tool\" has commits that were not pushed",
            "NOTES.md is not empty",
        ],
    );
}

#[test]
fn the_skills_and_claude_md_that_differ_after_their_opening_are_still_of_wd() {
    let container = ready("delete_opening");
    assert_passes(&container.open(&["work", "p"]));
    for file in ["CLAUDE.md", ".claude/skills/adr/SKILL.md"] {
        let path = container.instance_dir("work").join(file);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text}\nof another version\n")).unwrap();
    }
    assert_passes(&container.delete(&["work"]));
    container.assert_deleted();
}

#[test]
fn a_worktree_that_a_person_made_in_an_ignored_place_is_looked_at_and_deleted_too() {
    let container = ready("delete_nested");
    container.advance("app", "main", ".gitignore", "/inner\n");
    assert_made(&container.new_instance(&["work"]));
    let inner = container.worktree("work", "app").join("inner");
    container.inspect(
        "tool",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mine",
            inner.to_str().unwrap(),
            "origin/develop",
        ],
    );
    fs::write(inner.join("new"), "").unwrap();
    assert_stops(
        &container.delete(&["work"]),
        &["the worktree of the repo \"tool\" at \"repos/app/inner\" has changes"],
    );
    fs::remove_file(inner.join("new")).unwrap();
    let out = container.delete(&["work"]);
    assert_passes(&out);
    assert!(
        stderr(&out).contains("the branch \"mine\" of the repo \"tool\", which a worktree of the instance had checked out, stays"),
        "{}",
        stderr(&out)
    );
    container.assert_deleted();
    assert_ne!(container.inspect("tool", &["branch", "--list", "mine"]), "");
}

#[test]
fn a_commit_that_no_branch_of_origin_has_is_pushed_when_github_has_it() {
    let container = ready("delete_github");
    assert_made(&container.new_instance(&["work"]));
    let commit = container.commit("app");
    for (status, answer, part) in [
        (
            1,
            "gh: Not Found (HTTP 404)",
            "the token of this container cannot see github.com/me/app",
        ),
        (
            1,
            "dial tcp: no route to host",
            "dial tcp: no route to host",
        ),
    ] {
        container.github(&commit, status, answer);
        let before = container.state();
        assert_stops(
            &container.delete(&["work"]),
            &[
                "cannot tell whether GitHub has the commit",
                "nothing was deleted",
                part,
            ],
        );
        assert_eq!(container.state(), before);
    }
    container.github(&commit, 0, "");
    assert_passes(&container.delete(&["work"]));
    container.assert_deleted();
    let asked = format!("api --silent --hostname github.com repos/me/app/commits/{commit}\n");
    assert_eq!(container.log("gh"), asked.repeat(3));
}

#[test]
fn the_branch_of_the_instance_counts_when_another_one_is_checked_out_and_other_instances_do_not() {
    let container = ready("delete_branches");
    assert_made(&container.new_instance(&["work"]));
    assert!(container.new_instance(&["other"]).status.success());
    let other = container.worktree("other", "app");
    container.setup_git(&other, &["commit", "-q", "--allow-empty", "-m", "other"]);
    let commit = container.commit("app");
    let worktree = container.worktree("work", "app");
    container.setup_git(
        &worktree,
        &["checkout", "-q", "--no-track", "-b", "mine", "origin/main"],
    );
    let text = assert_stops(
        &container.delete(&["work"]),
        &["the branch \"wt/work\" of the repo \"app\" has commits that were not pushed"],
    );
    assert_eq!(text.lines().count(), 3, "{text}");
    container.github(&commit, 0, "");
    assert_passes(&container.delete(&["work"]));
    assert!(!container.instance_dir("work").exists());
    assert_eq!(
        container.inspect("app", &["branch", "--list", "wt/work"]),
        ""
    );
    assert_ne!(container.inspect("app", &["branch", "--list", "mine"]), "");
    assert!(other.is_dir());
}

#[test]
fn a_head_that_is_on_no_branch_counts() {
    let container = ready("delete_detached");
    assert_made(&container.new_instance(&["work"]));
    let worktree = container.worktree("work", "app");
    container.setup_git(&worktree, &["checkout", "-q", "--detach"]);
    let commit = container.commit("app");
    assert_stops(
        &container.delete(&["work"]),
        &["the worktree of the repo \"app\" has commits that were not pushed"],
    );
    let out = container.delete(&["work", "--force"]);
    assert_passes_with_output(&out);
    let back = String::from_utf8(out.stdout).unwrap();
    assert!(
        back.contains(&format!(
            "/repos/app.git branch wt/work-{} {commit}\n",
            &commit[..8]
        )),
        "{back}"
    );
}

#[test]
fn force_writes_the_commands_that_bring_the_branches_back_even_when_it_stops_later() {
    let container = ready("delete_force");
    assert_made(&container.new_instance(&["work"]));
    let commit = container.commit("app");
    let lock = container.bare("tool").join("refs/heads/wt/work.lock");
    fs::write(&lock, "").unwrap();
    let out = container.delete(&["work", "--force"]);
    assert_eq!(out.status.code(), Some(1));
    let back = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        container.inspect("app", &["branch", "--list", "wt/work"]),
        ""
    );
    let command = back.lines().find(|line| line.contains("app.git")).unwrap();
    let done = Command::new("sh").args(["-c", command]).status().unwrap();
    assert!(done.success());
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), commit);
    fs::remove_file(&lock).unwrap();
    assert_passes_with_output(&container.delete(&["work", "--force"]));
    container.assert_deleted();
    assert_eq!(container.log("gh"), "");
}

#[test]
fn force_deletes_no_branch_whose_command_it_could_not_write_first() {
    let container = ready("delete_unwritten");
    assert_made(&container.new_instance(&["work"]));
    container.delete(&["other"]);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = container
        .command("delete", &["work", "--force"])
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = stderr(&out);
    assert!(text.contains("the delete stopped in the middle"), "{text}");
    assert_ne!(
        container.inspect("control", &["branch", "--list", "wt/work"]),
        ""
    );
}

#[test]
fn a_change_after_the_checks_stops_a_delete_that_tells_what_is_gone() {
    let container = ready("delete_changed");
    assert_made(&container.new_instance(&["work"]));
    let tool = container.worktree("work", "tool");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'worktree remove'*'repos/app') : >{}/late;;\nesac",
        tool.display()
    ));
    assert_stops(
        &container.delete(&["work"]),
        &[
            "only some of its worktrees, which had no change, are removed",
            "the worktree of the repo \"tool\" has changes",
        ],
    );
    assert!(tool.join("late").exists());
}

#[test]
fn force_does_not_follow_a_symlink_in_the_instance() {
    let container = ready("delete_symlink");
    assert_made(&container.new_instance(&["work"]));
    assert!(container.new_instance(&["other"]).status.success());
    let mine = container.worktree("other", "app").join("mine");
    fs::write(&mine, "").unwrap();
    for (link, target) in [
        ("repos", "../other/repos"),
        ("repos/app", "../../other/repos/app"),
    ] {
        let at = container.instance_dir("work").join(link);
        fs::remove_dir_all(&at).unwrap();
        std::os::unix::fs::symlink(target, &at).unwrap();
        assert_eq!(container.delete(&["work"]).status.code(), Some(1));
        assert_passes_with_output(&container.delete(&["work", "--force"]));
        assert!(!container.instance_dir("work").exists());
        assert!(mine.exists());
        for (repo, _) in REPOS {
            assert_eq!(container.worktrees(repo).len(), 1, "{repo}");
        }
        assert_made(&container.new_instance(&["work"]));
    }
}

#[test]
fn a_submodule_that_a_person_cloned_by_hand_stops_a_delete() {
    let container = ready("delete_gitlink");
    assert_made(&container.new_instance(&["work"]));
    let app = container.worktree("work", "app");
    let origin = container.path("origins/me/tool.git");
    container.setup_git(&app, &["clone", "-q", origin.to_str().unwrap(), "sub"]);
    let commit = container.commit("app");
    container.github(&commit, 0, "");
    assert_stops(
        &container.delete(&["work"]),
        &["the worktree of the repo \"app\" has submodules"],
    );
}

#[test]
fn a_new_instance_of_the_name_of_a_deleted_one_has_no_upstream() {
    let container = ready("delete_upstream");
    assert_made(&container.new_instance(&["work"]));
    let app = container.worktree("work", "app");
    container.setup_git(&app, &["branch", "-q", "--set-upstream-to=origin/main"]);
    assert_passes(&container.delete(&["work"]));
    let config = fs::read_to_string(container.bare("app").join("config")).unwrap();
    assert!(!config.contains("wt/work"), "{config}");
}

#[test]
fn a_delete_goes_on_from_one_that_stopped_in_the_middle() {
    let container = ready("delete_again");
    assert_passes(&container.open(&["work", "p"]));
    container.fail_git_on("update-ref -d", "no");
    assert_stops(&container.delete(&["work"]), &["update-ref"]);
    assert!(container.instance_dir("work").exists());
    container.use_real_git();
    assert_passes(&container.delete(&["work"]));
    container.assert_deleted();
}

#[test]
fn a_branch_that_moves_after_the_checks_is_not_deleted() {
    let container = ready("delete_moved");
    assert_made(&container.new_instance(&["work"]));
    let commit = container.local_commit("app", "main");
    container.wrap_git(&format!(
        "case \"$*\" in\n*'worktree remove'*'repos/app') {} --git-dir {} update-ref refs/heads/wt/work {commit};;\nesac",
        real_git().display(),
        container.bare("app").display()
    ));
    assert_stops(&container.delete(&["work"]), &["wt/work"]);
    assert_eq!(container.inspect("app", &["rev-parse", "wt/work"]), commit);
}

#[test]
fn a_branch_that_another_worktree_has_checked_out_stays() {
    let container = ready("delete_elsewhere");
    assert_made(&container.new_instance(&["work"]));
    let worktree = container.worktree("work", "app");
    container.setup_git(&worktree, &["checkout", "-q", "--detach"]);
    let elsewhere = container.path("elsewhere");
    container.inspect(
        "app",
        &[
            "worktree",
            "add",
            "-q",
            elsewhere.to_str().unwrap(),
            "wt/work",
        ],
    );
    let out = container.delete(&["work"]);
    assert_passes(&out);
    assert!(
        stderr(&out).contains("stays, since another worktree has it checked out"),
        "{}",
        stderr(&out)
    );
    assert!(!container.instance_dir("work").exists());
    assert_ne!(
        container.inspect("app", &["branch", "--list", "wt/work"]),
        ""
    );
}

#[test]
fn an_instance_that_is_not_complete_is_deleted() {
    let container = ready("delete_incomplete");
    assert_made(&container.new_instance(&["work"]));
    container.unfinish("work", "app");
    fs::remove_dir_all(container.worktree("work", "tool")).unwrap();
    // An empty directory is left of this one.
    let control = container.worktree("work", "control");
    fs::remove_dir_all(&control).unwrap();
    fs::create_dir(&control).unwrap();
    assert_passes(&container.delete(&["work"]));
    container.assert_deleted();
}

#[test]
fn the_session_ends_after_the_checks_and_what_it_wrote_last_counts() {
    let container = ready("delete_session");
    assert_passes(&container.open(&["work", "p"]));
    let notes = container.instance_dir("work").join("NOTES.md");
    fs::write(container.path("session"), "").unwrap();
    fs::write(&notes, "a").unwrap();
    assert_stops(&container.delete(&["work"]), &["NOTES.md is not empty"]);
    assert_eq!(container.log("tmux"), "");
    fs::write(&notes, "").unwrap();
    fs::write(container.path("session-stays"), "").unwrap();
    assert_stops(
        &container.delete(&["work"]),
        &[
            "the tmux session \"wd-work\" cannot be ended",
            "tmux: not this one",
        ],
    );
    fs::remove_file(container.path("session-stays")).unwrap();
    fs::write(container.path("last-words"), notes.to_str().unwrap()).unwrap();
    assert_stops_after_the_session(&container.delete(&["work"]));
    assert!(!container.path("session").exists());
    assert!(
        container
            .log("tmux")
            .ends_with("#{pane_pid}\nkill-session -t =wd-work\n")
    );
    assert!(container.worktree("work", "app").is_dir());
    fs::write(&notes, "").unwrap();
    assert_passes(&container.delete(&["work"]));
}

#[test]
fn a_delete_waits_for_the_lock_and_reads_what_is_there_then() {
    let container = ready("delete_waits");
    assert_made(&container.new_instance(&["work"]));
    let out = run_after(&container, "delete", &["work"], || {
        fs::write(container.instance_dir("work").join("mine"), "").unwrap();
    });
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("\"mine\" was not made by wd"));
}

#[test]
fn a_delete_without_an_instance_or_with_a_bad_argument_deletes_nothing() {
    let container = ready("delete_arguments");
    assert_made(&container.new_instance(&["work"]));
    for (args, part) in [
        (
            &["other"][..],
            "there is no instance \"other\", so nothing was deleted",
        ),
        (&["other", "--force"], "there is no instance \"other\""),
        (&[], "<instance> [--force]"),
        (&["Work"], "<instance>"),
        (&["work", "other"], "other"),
        (&["work", "--all"], "--all"),
    ] {
        assert_stops(&container.delete(args), &[part]);
    }
    assert!(container.worktree("work", "app").is_dir());
}

#[test]
fn a_delete_waits_for_what_the_session_writes_while_it_ends() {
    let container = ready("delete_late");
    assert_passes(&container.open(&["work", "p"]));
    let notes = container.instance_dir("work").join("NOTES.md");
    let session = container.path("session");
    fs::write(&session, "").unwrap();
    let script = format!(
        "while test -e {0}; do sleep 0.01; done; sleep 0.3; echo late >{1}",
        session.display(),
        notes.display()
    );
    let mut pane = Command::new("sh").args(["-c", &script]).spawn().unwrap();
    fs::write(&session, format!("9 %0 {}\n", pane.id())).unwrap();
    // A process that ended is there until its parent asks for it.
    let waiting = std::thread::spawn(move || pane.wait().unwrap());
    assert_stops_after_the_session(&container.delete(&["work"]));
    waiting.join().unwrap();
}

#[test]
fn a_delete_in_the_session_that_it_would_end_stops() {
    let container = ready("delete_inside");
    assert_passes(&container.open(&["work", "p"]));
    fs::write(container.path("session"), "9 %3 1\n9 %4 1\n").unwrap();
    container.delete(&["other"]);
    let run = |server: &str| {
        container
            .command("delete", &["work", "--force"])
            .env("TMUX", format!("/tmp/tmux,{server},0"))
            .env("TMUX_PANE", "%4")
            .output()
            .unwrap()
    };
    assert_stops(&run("9"), &["wd runs in the tmux session \"wd-work\""]);
    assert!(container.path("session").exists());
    assert!(container.worktree("work", "app").is_dir());
    // The pane of another server has the same number.
    let out = run("8");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!container.path("session").exists());
}
