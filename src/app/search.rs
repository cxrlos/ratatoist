//! Searching the content and description of the loaded tasks, with no
//! request to Todoist.

use super::State;

/// An open search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {}

/// Opens the search; whether the screen changed.
pub(crate) fn open(_state: &mut State) -> bool {
    false
}

/// Whether the open search can take in the completed tasks, or leave them.
pub fn can_toggle_completed(_state: &State) -> bool {
    false
}

pub(crate) fn toggle_completed(_state: &mut State) -> bool {
    false
}
