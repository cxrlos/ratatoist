//! Moving a task to another project or section.

use super::picker::{Choice, Entry, PickerKind, entry, open_picker};
use super::sync::{OptimisticOp, new_uuid};
use super::view::is_open;
use super::{Effect, State};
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
    let current = task.and_then(|task| {
        let place = |destination: Destination| {
            entries
                .iter()
                .position(|e| e.value == Choice::Destination(destination.clone()))
        };
        task.section_id
            .clone()
            .and_then(|id| place(Destination::Section(id)))
            .or_else(|| place(Destination::Project(task.project_id.clone())))
    });
    let subject = task.map_or_else(String::new, |task| task.content.clone());
    (format!("Move {subject} to"), entries, current)
}

/// Moves the task [`State::edit_task`] names to `destination` with one
/// `item_move`, which names only the project or only the section. The
/// task and its open subtasks take the new place at once, the task as the
/// last top-level task there, and roll back together. The place it is in
/// sends nothing.
pub(crate) fn move_to(state: &mut State, destination: Destination, effects: &mut Vec<Effect>) {
    let Some(before) = state.edit_target() else {
        return;
    };
    let (project_id, section_id, place) = match &destination {
        Destination::Project(id) => {
            let Some(project) = state.store.projects.by_id(id) else {
                return;
            };
            (id.clone(), None, project.name.clone())
        }
        Destination::Section(id) => {
            let Some(section) = state.store.sections.by_id(id) else {
                return;
            };
            let project = state
                .store
                .projects
                .by_id(&section.project_id)
                .map_or_else(String::new, |project| format!("{} / ", project.name));
            (
                section.project_id.clone(),
                Some(id.clone()),
                format!("{project}{}", section.name),
            )
        }
    };
    if before.project_id == project_id && before.section_id == section_id {
        return;
    }
    let task_id = before.id.clone();
    let snapshots: Vec<Task> = open_family(state, &task_id)
        .iter()
        .filter_map(|id| state.store.tasks.by_id(id).cloned())
        .collect();
    let last = state
        .store
        .tasks
        .iter()
        .filter(|task| {
            task.project_id == project_id
                && task.section_id == section_id
                && task.parent_id.is_none()
        })
        .map(|task| task.child_order)
        .max();
    state.keep_focus(|state| {
        for snapshot in &snapshots {
            if let Some(task) = state.store.tasks.by_id_mut(&snapshot.id) {
                task.project_id.clone_from(&project_id);
                task.section_id.clone_from(&section_id);
                if task.id == task_id {
                    task.parent_id = None;
                    task.child_order = last.map_or(0, |order| order + 1);
                }
            }
        }
    });
    let args = match &destination {
        Destination::Project(id) => serde_json::json!({ "id": task_id, "project_id": id }),
        Destination::Section(id) => serde_json::json!({ "id": task_id, "section_id": id }),
    };
    let command = SyncCommand {
        r#type: "item_move".to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args,
    };
    state.notice = Some(format!("Moved to {place}"));
    let op = OptimisticOp::TasksMoved {
        task_id,
        before: snapshots,
    };
    state.send_command(command, Some(op), effects);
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
