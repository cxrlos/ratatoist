//! Moving a task to another project or section.

use super::picker::{Choice, Entry, PickerKind, entry, open_picker};
use super::sync::{OptimisticOp, new_uuid};
use super::view::is_open;
use super::{Effect, State, selection};
use crate::todoist::model::{Project, Task};
use crate::todoist::sync::SyncCommand;

/// Where a task can be moved: the top level of a project, or a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// A project, by id.
    Project(String),
    /// A section, by id.
    Section(String),
}

/// Opens the move picker of the focused task; whether it opened.
pub(crate) fn open(state: &mut State) -> bool {
    let Some(task) = state.selected_task() else {
        return false;
    };
    state.edit_task = Some(task.id.clone());
    open_picker(state, PickerKind::Move);
    true
}

/// The move picker's title, entries and current entry: the Inbox, then
/// every other project in the Projects tree's order, each followed by its
/// sections. The task's section is current, or its project when it has
/// none.
pub(crate) fn entries(state: &State) -> (String, Vec<Entry>, Option<usize>) {
    let task = state
        .edit_task
        .as_deref()
        .and_then(|id| state.store.tasks.by_id(id));
    let shown =
        |project: &&Project| project.is_deleted != Some(true) && project.is_archived != Some(true);
    let projects = state.store.projects.iter().filter(shown);
    let (inbox, rest): (Vec<&Project>, Vec<&Project>) = projects.partition(|p| p.is_inbox());
    let mut entries = Vec::new();
    for project in inbox.into_iter().chain(rest) {
        entries.push(entry(
            &project.name,
            Choice::Destination(Destination::Project(project.id.clone())),
        ));
        let mut sections: Vec<_> = state
            .store
            .sections
            .iter()
            .filter(|section| {
                section.project_id == project.id
                    && section.is_deleted != Some(true)
                    && section.is_archived != Some(true)
            })
            .collect();
        sections.sort_by_key(|section| section.section_order);
        entries.extend(sections.into_iter().map(|section| {
            entry(
                &section.name,
                Choice::Destination(Destination::Section(section.id.clone())),
            )
        }));
    }
    let place = |(project_id, section_id): (String, Option<String>)| {
        let at = |destination: Destination| {
            entries
                .iter()
                .position(|e| e.value == Choice::Destination(destination.clone()))
        };
        section_id
            .and_then(|id| at(Destination::Section(id)))
            .or_else(|| at(Destination::Project(project_id)))
    };
    let (subject, current) = if selection::edits_marked(state) {
        let shared = selection::common(state, |task| {
            (task.project_id.clone(), task.section_id.clone())
        });
        (selection::subject(state), shared.and_then(place))
    } else {
        let subject = task.map_or_else(String::new, |task| task.content.clone());
        let current =
            task.and_then(|task| place((task.project_id.clone(), task.section_id.clone())));
        (subject, current)
    };
    (format!("Move {subject} to"), entries, current)
}

/// Moves the task [`State::edit_task`] names to `destination` with one
/// `item_move`, which names only the project or only the section. The
/// task and its open subtasks take the new place at once, the task as the
/// last top-level task there, and roll back together. The place it is in
/// sends nothing. With no such task and tasks marked, moves the marked
/// tasks instead.
pub(crate) fn move_to(state: &mut State, destination: Destination, effects: &mut Vec<Effect>) {
    if selection::edits_marked(state) {
        move_marked(state, &destination, effects);
        return;
    }
    let Some(before) = state.edit_target() else {
        return;
    };
    let Some((project_id, section_id, place)) = resolve(state, &destination) else {
        return;
    };
    if before.project_id == project_id && before.section_id == section_id {
        return;
    }
    let order = next_order(state, &project_id, section_id.as_ref());
    let mut write = None;
    state.keep_focus(|state| {
        write = Some(move_write(state, before, &destination, order));
    });
    state.notice = Some(format!("Moved to {place}"));
    if let Some((command, op)) = write {
        state.send_command(command, Some(op), effects);
    }
}

/// Moves every marked task to `destination` as one batch of `item_move`s,
/// in list order, each after the one before it there. A marked task under
/// a marked task moves with it rather than on its own, and one already
/// there sends nothing. The notice counts every marked task that moved.
fn move_marked(state: &mut State, destination: &Destination, effects: &mut Vec<Effect>) {
    let Some((project_id, section_id, place)) = resolve(state, destination) else {
        return;
    };
    let there = |task: &Task| task.project_id == project_id && task.section_id == section_id;
    let mut order = next_order(state, &project_id, section_id.as_ref());
    let mut writes = Vec::new();
    let mut riding = Vec::new();
    for before in selection::marked_tasks(state) {
        if there(&before) {
            continue;
        }
        if has_marked_ancestor(state, &before) {
            riding.push(before.id);
            continue;
        }
        let (command, op) = move_write(state, before, destination, order);
        writes.push((command, Some(op)));
        order += 1;
    }
    let moved_along = riding
        .iter()
        .filter(|id| state.store.tasks.by_id(id).is_some_and(there))
        .count();
    let moved = writes.len() + moved_along;
    let notice = format!("Moved {} to {place}", selection::tasks(moved));
    selection::send(state, writes, notice, effects);
}

/// Whether a parent of `task`, at any depth, is marked.
fn has_marked_ancestor(state: &State, task: &Task) -> bool {
    let mut seen = vec![task.id.clone()];
    let mut parent = task.parent_id.clone();
    while let Some(id) = parent {
        if seen.contains(&id) {
            return false;
        }
        if state.selection.contains(&id) {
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

/// The project and section `destination` names, and how the notice names
/// it, as `Home / Errands`; `None` when the store lacks it.
fn resolve(state: &State, destination: &Destination) -> Option<(String, Option<String>, String)> {
    match destination {
        Destination::Project(id) => {
            let project = state.store.projects.by_id(id)?;
            Some((id.clone(), None, project.name.clone()))
        }
        Destination::Section(id) => {
            let section = state.store.sections.by_id(id)?;
            let project = state
                .store
                .projects
                .by_id(&section.project_id)
                .map_or_else(String::new, |project| format!("{} / ", project.name));
            Some((
                section.project_id.clone(),
                Some(id.clone()),
                format!("{project}{}", section.name),
            ))
        }
    }
}

/// The order after the last top-level task in the project and section.
fn next_order(state: &State, project_id: &str, section_id: Option<&String>) -> i32 {
    state
        .store
        .tasks
        .iter()
        .filter(|task| {
            task.project_id == project_id
                && task.section_id.as_ref() == section_id
                && task.parent_id.is_none()
        })
        .map(|task| task.child_order)
        .max()
        .map_or(0, |order| order + 1)
}

/// Moves `before` and its open subtasks to `destination` at once, `before`
/// at top level with `order`, with the `item_move` that tells Todoist and
/// the snapshot of all of them that rolls it back.
fn move_write(
    state: &mut State,
    before: Task,
    destination: &Destination,
    order: i32,
) -> (SyncCommand, OptimisticOp) {
    let (project_id, section_id) = match destination {
        Destination::Project(id) => (id.clone(), None),
        Destination::Section(id) => (
            state
                .store
                .sections
                .by_id(id)
                .map_or_else(|| before.project_id.clone(), |s| s.project_id.clone()),
            Some(id.clone()),
        ),
    };
    let task_id = before.id.clone();
    let snapshots: Vec<Task> = open_family(state, &task_id)
        .iter()
        .filter_map(|id| state.store.tasks.by_id(id).cloned())
        .collect();
    for snapshot in &snapshots {
        if let Some(task) = state.store.tasks.by_id_mut(&snapshot.id) {
            task.project_id.clone_from(&project_id);
            task.section_id.clone_from(&section_id);
            if task.id == task_id {
                task.parent_id = None;
                task.child_order = order;
            }
        }
    }
    let args = match destination {
        Destination::Project(id) => serde_json::json!({ "id": task_id, "project_id": id }),
        Destination::Section(id) => serde_json::json!({ "id": task_id, "section_id": id }),
    };
    let command = SyncCommand {
        r#type: "item_move".to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args,
    };
    let op = OptimisticOp::TasksMoved {
        task_id,
        before: snapshots,
    };
    (command, op)
}

/// The task `root` and its open subtasks at every depth, `root` first.
pub(crate) fn open_family(state: &State, root: &str) -> Vec<String> {
    let mut family = vec![root.to_owned()];
    let mut next = 0;
    while let Some(parent) = family.get(next).cloned() {
        let children: Vec<String> = state
            .store
            .tasks
            .iter()
            .filter(|task| task.parent_id.as_deref() == Some(parent.as_str()) && is_open(task))
            .map(|task| task.id.clone())
            .filter(|id| !family.contains(id))
            .collect();
        family.extend(children);
        next += 1;
    }
    family
}
