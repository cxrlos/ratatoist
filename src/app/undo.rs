//! The session's undo stack: each write Todoist accepted, with the
//! commands that reverse it.
//!
//! A write joins when it is sent, so the stack keeps the order the user
//! made them in, and becomes undoable when Todoist accepts it: the inverse
//! is built then, from the write's rollback snapshot as it stands after any
//! earlier write to the same task rolled back. A rolled-back write leaves
//! the stack. The stack lives for the session and a full re-sync clears it.

use serde_json::{Map, Value, json};

use super::move_task::open_family;
use super::sync::{OptimisticOp, new_uuid};
use super::{Effect, State};
use crate::todoist::model::{Due, Task};
use crate::todoist::sync::SyncCommand;

/// The writes of one flush, undone together by one flush.
#[derive(Debug, Clone, Default)]
pub(crate) struct UndoEntry {
    writes: Vec<UndoWrite>,
}

#[derive(Debug, Clone)]
struct UndoWrite {
    uuid: String,
    /// What the write did, as `complete "Buy oat milk"`.
    action: String,
    r#type: String,
    /// The fields an `item_update` set.
    fields: Vec<String>,
    /// The open subtasks at every depth of a task completed for good, in
    /// tree order: Todoist completes them with it, and `item_uncomplete`
    /// reopens only the task and its ancestors.
    subtasks: Vec<String>,
    /// The write's snapshot once Todoist accepted it; `None` while in
    /// flight.
    accepted: Option<OptimisticOp>,
}

impl UndoEntry {
    /// The entry for the undoable writes among `writes` (each command, its
    /// rollback snapshot and what it does), if any, as they are sent from
    /// `state`.
    pub(crate) fn of(
        state: &State,
        writes: &[(&SyncCommand, Option<&OptimisticOp>, &str)],
    ) -> Option<Self> {
        let writes: Vec<UndoWrite> = writes
            .iter()
            .filter(|(command, op, _)| undoable(command, *op))
            .map(|(command, op, action)| UndoWrite {
                uuid: command.uuid.clone(),
                action: (*action).to_owned(),
                r#type: command.r#type.clone(),
                fields: command
                    .args
                    .as_object()
                    .map(|args| args.keys().filter(|k| *k != "id").cloned().collect())
                    .unwrap_or_default(),
                subtasks: completed_with(state, command, *op),
                accepted: None,
            })
            .collect();
        (!writes.is_empty()).then_some(Self { writes })
    }

    fn settled(&self) -> bool {
        self.writes.iter().all(|write| write.accepted.is_some())
    }
}

/// The open subtasks Todoist completes along with `command`'s task: all
/// of them when it completes a task for good, none otherwise.
fn completed_with(state: &State, command: &SyncCommand, op: Option<&OptimisticOp>) -> Vec<String> {
    let Some(OptimisticOp::TaskUpdated { before, .. }) = op else {
        return Vec::new();
    };
    let completes = matches!(command.r#type.as_str(), "item_close" | "item_complete");
    if !completes || before.due.as_ref().is_some_and(|due| due.is_recurring) {
        return Vec::new();
    }
    let mut family = open_family(state, &before.id);
    family.remove(0);
    family
}

/// Whether `command` can be reversed: completing, reopening, editing or
/// moving a task, with the snapshot that says what it was before.
fn undoable(command: &SyncCommand, op: Option<&OptimisticOp>) -> bool {
    match (command.r#type.as_str(), op) {
        (
            "item_close" | "item_complete" | "item_reopen" | "item_uncomplete",
            Some(OptimisticOp::TaskUpdated { .. }),
        )
        | ("item_move", Some(OptimisticOp::TasksMoved { .. })) => true,
        ("item_update", Some(OptimisticOp::TaskUpdated { .. })) => command
            .args
            .as_object()
            .is_some_and(|args| args.keys().any(|key| RESTORED.contains(&key.as_str()))),
        _ => false,
    }
}

/// The `item_update` fields an undo restores.
const RESTORED: [&str; 7] = [
    "content",
    "description",
    "priority",
    "due",
    "due_string",
    "deadline",
    "labels",
];

impl State {
    /// The write with `uuid` was accepted with the snapshot `op`.
    pub(crate) fn undo_accepted(&mut self, uuid: &str, op: &OptimisticOp) {
        let write = self
            .undo_stack
            .iter_mut()
            .flat_map(|entry| entry.writes.iter_mut())
            .find(|write| write.uuid == uuid);
        if let Some(write) = write {
            write.accepted = Some(op.clone());
        }
    }

    /// The write with `uuid` rolled back, so it never joins the stack.
    pub(crate) fn undo_dropped(&mut self, uuid: &str) {
        for entry in &mut self.undo_stack {
            entry.writes.retain(|write| write.uuid != uuid);
        }
        self.undo_stack.retain(|entry| !entry.writes.is_empty());
    }
}

/// Whether `u` has a settled write to reverse.
pub fn can_undo(state: &State) -> bool {
    state.undo_stack.last().is_some_and(UndoEntry::settled)
}

/// Sends the inverse of the newest entry, in flushes of at most 100
/// commands; whether the screen changed.
pub(crate) fn undo(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    if !can_undo(state) {
        return false;
    }
    let Some(entry) = state.undo_stack.pop() else {
        return false;
    };
    let undone = match entry.writes.as_slice() {
        [write] => write.action.clone(),
        writes => format!("edit {} tasks", writes.len()),
    };
    let focused = state.selected_task().map(|task| task.id.clone());
    let mut writes: Vec<(SyncCommand, Option<OptimisticOp>)> = Vec::new();
    for write in entry.writes {
        let subtasks = write.subtasks.clone();
        let Some(reversed) = reverse(state, write) else {
            continue;
        };
        writes.push(reversed);
        writes.extend(subtasks.iter().filter_map(|id| reopen(state, id)));
    }
    state.notice = Some(if writes.is_empty() {
        "Nothing was undone".to_owned()
    } else {
        format!("Undid: {undone}")
    });
    state.send_in_flushes(writes, effects);
    state.keep_focus_on(focused, effects);
    true
}

/// Reopens the subtask `id` a completion took along, at once and with the
/// command that tells Todoist.
fn reopen(state: &mut State, id: &str) -> Option<(SyncCommand, Option<OptimisticOp>)> {
    let task = state.store.tasks.by_id_mut(id)?;
    let before = task.clone();
    task.checked = false;
    let command = SyncCommand {
        r#type: "item_uncomplete".to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args: json!({ "id": id }),
    };
    let op = OptimisticOp::TaskUpdated {
        task_id: id.to_owned(),
        before: Box::new(before),
    };
    Some((command, Some(op)))
}

/// Puts the tasks `write` changed back as its snapshot had them, with the
/// command that tells Todoist and the snapshot that rolls the undo back.
fn reverse(state: &mut State, write: UndoWrite) -> Option<(SyncCommand, Option<OptimisticOp>)> {
    let (args, r#type, op) = match write.accepted? {
        OptimisticOp::TaskUpdated { before, .. } => {
            let current = state.store.tasks.by_id(&before.id).cloned();
            let (r#type, args) = inverse(&write.r#type, &write.fields, &before)?;
            state.pending_due.remove(&before.id);
            if let Some(task) = state.store.tasks.by_id_mut(&before.id) {
                restore(task, &write.r#type, &write.fields, &before);
            }
            let op = current.map(|current| OptimisticOp::TaskUpdated {
                task_id: current.id.clone(),
                before: Box::new(current),
            });
            (args, r#type, op)
        }
        OptimisticOp::TasksMoved { task_id, before } => {
            let moved = before.first()?;
            let mut args = Map::new();
            args.insert("id".to_owned(), json!(moved.id));
            match (&moved.parent_id, &moved.section_id) {
                (Some(parent), _) => args.insert("parent_id".to_owned(), json!(parent)),
                (None, Some(section)) => args.insert("section_id".to_owned(), json!(section)),
                (None, None) => args.insert("project_id".to_owned(), json!(moved.project_id)),
            };
            let current: Vec<Task> = before
                .iter()
                .filter_map(|snapshot| state.store.tasks.by_id(&snapshot.id).cloned())
                .collect();
            for snapshot in &before {
                if let Some(task) = state.store.tasks.by_id_mut(&snapshot.id) {
                    task.project_id.clone_from(&snapshot.project_id);
                    task.section_id.clone_from(&snapshot.section_id);
                    task.parent_id.clone_from(&snapshot.parent_id);
                    task.child_order = snapshot.child_order;
                }
            }
            let op = (!current.is_empty()).then_some(OptimisticOp::TasksMoved {
                task_id,
                before: current,
            });
            (Value::Object(args), "item_move", op)
        }
        _ => return None,
    };
    let command = SyncCommand {
        r#type: r#type.to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args,
    };
    Some((command, op))
}

/// The command that reverses a write of `r#type` setting `fields` on the
/// task `before` was: its type and arguments.
fn inverse(r#type: &str, fields: &[String], before: &Task) -> Option<(&'static str, Value)> {
    let id = before.id.clone();
    match r#type {
        "item_close" | "item_complete" => match before.due.as_ref().filter(|d| d.is_recurring) {
            // Todoist moved the date on; `is_forward: false` moves it back
            // and takes the completion out of the history.
            Some(due) => {
                let mut due = due_arg(Some(due));
                if let Some(due) = due.as_object_mut() {
                    due.insert("is_recurring".to_owned(), json!(true));
                }
                Some((
                    "item_update_date_complete",
                    json!({ "id": id, "due": due, "is_forward": false }),
                ))
            }
            None => Some(("item_uncomplete", json!({ "id": id }))),
        },
        "item_reopen" | "item_uncomplete" => Some(("item_close", json!({ "id": id }))),
        "item_update" => {
            let mut args = Map::new();
            args.insert("id".to_owned(), json!(id));
            for field in fields {
                let value = match field.as_str() {
                    "content" => json!(before.content),
                    "description" => json!(before.description),
                    "priority" => json!(before.priority),
                    "labels" => json!(before.labels),
                    "deadline" => before
                        .deadline
                        .as_ref()
                        .map_or(Value::Null, |deadline| json!({ "date": deadline.date })),
                    "due" | "due_string" => due_arg(before.due.as_ref()),
                    _ => continue,
                };
                let key = if field == "due_string" { "due" } else { field };
                args.insert(key.to_owned(), value);
            }
            Some(("item_update", Value::Object(args)))
        }
        _ => None,
    }
}

/// Shows on `task` what the inverse of a write of `r#type` setting
/// `fields` brings back from `before`.
fn restore(task: &mut Task, r#type: &str, fields: &[String], before: &Task) {
    match r#type {
        "item_close" | "item_complete" => {
            task.checked = false;
            task.due.clone_from(&before.due);
        }
        "item_reopen" | "item_uncomplete" => task.checked = true,
        _ => {
            for field in fields {
                match field.as_str() {
                    "content" => task.content.clone_from(&before.content),
                    "description" => task.description.clone_from(&before.description),
                    "priority" => task.priority = before.priority,
                    "labels" => task.labels.clone_from(&before.labels),
                    "deadline" => task.deadline.clone_from(&before.deadline),
                    "due" | "due_string" => task.due.clone_from(&before.due),
                    _ => {}
                }
            }
        }
    }
}

/// `due` as an `item_update` sets it, `null` for none: its date with any
/// time and zone, and for a recurring one the rule, so the series stays.
fn due_arg(due: Option<&Due>) -> Value {
    let Some(due) = due else {
        return Value::Null;
    };
    let mut arg = Map::new();
    let date = due.datetime.as_deref().unwrap_or(&due.date);
    arg.insert("date".to_owned(), json!(date));
    if let Some(zone) = &due.timezone {
        arg.insert("timezone".to_owned(), json!(zone));
    }
    if due.is_recurring {
        if let Some(string) = &due.string {
            arg.insert("string".to_owned(), json!(string));
        }
        if let Some(lang) = &due.lang {
            arg.insert("lang".to_owned(), json!(lang));
        }
    }
    Value::Object(arg)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    use super::*;

    #[test]
    fn an_entry_with_no_inverse_says_nothing_was_undone_and_leaves_the_stack() {
        let now = date(2026, 11, 23)
            .at(9, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .unwrap();
        let mut state = State::new(now);
        state.undo_stack.push(UndoEntry {
            writes: vec![UndoWrite {
                uuid: "u1".to_owned(),
                action: "complete \"Buy oat milk\"".to_owned(),
                r#type: "item_close".to_owned(),
                fields: Vec::new(),
                subtasks: Vec::new(),
                accepted: Some(OptimisticOp::ReminderAdded {
                    temp_id: "r1".to_owned(),
                }),
            }],
        });
        let mut effects = Vec::new();

        undo(&mut state, &mut effects);

        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(state.notice.as_deref(), Some("Nothing was undone"));
        assert!(state.undo_stack.is_empty());
    }
}
