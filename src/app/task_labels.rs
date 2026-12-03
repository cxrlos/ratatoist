//! Setting a task's labels from the multi-select picker.

use std::collections::HashSet;

use super::picker::{Choice, Entry, PickerKind, entry, open_picker};
use super::sync::{OptimisticOp, new_uuid};
use super::{Effect, State};
use crate::todoist::sync::SyncCommand;

/// Opens the label picker of the focused task; whether it opened.
pub(crate) fn open(state: &mut State) -> bool {
    let Some(task) = state.selected_task() else {
        return false;
    };
    state.edit_task = Some(task.id.clone());
    open_picker(state, PickerKind::Labels);
    true
}

/// The label picker's title, entries and the entries to mark: every label
/// the Labels screen lists (the user's own, favourites first, then shared
/// ones), then any other label on the task, so none is dropped unseen. The
/// task's labels are marked.
pub(crate) fn entries(state: &State) -> (String, Vec<Entry>, Vec<usize>) {
    let task = state
        .edit_task
        .as_deref()
        .and_then(|id| state.store.tasks.by_id(id));
    let on_task: &[String] = task.map_or(&[], |task| &task.labels);
    let mut names: Vec<String> = state.label_rows().into_iter().map(|row| row.name).collect();
    for name in on_task {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let marked = names
        .iter()
        .enumerate()
        .filter(|(_, name)| on_task.contains(name))
        .map(|(index, _)| index)
        .collect();
    let entries = names
        .iter()
        .map(|name| entry(name, Choice::Label(name.clone())))
        .collect();
    let subject = task.map_or_else(String::new, |task| task.content.clone());
    (format!("Labels of {subject}"), entries, marked)
}

/// Gives the task [`State::edit_task`] names exactly the labels `marked`,
/// as one optimistic `item_update` with the full list. The labels it keeps
/// stay in their order and the new ones follow; the same set sends nothing.
pub(crate) fn apply(state: &mut State, marked: Vec<String>, effects: &mut Vec<Effect>) {
    let Some(before) = state.edit_target() else {
        return;
    };
    let wanted: HashSet<&String> = marked.iter().collect();
    let had: HashSet<&String> = before.labels.iter().collect();
    if wanted == had {
        return;
    }
    let mut labels: Vec<String> = before
        .labels
        .iter()
        .filter(|name| wanted.contains(name))
        .cloned()
        .collect();
    labels.extend(marked.into_iter().filter(|name| !had.contains(name)));
    let task_id = before.id.clone();
    if let Some(task) = state.store.tasks.by_id_mut(&task_id) {
        task.labels.clone_from(&labels);
    }
    let command = SyncCommand {
        r#type: "item_update".to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args: serde_json::json!({ "id": task_id, "labels": labels }),
    };
    let op = OptimisticOp::TaskUpdated {
        task_id,
        before: Box::new(before),
    };
    state.send_command(command, Some(op), effects);
}
