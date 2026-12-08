//! Setting a task's labels, or the marked tasks' labels, from the
//! multi-select picker.

use std::collections::HashSet;

use super::picker::{Choice, Entry, PickerKind, entry, open_picker};
use super::sync::{OptimisticOp, new_uuid};
use super::{Effect, State, selection};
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

/// The label picker's title, entries, the entries to mark and the entries
/// on only some of the tasks: every label the Filters & labels screen lists (the
/// user's own, favourites first, then shared ones), then any other label on
/// the tasks, so none is dropped unseen. For the task [`State::edit_task`]
/// names its labels are marked; for the marked tasks, a label on all of
/// them is marked and one on some is partly marked.
pub(crate) fn entries(state: &State) -> (String, Vec<Entry>, Vec<usize>, Vec<usize>) {
    let (subject, tasks) = if selection::edits_marked(state) {
        (selection::subject(state), selection::marked_tasks(state))
    } else {
        let task = state
            .edit_task
            .as_deref()
            .and_then(|id| state.store.tasks.by_id(id));
        let subject = task.map_or_else(String::new, |task| task.content.clone());
        (subject, task.cloned().into_iter().collect())
    };
    let mut names: Vec<String> = state.label_rows().into_iter().map(|row| row.name).collect();
    for name in tasks.iter().flat_map(|task| &task.labels) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let (mut marked, mut partial) = (Vec::new(), Vec::new());
    for (index, name) in names.iter().enumerate() {
        match tasks
            .iter()
            .filter(|task| task.labels.contains(name))
            .count()
        {
            0 => {}
            n if n == tasks.len() => marked.push(index),
            _ => partial.push(index),
        }
    }
    let entries = names
        .iter()
        .map(|name| entry(name, Choice::Label(name.clone())))
        .collect();
    (format!("Labels of {subject}"), entries, marked, partial)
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

/// Gives every marked task the labels `marked` and keeps each of the labels
/// `partial` on the tasks that have it, as one `item_update` of the full
/// list per task whose set changes, all in one batch. Each task keeps its
/// labels' order, the new ones after them.
pub(crate) fn apply_to_marked(
    state: &mut State,
    marked: &[String],
    partial: &[String],
    effects: &mut Vec<Effect>,
) {
    let mut writes = Vec::new();
    for before in selection::marked_tasks(state) {
        let mut labels: Vec<String> = before
            .labels
            .iter()
            .filter(|name| marked.contains(name) || partial.contains(name))
            .cloned()
            .collect();
        labels.extend(
            marked
                .iter()
                .filter(|name| !before.labels.contains(name))
                .cloned(),
        );
        let had: HashSet<&String> = before.labels.iter().collect();
        if labels.iter().collect::<HashSet<_>>() == had {
            continue;
        }
        let task_id = before.id.clone();
        if let Some(task) = state.store.tasks.by_id_mut(&task_id) {
            task.labels.clone_from(&labels);
        }
        let args = serde_json::json!({ "id": task_id, "labels": labels });
        writes.push(selection::task_write("item_update", args, before));
    }
    let notice = format!("Changed the labels of {}", selection::tasks(writes.len()));
    selection::send(state, writes, notice, effects);
}
