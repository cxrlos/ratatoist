//! Long text written in the user's `$EDITOR`: a new comment on the focused
//! task, or its description. The runtime hands the terminal to the editor
//! and sends back what was saved; a comment with text goes to Todoist as
//! one `note_add`, a changed description as one `item_update`, and anything
//! else sends nothing and says why.

use super::failure::{ErrorKind, Failure};
use super::sync::{OptimisticOp, new_uuid};
use super::{Effect, State};
use crate::todoist::sync::SyncCommand;

/// What the editor is writing, for the task it opened on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Writing {
    /// A new comment on the task with this id, whose content is `subject`.
    Comment { task_id: String, subject: String },
    /// The description of the task with this id, as it was when the editor
    /// opened.
    Description {
        task_id: String,
        subject: String,
        before: String,
    },
}

/// Opens the editor, empty, for a new comment on the focused task. Never
/// asks for a redraw: the editor hands the screen back whole.
pub(super) fn comment(state: &State, effects: &mut Vec<Effect>) -> bool {
    let Some(task) = state.selected_task() else {
        return false;
    };
    effects.push(Effect::OpenEditor {
        writing: Writing::Comment {
            task_id: task.id.clone(),
            subject: task.content.clone(),
        },
        text: String::new(),
    });
    false
}

/// Opens the editor on the focused task's description. Never asks for a
/// redraw: the editor hands the screen back whole.
pub(super) fn describe(state: &State, effects: &mut Vec<Effect>) -> bool {
    let Some(task) = state.selected_task() else {
        return false;
    };
    effects.push(Effect::OpenEditor {
        writing: Writing::Description {
            task_id: task.id.clone(),
            subject: task.content.clone(),
            before: task.description.clone(),
        },
        text: task.description.clone(),
    });
    false
}

/// A description as ratatoist compares it: without the whitespace an
/// editor leaves at its end.
fn tidy(description: &str) -> &str {
    description.trim_end()
}

/// Takes in what the editor saved for `writing`, or why it failed. Whether
/// the screen changed.
pub(super) fn closed(
    state: &mut State,
    writing: Writing,
    result: Result<String, String>,
    effects: &mut Vec<Effect>,
) -> bool {
    let saved = match result {
        Ok(saved) => saved,
        Err(error) => {
            let failure = Failure::new(ErrorKind::Other, "run the editor", error, &state.now);
            state.report(failure);
            return true;
        }
    };
    match writing {
        Writing::Comment { task_id, subject } => {
            let text = saved.trim();
            if text.is_empty() {
                state.notice = Some(format!("No comment on \"{subject}\": the file was empty"));
                return true;
            }
            state.submit_comment(task_id, text.to_owned(), effects);
        }
        Writing::Description {
            task_id,
            subject,
            before,
        } => {
            let text = tidy(&saved);
            if text == tidy(&before) {
                state.notice = Some(format!("The description of \"{subject}\" did not change"));
                return true;
            }
            update_description(state, &task_id, text, effects);
        }
    }
    true
}

/// Shows `description` on the task at once and sends it as one
/// `item_update`, rolled back if Todoist rejects it.
fn update_description(
    state: &mut State,
    task_id: &str,
    description: &str,
    effects: &mut Vec<Effect>,
) {
    let Some(before) = state.store.tasks.by_id(task_id).cloned() else {
        state.notice = Some("The task is gone, so its description was not changed".to_owned());
        return;
    };
    if let Some(task) = state.store.tasks.by_id_mut(task_id) {
        task.description = description.to_owned();
    }
    let command = SyncCommand {
        r#type: "item_update".to_string(),
        temp_id: None,
        uuid: new_uuid(),
        args: serde_json::json!({ "id": task_id, "description": description }),
    };
    let op = OptimisticOp::TaskUpdated {
        task_id: task_id.to_owned(),
        before: Box::new(before),
    };
    state.send_command(command, Some(op), effects);
}
