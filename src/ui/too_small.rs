//! What a terminal smaller than [`MIN_COLUMNS`] by [`MIN_ROWS`] shows in
//! place of everything else: why, centred, and the quit key on the last row,
//! or the close key while an overlay takes the keys.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use super::{MIN_COLUMNS, MIN_ROWS, hints, style, text};
use crate::app::{Action, State};

/// Draws the too-small screen over all of `area`.
pub fn render(state: &State, frame: &mut Frame, area: Rect) {
    let theme = state.theme();
    let room = usize::from(area.width);
    let [message_area, quit_area] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let lines = vec![
        Line::styled(text::fit("Terminal too small", room), style::error(theme)),
        Line::styled(
            text::fit(
                &format!(
                    "{MIN_COLUMNS}x{MIN_ROWS} needed, now {}x{}",
                    area.width, area.height
                ),
                room,
            ),
            style::muted(theme),
        ),
    ];
    let shown = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .min(message_area.height);
    let [_, message_area, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(shown),
        Constraint::Fill(1),
    ])
    .areas(message_area);
    frame.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        message_area,
    );
    let way_out = [Action::Quit, Action::Close]
        .into_iter()
        .map(|action| hints::action_line(state, action))
        .find(|line| !line.spans.is_empty())
        .unwrap_or_default();
    let quit = text::fit_line(way_out, room);
    frame.render_widget(Paragraph::new(quit).alignment(Alignment::Center), quit_area);
}
