//! Triage: stepping through a task list one task at a time, on a screen of
//! its own.

use super::State;

/// A triage under way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Triage {}

/// Whether `T` can start triage on the list on screen.
pub fn can_start_triage(_state: &State) -> bool {
    false
}

/// Whether triage has a task to step to.
pub fn can_step(_state: &State) -> bool {
    false
}

/// Starts triage on the list on screen; whether anything changed.
pub(crate) fn start(_state: &mut State) -> bool {
    false
}

/// Steps to the next task, or back to the one before; whether anything
/// changed.
pub(crate) fn step(_state: &mut State, _forward: bool) -> bool {
    false
}

/// Leaves triage back to its list; whether anything changed.
pub(crate) fn leave(_state: &mut State) -> bool {
    false
}
