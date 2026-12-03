//! The settings overlay: each `config.toml` key with its value in force and
//! where it came from, section by section, with the config's warnings under
//! the section they are about.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::{style, text};
use crate::app::{Action, SECTIONS, SETTINGS, State, section_of, why_not_editable};
use crate::keys;

const MAX_WIDTH: u16 = 80;
/// The key column, wide enough for `wide-layout-columns`.
const KEY_WIDTH: usize = 21;
/// Before a key and before each row of a warning.
const INDENT: &str = "   ";

/// Draws the overlay centred in `body`, scrolled down by `scroll` rows (no
/// further than its last row).
pub fn render(state: &State, scroll: u16, frame: &mut Frame, body: Rect) {
    let width = body.width.min(MAX_WIDTH);
    let lines = lines(state, width);
    let popup = popup(body, width, &lines);
    let scroll = scroll.min(hidden_rows(popup, &lines));
    let block = super::popup_block(state)
        .title(" Settings ")
        .title_bottom(keys_hint(state));
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).block(block).scroll((scroll, 0)),
        popup,
    );
}

/// How many rows of the overlay do not fit in `body`.
pub fn max_scroll(state: &State, body: Rect) -> u16 {
    let width = body.width.min(MAX_WIDTH);
    let lines = lines(state, width);
    hidden_rows(popup(body, width, &lines), &lines)
}

fn hidden_rows(popup: Rect, lines: &[Line]) -> u16 {
    u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_sub(popup.height.saturating_sub(2))
}

fn popup(body: Rect, width: u16, lines: &[Line]) -> Rect {
    let height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    super::centered(body, width, height)
}

/// The keys that edit, scroll and close the overlay, as its bottom border
/// shows them; editing only where it can run.
fn keys_hint(state: &State) -> Line<'static> {
    let contexts = keys::active_contexts(state);
    let first = |action| {
        state
            .keymap
            .keys_for(action, &contexts)
            .first()
            .map(ToString::to_string)
    };
    let theme = state.theme();
    let mut spans = Vec::new();
    let mut part = |keys: String, label: &str| {
        spans.push(Span::styled(format!(" {keys}"), style::accent(theme)));
        spans.push(Span::styled(format!(" {label} "), style::muted(theme)));
    };
    if why_not_editable(state).is_none()
        && let Some(edit) = first(Action::EditConfig)
    {
        part(edit, "edit config.toml");
    }
    match (first(Action::ScrollDown), first(Action::ScrollUp)) {
        (Some(down), Some(up)) => part(format!("{down}/{up}"), "scroll"),
        (Some(key), None) | (None, Some(key)) => part(key, "scroll"),
        (None, None) => {}
    }
    if let Some(close) = first(Action::Close) {
        part(close, "close");
    }
    Line::from(spans)
}

fn lines(state: &State, width: u16) -> Vec<Line<'static>> {
    let theme = state.theme();
    let muted = style::muted(theme);
    // The border and a space inside each side.
    let room = usize::from(width.saturating_sub(4));
    let config = &state.settings.config;
    let mut lines = Vec::new();
    let place = match (why_not_editable(state), &state.settings.dir) {
        (Some(why), _) => why.to_owned(),
        (None, Some(dir)) => dir.join(crate::config::FILE).display().to_string(),
        (None, None) => String::new(),
    };
    lines.extend(indented(&place, room, " ", muted));
    let sectioned: Vec<(Option<&str>, &str)> = config
        .warnings
        .iter()
        .map(|warning| (section_of(warning, &config.tables), warning.as_str()))
        .collect();
    for section in SECTIONS {
        lines.push(Line::default());
        lines.push(Line::styled(
            format!(" [{section}]"),
            Style::new().add_modifier(Modifier::BOLD),
        ));
        for row in SETTINGS.iter().filter(|row| row.section == section) {
            let key = text::fit(row.key, KEY_WIDTH);
            let value_room = room.saturating_sub(KEY_WIDTH + 2 + text::width(INDENT));
            let source = (row.source)(state).label();
            let value = text::fit(
                &(row.value)(state),
                value_room.saturating_sub(text::width(source) + 2),
            );
            let gap = value_room
                .saturating_sub(text::width(&value) + text::width(source))
                .max(2);
            lines.push(Line::from(vec![
                Span::raw(format!("{INDENT}{key:KEY_WIDTH$}  ")),
                Span::raw(value),
                Span::raw(" ".repeat(gap)),
                Span::styled(source.to_owned(), muted),
            ]));
        }
        for (_, warning) in sectioned.iter().filter(|(of, _)| *of == Some(section)) {
            lines.extend(indented(warning, room, INDENT, style::error(theme)));
        }
    }
    let others: Vec<&str> = sectioned
        .iter()
        .filter(|(of, _)| of.is_none())
        .map(|(_, warning)| *warning)
        .collect();
    if !others.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled(
            " The file",
            Style::new().add_modifier(Modifier::BOLD),
        ));
        for warning in others {
            lines.extend(indented(warning, room, INDENT, style::error(theme)));
        }
    }
    lines
}

/// `paragraph` wrapped to `room` cells, each row after `indent`.
fn indented(paragraph: &str, room: usize, indent: &str, style: Style) -> Vec<Line<'static>> {
    let wrap_room = room.saturating_sub(text::width(indent)).max(1);
    super::wrap(paragraph, wrap_room)
        .into_iter()
        .map(|row| Line::styled(format!("{indent}{row}"), style))
        .collect()
}
