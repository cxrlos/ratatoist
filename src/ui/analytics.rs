//! The Analytics screen's body: karma, goals, streaks and completion
//! history as plain lines in one bordered block, so the view scrolls as
//! one and nothing depends on a widget's own layout. From
//! `[ui] wide-layout-columns` on, the history shows beside the rest.

use jiff::civil::{Date, Weekday};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::theme::Theme;
use super::{style, text};
use crate::analytics::{
    self, DayCount, HeatCell, Heatmap, Karma, StreakSpan, Summary, Trend, WeekCount, bar_length,
};
use crate::app::{Screen, State};

const INDENT: &str = "  ";
/// The labels of the goals and streaks rows.
const LABEL_WIDTH: usize = 16;
/// The widest the seven-day bars grow.
const MAX_BAR: usize = 40;
/// The heatmap's weekday labels and its cells, two columns each.
const DAY_LABEL_WIDTH: usize = 6;
const DAY_WIDTH: usize = 2;
const BAR: char = '▮';

/// Draws the Analytics screen in `area`.
pub fn render(state: &State, frame: &mut Frame, area: Rect) {
    let block = Block::bordered()
        .border_style(style::border(state.theme()))
        .title(Screen::Analytics.title());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let status = status(state);
    let [status_area, body] = split(inner, &status);
    let width = usize::from(status_area.width);
    frame.render_widget(Paragraph::new(fit(status, width)), status_area);
    let columns = columns(state, area, body);
    let scroll = state
        .analytics
        .scroll()
        .min(hidden_rows(&columns, body.height));
    for (lines, area) in columns {
        frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), area);
    }
}

/// How many rows of the screen do not fit in `body`.
pub fn max_scroll(state: &State, body: Rect) -> u16 {
    let [_, sections] = split(Block::bordered().inner(body), &status(state));
    hidden_rows(&columns(state, body, sections), sections.height)
}

/// How many rows of the screen show at once in `body`.
pub fn rows(body: Rect) -> u16 {
    Block::bordered().inner(body).height
}

/// The status rows on top of `inner`, then the sections under them.
fn split(inner: Rect, status: &[Line]) -> [Rect; 2] {
    let rows = u16::try_from(status.len()).unwrap_or(0);
    Layout::vertical([Constraint::Length(rows), Constraint::Fill(1)]).areas(inner)
}

fn hidden_rows(columns: &[(Vec<Line<'static>>, Rect)], height: u16) -> u16 {
    let rows = columns
        .iter()
        .map(|(lines, _)| lines.len())
        .max()
        .unwrap_or(0);
    u16::try_from(rows)
        .unwrap_or(u16::MAX)
        .saturating_sub(height)
}

fn fit(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    lines
        .into_iter()
        .map(|line| text::fit_line(line, width))
        .collect()
}

/// Why the last ask failed, or that one is in flight; nothing otherwise.
fn status(state: &State) -> Vec<Line<'static>> {
    let theme = state.theme();
    let loaded = &state.analytics;
    if let Some(failure) = loaded.error() {
        vec![
            Line::styled(
                format!(
                    "{INDENT}Could not {}: {}.",
                    failure.action,
                    failure.kind.summary()
                ),
                style::error(theme),
            ),
            Line::styled(
                format!("{INDENT}{}", failure.kind.fix()),
                style::muted(theme),
            ),
        ]
    } else if loaded.is_loading() {
        vec![Line::styled(
            format!("{INDENT}Loading analytics from Todoist…"),
            style::muted(theme),
        )]
    } else if loaded.stats().is_none() && loaded.history().is_none() {
        vec![Line::styled(
            format!("{INDENT}Nothing loaded yet."),
            style::muted(theme),
        )]
    } else {
        Vec::new()
    }
}

/// The sections' lines and where each column of them goes in `body`: one
/// column below `[ui] wide-layout-columns` (measured on the screen's
/// `area`), else karma, goals, streaks and weeks beside the days and the
/// heatmap.
fn columns(state: &State, area: Rect, body: Rect) -> Vec<(Vec<Line<'static>>, Rect)> {
    let theme = state.theme();
    let today = state.today;
    let view = View { theme, today };
    let summary = state
        .analytics
        .stats()
        .map(|stats| analytics::summary(stats, today));
    let map = state.analytics.history().map(|history| {
        analytics::heatmap(
            &history.completions,
            history.since,
            today,
            state.now.time_zone(),
        )
    });
    let wide = area.width >= state.wide_layout_columns;
    let [left_area, _, right_area] = if wide {
        Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(2),
            Constraint::Fill(1),
        ])
        .areas(body)
    } else {
        [body, Rect::default(), Rect::default()]
    };
    let mut left = Vec::new();
    if let Some(summary) = &summary {
        left.extend(view.karma(summary.karma));
        left.extend(view.goals(summary));
        left.extend(view.streaks(summary));
        if wide {
            left.extend(view.weeks(&summary.weeks));
        }
    }
    let history_column_width = if wide {
        right_area.width
    } else {
        left_area.width
    };
    let mut history = Vec::new();
    if let Some(summary) = &summary {
        history.extend(view.days(&summary.days, usize::from(history_column_width)));
        if !wide {
            history.extend(view.weeks(&summary.weeks));
        }
    }
    if let Some(map) = &map {
        history.extend(view.heatmap(map));
    }
    if !wide {
        left.extend(history);
        return vec![(fit(left, usize::from(left_area.width)), left_area)];
    }
    vec![
        (fit(left, usize::from(left_area.width)), left_area),
        (fit(history, usize::from(right_area.width)), right_area),
    ]
}

struct View<'a> {
    theme: &'a Theme,
    today: Date,
}

impl View<'_> {
    /// A blank line and the section's title.
    fn title(&self, title: &str) -> [Line<'static>; 2] {
        [
            Line::default(),
            Line::styled(format!("{INDENT}{title}"), self.theme.section_heading()),
        ]
    }

    fn row(&self, label: &str, value: Vec<Span<'static>>) -> Line<'static> {
        let mut spans = vec![Span::raw(format!("{INDENT}{INDENT}{label:LABEL_WIDTH$}"))];
        spans.extend(value);
        Line::from(spans)
    }

    fn karma(&self, karma: Option<Karma>) -> Vec<Line<'static>> {
        let mut lines = self.title("Karma").to_vec();
        let Some(karma) = karma else {
            lines.push(Line::styled(
                format!("{INDENT}{INDENT}Karma is off in Todoist"),
                style::muted(self.theme),
            ));
            return lines;
        };
        let arrow = match karma.trend {
            Trend::Up => '↑',
            Trend::Down => '↓',
            Trend::Flat => '→',
        };
        lines.push(Line::from(vec![
            Span::raw(format!("{INDENT}{INDENT}{} {arrow}", karma.score)),
            Span::styled(
                format!("  last change {}", signed(karma.last_change)),
                style::muted(self.theme),
            ),
        ]));
        lines
    }

    fn goals(&self, summary: &Summary) -> Vec<Line<'static>> {
        let goals = &summary.goals;
        let mut lines = self.title("Goals").to_vec();
        lines.push(self.row("Today", self.progress(goals.today, goals.daily_goal)));
        lines.push(self.row(
            "This week",
            self.progress(goals.this_week, goals.weekly_goal),
        ));
        if goals.vacation {
            lines.push(Line::raw(format!("{INDENT}{INDENT}Vacation mode is on")));
        }
        if !goals.ignored.is_empty() {
            let days: Vec<&str> = goals.ignored.iter().map(|&day| weekday_name(day)).collect();
            lines.push(self.row("Days off", vec![Span::raw(days.join(", "))]));
        }
        lines
    }

    fn progress(&self, done: u32, goal: u32) -> Vec<Span<'static>> {
        if goal == 0 {
            return vec![
                Span::raw(done.to_string()),
                Span::styled(", no goal", style::muted(self.theme)),
            ];
        }
        vec![Span::raw(format!("{done} of {goal}"))]
    }

    fn streaks(&self, summary: &Summary) -> Vec<Line<'static>> {
        let streaks = &summary.streaks;
        let mut lines = self.title("Streaks").to_vec();
        for (label, span, unit) in [
            ("Current daily", streaks.daily, "day"),
            ("Longest daily", streaks.longest_daily, "day"),
            ("Current weekly", streaks.weekly, "week"),
            ("Longest weekly", streaks.longest_weekly, "week"),
        ] {
            lines.push(self.row(label, self.streak(span, unit)));
        }
        lines
    }

    fn streak(&self, span: StreakSpan, unit: &str) -> Vec<Span<'static>> {
        let count = format!("{:<10}", plural(span.count, unit));
        let mut spans = vec![Span::raw(count)];
        if let Some((start, end)) = span.dates {
            spans.push(Span::styled(
                format!("{} to {}", self.date(start), self.date(end)),
                style::muted(self.theme),
            ));
        }
        spans
    }

    /// `day` as `20 Nov`, with the year when it is not this one.
    fn date(&self, day: Date) -> String {
        if day.year() == self.today.year() {
            day.strftime("%-d %b").to_string()
        } else {
            day.strftime("%-d %b %Y").to_string()
        }
    }

    /// A line per day: the weekday and date, the count and a bar scaled to
    /// the busiest day.
    fn days(&self, days: &[DayCount], width: usize) -> Vec<Line<'static>> {
        let mut lines = self.title("Last 7 days").to_vec();
        let max = days.iter().map(|day| day.completed).max().unwrap_or(0);
        let count_width = text::width(&max.to_string()).max(2);
        // Indent, `Mon 23 Nov`, a space, the count and a space; the bar
        // keeps an indent clear on its right.
        let used = 2 * text::width(INDENT) + 10 + 1 + count_width + 1;
        let room = width
            .saturating_sub(used + text::width(INDENT))
            .min(MAX_BAR);
        for day in days {
            let bar: String =
                std::iter::repeat_n(BAR, bar_length(day.completed, max, room)).collect();
            let label = Span::raw(format!(
                "{INDENT}{INDENT}{} {:>count_width$} ",
                day.day.strftime("%a %-d %b"),
                day.completed,
            ));
            let label = if day.day == self.today {
                label.style(self.theme.today_row())
            } else {
                label
            };
            lines.push(Line::from(vec![
                label,
                Span::styled(bar, style::accent(self.theme)),
            ]));
        }
        if days.is_empty() {
            lines.push(Line::styled(
                format!("{INDENT}{INDENT}No days in the stats."),
                style::muted(self.theme),
            ));
        }
        lines
    }

    /// The weeks as a sparkline, then their counts.
    fn weeks(&self, weeks: &[WeekCount]) -> Vec<Line<'static>> {
        let mut lines = self.title("4 weeks").to_vec();
        let Some(first) = weeks.first() else {
            lines.push(Line::styled(
                format!("{INDENT}{INDENT}No weeks in the stats."),
                style::muted(self.theme),
            ));
            return lines;
        };
        let mut spans = vec![Span::raw(format!("{INDENT}{INDENT}"))];
        for week in weeks {
            spans.push(match week.level {
                0 => Span::styled("·", style::muted(self.theme)),
                level => Span::styled(spark(level).to_string(), style::accent(self.theme)),
            });
        }
        let counts: Vec<String> = weeks
            .iter()
            .map(|week| week.completed.to_string())
            .collect();
        spans.push(Span::raw(format!("  {}", counts.join("  "))));
        spans.push(Span::styled(
            format!("  weeks from {}", self.date(first.from)),
            style::muted(self.theme),
        ));
        lines.push(Line::from(spans));
        lines
    }

    /// A row per weekday and a column per week, each cell shaded by how
    /// many tasks were completed that day, then the legend.
    fn heatmap(&self, map: &Heatmap) -> Vec<Line<'static>> {
        let mut lines = self.title("12 weeks").to_vec();
        let muted = style::muted(self.theme);
        let mut months = vec![' '; DAY_LABEL_WIDTH + map.weeks.len() * DAY_WIDTH];
        let mut previous = None;
        let mut free_from = 0;
        for (column, week) in map.weeks.iter().enumerate() {
            let month = week.monday.month();
            let at = DAY_LABEL_WIDTH + column * DAY_WIDTH;
            let name = week.monday.strftime("%b").to_string();
            // A month's name runs over the next week's cell; one that would
            // run into the next name or past the map is left out.
            if previous != Some(month) && at >= free_from && at + text::width(&name) <= months.len()
            {
                for (slot, c) in months.iter_mut().skip(at).zip(name.chars()) {
                    *slot = c;
                }
                free_from = at + text::width(&name) + 1;
            }
            previous = Some(month);
        }
        let months: String = months.into_iter().collect();
        lines.push(Line::styled(
            format!("{INDENT}{}", months.trim_end()),
            muted,
        ));
        for weekday in 0..7 {
            let name = map
                .weeks
                .first()
                .and_then(|week| {
                    week.monday
                        .checked_add(jiff::Span::new().days(weekday))
                        .ok()
                })
                .map_or_else(String::new, |day| day.strftime("%a").to_string());
            let mut spans = vec![Span::styled(
                format!("{INDENT}{name:DAY_LABEL_WIDTH$}"),
                muted,
            )];
            for week in &map.weeks {
                let day = week.days.get(weekday as usize).copied().flatten();
                spans.push(match day {
                    None => Span::raw(" ".repeat(DAY_WIDTH)),
                    Some(HeatCell { level: 0, .. }) => {
                        Span::styled(format!("{:<DAY_WIDTH$}", shade(0)), muted)
                    }
                    Some(cell) => Span::styled(
                        format!("{:<DAY_WIDTH$}", shade(cell.level)),
                        self.theme.success(),
                    ),
                });
            }
            lines.push(Line::from(spans));
        }
        let mut legend = vec![Span::styled(
            format!("{INDENT}{:DAY_LABEL_WIDTH$}{} none", "", shade(0)),
            muted,
        )];
        for level in &map.legend {
            legend.push(Span::raw("  "));
            legend.push(Span::styled(
                shade(level.level).to_string(),
                self.theme.success(),
            ));
            let range = if level.low == level.high {
                level.low.to_string()
            } else {
                format!("{}–{}", level.low, level.high)
            };
            legend.push(Span::styled(format!(" {range}"), muted));
        }
        lines.push(Line::from(legend));
        lines
    }
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

fn plural(count: u32, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit}")
    } else {
        format!("{count} {unit}s")
    }
}

fn signed(value: i64) -> String {
    if value > 0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

/// A week's sparkline glyph for its level, 1 to [`analytics::SPARK_LEVELS`].
fn spark(level: u8) -> char {
    match level {
        0 | 1 => '▁',
        2 => '▂',
        3 => '▃',
        4 => '▄',
        5 => '▅',
        6 => '▆',
        7 => '▇',
        _ => '█',
    }
}

/// A heatmap cell's glyph by level; each has its own shape, so the map
/// reads without colour.
fn shade(level: u8) -> char {
    match level {
        0 => '·',
        1 => '░',
        2 => '▒',
        3 => '▓',
        _ => '█',
    }
}
