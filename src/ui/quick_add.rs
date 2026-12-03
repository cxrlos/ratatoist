//! The quick-add line with its preview: the line being typed, the
//! completion list under it while the cursor is in a `#`, `/` or `@`
//! token, then one row per token the line names, resolved against the
//! store. A popup over the body sized to what it shows.

use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Padding, Paragraph};

use super::{confirm, prompt, style, text};
use crate::app::{
    Action, Completion, Named, Preview, QuickAdd, State, completion_highlight, completions, preview,
};
use crate::todoist::model::Priority;

/// The widest the popup is drawn, so the preview reads as one column.
const MAX_WIDTH: u16 = 76;

/// How wide the label column of the preview is, its gap included.
const LABEL_WIDTH: usize = 13;

/// What an empty line shows under it: the tokens the syntax takes.
const SYNTAX: &str = "#project /section @label p1 {deadline} !reminder // description";

/// What the content row says after the content.
const DATES_NOTE: &str = "Todoist reads dates";

/// What a token that names nothing in the store shows after its name.
const UNKNOWN: &str = "new or unknown";

/// Draws `quick_add` centred in `area`. The keys that insert a completion,
/// add and close sit in the bottom border.
pub fn render(state: &State, quick_add: &QuickAdd, frame: &mut Frame, area: Rect) {
    let area = area.inner(Margin::new(1, 1));
    let list = completions(state);
    let mut keys = Vec::new();
    if !list.is_empty() {
        // The keymap credits a key shared with `toggle-entry` to that row,
        // which runs the completion over the line.
        let mut insert = confirm::keys(state, &[Action::AcceptCompletion], "insert");
        if insert.is_empty() {
            insert = confirm::keys(state, &[Action::ToggleEntry], "insert");
        }
        keys.push(insert);
    }
    keys.push(confirm::keys(state, &[Action::Accept], "add"));
    keys.push(confirm::keys(state, &[Action::Close], "close"));
    let bottom = Line::from(keys.concat());
    let width = area.width.min(MAX_WIDTH);
    let room = usize::from(width.saturating_sub(4).max(1));

    let theme = state.theme();
    let mut lines = vec![prompt::typed_line(state, "type a task", room)];
    if let Some(reason) = quick_add.error {
        lines.push(Line::styled(text::fit(reason, room), style::error(theme)));
    }
    let highlight = completion_highlight(quick_add, list.len());
    for (at, completion) in list.iter().enumerate() {
        lines.push(completion_line(state, completion, at == highlight, room));
    }
    if state.input.is_empty() {
        lines.push(Line::styled(text::fit(SYNTAX, room), style::muted(theme)));
    } else {
        lines.push(Line::default());
        lines.extend(preview_lines(
            state,
            &preview(state, state.input.text()),
            room,
        ));
    }

    let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
    let popup = super::centered(area, width, height);
    let edge = usize::from(popup.width.saturating_sub(2));
    let block = super::popup_block(state)
        .title(text::fit(" Quick add ", edge))
        .title_bottom(text::fit_line(bottom, edge))
        .padding(Padding::horizontal(1));
    frame.render_widget(Clear, popup);
    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

/// One completion, under the `> ` of the line: its sigil, muted, and its
/// name, the highlighted one in the selection style.
fn completion_line(
    state: &State,
    completion: &Completion,
    highlighted: bool,
    room: usize,
) -> Line<'static> {
    let theme = state.theme();
    let row_style = if highlighted {
        theme.selection
    } else {
        Style::default()
    };
    let name = text::fit(&completion.name, room.saturating_sub(3));
    let line = Line::from(vec![
        Span::raw("  "),
        Span::styled(completion.sigil.to_string(), style::muted(theme)),
        Span::styled(name, style::base(theme)),
    ]);
    let line = line.patch_style(row_style);
    if highlighted {
        let pad = room.saturating_sub(line.width());
        let mut spans = line.spans;
        spans.push(Span::styled(" ".repeat(pad), row_style));
        Line::from(spans)
    } else {
        line
    }
}

/// The preview's rows: the content, the project it adds to, then each
/// token the line names.
fn preview_lines(state: &State, preview: &Preview, room: usize) -> Vec<Line<'static>> {
    let theme = state.theme();
    let parsed = &preview.parsed;
    let mut rows: Vec<(&str, Vec<Span<'static>>)> = Vec::new();
    let content = if parsed.content.is_empty() {
        vec![Span::styled("none yet", style::muted(theme))]
    } else {
        vec![
            Span::styled(parsed.content.clone(), style::base(theme)),
            Span::styled(format!("  {DATES_NOTE}"), style::muted(theme)),
        ]
    };
    rows.push(("Content", content));
    rows.push(("Project", project_spans(state, preview)));
    if let Some(section) = &preview.section {
        rows.push(("Section", named_spans(state, "", section)));
    }
    if !preview.labels.is_empty() {
        let mut spans = Vec::new();
        for (at, label) in preview.labels.iter().enumerate() {
            if at > 0 {
                spans.push(Span::raw("  "));
            }
            spans.extend(named_spans(state, "@", label));
        }
        rows.push(("Labels", spans));
    }
    if let Some(priority) = parsed.priority {
        let glyph_style = if priority == Priority::P4 {
            style::muted(theme)
        } else {
            theme.priority_style(priority.api())
        };
        rows.push((
            "Priority",
            vec![
                Span::styled(
                    format!("{} ", state.icons().priority(priority)),
                    glyph_style,
                ),
                Span::styled(priority.label(), style::base(theme)),
            ],
        ));
    }
    if let Some(deadline) = &parsed.deadline {
        rows.push((
            "Deadline",
            vec![Span::styled(deadline.clone(), style::base(theme))],
        ));
    }
    if !parsed.reminders.is_empty() {
        rows.push((
            "Reminders",
            vec![Span::styled(
                parsed.reminders.join("  "),
                style::base(theme),
            )],
        ));
    }
    if let Some(description) = &parsed.description {
        rows.push((
            "Description",
            vec![Span::styled(description.clone(), style::base(theme))],
        ));
    }
    let value_room = room.saturating_sub(LABEL_WIDTH);
    rows.into_iter()
        .map(|(label, value)| {
            let label = text::fit(label, LABEL_WIDTH - 1);
            let gap = " ".repeat(LABEL_WIDTH - text::width(&label));
            let mut spans = vec![Span::styled(label + &gap, style::muted(theme))];
            spans.extend(text::fit_line(Line::from(value), value_room).spans);
            Line::from(spans)
        })
        .collect()
}

/// The project the line adds to, with its glyph in its colour; one the
/// store does not have, muted.
fn project_spans(state: &State, preview: &Preview) -> Vec<Span<'static>> {
    let theme = state.theme();
    let project = preview
        .project
        .id
        .as_deref()
        .and_then(|id| state.store.projects.by_id(id));
    match project {
        Some(project) if project.is_inbox() => vec![
            Span::styled(format!("{} ", state.icons().inbox), theme.inbox_icon()),
            Span::styled(project.name.clone(), style::base(theme)),
        ],
        Some(project) => vec![
            Span::styled(
                format!("{} ", state.icons().project),
                theme.project_dot(&project.color),
            ),
            Span::styled(project.name.clone(), style::base(theme)),
        ],
        None if preview.project_typed => named_spans(state, "#", &preview.project),
        None => vec![Span::styled(
            preview.project.name.clone(),
            style::base(theme),
        )],
    }
}

/// A section's or label's name after `sigil`; muted with a note when the
/// store has nothing by that name.
fn named_spans(state: &State, sigil: &str, named: &Named) -> Vec<Span<'static>> {
    let theme = state.theme();
    let name = format!("{sigil}{}", named.name);
    if named.id.is_some() {
        vec![Span::styled(name, style::base(theme))]
    } else {
        vec![Span::styled(
            format!("{name} ({UNKNOWN})"),
            style::muted(theme),
        )]
    }
}
