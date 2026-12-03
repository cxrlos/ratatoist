//! The palette: one query that fuzzy-finds every available action in the
//! registry, every loaded open task and every project, and Enter to run the
//! action, jump to the task or open the project's list.

use std::cmp::Reverse;

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use super::update::{Update, perform};
use super::{Action, ListFilter, Modal, Pane, Screen, State};
use crate::keys::{self, ACTIONS, ActionSpec};
use crate::todoist::model::{Project, Task};

/// The open palette: what has been typed, and the palette_highlight row among the
/// matches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Palette {
    pub query: String,
    /// The palette_highlight match, counted from the best one.
    pub selected: usize,
}

/// One thing the palette can find.
#[derive(Debug, Clone, Copy)]
pub enum PaletteEntry<'a> {
    Action(&'static ActionSpec),
    Task(&'a Task),
    Project(&'a Project),
}

impl PaletteEntry<'_> {
    /// Where it sorts among entries with the same score: actions, then
    /// tasks, then projects.
    fn rank(&self) -> u8 {
        match self {
            PaletteEntry::Action(_) => 0,
            PaletteEntry::Task(_) => 1,
            PaletteEntry::Project(_) => 2,
        }
    }
}

/// One query's fuzzy matcher: each word of the query must match fuzzily,
/// ignoring case.
pub(super) struct Fuzzy {
    pattern: Pattern,
    matcher: Matcher,
    buffer: Vec<char>,
}

impl Fuzzy {
    pub(super) fn new(query: &str) -> Self {
        Self {
            pattern: Pattern::new(
                query,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
            ),
            matcher: Matcher::new(Config::DEFAULT),
            buffer: Vec::new(),
        }
    }

    /// How well `text` matches, higher is better; `None` when it does not.
    pub(super) fn score(&mut self, text: &str) -> Option<u32> {
        self.pattern
            .score(Utf32Str::new(text, &mut self.buffer), &mut self.matcher)
    }

    /// Where in `text` the match starts, counted in characters (a grapheme
    /// cluster counts once), or `None` when it does not match.
    pub(super) fn first_match(&mut self, text: &str) -> Option<usize> {
        let mut indices = Vec::new();
        self.pattern.indices(
            Utf32Str::new(text, &mut self.buffer),
            &mut self.matcher,
            &mut indices,
        )?;
        let first = indices.into_iter().min().unwrap_or(0);
        usize::try_from(first).ok()
    }
}

/// Every action that applies to the screen under the palette and can run
/// now, every loaded open task and every project matching `query`, best
/// first. Each word of the query must match fuzzily, ignoring case, in an
/// action's description or id, a task's content or a project's name. Ties
/// keep actions in registry order, then tasks, then projects.
pub fn palette_matches<'a>(state: &'a State, query: &str) -> Vec<PaletteEntry<'a>> {
    let mut fuzzy = Fuzzy::new(query);
    let mut score = |text: &str| fuzzy.score(text);

    // Overlay actions never match these contexts, so they are left out
    // before availability is asked: the availability of the palette's own
    // keys asks for these matches. Closing and reopening the palette are
    // what Esc and its key already do.
    let contexts = keys::screen_contexts(state);
    let actions = ACTIONS
        .iter()
        .filter(|spec| spec.contexts.iter().any(|c| contexts.contains(c)))
        .filter(|spec| !matches!(spec.action, Action::Close | Action::ShowPalette))
        .filter(|spec| spec.availability(state).can_run())
        .map(PaletteEntry::Action);
    let tasks = state
        .store
        .tasks
        .iter()
        .filter(|task| !task.checked && !task.is_deleted)
        .map(PaletteEntry::Task);
    let projects = state.store.projects.iter().map(PaletteEntry::Project);

    let mut found: Vec<(u32, PaletteEntry)> = actions
        .chain(tasks)
        .chain(projects)
        .filter_map(|entry| {
            let text = match entry {
                PaletteEntry::Action(spec) => format!("{} {}", spec.description_in(state), spec.id),
                PaletteEntry::Task(task) => task.content.clone(),
                PaletteEntry::Project(project) => project.name.clone(),
            };
            Some((score(&text)?, entry))
        })
        .collect();
    found.sort_by_key(|(score, entry)| (Reverse(*score), entry.rank()));
    found.into_iter().map(|(_, entry)| entry).collect()
}

/// `selected` as an index into `matches` matches: a highlight left past
/// the end, as when a sync drops matches while the palette is open, is on
/// the last one.
pub fn palette_highlight(selected: usize, matches: usize) -> usize {
    selected.min(matches.saturating_sub(1))
}

/// Moves the highlight one match down or up, within the matches.
pub(super) fn step(state: &mut State, action: Action) -> bool {
    let Some(Modal::Palette(palette)) = state.top_modal() else {
        return false;
    };
    let matches = palette_matches(state, &palette.query).len();
    let Some(Modal::Palette(palette)) = state.top_modal_mut() else {
        return false;
    };
    let before = palette.selected;
    let current = palette_highlight(palette.selected, matches);
    palette.selected = match action {
        Action::ScrollDown => palette_highlight(current.saturating_add(1), matches),
        _ => current.saturating_sub(1),
    };
    palette.selected != before
}

/// Whether the highlight can move one match down.
pub fn palette_can_step_down(state: &State) -> bool {
    match state.top_modal() {
        Some(Modal::Palette(palette)) => {
            let matches = palette_matches(state, &palette.query).len();
            palette_highlight(palette.selected, matches) + 1 < matches
        }
        _ => false,
    }
}

/// Whether a match is palette_highlight for Enter to take.
pub fn palette_has_selection(state: &State) -> bool {
    match state.top_modal() {
        Some(Modal::Palette(palette)) => !palette_matches(state, &palette.query).is_empty(),
        _ => false,
    }
}

/// The palette_highlight match, as what Enter does with it.
enum Chosen {
    Action(Action),
    Task(String),
    Project(usize),
}

/// Runs the palette_highlight action on what is under the palette, jumps to the
/// palette_highlight task, or opens the palette_highlight project's list. With nothing
/// palette_highlight the palette stays open.
pub(super) fn accept(state: &mut State) -> Update {
    let Some(Modal::Palette(palette)) = state.top_modal() else {
        return Update::default();
    };
    let matches = palette_matches(state, &palette.query);
    let chosen = match matches.get(palette_highlight(palette.selected, matches.len())) {
        Some(PaletteEntry::Action(spec)) => Chosen::Action(spec.action),
        Some(PaletteEntry::Task(task)) => Chosen::Task(task.id.clone()),
        Some(PaletteEntry::Project(project)) => {
            match state.store.projects.iter().position(|p| p.id == project.id) {
                Some(index) => Chosen::Project(index),
                None => return Update::default(),
            }
        }
        None => return Update::default(),
    };
    state.modals.pop();
    let mut update = match chosen {
        Chosen::Action(action) => perform(state, action),
        Chosen::Task(id) => {
            jump_to(state, &id);
            Update::default()
        }
        Chosen::Project(index) => {
            open_project(state, index);
            Update::default()
        }
    };
    update.redraw = true;
    update
}

/// Opens the task list of the project at `index`, from its first row: on
/// the Inbox screen for the Inbox, on the Projects screen otherwise, with
/// no list filter so every open task shows.
fn open_project(state: &mut State, index: usize) {
    let inbox = state
        .store
        .projects
        .get(index)
        .is_some_and(|p| p.is_inbox());
    state.screen = if inbox {
        Screen::Inbox
    } else {
        Screen::Projects
    };
    state.selected_project = index;
    state.list_filter = ListFilter::default();
    state.selected_task = 0;
    state.detail_scroll = 0;
    state.active_pane = Pane::Tasks;
}

/// Focuses the task `id` in its project's list, unfolding the tasks above
/// it so it shows. A completed task, found among the loaded ones, shows
/// with the list filter on all tasks.
pub(super) fn jump_to(state: &mut State, id: &str) {
    let Some(task) = loaded_task(state, id) else {
        return;
    };
    let project_id = task.project_id.clone();
    let completed = task.checked;
    let mut parents: Vec<String> = Vec::new();
    let mut parent = task.parent_id.clone();
    while let Some(parent_id) = parent {
        if parents.contains(&parent_id) {
            break;
        }
        parent = loaded_task(state, &parent_id).and_then(|task| task.parent_id.clone());
        parents.push(parent_id);
    }
    for parent_id in &parents {
        state.collapsed.remove(parent_id);
    }
    let index = state
        .store
        .projects
        .iter()
        .position(|project| project.id == project_id)
        .unwrap_or(state.selected_project);
    open_project(state, index);
    if completed {
        state.list_filter = ListFilter::All;
    }
    if let Some(row) = state.visible_tasks().iter().position(|task| task.id == id) {
        state.selected_task = row;
    }
}

/// The task `id` in the store or, failing that, among the loaded completed
/// tasks.
fn loaded_task<'a>(state: &'a State, id: &str) -> Option<&'a Task> {
    state.store.tasks.by_id(id).or_else(|| {
        state
            .completed_cache
            .values()
            .flatten()
            .find(|task| task.id == id)
    })
}
