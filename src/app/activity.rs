//! The activity log of a task or a project: what changed and who changed
//! it. A task's loads when its detail is opened with Enter, a project's
//! when `A` opens its overlay; each is kept for the session, and
//! `load-older-activity` adds the page before the oldest one loaded.

use std::collections::HashMap;

use super::failure::Failure;
use super::modal::Modal;
use super::quick_add::is_being_added;
use super::state::{Pane, Screen};
use super::{Effect, State};
use crate::todoist::model::Activity;
use crate::todoist::{ActivityObject, ActivityPage, ActivityQuery, ClientError};
use crate::ui;

/// The overlay `A` opens on a project's activity, scrolled down by
/// `scroll` rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityOverlay {
    pub project_id: String,
    pub scroll: u16,
}

/// The activity loaded this session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActivityState {
    logs: HashMap<ActivityObject, ActivityLog>,
}

impl ActivityState {
    /// What has loaded of `object`'s log, if it was ever asked for.
    pub fn log(&self, object: &ActivityObject) -> Option<&ActivityLog> {
        self.logs.get(object)
    }
}

/// One task's or project's log as loaded so far, newest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActivityLog {
    pub events: Vec<Activity>,
    /// The cursor of the page before the oldest event loaded; `None` once
    /// the oldest page has come, or before the first one has.
    pub next_cursor: Option<String>,
    /// Whether the newest page has come.
    pub loaded: bool,
    /// Why the last page asked for did not load: the failure's summary.
    pub failure: Option<String>,
    /// The cursor of the page asked for and not answered yet, `Some(None)`
    /// for the newest page.
    pending: Option<Option<String>>,
}

impl ActivityLog {
    /// Whether a page has been asked for and not answered yet.
    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }
}

/// Whether the user's plan has an activity log; a plan not known yet does.
pub fn plan_has_activity(state: &State) -> bool {
    state
        .store
        .plan_limits
        .is_none_or(|limits| limits.activity_log)
}

/// How many days of activity the user's plan keeps, when it limits them.
pub fn plan_activity_days(state: &State) -> Option<i64> {
    state
        .store
        .plan_limits
        .and_then(|limits| limits.activity_log_limit)
        .filter(|days| *days > 0)
}

/// Whether `A` can open the focused project's activity.
pub fn can_show_activity(state: &State) -> bool {
    state.screen == Screen::Projects
        && state.active_pane == Pane::Browse
        && state.tree_project().is_some()
}

/// Whether an older page of the activity on screen can load.
pub fn can_load_older_activity(state: &State) -> bool {
    plan_has_activity(state)
        && on_screen(state)
            .and_then(|object| state.activity.log(&object))
            .is_some_and(|log| !log.is_loading() && log.next_cursor.is_some())
}

/// The log on screen: the activity overlay's under the palette or a
/// which-key popup, else the triage card's task or the task whose detail
/// shows.
pub fn on_screen(state: &State) -> Option<ActivityObject> {
    for modal in state.modals.iter().rev() {
        match modal {
            Modal::Palette(_) | Modal::WhichKey { .. } => {}
            Modal::Activity(overlay) => {
                return Some(ActivityObject::Project(overlay.project_id.clone()));
            }
            _ => return None,
        }
    }
    let detail_shows = !state.loading
        && state.load_error.is_none()
        && state.screen != Screen::Analytics
        && (state.triage.is_some()
            || state.active_pane == Pane::Detail
            || (state.active_pane == Pane::Tasks && state.is_wide()));
    if !detail_shows {
        return None;
    }
    state
        .selected_task()
        .map(|task| ActivityObject::Task(task.id.clone()))
}

/// Opens the focused project's activity; whether anything changed.
pub(crate) fn show(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    if !can_show_activity(state) {
        return false;
    }
    let Some(project_id) = state.tree_project().map(|project| project.id.clone()) else {
        return false;
    };
    load_first(state, ActivityObject::Project(project_id.clone()), effects);
    state.modals.push(Modal::Activity(ActivityOverlay {
        project_id,
        scroll: 0,
    }));
    true
}

/// Asks for `task_id`'s newest page as its detail opens, unless it has
/// loaded or is loading.
pub(crate) fn detail_opened(state: &mut State, task_id: &str, effects: &mut Vec<Effect>) {
    if is_being_added(state, task_id) {
        return;
    }
    load_first(state, ActivityObject::Task(task_id.to_owned()), effects);
}

/// Asks for `object`'s newest page unless it has loaded, is loading or the
/// plan has no activity log.
fn load_first(state: &mut State, object: ActivityObject, effects: &mut Vec<Effect>) {
    let log = state.activity.logs.get(&object);
    if !plan_has_activity(state) || log.is_some_and(|log| log.loaded || log.is_loading()) {
        return;
    }
    request(state, object, None, effects);
}

fn request(
    state: &mut State,
    object: ActivityObject,
    cursor: Option<String>,
    effects: &mut Vec<Effect>,
) {
    let log = state.activity.logs.entry(object.clone()).or_default();
    log.pending = Some(cursor.clone());
    log.failure = None;
    effects.push(Effect::FetchActivity(ActivityQuery { object, cursor }));
}

/// Loads the next page of the activity on screen; whether anything
/// changed.
pub(crate) fn load_older(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    if !can_load_older_activity(state) {
        return false;
    }
    let Some(object) = on_screen(state) else {
        return false;
    };
    let cursor = state
        .activity
        .log(&object)
        .and_then(|log| log.next_cursor.clone());
    request(state, object, cursor, effects);
    true
}

/// Takes the answer to `Effect::FetchActivity`; whether anything changed.
/// An answer to a page no longer asked for is dropped.
pub(crate) fn loaded(
    state: &mut State,
    query: ActivityQuery,
    result: Result<ActivityPage, ClientError>,
) -> bool {
    let Some(log) = state.activity.logs.get_mut(&query.object) else {
        return false;
    };
    if log.pending.as_ref() != Some(&query.cursor) {
        return false;
    }
    log.pending = None;
    match result {
        Ok(page) => {
            if query.cursor.is_none() {
                log.events = page.events;
            } else {
                log.events.extend(page.events);
            }
            log.next_cursor = page.next_cursor;
            log.loaded = true;
        }
        Err(error) => {
            let action = match &query.object {
                ActivityObject::Task(id) => match state.store.tasks.by_id(id) {
                    Some(task) => format!("load the activity of \"{}\"", task.content),
                    None => "load a task's activity".to_owned(),
                },
                ActivityObject::Project(id) => match state.store.projects.by_id(id) {
                    Some(project) => format!("load the activity of {}", project.name),
                    None => "load a project's activity".to_owned(),
                },
            };
            let failure = Failure::from_client(action, &error, &state.now);
            log.failure = Some(failure.kind.summary());
            state.log_failure(failure);
        }
    }
    true
}

/// Scrolls the activity overlay on top by `step` rows, never past its last
/// row; whether it moved.
pub(crate) fn scroll(state: &mut State, step: isize) -> bool {
    let max = ui::activity_max_scroll(state, state.screen_size());
    let Some(Modal::Activity(overlay)) = state.modals.last_mut() else {
        return false;
    };
    let before = overlay.scroll;
    let current = before.min(max);
    overlay.scroll = if step > 0 {
        current.saturating_add(1).min(max)
    } else {
        current.saturating_sub(1)
    };
    overlay.scroll != before
}

/// Scrolls the activity overlay on top one row down, asking for the older
/// page once it shows its last row; whether anything changed.
pub(crate) fn scroll_down(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let moved = scroll(state, 1);
    let max = ui::activity_max_scroll(state, state.screen_size());
    let at_end =
        matches!(state.top_modal(), Some(Modal::Activity(overlay)) if overlay.scroll >= max);
    let loading = at_end && load_older(state, effects);
    moved || loading
}

/// Forgets every log and closes the activity overlay, as `R` and a cache
/// dropped for another user do.
pub(crate) fn clear(state: &mut State) {
    state.activity.logs.clear();
    state
        .modals
        .retain(|modal| !matches!(modal, Modal::Activity(_)));
}
