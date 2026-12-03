//! The Upcoming screen: Overdue, then every day of its range under a
//! header such as `Mon 7 Dec (3)`, in the rows Today has; a task on its
//! deadline's day shows muted behind the deadline glyph, and a day with
//! nothing due says so.

use jiff::civil::Date;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::list::{Cells, Focus, highlight, project_name};
use super::{style, text};
use crate::app::State;
use crate::todoist::model::{Priority, Task};

/// What the header of `day`'s group calls it, as `Mon 7 Dec`, with today
/// and tomorrow named: `Today · Mon 23 Nov`.
pub fn day_label(day: Date, today: Date) -> String {
    let date = day.strftime("%a %-d %b").to_string();
    let name = if day == today {
        Some("Today")
    } else if today.tomorrow().ok() == Some(day) {
        Some("Tomorrow")
    } else {
        None
    };
    name.map_or_else(|| date.clone(), |name| format!("{name} · {date}"))
}

/// A task on its deadline's day: the focus or failed marker, then the
/// deadline glyph and the content, the priority and the project, all
/// muted.
pub fn render_deadline_row(
    state: &State,
    frame: &mut Frame,
    line_area: Rect,
    cells: &Cells,
    task: &Task,
    is_focused: bool,
    focus: Focus,
) {
    let theme = state.theme();
    let icons = state.icons();
    let muted = style::muted(theme);
    let areas = cells.split(line_area);
    let (Some(&marker), Some(&body), Some(&priority)) = (areas.first(), areas.get(1), areas.get(2))
    else {
        return;
    };
    if state.rollback_reason(&task.id).is_some() {
        text::draw(
            frame,
            Span::styled(icons.failed, style::error(theme)),
            marker,
        );
    } else if is_focused {
        text::draw(frame, Span::raw(icons.focus), marker);
    }
    let content = Line::from(vec![
        Span::styled(format!("{} ", icons.deadline), theme.deadline()),
        Span::styled(task.content.clone(), muted),
    ]);
    text::draw(frame, content, body);
    let level = Priority::from_api(task.priority);
    let level = format!("{} {}", icons.priority(level), level.label());
    text::draw(frame, Span::styled(level, muted), priority);
    if cells.show_project
        && let Some(&project) = areas.get(3)
    {
        let name = Span::styled(project_name(state, task).to_owned(), muted);
        text::draw(frame, name, project);
    }
    if is_focused {
        highlight(state, frame, line_area, focus);
    }
}

/// The one muted row of a day with nothing due, where a task's content
/// would start.
pub fn render_nothing_due(state: &State, frame: &mut Frame, line_area: Rect, cells: &Cells) {
    if let Some(&body) = cells.split(line_area).get(1) {
        let line = Span::styled("  nothing due", style::muted(state.theme()));
        text::draw(frame, line, body);
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::day_label;

    #[test]
    fn a_day_reads_as_weekday_day_month_with_today_and_tomorrow_named() {
        let today = date(2026, 11, 23);
        assert_eq!(day_label(today, today), "Today · Mon 23 Nov");
        assert_eq!(
            day_label(date(2026, 11, 24), today),
            "Tomorrow · Tue 24 Nov"
        );
        assert_eq!(day_label(date(2026, 12, 7), today), "Mon 7 Dec");
    }
}
