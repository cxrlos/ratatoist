//! The session's undo stack: each write Todoist accepted, with the
//! commands that reverse it.

use super::{Effect, State};

/// Whether `u` has a settled write to reverse.
pub fn can_undo(_state: &State) -> bool {
    false
}

/// Sends the inverse of the newest write; whether the screen changed.
pub(crate) fn undo(_state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    false
}
