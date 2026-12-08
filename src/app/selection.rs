//! Marked tasks: several tasks of a list chosen with `V`, which the task
//! edits then change together.
//!
//! Marks are kept by task id for the list they were made on: showing
//! another list, a full sync and a task leaving the store drop them. While
//! any task is marked, completing, the priority, the labels, the due date
//! and moving apply to every marked task, in list order, as one batch that
//! one `u` undoes; the edits that cannot apply to many are muted.

use std::collections::HashSet;

use super::prompt::{PromptField, open_prompt_on_many};
use super::state::{Pane, Screen};
use super::sync::{OptimisticOp, new_uuid};
use super::view::is_open;
use super::{Action, Editable, Effect, RescheduleTo, State, is_being_added};
use super::{PickerKind, open_picker, reschedule};
use crate::todoist::model::{Priority, Task};
use crate::todoist::sync::SyncCommand;

/// The tasks marked on the list on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    marked: HashSet<String>,
    /// The list the marks were made on.
    list: Option<ListId>,
}

/// What names the list on screen, so marks go when another one shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ListId {
    screen: Screen,
    browsing: bool,
    project: Option<String>,
    label: Option<String>,
    /// The filter list's saved filter and title, never its results, so a
    /// query running again keeps the marks.
    filter: Option<(Option<String>, String)>,
    /// Upcoming's week, so `]` and `[` show another list.
    week: u16,
}

impl ListId {
    fn of(state: &State) -> Self {
        Self {
            screen: state.screen,
            week: state.upcoming_week,
            browsing: state.active_pane == Pane::Browse,
            project: state.list_project().map(|project| project.id.clone()),
            label: state.opened_label.clone(),
            filter: state
                .filter_list
                .as_ref()
                .map(|list| (list.filter_id.clone(), list.title.clone())),
        }
    }
}

impl Selection {
    /// Whether no task is marked.
    pub fn is_empty(&self) -> bool {
        self.marked.is_empty()
    }

    /// How many tasks are marked.
    pub fn len(&self) -> usize {
        self.marked.len()
    }

    /// Whether task `id` is marked.
    pub fn contains(&self, id: &str) -> bool {
        self.marked.contains(id)
    }

    fn clear(&mut self) {
        self.marked.clear();
        self.list = None;
    }
}

/// The focused task, when it can be marked: on a task list, one the store
/// holds and Todoist knows.
fn markable(state: &State) -> Option<String> {
    if state.active_pane != Pane::Tasks || state.triage.is_some() {
        return None;
    }
    let task = state.selected_task()?;
    (state.store.tasks.by_id(&task.id).is_some() && !is_being_added(state, &task.id))
        .then(|| task.id.clone())
}

/// Whether `V` can mark the focused task and start selecting.
pub fn can_start_selection(state: &State) -> bool {
    markable(state).is_some()
}

/// Whether the focused task can be marked or unmarked.
pub fn can_toggle_mark(state: &State) -> bool {
    markable(state).is_some()
}

/// Whether any mark can be cleared.
pub fn can_clear_selection(state: &State) -> bool {
    !state.selection.is_empty()
}

/// Marks the focused task and starts selecting; whether anything changed.
pub(crate) fn start(state: &mut State) -> bool {
    toggle_mark(state)
}

/// Marks or unmarks the focused task; whether anything changed.
pub(crate) fn toggle_mark(state: &mut State) -> bool {
    let Some(id) = markable(state) else {
        return false;
    };
    if state.selection.is_empty() {
        state.selection.list = Some(ListId::of(state));
    }
    if !state.selection.marked.remove(&id) {
        state.selection.marked.insert(id);
    }
    if state.selection.is_empty() {
        state.selection.list = None;
    }
    true
}

/// Unmarks every task; whether anything changed.
pub(crate) fn clear(state: &mut State) -> bool {
    if state.selection.is_empty() {
        return false;
    }
    state.selection.clear();
    true
}

/// Drops the marks when the list they were made on no longer shows.
pub(crate) fn follow_list(state: &mut State) {
    if !state.selection.is_empty() && state.selection.list != Some(ListId::of(state)) {
        state.selection.clear();
    }
}

/// After a merge: a full sync drops every mark, and a task gone from the
/// store drops its own.
pub(crate) fn merged(state: &mut State, full: bool) {
    if full {
        state.selection.clear();
        return;
    }
    let store = &state.store;
    state
        .selection
        .marked
        .retain(|id| store.tasks.by_id(id).is_some());
    if state.selection.is_empty() {
        state.selection.list = None;
    }
}

/// Whether the picker or prompt open now edits the marked tasks rather than
/// one task.
pub(crate) fn edits_marked(state: &State) -> bool {
    state.edit_task.is_none() && !state.selection.is_empty()
}

/// The marked tasks as the store holds them, in list order, any no longer
/// listed after them in the store's order.
pub(crate) fn marked_tasks(state: &State) -> Vec<Task> {
    let mut seen = HashSet::new();
    let mut tasks = Vec::new();
    let listed = state
        .visible_tasks()
        .into_iter()
        .map(|task| task.id.clone());
    let rest = state.store.tasks.iter().map(|task| task.id.clone());
    for id in listed.chain(rest.collect::<Vec<_>>()) {
        if state.selection.contains(&id)
            && seen.insert(id.clone())
            && let Some(task) = state.store.tasks.by_id(&id)
        {
            tasks.push(task.clone());
        }
    }
    tasks
}

/// Whether any marked task is open.
pub(crate) fn any_open(state: &State) -> bool {
    state
        .selection
        .marked
        .iter()
        .filter_map(|id| state.store.tasks.by_id(id))
        .any(is_open)
}

/// The value every marked task shares, if they all share one.
pub(crate) fn common<T: PartialEq>(state: &State, value: impl Fn(&Task) -> T) -> Option<T> {
    let mut values = marked_tasks(state).into_iter().map(|task| value(&task));
    let first = values.next()?;
    values.all(|other| other == first).then_some(first)
}

/// `n tasks`, or `1 task`.
pub(crate) fn tasks(count: usize) -> String {
    match count {
        1 => "1 task".to_owned(),
        n => format!("{n} tasks"),
    }
}

/// The subject of a picker or prompt over the marked tasks, as `3 tasks`.
pub(crate) fn subject(state: &State) -> String {
    tasks(state.selection.len())
}

/// Carries out `action` on the marked tasks while any are marked: `None`
/// when nothing is marked or `action` is not a task edit, `Some(false)` for
/// an edit muted while tasks are marked, otherwise whether the screen
/// changed.
pub(crate) fn perform(
    state: &mut State,
    action: Action,
    effects: &mut Vec<Effect>,
) -> Option<bool> {
    if state.selection.is_empty() {
        return None;
    }
    Some(match action {
        Action::ToggleComplete => complete(state, effects),
        Action::Edit(Editable::Priority) => open_picker_on_marked(state, PickerKind::Priority),
        Action::Edit(Editable::Labels) => open_picker_on_marked(state, PickerKind::Labels),
        Action::MoveTask => open_picker_on_marked(state, PickerKind::Move),
        Action::Edit(Editable::DueDate) => {
            state.edit_task = None;
            open_prompt_on_many(state, PromptField::DueDate, &subject(state))
        }
        Action::Reschedule(to) => reschedule_marked(state, to, effects),
        Action::Edit(Editable::Content | Editable::Description | Editable::Deadline)
        | Action::Comment
        | Action::EditReminders
        | Action::AddTask => false,
        _ => return None,
    })
}

fn open_picker_on_marked(state: &mut State, kind: PickerKind) -> bool {
    state.edit_task = None;
    open_picker(state, kind);
    true
}

/// Sends `writes` as one batch, then clears the marks and says `notice`;
/// whether anything was sent.
pub(crate) fn send(
    state: &mut State,
    writes: Vec<(SyncCommand, Option<OptimisticOp>)>,
    notice: String,
    effects: &mut Vec<Effect>,
) -> bool {
    if writes.is_empty() {
        return false;
    }
    let focused = state.selected_task().map(|task| task.id.clone());
    state.send_batch(writes, effects);
    state.selection.clear();
    state.notice = Some(notice);
    state.keep_focus_on(focused, effects);
    true
}

/// Completes the open marked tasks, or reopens them all when every marked
/// task is completed. A recurring task stays open with its due pending,
/// as completing it alone does. A marked task under a marked task being
/// completed for good sends nothing: Todoist completes it with that task,
/// whose undo reopens it. The notice counts it all the same.
fn complete(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let marked = marked_tasks(state);
    let reopen = marked.iter().all(|task| task.checked);
    let closing: HashSet<String> = marked
        .iter()
        .filter(|task| !reopen && is_open(task) && !is_recurring(task))
        .map(|task| task.id.clone())
        .collect();
    let mut writes = Vec::new();
    let mut riding = 0;
    for before in marked {
        if before.checked != reopen {
            continue;
        }
        if has_ancestor_in(state, &before, &closing) {
            riding += 1;
            continue;
        }
        let id = before.id.clone();
        let recurring = before
            .due
            .as_ref()
            .filter(|due| due.is_recurring && !reopen)
            .map(|due| due.string.clone().unwrap_or_else(|| due.date.clone()));
        let r#type = match recurring {
            Some(rule) => {
                state.pending_due.insert(id.clone(), rule);
                "item_complete"
            }
            None => {
                if let Some(task) = state.store.tasks.by_id_mut(&id) {
                    task.checked = !reopen;
                }
                if reopen { "item_reopen" } else { "item_close" }
            }
        };
        writes.push(task_write(r#type, serde_json::json!({ "id": id }), before));
    }
    let verb = if reopen { "Reopened" } else { "Completed" };
    let notice = format!("{verb} {}", tasks(writes.len() + riding));
    send(state, writes, notice, effects)
}

fn is_recurring(task: &Task) -> bool {
    task.due.as_ref().is_some_and(|due| due.is_recurring)
}

/// Whether a parent of `task`, at any depth, is one of `ids`.
fn has_ancestor_in(state: &State, task: &Task, ids: &HashSet<String>) -> bool {
    let mut seen = vec![task.id.clone()];
    let mut parent = task.parent_id.clone();
    while let Some(id) = parent {
        if seen.contains(&id) {
            return false;
        }
        if ids.contains(&id) {
            return true;
        }
        parent = state
            .store
            .tasks
            .by_id(&id)
            .and_then(|task| task.parent_id.clone());
        seen.push(id);
    }
    false
}

/// Gives every marked task `priority`.
pub(crate) fn set_priority(state: &mut State, priority: Priority, effects: &mut Vec<Effect>) {
    let api = priority.api();
    let mut writes = Vec::new();
    for before in marked_tasks(state) {
        if before.priority == api {
            continue;
        }
        let id = before.id.clone();
        if let Some(task) = state.store.tasks.by_id_mut(&id) {
            task.priority = api;
        }
        let args = serde_json::json!({ "id": id, "priority": api });
        writes.push(task_write("item_update", args, before));
    }
    let notice = format!("Set {} to {}", tasks(writes.len()), priority.label());
    send(state, writes, notice, effects);
}

/// Sends the due string `text` to every open marked task, each showing
/// what was typed until Todoist answers.
pub(crate) fn set_due(state: &mut State, text: &str, effects: &mut Vec<Effect>) {
    let mut writes = Vec::new();
    for before in marked_tasks(state).into_iter().filter(is_open) {
        let id = before.id.clone();
        state.pending_due.insert(id.clone(), text.to_owned());
        let args = serde_json::json!({ "id": id, "due_string": text });
        writes.push(task_write("item_update", args, before));
    }
    let notice = format!("Set the due date of {} to {text}", tasks(writes.len()));
    send(state, writes, notice, effects);
}

/// Moves the due date of every open marked task to `to`.
fn reschedule_marked(state: &mut State, to: RescheduleTo, effects: &mut Vec<Effect>) -> bool {
    let marked = marked_tasks(state);
    let writes = reschedule::writes(state, marked, to);
    let count = tasks(writes.len());
    let notice = match to {
        RescheduleTo::Today => format!("Moved {count} to today"),
        RescheduleTo::Tomorrow => format!("Moved {count} to tomorrow"),
        RescheduleTo::NextWeek => format!("Moved {count} to next Monday"),
        RescheduleTo::NoDate => format!("Removed the due date of {count}"),
    };
    send(state, writes, notice, effects)
}

/// One command of `type` with `args`, rolled back to `before`.
pub(crate) fn task_write(
    r#type: &str,
    args: serde_json::Value,
    before: Task,
) -> (SyncCommand, Option<OptimisticOp>) {
    let command = SyncCommand {
        r#type: r#type.to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args,
    };
    let op = OptimisticOp::TaskUpdated {
        task_id: before.id.clone(),
        before: Box::new(before),
    };
    (command, Some(op))
}
