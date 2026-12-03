use super::activity::ActivityOverlay;
use super::confirm::Confirm;
use super::palette::Palette;
use super::picker::Picker;
use super::prompt::Prompt;
use super::quick_add::QuickAdd;
use super::search::Search;
use crate::keys::Key;

/// One overlay over the main screen. [`super::State::modals`] keeps them as
/// a stack: the top one takes keys and is the one drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    /// Every action and its keys for the context below, scrolled down by
    /// `scroll` rows when it is taller than the body.
    Cheatsheet { scroll: u16 },
    /// The keys that can follow `prefix`, the start of a chord.
    WhichKey { prefix: Vec<Key> },
    /// Find an action, a loaded task or a project by typing.
    Palette(Palette),
    /// Choose one value from a list, or mark several in multi-select mode.
    Picker(Picker),
    /// A question to answer before unsent changes are discarded.
    Confirm(Confirm),
    /// The messages log, newest first, scrolled down by `scroll` rows.
    Messages { scroll: u16 },
    /// The one-line prompt for a field of a task or a new reminder.
    Prompt(Prompt),
    /// The search over the loaded tasks.
    Search(Search),
    /// The settings in force, scrolled down by `scroll` rows.
    Settings { scroll: u16 },
    /// The quick-add line.
    QuickAdd(QuickAdd),
    /// A project's activity log.
    Activity(ActivityOverlay),
}
