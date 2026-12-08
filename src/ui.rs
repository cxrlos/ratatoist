//! Rendering: a pure function of [`State`].

mod activity;
mod analytics;
pub mod browse;
pub mod cheatsheet;
pub mod confirm;
pub mod dates;
pub mod detail;
mod error;
pub mod hints;
pub mod icons;
pub mod list;
mod markdown;
mod messages;
pub mod palette;
pub mod picker;
pub mod prompt;
mod quick_add;
pub mod release;
mod search;
mod settings;
pub mod style;
pub mod text;
pub mod theme;
mod too_small;
mod triage;
mod upcoming;
pub mod which_key;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect, Size};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{Action, Modal, Pane, Screen, State};
use crate::keys::{self, Context};

/// The most rows the notice above the bottom bar takes.
pub const MAX_NOTICE_ROWS: usize = 3;

/// Draws the whole screen from `state`: the tab row, the current screen's
/// body, the notice, the overlays over the body, then the bottom bar. Below
/// [`MIN_COLUMNS`] by [`MIN_ROWS`] it draws only the too-small screen.
pub fn draw(frame: &mut Frame, state: &State) {
    let theme = state.theme();
    let area = frame.area();
    frame.buffer_mut().set_style(area, style::base(theme));
    if area.width < MIN_COLUMNS || area.height < MIN_ROWS {
        too_small::render(state, frame, area);
        return;
    }
    let notice = notice_rows(state, area.width);
    let [tabs_area, body_area, notice_area, bar_area] = areas(area, notice.len());

    let titles = tab_titles(state, tabs_area.width);
    let tabs_width = titles_width(&titles);
    let tabs = text::fit_line(tab_line(state, titles), usize::from(tabs_area.width));
    frame.render_widget(Paragraph::new(tabs).style(style::muted(theme)), tabs_area);
    let indicator_width = render_sync_indicator(state, frame, tabs_area, tabs_width);
    release::render_release_notice(state, frame, tabs_area, tabs_width, indicator_width);
    render_body(state, frame, body_area);
    frame.render_widget(Paragraph::new(notice), notice_area);

    for modal in &state.modals {
        match modal {
            Modal::Picker(picker) => picker::render(state, picker, frame, body_area),
            Modal::Confirm(confirm) => confirm::render(state, confirm, frame, body_area),
            // A prompt on the task whose detail shows draws in the detail.
            Modal::Prompt(prompt) if list::prompt_in_place(state, body_area.width).is_none() => {
                prompt::render(state, prompt, frame, body_area);
            }
            Modal::Prompt(_) => {}
            Modal::Cheatsheet { scroll } => cheatsheet::render(state, *scroll, frame, body_area),
            Modal::WhichKey { prefix } => which_key::render(state, prefix, frame, body_area),
            Modal::Messages { scroll } => messages::render(state, *scroll, frame, body_area),
            Modal::Palette(palette) => palette::render(state, palette, frame, body_area),
            Modal::Search(search) => search::render(state, search, frame, body_area),
            Modal::Settings { scroll } => settings::render(state, *scroll, frame, body_area),
            Modal::QuickAdd(quick_add) => quick_add::render(state, quick_add, frame, body_area),
            Modal::Activity(overlay) => activity::render(state, overlay, frame, body_area),
        }
    }
    hints::render(state, frame, bar_area);
}

/// The current screen in `area`: the loading line or an error screen until
/// the tasks are in, then the screen's tree, or its task list with the
/// focused task's detail.
fn render_body(state: &State, frame: &mut Frame, area: Rect) {
    let title = state.screen.title();
    if let Some(load_error) = state.load_error {
        error::render(
            load_error,
            state.token_source,
            title,
            state.theme(),
            frame,
            area,
        );
        return;
    }
    if state.loading {
        error::render_loading(state.theme(), title, frame, area);
        return;
    }
    if state.triage.is_some() {
        triage::render(state, frame, area);
        return;
    }
    match (state.screen, state.active_pane) {
        (Screen::Analytics, _) => analytics::render(state, frame, area),
        (Screen::Labels, Pane::Browse) => browse::render_labels(state, frame, area),
        (_, Pane::Browse) => browse::render_projects(state, frame, area),
        _ => list::render(state, frame, area),
    }
}

/// Every tab's title, as [`tab_title`] has it. When they do not fit in
/// `width` beside the sync indicator and the release notice, the tabs of
/// the other screens show only their key, as `[2]`: the notice wins over
/// the full titles. When even those do not fit beside the notice, it is
/// left out and the full titles come back if they fit without it.
fn tab_titles(state: &State, width: u16) -> [String; Screen::ALL.len()] {
    let full = Screen::ALL.map(|screen| tab_title(state, screen, false));
    let short = Screen::ALL.map(|screen| tab_title(state, screen, screen != state.screen));
    let indicator = state
        .indicator()
        .map_or(0, |indicator| text::width(&indicator.text) + 2);
    let room = usize::from(width).saturating_sub(indicator);
    let fits = |titles: &[String], room: usize| usize::from(titles_width(titles)) <= room;
    if let Some(notice) = release::notice_text(state) {
        let beside_notice = room.saturating_sub(text::width(&notice));
        if fits(&full, beside_notice) {
            return full;
        }
        if fits(&short, beside_notice) {
            return short;
        }
    }
    if fits(&full, room) { full } else { short }
}

/// The screen's title after the first key that shows it from here, as
/// `[1] Inbox`, or only the key when `short`, as `[1]`. The bare title if no
/// key reaches it (unbound, or shadowed by a binding of the current screen).
fn tab_title(state: &State, screen: Screen, short: bool) -> String {
    match state
        .keymap
        .keys_for(Action::ShowScreen(screen), &keys::screen_contexts(state))
        .first()
    {
        Some(key) if short => format!("[{key}]"),
        Some(key) => format!("[{key}] {}", screen.title()),
        None => screen.title().to_owned(),
    }
}

/// The tab row: each title padded by a space on both sides, the current
/// screen's accented, with a `│` between them.
fn tab_line(state: &State, titles: [String; Screen::ALL.len()]) -> Line<'static> {
    let mut spans = Vec::with_capacity(titles.len() * 4);
    for (index, (title, screen)) in titles.into_iter().zip(Screen::ALL).enumerate() {
        if index > 0 {
            spans.push(Span::raw("│"));
        }
        spans.push(Span::raw(" "));
        if screen == state.screen {
            spans.push(Span::styled(title, style::accent(state.theme())));
        } else {
            spans.push(Span::raw(title));
        }
        spans.push(Span::raw(" "));
    }
    Line::from(spans)
}

/// How wide [`tab_line`] draws `titles`: each padded by a space on both
/// sides, with a one-column divider between them.
fn titles_width(titles: &[String]) -> u16 {
    let padded: usize = titles.iter().map(|title| text::width(title) + 2).sum();
    let dividers = titles.len().saturating_sub(1);
    u16::try_from(padded + dividers).unwrap_or(u16::MAX)
}

/// The sync indicator at the right end of the tab row, muted while sync is
/// fine, live or polling, and accented when it is offline or failing.
/// Left out when it would touch the tabs. Returns how many columns it took.
fn render_sync_indicator(state: &State, frame: &mut Frame, area: Rect, tabs_width: u16) -> u16 {
    let Some(indicator) = state.indicator() else {
        return 0;
    };
    let text = format!("{} ", indicator.text);
    let width = u16::try_from(text::width(&text)).unwrap_or(u16::MAX);
    if tabs_width.saturating_add(width).saturating_add(1) > area.width {
        return 0;
    }
    let style = if indicator.alert {
        style::accent(state.theme())
    } else {
        style::muted(state.theme())
    };
    let [_, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(area);
    frame.render_widget(Span::styled(text, style), right);
    width
}

/// The fewest columns the screen is drawn in; below it, or below
/// [`MIN_ROWS`], the frame only says the terminal is too small.
pub const MIN_COLUMNS: u16 = 40;
/// The fewest rows the screen is drawn in.
pub const MIN_ROWS: u16 = 10;

/// The tab row, the body, the notice and the bottom bar, top to bottom. The
/// notice takes `notice_rows` rows, none when it is empty.
pub fn areas(area: Rect, notice_rows: usize) -> [Rect; 4] {
    let notice = notice_rows.min(MAX_NOTICE_ROWS);
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(u16::try_from(notice).unwrap_or(0)),
        Constraint::Length(hints::ROWS),
    ])
    .areas(area)
}

/// The body of a `viewport`-sized terminal: what the tab row, the notice
/// and the bottom bar leave.
pub fn body_area(state: &State, viewport: Size) -> Rect {
    let area = Rect::from((Position::ORIGIN, viewport));
    let [_, body_area, _, _] = areas(area, notice_rows(state, viewport.width).len());
    body_area
}

/// How many task rows fit in the list pane of a `viewport`-sized
/// terminal, inside its border. Page moves use it.
pub fn list_rows(state: &State, viewport: Size) -> usize {
    let area = list::panes_area(state, body_area(state, viewport));
    let (list, _) = list::panes(state, area);
    list.map_or(0, |(area, _)| usize::from(area.height.saturating_sub(2)))
}

/// Where the text of the focused task's detail goes in a
/// `viewport`-sized terminal, inside its border; `None` when the detail
/// does not show.
pub fn detail_rows(state: &State, viewport: Size) -> Option<Rect> {
    if state.active_pane == Pane::Browse {
        return None;
    }
    let area = list::panes_area(state, body_area(state, viewport));
    let (_, detail) = list::panes(state, area);
    detail.map(|(area, _)| Block::bordered().inner(area))
}

/// Where the text of triage's card goes in a `viewport`-sized terminal,
/// inside its border and above the progress row.
pub fn triage_card_rows(state: &State, viewport: Size) -> Rect {
    triage::card_area(body_area(state, viewport))
}

/// How far triage's card scrolls before its last line shows in a
/// `viewport`-sized terminal; 0 on the end card or with no triage.
pub fn triage_max_scroll(state: &State, viewport: Size) -> u16 {
    triage::max_scroll(state, body_area(state, viewport))
}

/// How many rows of the messages log do not fit in a `viewport`-sized
/// terminal, so scrolling stops at its last row.
pub fn messages_max_scroll(state: &State, viewport: Size) -> u16 {
    messages::max_scroll(state, body_area(state, viewport))
}

/// How many rows of the Analytics screen do not fit in a `viewport`-sized
/// terminal, so scrolling stops at its last row.
pub fn analytics_max_scroll(state: &State, viewport: Size) -> u16 {
    analytics::max_scroll(state, body_area(state, viewport))
}

/// How many rows of the Analytics screen show at once in a
/// `viewport`-sized terminal. Half-page moves use it.
pub fn analytics_rows(state: &State, viewport: Size) -> u16 {
    analytics::rows(body_area(state, viewport))
}

/// How many rows the activity overlay on top scrolls before its last row
/// shows, on a terminal of `viewport`; 0 when it is not on top.
pub fn activity_max_scroll(state: &State, viewport: Size) -> u16 {
    match state.top_modal() {
        Some(Modal::Activity(overlay)) => {
            activity::max_scroll(state, overlay, body_area(state, viewport))
        }
        _ => 0,
    }
}

/// How many rows the settings overlay scrolls before its last row shows,
/// on a terminal of `viewport`.
pub fn settings_max_scroll(state: &State, viewport: Size) -> u16 {
    settings::max_scroll(state, body_area(state, viewport))
}

/// The notice under the body, cut into rows of `width` cells: the newest
/// failure in the error style until the next key, or else the plain notice,
/// muted.
fn notice_rows(state: &State, width: u16) -> Vec<Line<'static>> {
    let theme = state.theme();
    if state.show_failure
        && let Some(failure) = state.failures.newest()
    {
        return notice_lines(&failure.notice(), width, style::error(theme));
    }
    state
        .notice
        .as_deref()
        .map(|notice| notice_lines(notice, width, style::muted(theme)))
        .unwrap_or_default()
}

/// `paragraph` wrapped at spaces into rows of at most `room` cells; a word
/// wider than a row is cut.
pub(crate) fn wrap(paragraph: &str, room: usize) -> Vec<String> {
    let room = room.max(1);
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in paragraph.split_whitespace() {
        let joined = if row.is_empty() {
            word.to_owned()
        } else {
            format!("{row} {word}")
        };
        if text::width(&joined) <= room || row.is_empty() {
            row = joined;
        } else {
            rows.push(std::mem::replace(&mut row, word.to_owned()));
        }
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows.into_iter().map(|row| text::fit(&row, room)).collect()
}

/// `notice` wrapped at spaces into rows of `width` cells in `style`, at most
/// [`MAX_NOTICE_ROWS`]; the last ends in `…` when the rest does not fit.
fn notice_lines(notice: &str, width: u16, style: ratatui::style::Style) -> Vec<Line<'static>> {
    let room = usize::from(width.max(1));
    let mut rows = wrap(notice, room);
    let overflow = rows.len() > MAX_NOTICE_ROWS;
    rows.truncate(MAX_NOTICE_ROWS);
    let last = rows.len().saturating_sub(1);
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let row = if overflow && index == last {
                text::fit(&format!("{row} …"), room)
            } else {
                text::fit(&row, room)
            };
            Line::styled(row, style)
        })
        .collect()
}

/// The block of a popup: its border in the theme's border colour, and the
/// theme's text and background under it, since `Clear` resets them.
pub fn popup_block(state: &State) -> Block<'static> {
    Block::bordered()
        .border_style(style::border(state.theme()))
        .style(style::base(state.theme()))
}

/// Clears `popup` for a popup to draw on. A wide character that starts
/// just left of it and spills into it is blanked too: left alone, the
/// terminal would draw its second half over the popup's left border and
/// skip the rest of that row.
pub fn clear_popup(frame: &mut Frame, popup: Rect) {
    frame.render_widget(Clear, popup);
    let Some(left) = popup.x.checked_sub(1) else {
        return;
    };
    let buffer = frame.buffer_mut();
    for y in popup.top()..popup.bottom() {
        if let Some(cell) = buffer.cell_mut(Position::new(left, y))
            && text::width(cell.symbol()) > 1
        {
            cell.set_symbol(" ");
        }
    }
}

/// A `width` by `height` box centred in `area`, shrunk to fit.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// How many rows the cheatsheet scrolls before its last row shows, on a
/// terminal of `viewport`.
pub fn cheatsheet_max_scroll(state: &State, viewport: Size) -> u16 {
    cheatsheet::max_scroll(state, body_area(state, viewport))
}

/// The bottom border of a popup: the key that closes it.
fn close_hint(state: &State) -> Line<'static> {
    match state
        .keymap
        .keys_for(Action::Close, &[Context::Overlay])
        .first()
    {
        Some(key) => Line::from(vec![
            Span::raw(" "),
            Span::styled(key.to_string(), style::accent(state.theme())),
            Span::raw(" close "),
        ]),
        None => Line::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(lines: &[Line]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn clearing_a_popup_blanks_a_wide_character_straddling_its_left_edge() {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(8, 1)).unwrap();
        terminal
            .draw(|frame| {
                text::draw(frame, "a買b", frame.area());
                clear_popup(frame, Rect::new(2, 0, 4, 1));
                text::draw(frame, "|xy|", Rect::new(2, 0, 4, 1));
            })
            .unwrap();

        let row: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert_eq!(row, "a |xy|  ");
    }

    #[test]
    fn a_notice_wraps_at_spaces() {
        let lines = notice_lines("one two three four", 9, ratatui::style::Style::new());

        assert_eq!(texts(&lines), ["one two", "three", "four"]);
    }

    #[test]
    fn a_notice_longer_than_three_rows_ends_in_an_ellipsis() {
        let lines = notice_lines("aa bb cc dd ee ff gg", 5, ratatui::style::Style::new());

        assert_eq!(texts(&lines), ["aa bb", "cc dd", "ee f…"]);
    }

    #[test]
    fn a_word_wider_than_the_row_is_cut() {
        let lines = notice_lines("abcdefgh", 4, ratatui::style::Style::new());

        assert_eq!(texts(&lines), ["abc…"]);
    }
}
