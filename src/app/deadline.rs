//! Setting and clearing a task's deadline.

use super::State;

/// Opens the deadline prompt of the focused task; whether it opened.
pub(crate) fn open(_state: &mut State) -> bool {
    false
}
