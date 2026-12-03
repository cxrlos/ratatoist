//! Filter lists: a saved filter or a query typed after `F`, run by Todoist
//! and listed as tasks.

use super::{Effect, State};
use crate::todoist::ClientError;
use crate::todoist::model::Task;

/// The filter list on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterList {}

/// Whether `F` can open the filter query prompt.
pub fn can_query_filter(_state: &State) -> bool {
    false
}

/// Opens the prompt for a filter query; whether anything changed.
pub(crate) fn query(_state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    false
}

/// Runs the filter query `text` typed in the prompt.
pub(crate) fn submit(_state: &mut State, _text: &str, _effects: &mut Vec<Effect>) {}

/// Takes the answer to part `part` of run `seq` of a filter list; whether
/// anything changed.
pub(crate) fn results_loaded(
    _state: &mut State,
    _seq: u64,
    _part: usize,
    _result: Result<Vec<Task>, ClientError>,
) -> bool {
    false
}
