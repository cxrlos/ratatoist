//! Todoist's web app: the page of the focused task or project, opened in
//! the browser or copied as a link, its text or a Markdown link.

use super::failure::{ErrorKind, Failure};
use super::{CopyFailure, CopyWhat, Effect, Pane, Screen, State, is_being_added};

/// The page of a task with this id in Todoist's web app.
pub fn task_url(id: &str) -> String {
    format!("https://app.todoist.com/app/task/{id}")
}

/// The page of a project with this id in Todoist's web app.
pub fn project_url(id: &str) -> String {
    format!("https://app.todoist.com/app/project/{id}")
}

/// `[text](url)`, with `\`, `[` and `]` escaped in the text and `(`, `)`
/// and spaces percent-encoded in the URL, so the link stays one link.
pub fn markdown_link(text: &str, url: &str) -> String {
    let mut label = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']') {
            label.push('\\');
        }
        label.push(c);
    }
    let url = url
        .replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29");
    format!("[{label}]({url})")
}

/// What the focus is on that has a page in the web app: its URL and its
/// text (a task's content, a project's name).
struct Target {
    url: String,
    text: String,
}

/// The focused task (a list row, the detail, triage's card) unless it is
/// still being added, or the focused project on the Projects screen; none
/// while tasks are marked.
fn target(state: &State) -> Option<Target> {
    if !state.selection.is_empty() {
        return None;
    }
    if state.active_pane == Pane::Browse {
        if state.screen != Screen::Projects {
            return None;
        }
        let project = state.tree_project()?;
        return Some(Target {
            url: project_url(&project.id),
            text: project.name.clone(),
        });
    }
    let task = state.selected_task()?;
    if is_being_added(state, &task.id) {
        return None;
    }
    Some(Target {
        url: task_url(&task.id),
        text: task.content.clone(),
    })
}

/// Whether the focus is on a task or project with a page in the web app,
/// so it can be opened or copied.
pub fn can_open_in_browser(state: &State) -> bool {
    target(state).is_some()
}

/// Opens the focused task or project in the browser.
pub(super) fn open(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let Some(target) = target(state) else {
        return false;
    };
    effects.push(Effect::OpenUrl(target.url));
    state.notice = Some(format!("Opened \"{}\" in the browser", target.text));
    true
}

/// Copies `what` of the focused task or project. The notice says it was
/// copied; the runtime answers with [`super::Event::CopyFailed`] when it
/// was not.
pub(super) fn copy(state: &mut State, what: CopyWhat, effects: &mut Vec<Effect>) -> bool {
    let Some(target) = target(state) else {
        return false;
    };
    let (text, notice) = match what {
        CopyWhat::Url => (
            target.url,
            format!("Copied the link to \"{}\"", target.text),
        ),
        CopyWhat::Content => (target.text.clone(), format!("Copied \"{}\"", target.text)),
        CopyWhat::MarkdownLink => (
            markdown_link(&target.text, &target.url),
            format!("Copied a Markdown link to \"{}\"", target.text),
        ),
    };
    effects.push(Effect::Copy(text));
    state.notice = Some(notice);
    true
}

/// Takes back the notice that claimed the copy and reports why it did not
/// reach the clipboard.
pub(super) fn copy_failed(state: &mut State, failure: CopyFailure) {
    let (kind, message) = match failure {
        CopyFailure::Tmux(message) => (ErrorKind::TmuxClipboard, message),
        CopyFailure::Write(message) => (ErrorKind::Other, message),
    };
    state.notice = None;
    let failure = Failure::new(kind, "copy to the clipboard", message, &state.now);
    state.report(failure);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_follow_the_web_app_s_paths() {
        assert_eq!(
            task_url("6X7rM8997g3RQmvh"),
            "https://app.todoist.com/app/task/6X7rM8997g3RQmvh"
        );
        assert_eq!(
            project_url("6Jf8VQXxpwv56VQ7"),
            "https://app.todoist.com/app/project/6Jf8VQXxpwv56VQ7"
        );
    }

    #[test]
    fn a_markdown_link_wraps_the_text_and_the_url() {
        assert_eq!(
            markdown_link("Buy oat milk", "https://app.todoist.com/app/task/1"),
            "[Buy oat milk](https://app.todoist.com/app/task/1)"
        );
    }

    #[test]
    fn a_markdown_link_escapes_brackets_and_backslashes_in_the_text() {
        assert_eq!(
            markdown_link(r"Read [RFC] a\b", "https://x/1"),
            r"[Read \[RFC\] a\\b](https://x/1)"
        );
    }

    #[test]
    fn a_markdown_link_encodes_parentheses_and_spaces_in_the_url() {
        assert_eq!(
            markdown_link("a", "https://x/(1) 2"),
            "[a](https://x/%281%29%202)"
        );
    }
}
