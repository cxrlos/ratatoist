//! Quick add: one line in Todoist's own syntax, previewed locally and
//! parsed by Todoist.
//!
//! The preview reads only the tokens the syntax names (`#project`,
//! `/section`, `@label`, `p1`, `{deadline}`, `!reminder`, `// description`)
//! and resolves them against the store; dates stay in the content for
//! Todoist to read. The line goes to `POST /tasks/quick` as its own request,
//! not through the sync lane, so no temp id mapping comes back: the task
//! shows at once under a temp id, and writes to it wait for the answer.

use std::ops::Range;

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use super::failure::Failure;
use super::modal::Modal;
use super::sync::{OptimisticOp, new_uuid};
use super::text_field::TextField;
use super::{Action, Effect, State};
use crate::todoist::ClientError;
use crate::todoist::model::{Priority, Project, Task};

/// The most completions the list shows.
pub const MAX_COMPLETIONS: usize = 8;

/// Why Enter keeps a line with nothing but tokens open.
const NO_CONTENT: &str = "A task needs content";

/// Why Enter keeps the line open while Todoist cannot be reached: quick add
/// has no uuid to make sending it again safe, so it is never queued.
const OFFLINE: &str = "Quick add needs Todoist to read the line; try again when online";

/// The open quick-add line. Its text is [`State::input`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickAdd {
    /// Why the last Enter did not add the task.
    pub error: Option<&'static str>,
    /// The highlighted completion, counted from the best one.
    pub highlight: usize,
    /// Esc closed the completion list; the next edit opens it again.
    pub list_closed: bool,
}

/// The tokens of a quick-add line, as typed, names unescaped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    /// What is left once the tokens are taken out, dates included.
    pub content: String,
    pub project: Option<String>,
    pub section: Option<String>,
    pub labels: Vec<String>,
    pub priority: Option<Priority>,
    /// Inside the braces, as typed.
    pub deadline: Option<String>,
    /// Each with its `!`, as typed.
    pub reminders: Vec<String>,
    pub description: Option<String>,
}

/// Reads the tokens of `text`. The last project, section and priority
/// typed win, as each names one value.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let spans = words(text);
    let line_end = description_start(text, &spans);
    if line_end < text.len() {
        let description = text[line_end + 2..].trim();
        if !description.is_empty() {
            parsed.description = Some(description.to_owned());
        }
    }
    let line = &text[..line_end];
    let mut content = Vec::new();
    let mut skip_to = 0;
    for span in spans.into_iter().filter(|span| span.end <= line_end) {
        if span.start < skip_to {
            continue;
        }
        let word = &line[span.clone()];
        if word.starts_with('{')
            && let Some(close) = line[span.start..].find('}')
        {
            let close = span.start + close;
            parsed.deadline = Some(line[span.start + 1..close].trim().to_owned());
            skip_to = close + 1;
            continue;
        }
        match token(word) {
            Some(Token::Project(name)) => parsed.project = Some(name),
            Some(Token::Section(name)) => parsed.section = Some(name),
            Some(Token::Label(name)) => parsed.labels.push(name),
            Some(Token::Priority(priority)) => parsed.priority = Some(priority),
            Some(Token::Reminder) => parsed.reminders.push(word.to_owned()),
            None => content.push(word),
        }
    }
    parsed.content = content.join(" ");
    parsed
}

/// Where the `// description` of `text` starts, else its end.
fn description_start(text: &str, spans: &[Range<usize>]) -> usize {
    spans
        .iter()
        .find(|span| text[(*span).clone()].starts_with("//"))
        .map_or(text.len(), |span| span.start)
}

/// One word the syntax reads.
enum Token {
    Project(String),
    Section(String),
    Label(String),
    Priority(Priority),
    Reminder,
}

fn token(word: &str) -> Option<Token> {
    let mut chars = word.chars();
    let first = chars.next()?;
    let rest = chars.as_str();
    let priority = |digit: &str| match digit {
        "1" => Some(Priority::P1),
        "2" => Some(Priority::P2),
        "3" => Some(Priority::P3),
        "4" => Some(Priority::P4),
        _ => None,
    };
    if rest.is_empty() {
        return None;
    }
    match first {
        '#' => Some(Token::Project(unescape(rest))),
        '/' => Some(Token::Section(unescape(rest))),
        '@' => Some(Token::Label(unescape(rest))),
        'p' => priority(rest).map(Token::Priority),
        '!' => match rest.strip_prefix('!') {
            Some(digit) => priority(digit).map(Token::Priority),
            None => Some(Token::Reminder),
        },
        _ => None,
    }
}

/// The byte spans of the words of `text`: runs without whitespace, where
/// a backslash keeps the space after it in the word.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        if c.is_whitespace() && !escaped {
            if let Some(start) = start.take() {
                spans.push(start..at);
            }
        } else if start.is_none() {
            start = Some(at);
        }
        escaped = c == '\\' && !escaped;
    }
    if let Some(start) = start {
        spans.push(start..text.len());
    }
    spans
}

/// `name` as Quick Add takes it in a token: a backslash before each space,
/// as `My\ Project`.
pub fn escape(name: &str) -> String {
    name.replace(' ', "\\ ")
}

fn unescape(name: &str) -> String {
    name.replace("\\ ", " ")
}

/// A token's name and what it is in the store; no id when the store has
/// nothing by that name, which Todoist may create or leave as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub id: Option<String>,
}

/// What the line adds, as far as the store can tell before Todoist reads
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub parsed: Parsed,
    /// The project the line names, else the one it adds to without one.
    pub project: Named,
    /// Whether the line names the project.
    pub project_typed: bool,
    pub section: Option<Named>,
    pub labels: Vec<Named>,
}

/// The tokens of `text` resolved against the store, names compared
/// ignoring case.
pub fn preview(state: &State, text: &str) -> Preview {
    let parsed = parse(text);
    let project = match &parsed.project {
        Some(name) => Named {
            name: name.clone(),
            id: find_project(state, name).map(|p| p.id.clone()),
        },
        None => default_project(state),
    };
    let section = parsed.section.as_ref().map(|name| Named {
        name: name.clone(),
        id: project
            .id
            .as_deref()
            .and_then(|pid| {
                open_sections(state, pid).find(|(_, section)| section.eq_ignore_ascii_case(name))
            })
            .map(|(id, _)| id.to_owned()),
    });
    let labels = parsed
        .labels
        .iter()
        .map(|name| Named {
            name: name.clone(),
            id: open_labels(state)
                .find(|(_, label)| label.eq_ignore_ascii_case(name))
                .map(|(id, _)| id.to_owned()),
        })
        .collect();
    Preview {
        project_typed: parsed.project.is_some(),
        project,
        section,
        labels,
        parsed,
    }
}

/// Where a line without a project adds the task: the project in view,
/// else the Inbox.
fn default_project(state: &State) -> Named {
    match state
        .list_project()
        .or_else(|| state.store.projects.iter().find(|p| p.is_inbox()))
    {
        Some(project) => Named {
            name: project.name.clone(),
            id: Some(project.id.clone()),
        },
        None => Named {
            name: "Inbox".to_owned(),
            id: None,
        },
    }
}

fn open_projects(state: &State) -> impl Iterator<Item = &Project> {
    state
        .store
        .projects
        .iter()
        .filter(|p| p.is_deleted != Some(true) && p.is_archived != Some(true))
}

fn find_project<'a>(state: &'a State, name: &str) -> Option<&'a Project> {
    open_projects(state).find(|p| p.name.eq_ignore_ascii_case(name))
}

/// The sections of project `project_id`, as (id, name).
fn open_sections<'a>(
    state: &'a State,
    project_id: &'a str,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    state
        .store
        .sections
        .iter()
        .filter(move |s| {
            s.project_id == project_id && s.is_deleted != Some(true) && s.is_archived != Some(true)
        })
        .map(|s| (s.id.as_str(), s.name.as_str()))
}

/// The user's labels, as (id, name).
fn open_labels(state: &State) -> impl Iterator<Item = (&str, &str)> {
    state
        .store
        .labels
        .iter()
        .filter(|l| l.is_deleted != Some(true))
        .map(|l| (l.id.as_str(), l.name.as_str()))
}

/// The `#`, `/` or `@` token the cursor is in or just after: its sigil,
/// what follows the sigil up to the cursor (unescaped), and the token's
/// byte span.
fn token_at(text: &str, cursor: usize) -> Option<(char, String, Range<usize>)> {
    let span = words(text)
        .into_iter()
        .find(|span| span.start < cursor && cursor <= span.end)?;
    let word = &text[span.clone()];
    let sigil = word
        .chars()
        .next()
        .filter(|c| matches!(c, '#' | '/' | '@'))?;
    if word.starts_with("//") {
        return None;
    }
    let typed = unescape(&text[span.start + 1..cursor]);
    Some((sigil, typed, span))
}

/// A name the completion list offers, with the sigil it goes after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub sigil: char,
    pub name: String,
}

impl Completion {
    /// As it goes into the line, as `#My\ Project`.
    pub fn token(&self) -> String {
        format!("{}{}", self.sigil, escape(&self.name))
    }
}

/// What the completion list offers now: the projects, labels or sections
/// matching the token at the cursor of the quick-add line on top, best
/// first, at most [`MAX_COMPLETIONS`]. Sections are the typed project's,
/// else the default project's. Empty when the list is closed.
pub fn completions(state: &State) -> Vec<Completion> {
    let Some(Modal::QuickAdd(quick_add)) = state.top_modal() else {
        return Vec::new();
    };
    if quick_add.list_closed {
        return Vec::new();
    }
    let text = state.input.text();
    let Some((sigil, typed, _)) = token_at(text, state.input.before_cursor().len()) else {
        return Vec::new();
    };
    let names: Vec<String> = match sigil {
        '#' => open_projects(state).map(|p| p.name.clone()).collect(),
        '@' => open_labels(state)
            .map(|(_, name)| name.to_owned())
            .collect(),
        _ => {
            let typed_project = preview(state, text).project.id;
            match typed_project.or_else(|| default_project(state).id) {
                Some(id) => open_sections(state, &id)
                    .map(|(_, name)| name.to_owned())
                    .collect(),
                None => Vec::new(),
            }
        }
    };
    let pattern = Pattern::new(
        &typed,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buffer = Vec::new();
    let mut found: Vec<(u32, String)> = names
        .into_iter()
        .filter_map(|name| {
            let score = pattern.score(Utf32Str::new(&name, &mut buffer), &mut matcher)?;
            Some((score, name))
        })
        .collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found
        .into_iter()
        .take(MAX_COMPLETIONS)
        .map(|(_, name)| Completion { sigil, name })
        .collect()
}

/// The highlighted completion's place in `count` completions.
pub fn highlight(quick_add: &QuickAdd, count: usize) -> usize {
    quick_add.highlight.min(count.saturating_sub(1))
}

/// Whether the quick-add line offers a completion to accept.
pub fn can_accept_completion(state: &State) -> bool {
    !completions(state).is_empty()
}

/// Puts the highlighted completion in place of the token at the cursor,
/// escaped, with a space after it.
pub(crate) fn accept_completion(state: &mut State) -> bool {
    let list = completions(state);
    let Some(Modal::QuickAdd(quick_add)) = state.top_modal() else {
        return false;
    };
    let Some(chosen) = list.get(highlight(quick_add, list.len())) else {
        return false;
    };
    let Some((_, _, span)) = token_at(state.input.text(), state.input.before_cursor().len()) else {
        return false;
    };
    state.input.replace(span, &chosen.token());
    if state.input.after_cursor().starts_with(' ') {
        state.input.right();
    } else {
        state.input.insert(' ');
    }
    edited(state);
    true
}

/// Opens an empty quick-add line.
pub(crate) fn open(state: &mut State) -> bool {
    state.modals.push(Modal::QuickAdd(QuickAdd::default()));
    state.input = TextField::default();
    true
}

/// After an edit or a cursor move: the refusal goes, and the completion
/// list opens again from its best match.
pub(crate) fn edited(state: &mut State) {
    if let Some(Modal::QuickAdd(quick_add)) = state.modals.last_mut() {
        *quick_add = QuickAdd::default();
    }
}

/// Moves the completion highlight by `step`, within the list.
pub(crate) fn step(state: &mut State, step: isize) -> bool {
    let count = completions(state).len();
    let Some(Modal::QuickAdd(quick_add)) = state.modals.last_mut() else {
        return false;
    };
    let before = highlight(quick_add, count);
    let after = before
        .saturating_add_signed(step)
        .min(count.saturating_sub(1));
    quick_add.highlight = after;
    after != before
}

/// Esc over the line: closes the completion list when it shows; whether
/// it did, so a second Esc closes the line.
pub(crate) fn close_list(state: &mut State) -> bool {
    if completions(state).is_empty() {
        return false;
    }
    if let Some(Modal::QuickAdd(quick_add)) = state.modals.last_mut() {
        quick_add.list_closed = true;
    }
    true
}

/// Enter: shows the task at once under a temp id and asks Todoist to add
/// it, or keeps the line open with the reason when it has no content or
/// Todoist cannot be reached.
pub(crate) fn submit(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let text = state.input.text().trim().to_owned();
    let preview = preview(state, &text);
    let refused = if preview.parsed.content.is_empty() {
        Some(NO_CONTENT)
    } else if state.sync_health == super::SyncHealth::Offline {
        Some(OFFLINE)
    } else {
        None
    };
    if let Some(reason) = refused {
        if let Some(Modal::QuickAdd(quick_add)) = state.modals.last_mut() {
            quick_add.error = Some(reason);
        }
        return true;
    }
    let inbox = state
        .store
        .projects
        .iter()
        .find(|p| p.is_inbox())
        .map(|p| p.id.clone());
    // Todoist adds a line without a project to the Inbox, so the project
    // in view goes into the line it reads, before any description.
    let sent = match (&preview.project.id, preview.project_typed) {
        (Some(id), false) if Some(id) != inbox.as_ref() => {
            let (line, description) = text.split_at(description_start(&text, &words(&text)));
            let project = format!("#{}", escape(&preview.project.name));
            if description.is_empty() {
                format!("{line} {project}")
            } else {
                format!("{line}{project} {description}")
            }
        }
        _ => text.clone(),
    };
    let project_id = preview.project.id.clone().or(inbox).unwrap_or_default();
    let child_order = state
        .store
        .tasks
        .iter()
        .filter(|t| t.project_id == project_id)
        .map(|t| t.child_order)
        .max()
        .map_or(0, |order| order + 1);
    let temp_id = new_uuid();
    state.store.tasks.upsert(Task {
        id: temp_id.clone(),
        content: preview.parsed.content.clone(),
        description: preview.parsed.description.clone().unwrap_or_default(),
        project_id,
        section_id: preview.section.and_then(|s| s.id),
        labels: preview.labels.into_iter().map(|l| l.name).collect(),
        priority: preview.parsed.priority.map_or(1, Priority::api),
        child_order,
        ..Task::default()
    });

    let request = new_uuid();
    state
        .temp_id_pending
        .insert(request.clone(), OptimisticOp::TaskAdded { temp_id });
    state.pending_order.push(request.clone());
    state
        .pending_actions
        .insert(request.clone(), format!("add \"{text}\""));
    effects.push(Effect::QuickAdd {
        request,
        text: sent,
    });
    state
        .modals
        .retain(|modal| !matches!(modal, Modal::QuickAdd(_)));
    state.input = TextField::default();
    true
}

/// The answer to the quick add `request`: the temp row gives way to
/// Todoist's task, unless a sync brought that task first, and the notice
/// says how Todoist read the line. A failure removes the row and reports
/// the line typed.
pub(crate) fn answered(
    state: &mut State,
    request: &str,
    result: Result<Box<Task>, ClientError>,
    effects: &mut Vec<Effect>,
) {
    let temp_id = match state.take_pending(request) {
        Some((_, OptimisticOp::TaskAdded { temp_id })) => Some(temp_id),
        _ => None,
    };
    let action = state
        .pending_actions
        .remove(request)
        .unwrap_or_else(|| "add a task".to_owned());
    let focused = state.selected_task().map(|task| task.id.clone());
    if let Some(temp_id) = &temp_id {
        state.store.tasks.retain(|task| task.id != *temp_id);
    }
    let focus = match result {
        Ok(task) => {
            state.notice = Some(added(state, &task));
            let id = task.id.clone();
            if state.store.tasks.by_id(&id).is_none() {
                state.store.apply_task(*task);
            }
            state.mark_cache_dirty();
            if focused.is_some() && focused == temp_id {
                Some(id)
            } else {
                focused
            }
        }
        Err(error) => {
            state.report(Failure::from_client(action, &error, &state.now));
            focused
        }
    };
    state.keep_focus_on(focus, effects);
}

/// How Todoist read the line, from its answer, as `Added "Buy milk" to
/// Home, due tomorrow, p2, @errands`.
fn added(state: &State, task: &Task) -> String {
    let mut parts = Vec::new();
    let project = state.store.projects.by_id(&task.project_id);
    let section = task
        .section_id
        .as_deref()
        .and_then(|id| state.store.sections.by_id(id));
    let mut head = format!("Added \"{}\"", task.content);
    if let Some(project) = project {
        head.push_str(" to ");
        head.push_str(&project.name);
        if let Some(section) = section {
            head.push_str(" / ");
            head.push_str(&section.name);
        }
    }
    parts.push(head);
    if let Some(due) = &task.due {
        let when = due.string.as_deref().filter(|s| !s.is_empty());
        parts.push(format!("due {}", when.unwrap_or(&due.date)));
    }
    if let Some(deadline) = &task.deadline {
        parts.push(format!("deadline {}", deadline.date));
    }
    let priority = Priority::from_api(task.priority);
    if priority != Priority::P4 {
        parts.push(priority.label().to_lowercase());
    }
    parts.extend(task.labels.iter().map(|label| format!("@{label}")));
    parts.join(", ")
}

/// Whether the task `task_id` is still under its temp id, waiting for
/// Todoist to answer with the real one.
pub fn is_being_added(state: &State, task_id: &str) -> bool {
    state
        .temp_id_pending
        .values()
        .any(|op| matches!(op, OptimisticOp::TaskAdded { temp_id } if temp_id == task_id))
}

/// Whether `action` writes to the focused task while that task is still
/// under its temp id: no id Todoist knows can name it until the answer.
pub(crate) fn waits_for_id(state: &State, action: Action) -> bool {
    matches!(
        action,
        Action::Open
            | Action::ToggleComplete
            | Action::Edit(_)
            | Action::Comment
            | Action::MoveTask
            | Action::EditReminders
            | Action::Reschedule(_)
    ) && state
        .selected_task()
        .is_some_and(|task| is_being_added(state, &task.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_come_out_of_the_content() {
        let parsed = parse("Buy milk tomorrow p2 @errands #Home");
        assert_eq!(parsed.content, "Buy milk tomorrow");
        assert_eq!(parsed.project.as_deref(), Some("Home"));
        assert_eq!(parsed.labels, ["errands"]);
        assert_eq!(parsed.priority, Some(Priority::P2));
    }

    #[test]
    fn an_escaped_space_stays_in_the_name() {
        let parsed = parse(r"Tile quote #Kitchen\ renovation /Long\ wall @deep\ work");
        assert_eq!(parsed.content, "Tile quote");
        assert_eq!(parsed.project.as_deref(), Some("Kitchen renovation"));
        assert_eq!(parsed.section.as_deref(), Some("Long wall"));
        assert_eq!(parsed.labels, ["deep work"]);
    }

    #[test]
    fn several_labels_and_both_priority_forms() {
        let parsed = parse("Call @phone @quick !!1");
        assert_eq!(parsed.labels, ["phone", "quick"]);
        assert_eq!(parsed.priority, Some(Priority::P1));
        assert_eq!(parse("x p4").priority, Some(Priority::P4));
        assert_eq!(parse("x p5").content, "x p5");
        assert_eq!(parse("x P2").content, "x P2");
    }

    #[test]
    fn deadline_and_reminders_show_as_typed() {
        let parsed = parse("File taxes {march 30} !30m !tomorrow");
        assert_eq!(parsed.content, "File taxes");
        assert_eq!(parsed.deadline.as_deref(), Some("march 30"));
        assert_eq!(parsed.reminders, ["!30m", "!tomorrow"]);
    }

    #[test]
    fn an_unclosed_brace_is_content() {
        assert_eq!(parse("a {b c").content, "a {b c");
    }

    #[test]
    fn the_description_is_everything_after_slashes() {
        let parsed = parse("Pack bag #Home // passport, #charger and p1");
        assert_eq!(parsed.content, "Pack bag");
        assert_eq!(parsed.project.as_deref(), Some("Home"));
        assert_eq!(
            parsed.description.as_deref(),
            Some("passport, #charger and p1")
        );
        assert_eq!(parsed.priority, None);
    }

    #[test]
    fn a_bare_sigil_and_words_with_one_inside_are_content() {
        let parsed = parse("# mail a@b.c 5/6 !");
        assert_eq!(parsed.content, "# mail a@b.c 5/6 !");
        assert_eq!(
            parsed,
            Parsed {
                content: parsed.content.clone(),
                ..Parsed::default()
            }
        );
    }

    #[test]
    fn escaping_puts_a_backslash_before_each_space() {
        assert_eq!(escape("My Project x"), r"My\ Project\ x");
        assert_eq!(unescape(r"My\ Project"), "My Project");
    }

    #[test]
    fn the_token_at_the_cursor_is_found_through_escapes() {
        let text = r"Buy #Kitchen\ re milk";
        let cursor = r"Buy #Kitchen\ re".len();
        let (sigil, typed, span) = token_at(text, cursor).unwrap();
        assert_eq!(sigil, '#');
        assert_eq!(typed, "Kitchen re");
        assert_eq!(&text[span], r"#Kitchen\ re");
    }

    #[test]
    fn no_token_after_a_space_or_in_a_plain_word() {
        assert_eq!(token_at("Buy #Home ", 10), None);
        assert_eq!(token_at("Buy milk", 3), None);
        assert_eq!(token_at("x //note", 8), None);
        let (sigil, typed, _) = token_at("a @", 3).unwrap();
        assert_eq!((sigil, typed.as_str()), ('@', ""));
    }
}
