//! Marked tasks: several tasks of a list chosen with `V`, which the task
//! edits then change together.

use super::State;

/// The tasks marked on the list on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {}

impl Selection {
    /// Whether no task is marked.
    pub fn is_empty(&self) -> bool {
        true
    }
}

/// Whether `V` can mark the focused task and start selecting.
pub fn can_start_selection(_state: &State) -> bool {
    false
}

/// Whether the focused task can be marked or unmarked.
pub fn can_toggle_mark(_state: &State) -> bool {
    false
}

/// Whether any mark can be cleared.
pub fn can_clear_selection(_state: &State) -> bool {
    false
}

/// Marks the focused task and starts selecting; whether anything changed.
pub(crate) fn start(_state: &mut State) -> bool {
    false
}

/// Marks or unmarks the focused task; whether anything changed.
pub(crate) fn toggle_mark(_state: &mut State) -> bool {
    false
}

/// Unmarks every task; whether anything changed.
pub(crate) fn clear(_state: &mut State) -> bool {
    false
}
