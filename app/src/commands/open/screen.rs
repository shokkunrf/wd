//! What the screen of Claude Code in the tmux session shows and what it asks for.

use crate::output::Untrusted;

const TRUST_DIALOG: &str = "trust this folder";
const TRUST_CHOICE: &str = "Yes, I trust this folder";
/// The line before the directory in the trust dialog and the start of the line after it, as of Claude Code 2.1.333 and 2.1.357. Both are kept, since the container can have either.
const AROUND_DIRECTORY: [(&str, &str); 2] = [
    ("Accessing workspace:", "Quick safety check"),
    (
        "Trust this folder?",
        "Files here can run code without asking",
    ),
];
const CURSOR: char = '❯';
// The first-run texts and ACTIVE follow Claude Code's screens as of 2.1.333 and were not checked against a real screen.
/// Texts that the screens of Claude Code show after the login and that the default answer passes. They follow Claude Code's screens, so they change with it, and a screen that none of them names is never answered.
const FIRST_RUN_SCREENS: [&str; 2] = ["Choose the text style", "Security notes"];
const ACTIVE: &str = "remote-control is active";
const URL_START: &str = "https://claude.ai/code/";
const TAIL_LINES: usize = 20;

/// Which choice of the folder trust dialog is selected, as far as the screen tells.
#[derive(Debug, PartialEq, Eq)]
pub enum Trust {
    /// The only cursor of the choices is on the choice that trusts the folder.
    Trusted,
    /// The only cursor of the choices is on another choice of the same block, so moving it down is safe.
    Other,
    /// The dialog is for another folder or is not laid out as expected, so no key is sent.
    Unclear,
}

/// A capture of the screen. Text that the container sets, such as a status line, can be on it too, so only what the matches below pick out is relied on.
pub struct Screen(String);

impl Screen {
    pub fn new(text: String) -> Screen {
        Screen(text)
    }

    /// The first text of the screen that is `https://claude.ai/code/` and the characters of the ID after it, which is all that is shown as a URL.
    pub fn url(&self) -> Option<String> {
        let mut rest = self.0.as_str();
        while let Some(at) = rest.find(URL_START) {
            let after = &rest[at + URL_START.len()..];
            let id: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            if !id.is_empty() {
                return Some(format!("{URL_START}{id}"));
            }
            rest = after;
        }
        None
    }

    /// Whether the session is connected: it says so or it shows the URL.
    pub fn is_connected(&self) -> bool {
        self.0.contains(ACTIVE) || self.url().is_some()
    }

    /// The folder trust dialog for `directory`, with the choice that the cursor is on. It is only told when the directory is between the two lines of a pair of AROUND_DIRECTORY (the one after it is Claude Code's own, so a longer path cannot pass for the directory), and the choice counts as the one that trusts only when the block of choices has one cursor and it is on a line that holds nothing but the cursor, a number and the choice.
    pub fn trust_dialog(&self, directory: &str) -> Option<Trust> {
        if !self.0.contains(TRUST_DIALOG) {
            return None;
        }
        let lines: Vec<String> = self
            .0
            .lines()
            .map(plain)
            .filter(|line| !line.trim().is_empty())
            .collect();
        Some(selected(&lines, directory).unwrap_or(Trust::Unclear))
    }

    /// The number of the first first-run screen that is shown and is not in `answered`, so that a screen that is still shown after its answer does not hide the next one.
    pub fn first_run(&self, answered: &[usize]) -> Option<usize> {
        FIRST_RUN_SCREENS
            .iter()
            .enumerate()
            .find(|(number, marker)| !answered.contains(number) && self.0.contains(**marker))
            .map(|(number, _)| number)
    }

    /// The last lines of the screen that show anything, and whether lines came before them.
    pub fn tail(&self) -> (Vec<Untrusted>, bool) {
        let mut lines: Vec<&str> = self
            .0
            .lines()
            .filter(|line| {
                !Untrusted::new((*line).to_owned())
                    .sanitized()
                    .trim()
                    .is_empty()
            })
            .collect();
        let cut = lines.len() > TAIL_LINES;
        if cut {
            lines.drain(..lines.len() - TAIL_LINES);
        }
        (
            lines
                .into_iter()
                .map(|line| Untrusted::new(line.to_owned()))
                .collect(),
            cut,
        )
    }
}

/// A line of the screen as the choice parser sees it: the border characters at its ends are spaces or gone, so that a boxed line has the columns of an unboxed one.
fn plain(line: &str) -> String {
    let mut text = String::new();
    let mut at_edge = true;
    for c in line.chars() {
        if at_edge && is_border(c) {
            text.push(' ');
            continue;
        }
        at_edge &= c.is_whitespace();
        text.push(c);
    }
    text.trim_end_matches(|c: char| c.is_whitespace() || is_border(c))
        .to_owned()
}

fn is_border(c: char) -> bool {
    ('\u{2500}'..='\u{257f}').contains(&c)
}

/// A line read as a choice: whether it starts with the cursor, the column where its text starts after the cursor and a number, and the text.
struct Choice {
    cursor: bool,
    column: usize,
    text: String,
}

fn choice(line: &str) -> Choice {
    let rest = line.trim_start();
    let mut column = line.chars().count() - rest.chars().count();
    let (cursor, rest) = match rest.strip_prefix(CURSOR) {
        Some(after) => {
            column += 1;
            (true, after)
        }
        None => (false, rest),
    };
    let text = rest.trim_start();
    column += rest.chars().count() - text.chars().count();
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let text = match text[digits..].strip_prefix(". ") {
        Some(after) if digits > 0 => {
            column += digits + 2;
            after
        }
        _ => text,
    };
    let trimmed = text.trim_start();
    column += text.chars().count() - trimmed.chars().count();
    Choice {
        cursor,
        column,
        text: trimmed.trim_end().to_owned(),
    }
}

/// The index of the line after the ones from `from` that together are `directory`, since Claude Code breaks a line that is wider than its screen. Lines that begin like the directory and then differ are not it, and neither are lines that are not followed by `next`, such as the start of a longer path.
fn directory_end(lines: &[String], from: usize, directory: &str, next: &str) -> Option<usize> {
    let mut seen = String::new();
    for (at, line) in lines.iter().enumerate().skip(from) {
        seen.push_str(line.trim());
        if seen == directory {
            let follows = lines
                .get(at + 1)
                .is_some_and(|line| line.trim().starts_with(next));
            return follows.then_some(at + 1);
        }
        if !directory.starts_with(&seen) {
            return None;
        }
    }
    None
}

/// The choice that the cursor is on, when the dialog is for `directory`, the choice that trusts is there, and the cursor is the only one in the block of lines around it whose text starts in the same column.
fn selected(lines: &[String], directory: &str) -> Option<Trust> {
    let after = (0..lines.len()).find_map(|at| {
        AROUND_DIRECTORY
            .iter()
            .filter(|(label, _)| lines[at].trim() == *label)
            .find_map(|(_, next)| directory_end(lines, at + 1, directory, next))
    })?;
    let choices: Vec<Choice> = lines[after..].iter().map(|line| choice(line)).collect();
    let trust = choices.iter().position(|c| c.text == TRUST_CHOICE)?;
    let column = choices[trust].column;
    let mut first = trust;
    while first > 0 && choices[first - 1].column == column {
        first -= 1;
    }
    let mut end = trust + 1;
    while end < choices.len() && choices[end].column == column {
        end += 1;
    }
    let mut cursors = choices[first..end].iter().filter(|c| c.cursor);
    let (Some(on), None) = (cursors.next(), cursors.next()) else {
        return None;
    };
    Some(if on.text == TRUST_CHOICE {
        Trust::Trusted
    } else {
        Trust::Other
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(text: &str) -> Screen {
        Screen::new(text.to_owned())
    }

    #[test]
    fn only_the_id_after_the_fixed_start_is_shown_as_the_url() {
        for (text, expected) in [
            (
                "see https://claude.ai/code/session_01AbC-x ok",
                Some("https://claude.ai/code/session_01AbC-x"),
            ),
            (
                "https://claude.ai/code/abc\u{1b}[31m",
                Some("https://claude.ai/code/abc"),
            ),
            (
                "https://claude.ai/code/ https://claude.ai/code/a_b",
                Some("https://claude.ai/code/a_b"),
            ),
            ("https://claude.ai/code/", None),
            ("https://claude.ai/codex/abc", None),
            ("http://claude.ai/code/abc", None),
            ("", None),
        ] {
            assert_eq!(screen(text).url().as_deref(), expected, "{text:?}");
        }
    }

    #[test]
    fn a_session_is_connected_when_it_says_so_or_shows_the_url() {
        assert!(screen("Remote Control: remote-control is active").is_connected());
        assert!(screen("https://claude.ai/code/x").is_connected());
        assert!(!screen("Remote Control is starting").is_connected());
    }

    const DIRECTORY: &str = "/workspaces/demo/instances/work";
    const ON_EXIT: &str = " ❯ No, exit\n   Yes, I trust this folder\n";
    const ON_TRUST: &str = "   No, exit\n ❯ Yes, I trust this folder\n";

    /// The dialog of each version of Claude Code that is known, with `choices`.
    fn dialogs(choices: &str) -> [String; 2] {
        [
            include_str!("../../../tests/fixtures/trust-screen-2.1.333.txt"),
            include_str!("../../../tests/fixtures/trust-screen-2.1.357.txt"),
        ]
        .map(|fixture| {
            assert!(fixture.contains(ON_EXIT));
            fixture
                .replace("<PATH>", DIRECTORY)
                .replace(ON_EXIT, choices)
        })
    }

    fn trust(text: &str) -> Option<Trust> {
        screen(text).trust_dialog(DIRECTORY)
    }

    #[test]
    fn the_real_dialog_is_told_by_the_cursor_on_its_unnumbered_choices() {
        for text in dialogs(ON_EXIT) {
            assert_eq!(trust(&text), Some(Trust::Other), "{text}");
        }
        for text in dialogs(ON_TRUST) {
            assert_eq!(trust(&text), Some(Trust::Trusted), "{text}");
            let spaced = text.replace('\n', "\n\n");
            assert_eq!(trust(&spaced), Some(Trust::Trusted), "{spaced}");
        }
    }

    #[test]
    fn a_directory_that_is_broken_over_lines_is_told_at_any_width() {
        for at in [1, 8, 20, DIRECTORY.len() - 1] {
            let wrapped = format!("{}\n  {}", &DIRECTORY[..at], &DIRECTORY[at..]);
            for text in dialogs(ON_TRUST) {
                let text = text.replace(DIRECTORY, &wrapped);
                assert_eq!(trust(&text), Some(Trust::Trusted), "{text}");
            }
        }
        let three = "/workspaces/demo\n  /instances\n  /work";
        for text in dialogs(ON_EXIT) {
            let text = text.replace(DIRECTORY, three);
            assert_eq!(trust(&text), Some(Trust::Other), "{text}");
        }
    }

    #[test]
    fn a_broken_directory_that_is_not_the_instance_directory_is_not_told() {
        for wrapped in [
            "/workspaces/demo/instances/wo\n  rk2",
            "/workspaces/demo/instances/wo\n  rx",
            "/workspaces/demo\n  /instances",
            "/workspaces/demo/instances/work\n  2",
            "/workspaces/demo/instances/work\n  /sub",
            "/workspaces/demo/instances/wo\n  rk\n  /sub",
        ] {
            for text in dialogs(ON_TRUST) {
                let text = text.replace(DIRECTORY, wrapped);
                assert_eq!(trust(&text), Some(Trust::Unclear), "{text}");
            }
        }
    }

    #[test]
    fn numbered_and_boxed_choices_are_told_the_same() {
        for (choices, expected) in [
            (
                "   1. Yes, I trust this folder\n ❯ 2. No, exit\n",
                Trust::Other,
            ),
            (
                " ❯ 1. Yes, I trust this folder\n   2. No, exit\n",
                Trust::Trusted,
            ),
            (
                "│ ❯ Yes, I trust this folder │\n│   No, exit │\n",
                Trust::Trusted,
            ),
        ] {
            for text in dialogs(choices) {
                assert_eq!(trust(&text).as_ref(), Some(&expected), "{text}");
            }
        }
        for text in [dialogs(ON_EXIT), dialogs(ON_TRUST)].concat() {
            let boxed: String = text.lines().map(|line| format!("│ {line} │\n")).collect();
            assert_eq!(trust(&boxed), trust(&text), "{boxed}");
        }
    }

    #[test]
    fn a_dialog_for_another_folder_or_without_the_path_is_not_told() {
        for text in dialogs(ON_TRUST) {
            for changed in [
                text.replace(DIRECTORY, "/workspaces/demo/instances/other"),
                text.replace(DIRECTORY, &format!("{DIRECTORY}/sub")),
                text.replace(DIRECTORY, ""),
                text.replace("Accessing workspace:", "Workspace:")
                    .replace("Trust this folder?", "Trust it?"),
                text.replace("Quick safety check", "Check")
                    .replace("Files here can run code", "Files"),
            ] {
                assert_eq!(trust(&changed), Some(Trust::Unclear), "{changed}");
            }
        }
        assert_eq!(trust("❯ 1. Yes, proceed"), None);
    }

    #[test]
    fn the_lines_around_the_directory_must_be_of_the_same_dialog() {
        let (old, new) = ("Accessing workspace:", "Trust this folder?");
        let [first, second] = dialogs(ON_TRUST);
        for mixed in [first.replace(old, new), second.replace(new, old)] {
            assert_eq!(trust(&mixed), Some(Trust::Unclear), "{mixed}");
        }
    }

    #[test]
    fn a_cursor_that_is_not_alone_in_the_block_or_a_choice_that_is_not_exact_is_not_told() {
        for choices in [
            " ❯ No, exit\n ❯ Yes, I trust this folder\n",
            "   No, exit\n   Yes, I trust this folder\n",
            " ❯ No, exit\n   Yes, I trust this folder now\n",
            "   No, exit\n ❯ Yes, I trust this folder?\n",
            "x ❯ No, exit\n   Yes, I trust this folder\n",
        ] {
            for text in dialogs(choices) {
                assert_eq!(trust(&text), Some(Trust::Unclear), "{text}");
            }
        }
    }

    #[test]
    fn a_cursor_line_outside_the_block_of_choices_does_not_count() {
        for text in dialogs(ON_EXIT) {
            for changed in [
                format!("{text}❯ Yes, I trust this folder\n"),
                format!("❯ Yes, I trust this folder\n{text}"),
                text.replace(
                    "Security guide",
                    "Security guide ❯ Yes, I trust this folder",
                )
                .replace("Learn more", "Learn more ❯ Yes, I trust this folder"),
            ] {
                assert_eq!(trust(&changed), Some(Trust::Other), "{changed}");
            }
        }
    }

    #[test]
    fn a_first_run_screen_is_known_by_its_text_and_one_that_was_answered_does_not_hide_the_next() {
        assert_eq!(
            screen("Choose the text style that looks best").first_run(&[]),
            Some(0)
        );
        assert_eq!(screen("Security notes:").first_run(&[]), Some(1));
        assert_eq!(screen("Anything else").first_run(&[]), None);
        let both = screen("Choose the text style\nSecurity notes");
        assert_eq!(both.first_run(&[]), Some(0));
        assert_eq!(both.first_run(&[0]), Some(1));
        assert_eq!(both.first_run(&[0, 1]), None);
        assert_eq!(screen("Choose the text style").first_run(&[0]), None);
    }

    #[test]
    fn the_tail_is_the_last_twenty_lines_that_show_something() {
        let text: String = (1..=30).map(|n| format!("l{n}\n\n \x1b[0m\n")).collect();
        let (tail, cut) = screen(&text).tail();
        assert!(cut);
        assert_eq!(tail.len(), 20);
        assert!(tail[0].is("l11") && tail[19].is("l30"));
        let (tail, cut) = screen("a\n\nb\n").tail();
        assert!(!cut && tail.len() == 2);
    }
}
