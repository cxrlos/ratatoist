//! The activity log of a task or a project: what changed and who changed
//! it.

use super::{Effect, State};
use crate::todoist::{ActivityPage, ActivityQuery, ClientError};

/// The overlay `A` opens on a project's activity, scrolled down by
/// `scroll` rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityOverlay {
    pub project_id: String,
    pub scroll: u16,
}

/// The activity loaded this session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActivityState {}

/// Whether `A` can open the focused project's activity.
pub fn can_show_activity(_state: &State) -> bool {
    false
}

/// Whether an older page of the activity on screen can load.
pub fn can_load_older_activity(_state: &State) -> bool {
    false
}

/// Opens the focused project's activity; whether anything changed.
pub(crate) fn show(_state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    false
}

/// Loads the next page of the activity on screen; whether anything
/// changed.
pub(crate) fn load_older(_state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    false
}

/// Takes the answer to `Effect::FetchActivity`; whether anything changed.
pub(crate) fn loaded(
    _state: &mut State,
    _query: ActivityQuery,
    _result: Result<ActivityPage, ClientError>,
) -> bool {
    false
}

/// Scrolls the activity overlay on top by `step` rows; whether it moved.
pub(crate) fn scroll(_state: &mut State, _step: isize) -> bool {
    false
}
