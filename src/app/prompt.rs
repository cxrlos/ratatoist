//! The one prompt for a one-line input that writes a task's content, due
//! date or deadline, or adds a reminder. The quick-add line and the search
//! and palette queries are overlays of their own; comments and descriptions
//! are written in `$EDITOR` (`compose.rs`).

use std::borrow::Cow;

use super::{Modal, State, TextField};

/// What a prompt writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptField {
    Content,
    /// A due string Todoist parses, as `tomorrow` or `every fri`.
    DueDate,
    /// A deadline, read here as a day: see [`super::deadline`].
    Deadline,
    /// A new reminder, read here: see [`super::reminders`].
    Reminder,
    /// A filter query, run by Todoist as a task list; it writes to no task.
    FilterQuery,
}

impl PromptField {
    /// The words before the task's content in the title, as `Due date of`.
    pub fn title(self) -> &'static str {
        match self {
            PromptField::Content => "Content of",
            PromptField::DueDate => "Due date of",
            PromptField::Deadline => "Deadline of",
            PromptField::Reminder => "Reminder on",
            PromptField::FilterQuery => "Filter query",
        }
    }

    /// The muted line under the input saying what it takes.
    pub fn hint(self) -> &'static str {
        match self {
            PromptField::Content => "The task's title, Markdown kept as typed",
            PromptField::DueDate => "today, tomorrow, fri, Dec 3, every week or no date",
            PromptField::Deadline => "2026-12-24, fri, +3d, +2w or clear",
            PromptField::Reminder => "30m, 1h or 0 before due, or fri 9:00",
            PromptField::FilterQuery => "today | overdue, @phone & p1, #Home",
        }
    }

    /// What the empty input line says, muted.
    pub fn placeholder(self) -> &'static str {
        match self {
            PromptField::Content => "type the content",
            PromptField::DueDate | PromptField::Deadline => "type a date",
            PromptField::Reminder => "type when",
            PromptField::FilterQuery => "type a query",
        }
    }

    /// The word after the accept key, as `Enter set`.
    pub fn verb(self) -> &'static str {
        match self {
            PromptField::Reminder => "add",
            PromptField::FilterQuery => "run",
            PromptField::Content | PromptField::DueDate | PromptField::Deadline => "set",
        }
    }

    /// Why `text` (already trimmed) cannot be sent, if it cannot.
    pub fn refusal(self, text: &str) -> Option<&'static str> {
        if !text.is_empty() {
            return None;
        }
        match self {
            PromptField::Content => Some("A task needs content"),
            PromptField::DueDate => Some("Type a date, or no date to clear it"),
            PromptField::Reminder => Some("Type when, as 30m or fri 9:00"),
            PromptField::FilterQuery => Some("Type a filter query"),
            PromptField::Deadline => None,
        }
    }
}

/// An open prompt: what it writes, the task it writes to (taken when it
/// opened, so a sync that reorders the list does not move it), that task's
/// content for the title, and why the last Enter was refused. The typed
/// text is [`State::input`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub field: PromptField,
    pub task_id: String,
    pub subject: String,
    pub error: Option<Cow<'static, str>>,
}

/// Opens the prompt that writes `field` of the focused task. Content starts
/// with its current text and the cursor at the end; a due date, a deadline
/// and a reminder start empty. Returns whether a task was focused.
pub fn open_prompt(state: &mut State, field: PromptField) -> bool {
    match state.selected_task() {
        Some(task) => open_prompt_on(state, field, &task.id.clone()),
        None => false,
    }
}

/// Opens the prompt that writes `field` of the task `task_id`, as
/// [`open_prompt`] does for the focused one; whether that task is there.
pub(crate) fn open_prompt_on(state: &mut State, field: PromptField, task_id: &str) -> bool {
    let Some(task) = state.store.tasks.by_id(task_id) else {
        return false;
    };
    let text = match field {
        PromptField::Content => task.content.clone(),
        PromptField::DueDate
        | PromptField::Deadline
        | PromptField::Reminder
        | PromptField::FilterQuery => String::new(),
    };
    let prompt = Prompt {
        field,
        task_id: task.id.clone(),
        subject: task.content.clone(),
        error: None,
    };
    state.edit_task = Some(prompt.task_id.clone());
    state.input = TextField::new(text);
    state.modals.push(Modal::Prompt(prompt));
    true
}

/// Opens the prompt that writes `field` of every marked task, titled for
/// `subject` (as `3 tasks`), empty. It names no task, so the detail never
/// draws it in place and it shows no value in force.
pub(crate) fn open_prompt_on_many(state: &mut State, field: PromptField, subject: &str) -> bool {
    state.edit_task = None;
    state.input = TextField::default();
    state.modals.push(Modal::Prompt(Prompt {
        field,
        task_id: String::new(),
        subject: subject.to_owned(),
        error: None,
    }));
    true
}
