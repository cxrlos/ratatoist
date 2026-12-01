//! One-key reschedules of the focused task, and moving every overdue task
//! to today in one flush.

use super::{Effect, RescheduleTo, State};

/// Whether the focused task can be rescheduled now.
pub fn can_reschedule(_state: &State) -> bool {
    false
}

/// Moves the focused task's due date to `to`; whether the screen changed.
pub(crate) fn reschedule(
    _state: &mut State,
    _to: RescheduleTo,
    _effects: &mut Vec<Effect>,
) -> bool {
    false
}

/// Whether any open task is overdue.
pub fn can_postpone_overdue(_state: &State) -> bool {
    false
}

/// Moves every overdue open task to today; whether the screen changed.
pub(crate) fn postpone_overdue(_state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    false
}
