//! Triage: stepping through a task list one task at a time, on a screen of
//! its own.
//!
//! `T` takes the list's open tasks once, in row order with folds respected,
//! so completing or moving one never reshuffles what comes next. While
//! triage lasts `State::selected_task` is the card's task, whether or not
//! the list still shows it, so every task edit applies to it with its
//! usual key, `x` reopening a completed one; completing it, moving it and
//! changing its due date step on to the next task. Esc keeps the place for
//! that list for the session, and `T` on the same list resumes there.

use std::collections::{HashMap, HashSet};

use super::prompt::PromptField;
use super::state::{Pane, Screen};
use super::view::is_open;
use super::{Action, Effect, Modal, PickerKind, State, activity, is_being_added};
use crate::todoist::model::Task;

/// A triage under way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Triage {
    /// The list it steps through.
    list: Option<ListId>,
    /// The list's title when triage started.
    title: String,
    /// The tasks, taken when triage started.
    ids: Vec<String>,
    /// The card's place in `ids`; `ids.len()` once past the last task.
    at: usize,
    /// What happened to each task triage has passed, by task id.
    outcomes: HashMap<String, Outcome>,
}

/// What triage did with a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Completed,
    /// Moved to another project or section, or to another day.
    Moved,
    /// Changed otherwise, and left on its card.
    Edited,
    /// Stepped past without a change.
    Skipped,
}

/// The counts of the progress row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub completed: usize,
    pub moved: usize,
    pub skipped: usize,
}

/// What names a task list for triage's kept places: its screen, and its
/// project, label or filter.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ListId {
    Screen(Screen),
    Project(String),
    Label(String),
    /// A saved filter by id, or a typed query by its text.
    Filter(String),
}

impl ListId {
    /// The task list on screen, or `None` where no task list shows.
    fn of(state: &State) -> Option<Self> {
        if state.active_pane == Pane::Browse || state.screen == Screen::Analytics {
            return None;
        }
        if let Some(list) = state.shown_filter_list() {
            return Some(ListId::Filter(
                list.filter_id.clone().unwrap_or_else(|| list.title.clone()),
            ));
        }
        Some(
            match (state.screen, state.list_project(), &state.opened_label) {
                (Screen::Projects, Some(project), _) => ListId::Project(project.id.clone()),
                (Screen::Labels, _, Some(label)) => ListId::Label(label.clone()),
                (screen, ..) => ListId::Screen(screen),
            },
        )
    }
}

impl Triage {
    /// The list's title when triage started.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// How many tasks it steps through.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The card's number, counting from 1; `len() + 1` past the last task.
    pub fn position(&self) -> usize {
        self.at + 1
    }

    /// Whether triage is past the last task.
    pub fn is_done(&self) -> bool {
        self.at >= self.ids.len()
    }

    /// The id of the card's task, unless triage is past the last one.
    pub fn card_id(&self) -> Option<&str> {
        self.ids.get(self.at).map(String::as_str)
    }

    /// The task ids it steps through, in order.
    pub fn task_ids(&self) -> &[String] {
        &self.ids
    }
}

/// The task triage shows: the store's, or the list's where only the list
/// has it (a filter list's task the store lacks).
pub fn card_task(state: &State) -> Option<&Task> {
    let id = state.triage.as_ref()?.card_id()?;
    find(state, id)
}

/// The progress row's counts. A write Todoist rejected counts for nothing
/// while its task shows the failed mark.
pub fn tally(state: &State) -> Tally {
    let mut tally = Tally::default();
    let Some(triage) = &state.triage else {
        return tally;
    };
    for (id, outcome) in &triage.outcomes {
        if state.rollback_reason(id).is_some() {
            continue;
        }
        match outcome {
            Outcome::Completed => tally.completed += 1,
            Outcome::Moved => tally.moved += 1,
            Outcome::Skipped => tally.skipped += 1,
            Outcome::Edited => {}
        }
    }
    tally
}

/// Task `id` as the store has it, or as the list on screen shows it.
fn find<'s>(state: &'s State, id: &str) -> Option<&'s Task> {
    state
        .store
        .tasks
        .by_id(id)
        .or_else(|| state.visible_tasks().into_iter().find(|task| task.id == id))
}

/// The open tasks of the list on screen, in row order, each once.
fn open_ids(state: &State) -> Vec<String> {
    let mut seen = HashSet::new();
    state
        .visible_tasks()
        .into_iter()
        .filter(|task| is_open(task) && !is_being_added(state, &task.id))
        .filter(|task| seen.insert(task.id.clone()))
        .map(|task| task.id.clone())
        .collect()
}

/// Whether `T` can start triage on the list on screen, from the list or
/// its detail: a task list with an open task, and no task marked.
pub fn can_start_triage(state: &State) -> bool {
    state.triage.is_none()
        && matches!(state.active_pane, Pane::Tasks | Pane::Detail)
        && state.selection.is_empty()
        && ListId::of(state).is_some()
        && !open_ids(state).is_empty()
}

/// Whether triage has a task after the card, or the end card, to step to.
pub fn can_step(state: &State) -> bool {
    state
        .triage
        .as_ref()
        .is_some_and(|triage| !triage.is_done())
}

/// Whether triage has a task before the card to step back to.
pub fn can_step_back(state: &State) -> bool {
    state
        .triage
        .as_ref()
        .is_some_and(|triage| previous_present(state, triage).is_some())
}

/// Starts triage on the list on screen, or resumes the place kept for it;
/// whether anything changed.
pub(crate) fn start(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    if !can_start_triage(state) {
        return false;
    }
    let Some(list) = ListId::of(state) else {
        return false;
    };
    let triage = match state.triage_places.remove(&list) {
        Some(kept) if !kept.is_done() => kept,
        _ => Triage {
            list: Some(list),
            title: state.list_title(),
            ids: open_ids(state),
            at: 0,
            outcomes: HashMap::new(),
        },
    };
    state.triage = Some(triage);
    move_to(state, first_present, effects);
    true
}

/// Steps to the next task, or back to the one before; whether anything
/// changed. Stepping on past a task triage did not change counts it as
/// skipped; a task gone from Todoist meanwhile is passed over.
pub(crate) fn step(state: &mut State, forward: bool, effects: &mut Vec<Effect>) -> bool {
    let can = if forward {
        can_step(state)
    } else {
        can_step_back(state)
    };
    if !can {
        return false;
    }
    if forward
        && let Some(triage) = state.triage.as_mut()
        && let Some(id) = triage.card_id()
    {
        triage
            .outcomes
            .entry(id.to_owned())
            .or_insert(Outcome::Skipped);
    }
    if forward {
        move_to(state, next_present, effects);
    } else {
        move_to(
            state,
            |state, triage| previous_present(state, triage).unwrap_or(triage.at),
            effects,
        );
    }
    true
}

/// Leaves triage back to its list, focused on the card's task, and keeps
/// the place for that list; whether anything changed.
pub(crate) fn leave(state: &mut State) -> bool {
    let Some(triage) = state.triage.take() else {
        return false;
    };
    let focus = triage
        .card_id()
        .or_else(|| triage.ids.last().map(String::as_str))
        .and_then(|id| state.task_row(id));
    match focus {
        Some(row) => state.selected_task = row,
        None => {
            state.selected_task = 0;
            state.clamp_selected_task();
        }
    }
    state.active_pane = Pane::Tasks;
    state.detail_scroll = 0;
    if let Some(list) = triage.list.clone() {
        state.triage_places.insert(list, triage);
    }
    true
}

/// Ends triage and forgets every kept place, as `R` and a cache dropped for
/// another user do.
pub(crate) fn clear(state: &mut State) {
    state.triage = None;
    state.triage_places.clear();
}

/// The place of the card's task, or the first one after it, that is still
/// there, or the end.
fn first_present(state: &State, triage: &Triage) -> usize {
    present_from(state, triage, triage.at)
}

/// The place of the first task after the card that is still there, or the
/// end.
fn next_present(state: &State, triage: &Triage) -> usize {
    present_from(state, triage, triage.at.saturating_add(1))
}

/// The place of the first task from `start` on that is still there, or the
/// end.
fn present_from(state: &State, triage: &Triage, start: usize) -> usize {
    triage
        .ids
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, id)| find(state, id).is_some())
        .map_or(triage.ids.len(), |(at, _)| at)
}

/// The place of the last task before the card that is still there.
fn previous_present(state: &State, triage: &Triage) -> Option<usize> {
    triage
        .ids
        .iter()
        .enumerate()
        .take(triage.at)
        .rev()
        .find(|(_, id)| find(state, id).is_some())
        .map(|(at, _)| at)
}

/// What an action run in triage would do to the card's task, judged before
/// it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    Complete,
    Move,
    Due,
    Edit,
    Undo,
}

/// What a task looks like, to tell whether a write changed it: the task,
/// the due string sent for it, its comments and its reminders.
#[derive(Debug, PartialEq)]
struct Fingerprint {
    task: Option<serde_json::Value>,
    pending_due: Option<String>,
    comments: usize,
    reminders: usize,
}

impl Fingerprint {
    fn of(state: &State, id: &str) -> Self {
        let on_task = |item_id: Option<&str>| item_id == Some(id);
        Self {
            task: find(state, id).and_then(|task| serde_json::to_value(task).ok()),
            pending_due: state.pending_due(id).map(str::to_owned),
            comments: state.store.comments_by_task.get(id).map_or(0, Vec::len)
                + state
                    .comments
                    .iter()
                    .filter(|c| on_task(c.item_id.as_deref().or(c.task_id.as_deref())))
                    .count(),
            reminders: state.store.reminders_of(id).count(),
        }
    }
}

/// The card's task as an action found it, to judge afterwards what the
/// action did to it.
#[derive(Debug)]
pub(crate) struct Watch {
    intent: Intent,
    card: String,
    before: Fingerprint,
    /// For an undo, every task triage has passed, as they were.
    passed: Vec<(String, Fingerprint)>,
}

/// Notes what `action` is about to do to the card's task, while triage is
/// on screen.
pub(crate) fn watch(state: &State, action: Action) -> Option<Watch> {
    let triage = state.triage.as_ref()?;
    let card = triage.card_id().unwrap_or_default().to_owned();
    let intent = match action {
        Action::ToggleComplete => match find(state, &card) {
            Some(task) if is_open(task) => Intent::Complete,
            _ => Intent::Edit,
        },
        Action::Reschedule(_) => Intent::Due,
        Action::Accept | Action::PickNumber(_) => match state.top_modal() {
            Some(Modal::Prompt(prompt)) if prompt.field == PromptField::DueDate => Intent::Due,
            Some(Modal::Picker(picker)) if picker.kind == PickerKind::Move => Intent::Move,
            _ => Intent::Edit,
        },
        Action::Undo => Intent::Undo,
        _ => Intent::Edit,
    };
    let passed = match intent {
        Intent::Undo => triage
            .outcomes
            .keys()
            .map(|id| (id.clone(), Fingerprint::of(state, id)))
            .collect(),
        _ => Vec::new(),
    };
    Some(Watch {
        intent,
        before: Fingerprint::of(state, &card),
        card,
        passed,
    })
}

/// Notes a comment or description coming back from the editor, which
/// changes the card's task and leaves it on its card.
pub(crate) fn watch_edit(state: &State) -> Option<Watch> {
    watch(state, Action::Comment)
}

/// Records what the watched action did: a completed, moved or rescheduled
/// card steps on to the next task, any other change keeps it on its card,
/// and an undo forgets what triage counted for the tasks it changed back.
/// Whether anything changed.
pub(crate) fn settle(state: &mut State, watch: Option<Watch>, effects: &mut Vec<Effect>) -> bool {
    let Some(watch) = watch else {
        return false;
    };
    if watch.intent == Intent::Undo {
        let undone: Vec<String> = watch
            .passed
            .iter()
            .filter(|(id, before)| Fingerprint::of(state, id) != *before)
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(triage) = state.triage.as_mut() {
            for id in undone {
                triage.outcomes.remove(&id);
            }
        }
        return false;
    }
    if watch.card.is_empty() || Fingerprint::of(state, &watch.card) == watch.before {
        return false;
    }
    let outcome = match watch.intent {
        Intent::Complete => Outcome::Completed,
        Intent::Move | Intent::Due => Outcome::Moved,
        Intent::Edit | Intent::Undo => Outcome::Edited,
    };
    let Some(triage) = state.triage.as_mut() else {
        return false;
    };
    if triage.card_id() != Some(watch.card.as_str()) {
        // A nested action already stepped on from this card.
        return false;
    }
    let kept = triage.outcomes.get(&watch.card).copied();
    if outcome != Outcome::Edited || !matches!(kept, Some(Outcome::Completed | Outcome::Moved)) {
        triage.outcomes.insert(watch.card, outcome);
    }
    if outcome == Outcome::Edited {
        return true;
    }
    move_to(state, next_present, effects);
    true
}

/// Puts the card on the place `target` finds, and loads what it shows.
fn move_to(
    state: &mut State,
    target: impl Fn(&State, &Triage) -> usize,
    effects: &mut Vec<Effect>,
) {
    let Some(at) = state.triage.as_ref().map(|triage| target(state, triage)) else {
        return;
    };
    if let Some(triage) = state.triage.as_mut() {
        triage.at = at;
    }
    state.detail_scroll = 0;
    card_shown(state, effects);
}

/// Keeps triage in step with the app after any event: it ends, keeping its
/// place, when another list shows; a card whose task has gone passes on to
/// the next one; and the list's focus follows the card's task's row, or
/// rests on no row when the list no longer shows it (the task edits still
/// act on the card's task through `State::selected_task`). Whether the
/// card changed.
pub(crate) fn follow(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let Some(triage) = &state.triage else {
        return false;
    };
    if state.loading || state.load_error.is_some() {
        return false;
    }
    if ListId::of(state) != triage.list {
        if let Some(triage) = state.triage.take()
            && let Some(list) = triage.list.clone()
        {
            state.triage_places.insert(list, triage);
        }
        return true;
    }
    let mut changed = false;
    if let Some(id) = triage.card_id()
        && find(state, id).is_none()
    {
        move_to(state, next_present, effects);
        changed = true;
    }
    let card = state
        .triage
        .as_ref()
        .and_then(Triage::card_id)
        .map(str::to_owned);
    state.selected_task = card
        .and_then(|id| state.task_row(&id))
        .unwrap_or(usize::MAX);
    changed
}

/// Loads what the card shows of its task, as opening its detail does: the
/// comments, served from the cache meanwhile, and the activity log.
pub(crate) fn card_shown(state: &mut State, effects: &mut Vec<Effect>) {
    let Some(id) = state
        .triage
        .as_ref()
        .and_then(Triage::card_id)
        .map(str::to_owned)
    else {
        return;
    };
    state.comments = state
        .store
        .comments_by_task
        .get(&id)
        .cloned()
        .unwrap_or_default();
    activity::detail_opened(state, &id, effects);
    state.fetch_comments(id, effects);
}
