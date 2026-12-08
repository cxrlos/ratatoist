//! Triage's card: one task of the list, full width, with its detail and the
//! progress row under it, or the end card with the tally once past the
//! last task.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::list::{self, Focus};
use super::{detail, style, text};
use crate::app::{State, Triage, triage_card_task, triage_tally};

/// The cells of the progress bar.
const BAR_CELLS: usize = 20;
/// A task behind the card, and one still to come.
const DONE: &str = "▰";
const LEFT: &str = "▱";

/// Draws the card of the triage under way in `area`, the whole body.
pub fn render(state: &State, frame: &mut Frame, area: Rect) {
    let Some(triage) = &state.triage else {
        return;
    };
    let theme = state.theme();
    let block = list::pane_block(title(triage), area, Focus::Focused, theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [card_area, _, progress_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    text::draw(frame, progress(state, triage), progress_area);

    let task = triage_card_task(state);
    let Some(task) = task.filter(|_| !triage.is_done()) else {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let done = Line::styled(format!("All {} triaged", triage.len()), bold);
        text::draw(frame, done, card_area);
        return;
    };
    let editing = list::prompt_in_place(state, area.width);
    let (lines, input) = detail::lines(state, task, card_area.width, editing);
    let height = usize::from(card_area.height);
    // The prompt's line and the hint under it stay in view.
    let scroll = input.map_or(0, |row| (row + 2).saturating_sub(height).min(row));
    let shown: Vec<Line> = lines.into_iter().skip(scroll).collect();
    frame.render_widget(Paragraph::new(shown), card_area);
}

/// `Triage Inbox · 3 of 17`, the place past the last task counting as the
/// last.
fn title(triage: &Triage) -> String {
    let place = triage.position().min(triage.len());
    format!("Triage {} · {place} of {}", triage.title(), triage.len())
}

/// The progress row: a bar of the tasks behind the card, then the place
/// and the tally, as `▰▰▱▱  3 of 17 · 1 completed · 1 moved · 0 skipped`.
fn progress(state: &State, triage: &Triage) -> Line<'static> {
    let theme = state.theme();
    let total = triage.len().max(1);
    let behind = (triage.position() - 1).min(total);
    let filled = (behind * BAR_CELLS).div_ceil(total).min(BAR_CELLS);
    let tally = triage_tally(state);
    let place = triage.position().min(triage.len());
    let words = format!(
        "  {place} of {} · {} completed · {} moved · {} skipped",
        triage.len(),
        tally.completed,
        tally.moved,
        tally.skipped,
    );
    Line::from(vec![
        Span::styled(DONE.repeat(filled), style::accent(theme)),
        Span::styled(LEFT.repeat(BAR_CELLS - filled), style::muted(theme)),
        Span::styled(words, style::muted(theme)),
    ])
}
