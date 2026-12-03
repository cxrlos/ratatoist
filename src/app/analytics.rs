//! The Analytics screen: karma, goals, streaks and completion history.

use super::{Action, State};
use crate::todoist::ClientError;
use crate::todoist::model::CompletedStats;

/// What the Analytics screen has loaded and how far it is scrolled.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnalyticsState {}

/// Takes the answer to `Effect::FetchStats`; whether anything changed.
pub(crate) fn stats_loaded(
    _state: &mut State,
    _result: Result<Box<CompletedStats>, ClientError>,
) -> bool {
    false
}

/// Scrolls the Analytics screen by the move `action`; whether it moved.
pub(crate) fn scroll(_state: &mut State, _action: Action) -> bool {
    false
}
