//! The Projects and Filters & labels screens: the tree of projects (the
//! personal space, then each workspace with its folders), and the saved
//! filters then the labels, each row with its count. Enter lists the
//! focused project's, filter's or label's tasks, so every task action works
//! on them, and Esc comes back here with the focus where it was.

use std::collections::{HashMap, HashSet};

use super::effect::Effect;
use super::state::{Pane, Screen, State};
use super::sync::OptimisticOp;
use super::view::is_open;
use super::{Action, ListFilter, filters};
use crate::todoist::model::Project;
use crate::todoist::sync::SyncCommand;

/// A row of the Projects tree the focus can rest on, by id so it stays
/// put while projects change around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeItem {
    Folder(String),
    Project(String),
}

/// One row of the Projects tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeRow {
    /// The head of a space: the personal one (`None`) or a workspace, by
    /// its name.
    Space(Option<String>),
    /// A folder of a workspace and whether its projects show.
    Folder {
        id: String,
        name: String,
        open: bool,
    },
    /// The project at this index of `State::projects`, `depth` levels
    /// under its top-level project, inside a folder or not.
    Project {
        index: usize,
        depth: usize,
        in_folder: bool,
    },
}

impl TreeRow {
    /// The focusable item this row is, if any.
    pub fn item(&self, state: &State) -> Option<TreeItem> {
        match self {
            TreeRow::Space(_) => None,
            TreeRow::Folder { id, .. } => Some(TreeItem::Folder(id.clone())),
            TreeRow::Project { index, .. } => state
                .store
                .projects
                .get(*index)
                .map(|project| TreeItem::Project(project.id.clone())),
        }
    }
}

/// One row of the Filters & labels screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelRow {
    pub name: String,
    pub favourite: bool,
    /// How many open tasks carry it: the tasks its list shows.
    pub count: usize,
}

/// A row of Filters & labels the focus can rest on: a saved filter by id
/// or a label by name, so it stays put while they change around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelsItem {
    Filter(String),
    Label(String),
}

/// One saved filter on Filters & labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterRow {
    pub id: String,
    pub name: String,
    pub favourite: bool,
    /// Over the plan's filter limit: listed muted, and it does not open.
    pub frozen: bool,
    /// The size of its last list, once one has loaded this session.
    pub count: Option<usize>,
}

/// One row of Filters & labels: a group's heading, a filter or a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelsRow {
    /// The heading of the saved filters.
    Filters,
    /// The heading of the labels.
    Labels,
    Filter(FilterRow),
    Label(LabelRow),
}

impl LabelsRow {
    /// The focusable item this row is, if any.
    pub fn item(&self) -> Option<LabelsItem> {
        match self {
            LabelsRow::Filters | LabelsRow::Labels => None,
            LabelsRow::Filter(row) => Some(LabelsItem::Filter(row.id.clone())),
            LabelsRow::Label(row) => Some(LabelsItem::Label(row.name.clone())),
        }
    }
}

impl State {
    /// The saved filters, favourites first and then in their order, each
    /// with its last list's size.
    pub fn filter_rows(&self) -> Vec<FilterRow> {
        let mut filters: Vec<_> = self
            .store
            .filters
            .iter()
            .filter(|filter| !filter.is_deleted)
            .collect();
        filters.sort_by_key(|filter| (!filter.is_favorite, filter.item_order));
        filters
            .into_iter()
            .map(|filter| FilterRow {
                id: filter.id.clone(),
                name: filter.name.clone(),
                favourite: filter.is_favorite,
                frozen: filter.is_frozen,
                count: self.filter_runs.counts.get(&filter.id).copied(),
            })
            .collect()
    }

    /// Filters & labels: the Filters group, then the Labels group, each
    /// under its heading while it has rows.
    pub fn labels_screen_rows(&self) -> Vec<LabelsRow> {
        let mut rows = Vec::new();
        let filters = self.filter_rows();
        if !filters.is_empty() {
            rows.push(LabelsRow::Filters);
            rows.extend(filters.into_iter().map(LabelsRow::Filter));
        }
        let labels = self.label_rows();
        if !labels.is_empty() {
            rows.push(LabelsRow::Labels);
            rows.extend(labels.into_iter().map(LabelsRow::Label));
        }
        rows
    }

    fn labels_items(&self) -> Vec<LabelsItem> {
        self.labels_screen_rows()
            .iter()
            .filter_map(LabelsRow::item)
            .collect()
    }

    /// The Projects tree, in Todoist's order: the personal space, then
    /// each workspace with its projects outside a folder and then each
    /// folder's. The Inbox has its own screen and is left out; a folded
    /// folder keeps its row and hides its projects.
    pub fn tree_rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        let mut space: Option<Option<&str>> = None;
        let mut folder: Option<&str> = None;
        for (index, project) in self.store.projects.iter().enumerate() {
            if project.is_inbox() {
                continue;
            }
            let workspace = project.workspace_id.as_deref();
            if space != Some(workspace) {
                space = Some(workspace);
                folder = None;
                let name = workspace.map(|id| {
                    self.store
                        .workspaces
                        .iter()
                        .find(|w| w.id == id)
                        .map_or_else(|| id.to_owned(), |w| w.name.clone())
                });
                rows.push(TreeRow::Space(name));
            }
            let folder_id = project.folder_id.as_deref();
            if folder_id.is_some() && folder != folder_id {
                folder = folder_id;
                if let Some(id) = folder_id {
                    let name = self
                        .store
                        .folders
                        .iter()
                        .find(|f| f.id == id)
                        .map_or_else(|| id.to_owned(), |f| f.name.clone());
                    rows.push(TreeRow::Folder {
                        id: id.to_owned(),
                        name,
                        open: !self.collapsed_folders.contains(id),
                    });
                }
            }
            if folder_id.is_some_and(|id| self.collapsed_folders.contains(id)) {
                continue;
            }
            rows.push(TreeRow::Project {
                index,
                depth: self.project_depth(&project.id),
                in_folder: folder_id.is_some(),
            });
        }
        rows
    }

    /// Every label: the user's own, favourites first and then in their
    /// order, then those shared with the user that only tasks carry, by
    /// name. Each counts the open tasks carrying it in a loaded project,
    /// the ones Enter on it lists.
    pub(crate) fn build_label_rows(&self) -> Vec<LabelRow> {
        let mut own: Vec<_> = self
            .store
            .labels
            .iter()
            .filter(|label| label.is_deleted != Some(true))
            .collect();
        own.sort_by_key(|label| (!label.is_favorite, label.item_order));
        let mut rows: Vec<LabelRow> = own
            .into_iter()
            .map(|label| LabelRow {
                name: label.name.clone(),
                favourite: label.is_favorite,
                count: 0,
            })
            .collect();
        let own_names: HashSet<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        let mut shared: Vec<&str> = self
            .store
            .tasks
            .iter()
            .flat_map(|task| task.labels.iter().map(String::as_str))
            .filter(|name| !own_names.contains(name))
            .collect();
        shared.sort_unstable();
        shared.dedup();
        let shared: Vec<String> = shared.into_iter().map(str::to_owned).collect();
        rows.extend(shared.into_iter().map(|name| LabelRow {
            name,
            favourite: false,
            count: 0,
        }));
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for task in self.store.tasks.iter() {
            if !is_open(task) || self.store.projects.by_id(&task.project_id).is_none() {
                continue;
            }
            let names: HashSet<&str> = task.labels.iter().map(String::as_str).collect();
            for name in names {
                *counts.entry(name).or_default() += 1;
            }
        }
        for row in &mut rows {
            row.count = counts.get(row.name.as_str()).copied().unwrap_or(0);
        }
        rows
    }

    /// The row the tree's focus is on: the one it rests on, or the first
    /// while it rests on none that shows.
    pub fn tree_focused(&self) -> Option<TreeItem> {
        let items = self.tree_items();
        self.tree_focus
            .clone()
            .filter(|focus| items.contains(focus))
            .or_else(|| items.into_iter().next())
    }

    /// The project the tree's focus is on.
    pub fn tree_project(&self) -> Option<&Project> {
        match self.tree_focused() {
            Some(TreeItem::Project(id)) => self.store.projects.iter().find(|p| p.id == id),
            _ => None,
        }
    }

    /// Where the focus is among the focusable rows of the tree or Filters
    /// & labels: the first one when it rests on none.
    pub fn browse_focus_index(&self) -> usize {
        match self.screen {
            Screen::Labels => self
                .label_focus
                .as_ref()
                .and_then(|focus| self.labels_items().iter().position(|item| item == focus))
                .unwrap_or(0),
            _ => {
                let items = self.tree_items();
                self.tree_focus
                    .as_ref()
                    .and_then(|focus| items.iter().position(|item| item == focus))
                    .unwrap_or(0)
            }
        }
    }

    fn tree_items(&self) -> Vec<TreeItem> {
        self.tree_rows()
            .iter()
            .filter_map(|row| row.item(self))
            .collect()
    }

    /// Moves the focus of the Projects tree or the labels by `action`.
    pub(crate) fn move_in_browse(&mut self, action: Action) -> bool {
        let len = match self.screen {
            Screen::Labels => self.labels_items().len(),
            _ => self.tree_items().len(),
        };
        let Some(last) = len.checked_sub(1) else {
            return false;
        };
        let current = self.browse_focus_index();
        let next = match action {
            Action::MoveDown => (current + 1).min(last),
            Action::MoveUp => current.saturating_sub(1),
            Action::MoveToTop => 0,
            Action::MoveToBottom => last,
            Action::HalfPageDown => current.saturating_add(self.half_page()).min(last),
            _ => current.saturating_sub(self.half_page()),
        };
        self.focus_browse_row(next);
        true
    }

    fn focus_browse_row(&mut self, index: usize) {
        match self.screen {
            Screen::Labels => {
                self.label_focus = self.labels_items().get(index).cloned();
            }
            _ => self.tree_focus = self.tree_items().get(index).cloned(),
        }
    }

    /// Opens the task list of the focused project, filter or label.
    pub(crate) fn open_list(&mut self, effects: &mut Vec<Effect>) -> bool {
        if self.active_pane != Pane::Browse {
            return false;
        }
        match self.screen {
            Screen::Projects => {
                let Some(id) = self.tree_project().map(|p| p.id.clone()) else {
                    return false;
                };
                let Some(index) = self.store.projects.iter().position(|p| p.id == id) else {
                    return false;
                };
                self.selected_project = index;
            }
            Screen::Labels => {
                let index = self.browse_focus_index();
                match self.labels_items().into_iter().nth(index) {
                    Some(LabelsItem::Filter(id)) => return filters::open_saved(self, &id, effects),
                    Some(LabelsItem::Label(name)) => {
                        self.label_focus = Some(LabelsItem::Label(name.clone()));
                        self.opened_label = Some(name);
                        self.filter_list = None;
                    }
                    None => return false,
                }
            }
            Screen::Inbox | Screen::Today | Screen::Upcoming | Screen::Analytics => return false,
        }
        self.active_pane = Pane::Tasks;
        self.list_filter = ListFilter::default();
        self.selected_task = 0;
        self.detail_scroll = 0;
        true
    }

    /// From a list opened on Projects or Filters & labels back to its tree, focused
    /// on the project or label it listed.
    pub(crate) fn back_to_browse(&mut self) {
        if self.screen == Screen::Projects
            && let Some(project) = self.store.projects.get(self.selected_project)
        {
            self.tree_focus = Some(TreeItem::Project(project.id.clone()));
        }
        self.active_pane = Pane::Browse;
        self.filter_list = None;
        self.list_filter = ListFilter::default();
        self.selected_task = 0;
        self.detail_scroll = 0;
    }

    /// Folds or unfolds the focused folder, or the folder of the focused
    /// project, which then takes the focus.
    pub(crate) fn toggle_folder(&mut self) -> bool {
        let folder = match self.tree_focused() {
            Some(TreeItem::Folder(id)) => Some(id),
            Some(TreeItem::Project(_)) => self.tree_project().and_then(|p| p.folder_id.clone()),
            None => None,
        };
        let Some(id) = folder else {
            return false;
        };
        if !self.collapsed_folders.remove(&id) {
            self.collapsed_folders.insert(id.clone());
        }
        self.tree_focus = Some(TreeItem::Folder(id));
        true
    }

    /// Marks the focused project as a favourite, or unmarks it, at once;
    /// a rejection restores it and marks its row.
    pub(crate) fn toggle_favourite(&mut self, effects: &mut Vec<Effect>) -> bool {
        let Some(project) = self.tree_project() else {
            return false;
        };
        let before = project.clone();
        let id = before.id.clone();
        let favourite = !before.is_favorite;
        if let Some(project) = self.store.projects.by_id_mut(&id) {
            project.is_favorite = favourite;
        }
        self.rolled_back_projects.remove(&id);
        self.sort_projects();
        let command = SyncCommand {
            r#type: "project_update".to_owned(),
            temp_id: None,
            uuid: super::sync::new_uuid(),
            args: serde_json::json!({ "id": id, "is_favorite": favourite }),
        };
        let op = OptimisticOp::ProjectUpdated {
            project_id: id,
            before: Box::new(before),
        };
        self.send_command(command, Some(op), effects);
        true
    }
}
