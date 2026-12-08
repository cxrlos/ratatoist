//! The event-driven core: [`State`] in, [`Event`]s applied by [`update`],
//! [`Effect`]s out. [`App`] owns the state and the terminal and redraws only
//! when an event changed the screen.

mod action;
mod activity;
mod analytics;
mod browse;
mod compose;
mod confirm;
mod date_input;
mod deadline;
mod effect;
mod event;
mod failure;
mod filters;
mod live;
mod modal;
mod move_task;
mod palette;
mod picker;
mod prompt;
mod quick_add;
mod release;
mod reminders;
mod reschedule;
mod search;
mod selection;
mod settings;
mod state;
mod store;
mod sync;
mod task_labels;
mod text_field;
mod triage;
mod undo;
mod upcoming;
mod update;
mod view;
mod web;

pub use action::{Action, CopyWhat, Editable, RescheduleTo};
pub use activity::{
    ActivityLog, ActivityOverlay, ActivityState, can_load_older_activity, can_show_activity,
    on_screen as activity_on_screen, plan_activity_days, plan_has_activity,
};
pub use analytics::AnalyticsState;
pub use browse::{FilterRow, LabelRow, LabelsItem, LabelsRow, TreeItem, TreeRow};
pub use compose::Writing;
pub use confirm::{Confirm, Confirmed};
pub use effect::Effect;
pub use event::{CopyFailure, Event};
pub use failure::{ERROR_LOG_CAP, ErrorKind, ErrorLog, Failure, LoadError};
pub use filters::{FilterList, FilterPart, FilterRuns, can_query_filter, split_query};
pub use live::{LIVE_DEBOUNCE, LiveLink, POLL_INTERVAL};
pub use modal::Modal;
pub use move_task::Destination;
pub use palette::{
    Palette, PaletteEntry, palette_can_step_down, palette_has_selection, palette_highlight,
    palette_matches,
};
pub use picker::{Choice, Entry, Picker, PickerKind, can_toggle_entry, open_picker};
pub use prompt::{Prompt, PromptField, open_prompt};
pub use quick_add::{
    Completion, MAX_COMPLETIONS, Named, Parsed as QuickAddParse, Preview, QuickAdd,
    can_accept_completion, completions, escape as escape_name, highlight as completion_highlight,
    is_being_added, parse as parse_quick_add, preview,
};
pub use release::ReleaseState;
pub use reminders::can_edit_reminders;
pub use reschedule::{can_postpone_overdue, can_reschedule};
pub use search::{Excerpt, Search, SearchGroup, SearchHit, can_toggle_completed, search_results};
pub use selection::{Selection, can_clear_selection, can_start_selection, can_toggle_mark};
pub(crate) use settings::apply as apply_settings;
pub use settings::{
    OldSettings, SECTIONS, SETTINGS, SettingRow, Settings, Source, can_edit_config, section_of,
    why_not_editable,
};
pub use state::{
    COUNTED_FILTERS, DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_UPCOMING_DAYS, DEFAULT_WIDE_LAYOUT_COLUMNS,
    Indicator, ListFilter, OverviewStats, Pane, Screen, Sort, State, SyncHealth, UserRecord,
};
pub use store::{Keyed, Merged, Stamped, Store, Table};
pub use sync::command_request;
pub use sync::{OptimisticOp, QueuedWrite};
pub use text_field::TextField;
pub use triage::{
    Tally, Triage, can_start_triage, can_step as can_step_triage,
    can_step_back as can_step_back_triage, card_task as triage_card_task, tally as triage_tally,
};
pub use undo::can_undo;
pub use upcoming::can_move_week;
pub use update::{Update, perform, update};
pub use view::{Group, GroupKind, ListRow};
pub use web::{can_open_in_browser, markdown_link, project_url, task_url};

use ratatui::Terminal;
use ratatui::backend::Backend;

use crate::ui;

pub struct App<B: Backend> {
    state: State,
    terminal: Terminal<B>,
    frames_drawn: u64,
}

impl<B: Backend> App<B> {
    /// Builds the app on `backend` showing `state`, and draws the first frame.
    /// The terminal reports a resize only when its size changes, so the
    /// starting size is read here.
    pub fn new(backend: B, mut state: State) -> Result<Self, B::Error> {
        let terminal = Terminal::new(backend)?;
        if state.viewport.is_none() {
            state.viewport = Some(terminal.size()?);
        }
        let mut app = Self {
            state,
            terminal,
            frames_drawn: 0,
        };
        app.draw()?;
        Ok(app)
    }

    /// Applies `event`, redraws if the screen changed, and returns the
    /// effects the runtime must carry out.
    pub fn handle(&mut self, event: Event) -> Result<Vec<Effect>, B::Error> {
        let Update { redraw, effects } = update(&mut self.state, event);
        if redraw {
            self.draw()?;
        }
        Ok(effects)
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// How many frames have been drawn, so tests can assert that an event
    /// that changes nothing does not redraw.
    pub fn frames_drawn(&self) -> u64 {
        self.frames_drawn
    }

    pub fn backend(&self) -> &B {
        self.terminal.backend()
    }

    /// Draws the whole screen again, as after another program drew over it.
    /// Clears and forgets the last frame as `Terminal::clear` does, through
    /// `resize`, then draws as a resize to the current size does.
    pub fn redraw_all(&mut self) -> Result<(), B::Error> {
        let size = self.terminal.size()?;
        self.terminal
            .resize(ratatui::layout::Rect::new(0, 0, size.width, size.height))?;
        self.handle(Event::Resize {
            width: size.width,
            height: size.height,
        })?;
        Ok(())
    }

    fn draw(&mut self) -> Result<(), B::Error> {
        let state = &self.state;
        self.terminal.draw(|frame| ui::draw(frame, state))?;
        self.frames_drawn += 1;
        Ok(())
    }
}
