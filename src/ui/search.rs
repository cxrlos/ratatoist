//! The search overlay: a query line that says whether completed tasks are
//! searched, a rule, then the matching tasks in the list's row look under
//! their project's header, a description match with its excerpt below.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::list::{self, Focus};
use super::{palette, style, text};
use crate::app::{self, Excerpt, Group, GroupKind, Search, SearchHit, State};

/// One row of the results.
enum Row<'a> {
    Header(Group),
    /// The result at this index among all the results.
    Hit(usize, SearchHit<'a>),
    Excerpt(usize, Excerpt<'a>),
}

pub fn render(state: &State, search: &Search, frame: &mut Frame, area: Rect) {
    let theme = state.theme();
    let scope = if search.completed {
        Span::styled("open + completed", style::accent(theme))
    } else {
        Span::styled("open", style::muted(theme))
    };
    let list = palette::finder(
        state,
        " Search ",
        "/",
        &search.query,
        Some(scope),
        frame,
        area,
    );
    let rows = rows(state, search);
    let count = rows
        .iter()
        .filter(|row| matches!(row, Row::Hit(..)))
        .count();
    if count == 0 {
        let none = Line::styled(" Nothing matches.", style::muted(theme));
        frame.render_widget(none, list);
        return;
    }
    let selected = app::palette_highlight(search.selected, count);
    // The highlighted result shows whole, with its excerpt.
    let last = rows
        .iter()
        .rposition(|row| match row {
            Row::Hit(index, _) | Row::Excerpt(index, _) => *index == selected,
            Row::Header(_) => false,
        })
        .unwrap_or(0);
    let offset = list::visible_offset(last, list);
    let cells = list::flat_cells(state);
    for (row_area, row) in list.rows().zip(rows.iter().skip(offset)) {
        match row {
            Row::Header(group) => text::draw(frame, list::group_line(state, group), row_area),
            Row::Hit(index, hit) => list::render_row(
                state,
                frame,
                row_area,
                &cells,
                hit.task,
                0,
                *index == selected,
                Focus::Focused,
            ),
            Row::Excerpt(index, excerpt) => {
                text::draw(frame, excerpt_line(state, excerpt, row_area), row_area);
                if *index == selected {
                    frame
                        .buffer_mut()
                        .set_style(row_area, theme.selected_item());
                }
            }
        }
    }
}

/// The results as rows: each project's header, then its results.
fn rows<'a>(state: &'a State, search: &Search) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    let mut index = 0;
    for group in app::search_results(state, search) {
        let name = state
            .store
            .projects
            .by_id(group.project_id)
            .map_or(group.project_id, |project| project.name.as_str());
        rows.push(Row::Header(Group {
            kind: GroupKind::Project(name.to_owned()),
            count: group.hits.len(),
            folded: false,
        }));
        for hit in group.hits {
            rows.push(Row::Hit(index, hit));
            if let Some(excerpt) = hit.excerpt {
                rows.push(Row::Excerpt(index, excerpt));
            }
            index += 1;
        }
    }
    rows
}

/// The matched description line, muted and lined up with the content
/// above it: whole when it fits, otherwise from the word the match starts
/// in.
fn excerpt_line(state: &State, excerpt: &Excerpt, area: Rect) -> Line<'static> {
    let indent = 2 + text::width(state.icons().check(false)) + 1;
    let room = usize::from(area.width).saturating_sub(indent + 1);
    let shown = if text::width(excerpt.line) <= room || excerpt.word_start == 0 {
        excerpt.line.to_owned()
    } else {
        format!(
            "{}{}",
            text::ELLIPSIS,
            excerpt.line.get(excerpt.word_start..).unwrap_or_default()
        )
    };
    Line::from(vec![
        Span::raw(" ".repeat(indent)),
        Span::styled(text::fit(&shown, room), style::muted(state.theme())),
    ])
}
