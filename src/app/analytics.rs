//! The Analytics screen: karma, goals, streaks and completion history.
//! Showing the tab asks for the completion stats and the newest window of
//! completed tasks, all projects, when nothing is loaded this session or a
//! completion settled since the last ask; never on a sync.

use std::collections::HashSet;

use jiff::Timestamp;
use jiff::civil::Date;

use super::{Action, Effect, Failure, State};
use crate::analytics::completion_times;
use crate::todoist::model::{CompletedStats, Task};
use crate::todoist::{ClientError, CompletedQuery, CompletedWindow};
use crate::ui;

/// What the Analytics screen has loaded and how far it is scrolled.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnalyticsState {
    stats: Option<CompletedStats>,
    history: Option<History>,
    stats_loading: bool,
    history_loading: bool,
    /// Why the last ask failed, until one succeeds.
    error: Option<Failure>,
    /// A completion settled since the last ask.
    stale: bool,
    /// The commands completing a task that Todoist has not answered.
    completing: HashSet<String>,
    scroll: u16,
}

/// The completions of the newest window of completed tasks, for the
/// heatmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    /// The window's first day.
    pub since: Date,
    pub completions: Vec<Timestamp>,
}

impl AnalyticsState {
    pub fn stats(&self) -> Option<&CompletedStats> {
        self.stats.as_ref()
    }

    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// Whether an ask is in flight.
    pub fn is_loading(&self) -> bool {
        self.stats_loading || self.history_loading
    }

    /// Why the last ask failed, until one succeeds.
    pub fn error(&self) -> Option<&Failure> {
        self.error.as_ref()
    }

    /// How many rows the screen is scrolled down.
    pub fn scroll(&self) -> u16 {
        self.scroll
    }
}

/// The tab was shown: asks for what is not loaded, or for everything again
/// after a completion settled, unless an ask is in flight or the tasks
/// cannot load at all.
pub(crate) fn shown(state: &mut State, effects: &mut Vec<Effect>) {
    if state.load_error.is_some() {
        return;
    }
    let analytics = &mut state.analytics;
    let stale = analytics.stale;
    // An ask in flight may have left before the completion settled, so the
    // next showing asks again.
    analytics.stale = stale && (analytics.stats_loading || analytics.history_loading);
    if !analytics.stats_loading && (stale || analytics.stats.is_none()) {
        analytics.stats_loading = true;
        effects.push(Effect::FetchStats);
    }
    if !analytics.history_loading && (stale || analytics.history.is_none()) {
        analytics.history_loading = true;
        effects.push(Effect::FetchCompletedTasks(CompletedQuery {
            project_id: None,
            window: CompletedWindow::latest(state.today),
        }));
    }
}

/// Takes the answer to `Effect::FetchStats`; whether anything changed.
pub(crate) fn stats_loaded(
    state: &mut State,
    result: Result<Box<CompletedStats>, ClientError>,
) -> bool {
    state.analytics.stats_loading = false;
    match result {
        Ok(stats) => {
            state.analytics.stats = Some(*stats);
            state.analytics.error = None;
        }
        Err(error) => failed(state, "load the completion stats", &error),
    }
    true
}

/// Takes the answer to a completed-tasks ask for all projects, the
/// heatmap's.
pub(crate) fn history_loaded(
    state: &mut State,
    window: CompletedWindow,
    result: Result<Vec<Task>, ClientError>,
) {
    state.analytics.history_loading = false;
    match result {
        Ok(tasks) => {
            state.analytics.history = Some(History {
                since: window.since,
                completions: completion_times(tasks.iter().map(|t| t.completed_at.as_deref())),
            });
            state.analytics.error = None;
        }
        Err(error) => failed(state, "load the completed tasks", &error),
    }
}

fn failed(state: &mut State, action: &str, error: &ClientError) {
    let failure = Failure::from_client(action, error, &state.now);
    state.analytics.error = Some(failure.clone());
    state.log_failure(failure);
}

/// A command completing a task went out under `uuid`.
pub(crate) fn completion_sent(state: &mut State, uuid: &str) {
    state.analytics.completing.insert(uuid.to_owned());
}

/// Todoist answered the command `uuid`: a completion it accepted makes the
/// numbers loaded stale.
pub(crate) fn settled(state: &mut State, uuid: &str, accepted: bool) {
    if state.analytics.completing.remove(uuid) && accepted {
        state.analytics.stale = true;
    }
}

/// Scrolls the Analytics screen by the move `action`; whether it moved.
pub(crate) fn scroll(state: &mut State, action: Action) -> bool {
    let size = state.screen_size();
    let max = ui::analytics_max_scroll(state, size);
    let half = (ui::analytics_rows(state, size) / 2).max(1);
    let before = state.analytics.scroll;
    let current = before.min(max);
    state.analytics.scroll = match action {
        Action::MoveDown => current.saturating_add(1).min(max),
        Action::MoveUp => current.saturating_sub(1),
        Action::HalfPageDown => current.saturating_add(half).min(max),
        Action::HalfPageUp => current.saturating_sub(half),
        Action::MoveToTop => 0,
        Action::MoveToBottom => max,
        _ => current,
    };
    state.analytics.scroll != before
}
