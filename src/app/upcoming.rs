//! The weeks Upcoming plans: which day it starts on, moved a week at a time.

use super::State;

/// Whether Upcoming is on screen, so `]` and `[` have weeks to move through.
pub fn can_move_week(_state: &State) -> bool {
    false
}

/// Moves the first day Upcoming shows by `weeks`; whether the screen changed.
pub(crate) fn move_week(_state: &mut State, _weeks: i8) -> bool {
    false
}
