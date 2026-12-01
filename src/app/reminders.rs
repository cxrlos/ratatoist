//! The focused task's reminders: listed, added and removed.

use super::State;

/// Whether the focused task's reminders can be opened.
pub fn can_edit_reminders(_state: &State) -> bool {
    false
}

/// Opens the reminders of the focused task; whether the screen changed.
pub(crate) fn open(_state: &mut State) -> bool {
    false
}
