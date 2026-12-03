//! The weeks Upcoming plans: which day it starts on, moved a week at a time.

use jiff::ToSpan;
use jiff::civil::Date;

use super::State;
use super::state::Screen;

/// Whether Upcoming is on screen, so `]` and `[` have weeks to move through.
pub fn can_move_week(state: &State) -> bool {
    state.screen == Screen::Upcoming
}

/// Moves the first day Upcoming shows by `weeks`, never before today, and
/// focuses its first task; whether the screen changed.
pub(crate) fn move_week(state: &mut State, weeks: i8) -> bool {
    let week = state.upcoming_week.saturating_add_signed(i16::from(weeks));
    if week == state.upcoming_week || first_day_of(state.today, week).is_none() {
        return false;
    }
    state.upcoming_week = week;
    state.selected_task = 0;
    state.detail_scroll = 0;
    true
}

/// The days Upcoming shows, from its first day on, `[ui] upcoming-days`
/// of them.
pub(crate) fn days(state: &State) -> Vec<Date> {
    let Some(first) = first_day_of(state.today, state.upcoming_week) else {
        return Vec::new();
    };
    (0..i64::from(state.upcoming_days.max(1)))
        .map_while(|offset| first.checked_add(offset.days()).ok())
        .collect()
}

/// The day `week` weeks after `today`.
fn first_day_of(today: Date, week: u16) -> Option<Date> {
    today.checked_add((i64::from(week) * 7).days()).ok()
}
