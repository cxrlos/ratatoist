//! Quick add: one line in Todoist's own syntax, previewed locally and
//! parsed by Todoist.

use super::State;

/// The open quick-add line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickAdd {}

/// Whether the quick-add line offers a completion to accept.
pub fn can_accept_completion(_state: &State) -> bool {
    false
}

pub(crate) fn accept_completion(_state: &mut State) -> bool {
    false
}
