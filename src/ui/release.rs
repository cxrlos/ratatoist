//! The release notice in the tab row.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Span;

use super::{style, text};
use crate::app::State;

/// What the notice says, with the gap after it, when a newer release is
/// known.
pub(super) fn notice_text(state: &State) -> Option<String> {
    state
        .release
        .notice()
        .map(|version| format!("v{version} available  "))
}

/// The release notice, muted, between the tabs, `tabs_width` wide, and the
/// sync indicator, `indicator_width` wide. It wins over the full tab
/// titles, which shrink to their keys to make room for it, and is left out
/// only when it does not fit beside even those.
pub fn render_release_notice(
    state: &State,
    frame: &mut Frame,
    area: Rect,
    tabs_width: u16,
    indicator_width: u16,
) {
    let Some(text) = notice_text(state) else {
        return;
    };
    let width = u16::try_from(text::width(&text)).unwrap_or(u16::MAX);
    let taken = tabs_width.saturating_add(indicator_width);
    if taken.saturating_add(width).saturating_add(1) > area.width {
        return;
    }
    let left = area.width - indicator_width - width;
    let notice = Rect {
        x: area.x.saturating_add(left),
        width,
        ..area
    };
    frame.render_widget(Span::styled(text, style::muted(state.theme())), notice);
}
