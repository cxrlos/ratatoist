//! The action registry and the keymap built from it. Key dispatch, chords,
//! the which-key popup, the bottom bar, the cheatsheet, the palette and the
//! config all read bindings from [`ACTIONS`]; no key is bound anywhere else.

mod key;
mod keymap;
mod reference;
mod registry;

pub use key::{Key, KeySequence, ParseKeyError};
pub use keymap::{Change, Keymap, Override, Resolution, Target};
pub use reference::keymap_reference;
pub use registry::{
    ACTIONS, ActionSpec, Availability, Group, Hint, HintRow, OverlayKind, Preset, STANDARD, by_id,
    spec,
};

use crate::app::{Pane, Screen, State};

/// Where a binding applies. Several contexts are active at once, most
/// specific first, and the first one that binds a key wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    /// Everywhere outside an overlay.
    Global,
    /// A task list: Inbox, Today, Upcoming, or a list opened from Projects
    /// or Labels.
    List,
    /// A task's detail.
    Detail,
    /// The Projects and Filters & labels screens.
    Browse,
    /// The Projects screen, ahead of [`Context::Browse`] there.
    Projects,
    /// The Upcoming list, ahead of [`Context::List`] there.
    Upcoming,
    /// A task list with marked tasks, ahead of [`Context::Upcoming`] and
    /// [`Context::List`] there.
    Selection,
    /// Triage, which takes the screen while it lasts.
    Triage,
    /// The Analytics screen.
    Analytics,
    /// An overlay such as the cheatsheet, which takes every key.
    Overlay,
}

impl Context {
    pub const ALL: [Context; 10] = [
        Context::Global,
        Context::List,
        Context::Detail,
        Context::Browse,
        Context::Projects,
        Context::Upcoming,
        Context::Selection,
        Context::Triage,
        Context::Analytics,
        Context::Overlay,
    ];

    /// The name of its table in `config.toml`, as in `[keys.list]`.
    pub fn name(self) -> &'static str {
        match self {
            Context::Global => "global",
            Context::List => "list",
            Context::Detail => "detail",
            Context::Browse => "browse",
            Context::Projects => "projects",
            Context::Upcoming => "upcoming",
            Context::Selection => "selection",
            Context::Triage => "triage",
            Context::Analytics => "analytics",
            Context::Overlay => "overlay",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Context::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The heading of its table in the keymap reference, and of the
    /// cheatsheet pane of its own keys.
    pub fn title(self) -> &'static str {
        match self {
            Context::Global => "Everywhere",
            Context::List => "Task list",
            Context::Detail => "Task detail",
            Context::Browse => "Projects and Filters & labels",
            Context::Projects => "Projects",
            Context::Upcoming => "Upcoming",
            Context::Selection => "Selected tasks",
            Context::Triage => "Triage",
            Context::Analytics => "Analytics",
            Context::Overlay => "Overlays",
        }
    }
}

/// The contexts taking keys now, most specific first. An open which-key
/// popup is ignored: it only waits for the rest of a chord from below it.
pub fn active_contexts(state: &State) -> Vec<Context> {
    match active_overlay(state) {
        Some(_) => vec![Context::Overlay],
        None => screen_contexts(state),
    }
}

/// The kind of the overlay that takes keys now, under any which-key popup.
pub fn active_overlay(state: &State) -> Option<OverlayKind> {
    state.modals.iter().rev().find_map(OverlayKind::of)
}

/// The contexts of the screen and its focused pane under any overlay.
/// While the first sync runs, or when the tasks cannot load, only the keys
/// that apply everywhere. Triage takes the screen while it lasts; marked
/// tasks put [`Context::Selection`] first on a task list.
pub fn screen_contexts(state: &State) -> Vec<Context> {
    if state.loading || state.load_error.is_some() {
        return vec![Context::Global];
    }
    if state.triage.is_some() {
        return vec![Context::Triage, Context::Global];
    }
    if state.screen == Screen::Analytics {
        return vec![Context::Analytics, Context::Global];
    }
    let mut contexts = match (state.screen, state.active_pane) {
        (_, Pane::Detail) => vec![Context::Detail, Context::Global],
        (Screen::Projects, Pane::Browse) => {
            vec![Context::Projects, Context::Browse, Context::Global]
        }
        (_, Pane::Browse) => vec![Context::Browse, Context::Global],
        (Screen::Upcoming, Pane::Tasks) => {
            vec![Context::Upcoming, Context::List, Context::Global]
        }
        (_, Pane::Tasks) => vec![Context::List, Context::Global],
    };
    if state.active_pane == Pane::Tasks && !state.selection.is_empty() {
        contexts.insert(0, Context::Selection);
    }
    contexts
}
