//! The overlay of a project's activity log.

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::{ActivityOverlay, State};

const MAX_WIDTH: u16 = 80;

/// Draws the activity overlay centred in `body`.
pub fn render(state: &State, _overlay: &ActivityOverlay, frame: &mut Frame, body: Rect) {
    let popup = super::centered(body, body.width.min(MAX_WIDTH), body.height);
    super::clear_popup(frame, popup);
    frame.render_widget(super::popup_block(state).title(" Activity "), popup);
}
