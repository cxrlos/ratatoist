//! The Analytics screen's body.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Block;

use super::{style, text};
use crate::app::{Screen, State};

/// Draws the Analytics screen in `area`.
pub fn render(state: &State, frame: &mut Frame, area: Rect) {
    let theme = state.theme();
    let block = Block::bordered()
        .border_style(style::border(theme))
        .title(Screen::Analytics.title());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    text::draw(
        frame,
        Line::styled("Analytics comes in this release.", style::muted(theme)),
        inner,
    );
}
