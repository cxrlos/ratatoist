//! The settings in force, where each came from, and `config.toml` opened
//! in `$EDITOR` to change them.

use super::{Effect, State};

/// Opens the settings overlay; whether the screen changed.
pub(crate) fn open(_state: &mut State) -> bool {
    false
}

/// Whether `config.toml` can be opened in the editor now.
pub fn can_edit_config(_state: &State) -> bool {
    false
}

pub(crate) fn edit_config(_state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    false
}
