//! The activity log as lines: one per event, when, who and what, then how
//! the log ends. The task detail's Activity section and the overlay of a
//! project's activity both draw them.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, civil};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use serde_json::Value;

use super::{style, text};
use crate::app::{ActivityOverlay, State, plan_activity_days, plan_has_activity};
use crate::todoist::ActivityObject;
use crate::todoist::model::Activity;

const MAX_WIDTH: u16 = 80;
/// The width of an event's time, as `Nov 20 14:02`, and the gap after it.
const WHEN_WIDTH: usize = 12;
const GAP: &str = "  ";
/// How much of a comment an event line quotes.
const COMMENT_START: usize = 40;

/// Draws the activity overlay centred in `body`, as tall as its lines,
/// scrolled down by the overlay's `scroll` rows (no further than its last
/// row).
pub fn render(state: &State, overlay: &ActivityOverlay, frame: &mut Frame, body: Rect) {
    let width = body.width.min(MAX_WIDTH);
    let lines = overlay_lines(state, overlay, width);
    let popup = popup(body, width, &lines);
    let scroll = overlay.scroll.min(hidden_rows(popup, &lines));
    let edge = usize::from(popup.width.saturating_sub(2));
    let name = state
        .store
        .projects
        .by_id(&overlay.project_id)
        .map_or(overlay.project_id.as_str(), |project| project.name.as_str());
    let title = text::fit(&format!(" Activity · {name} "), edge);
    let block = super::popup_block(state)
        .title(title)
        .title_bottom(text::fit_line(super::close_hint(state), edge));
    super::clear_popup(frame, popup);
    frame.render_widget(
        Paragraph::new(lines).block(block).scroll((scroll, 0)),
        popup,
    );
}

/// How many rows of the activity overlay on top do not fit in `body`.
pub fn max_scroll(state: &State, overlay: &ActivityOverlay, body: Rect) -> u16 {
    let width = body.width.min(MAX_WIDTH);
    let lines = overlay_lines(state, overlay, width);
    hidden_rows(popup(body, width, &lines), &lines)
}

fn overlay_lines(state: &State, overlay: &ActivityOverlay, width: u16) -> Vec<Line<'static>> {
    let subject = ActivityObject::Project(overlay.project_id.clone());
    // The border and a space inside each side.
    let room = usize::from(width.saturating_sub(4));
    lines(state, &subject, room)
        .into_iter()
        .map(|line| {
            let mut spans = vec![Span::raw(" ")];
            spans.extend(line.spans);
            Line::from(spans)
        })
        .collect()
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

/// `subject`'s log as loaded, wrapped to `room` cells: each event shown,
/// newest first, then the line that says how it ends.
pub(super) fn lines(state: &State, subject: &ActivityObject, room: usize) -> Vec<Line<'static>> {
    let theme = state.theme();
    let muted = style::muted(theme);
    let note = |text: &str, style: Style| {
        super::wrap(text, room)
            .into_iter()
            .map(move |row| Line::styled(row, style))
    };
    if !plan_has_activity(state) {
        return note("Your Todoist plan has no activity log", muted).collect();
    }
    let Some(log) = state.activity.log(subject) else {
        return note("Not loaded.", muted).collect();
    };
    let mut lines = Vec::new();
    let mut shown = 0;
    for event in &log.events {
        let Some(what) = describe(state, subject, event) else {
            continue;
        };
        shown += 1;
        lines.extend(event_lines(state, event, &what, room));
    }
    if log.is_loading() && log.loaded {
        lines.extend(note("Loading older…", muted));
    } else if log.is_loading() {
        lines.extend(note("Loading…", muted));
    } else if let Some(summary) = &log.failure {
        lines.extend(note(summary, style::error(theme)));
    } else if log.loaded && log.next_cursor.is_some() {
        lines.extend(note("Older activity not loaded.", muted));
    } else if log.loaded {
        if shown == 0 {
            lines.extend(note("No activity.", muted));
        }
        match plan_activity_days(state) {
            Some(days) => {
                let days = if days == 1 {
                    "1 day".to_owned()
                } else {
                    format!("{days} days")
                };
                lines.extend(note(&format!("Your plan keeps {days} of activity"), muted));
            }
            None if shown > 0 => lines.extend(note("Nothing older", muted)),
            None => {}
        }
    }
    lines
}

/// `event`'s time, muted, then `what` wrapped under itself.
fn event_lines(state: &State, event: &Activity, what: &str, room: usize) -> Vec<Line<'static>> {
    let muted = style::muted(state.theme());
    let indent = WHEN_WIDTH + text::width(GAP);
    let when = when(state, event).unwrap_or_default();
    let when = format!("{:<WHEN_WIDTH$}{GAP}", text::fit(&when, WHEN_WIDTH));
    let rows = super::wrap(what, room.saturating_sub(indent));
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let prefix = if index == 0 {
                Span::styled(when.clone(), muted)
            } else {
                Span::raw(" ".repeat(indent))
            };
            text::fit_line(Line::from(vec![prefix, Span::raw(row)]), room)
        })
        .collect()
}

/// When `event` happened in the zone of `State::now`, as `Nov 20 14:02`.
fn when(state: &State, event: &Activity) -> Option<String> {
    let at = parse_time(&event.event_date)?;
    Some(
        at.to_zoned(state.now.time_zone().clone())
            .strftime("%b %-d %H:%M")
            .to_string(),
    )
}

fn parse_time(at: &str) -> Option<Timestamp> {
    if let Ok(time) = at.parse::<Timestamp>() {
        return Some(time);
    }
    at.parse::<civil::DateTime>()
        .ok()?
        .to_zoned(TimeZone::UTC)
        .ok()
        .map(|time| time.timestamp())
}

/// Who did `event` and what they did, as `You completed` or `Teo Varga
/// updated content "a" → "b"`, naming the task or project when it is not
/// `subject` itself; `None` for the events the log leaves out.
pub(crate) fn describe(
    state: &State,
    subject: &ActivityObject,
    event: &Activity,
) -> Option<String> {
    let extra = event.extra_data.as_ref();
    let field = |key: &str| extra.and_then(|extra| extra.get(key));
    let string = |key: &str| field(key).and_then(Value::as_str);
    let what = match event.object_type.as_str() {
        "note" if event.event_type == "added" => match string("content") {
            Some(content) => {
                let start = content.lines().next().unwrap_or_default();
                format!("commented \"{}\"", text::fit(start, COMMENT_START))
            }
            None => "commented".to_owned(),
        },
        "item" | "project" => {
            let verb = match event.event_type.as_str() {
                "added" => "added",
                "completed" if event.object_type == "item" => "completed",
                "uncompleted" if event.object_type == "item" => "reopened",
                "deleted" => "deleted",
                "moved" if event.object_type == "item" => "moved",
                "updated" => "updated",
                _ => return None,
            };
            let named = match (subject, event.object_type.as_str()) {
                (ActivityObject::Task(id), "item") if *id == event.object_id => None,
                (_, "project") => Some("the project".to_owned()),
                _ => Some(format!(
                    "\"{}\"",
                    string("content").unwrap_or("a task").trim()
                )),
            };
            let detail = match verb {
                "moved" => moved_to(state, event).map(|place| format!("to {place}")),
                "updated" => changes(event),
                _ => None,
            };
            match (named, detail) {
                (None, None) => verb.to_owned(),
                (None, Some(detail)) => format!("{verb} {detail}"),
                (Some(named), None) => format!("{verb} {named}"),
                (Some(named), Some(detail)) if verb == "moved" => {
                    format!("{verb} {named} {detail}")
                }
                (Some(named), Some(detail)) => format!("{verb} {named}: {detail}"),
            }
        }
        _ => return None,
    };
    Some(format!("{} {what}", who(state, event)))
}

/// `You` for the user, else a collaborator's name, else `Someone`. Todoist
/// names no initiator for the user's own unshared objects.
fn who(state: &State, event: &Activity) -> String {
    let Some(id) = event.initiator_id.as_deref() else {
        return "You".to_owned();
    };
    if state.store.current_user_id.as_deref() == Some(id) {
        return "You".to_owned();
    }
    state
        .store
        .user_names
        .get(id)
        .map_or_else(|| "Someone".to_owned(), |user| user.name.clone())
}

/// Where a moved task went: the project it went to, else the section,
/// when the store knows its name.
fn moved_to(state: &State, event: &Activity) -> Option<String> {
    let extra = event.extra_data.as_ref()?;
    let id = |key: &str| extra.get(key).and_then(Value::as_str);
    if let Some(project) = id("destination_project_id") {
        return state
            .store
            .projects
            .by_id(project)
            .map(|project| project.name.clone());
    }
    let section = id("section_id")?;
    state
        .store
        .sections
        .iter()
        .find(|known| known.id == section)
        .map(|known| known.name.clone())
}

/// What an update changed that the log names: the content and the due
/// date, as `content "a" → "b", due Nov 20 → Nov 21`.
fn changes(event: &Activity) -> Option<String> {
    let extra = event.extra_data.as_ref()?;
    let mut parts = Vec::new();
    if let Some(last) = extra.get("last_content") {
        let now = extra.get("content").and_then(Value::as_str).unwrap_or("");
        parts.push(format!(
            "content \"{}\" → \"{now}\"",
            last.as_str().unwrap_or("")
        ));
    }
    if let Some(last) = extra.get("last_due_date") {
        parts.push(format!(
            "due {} → {}",
            due_day(Some(last)),
            due_day(extra.get("due_date"))
        ));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// A due date in an event, as `Nov 20`, or `none`.
fn due_day(value: Option<&Value>) -> String {
    let Some(raw) = value.and_then(Value::as_str) else {
        return "none".to_owned();
    };
    raw.get(..10)
        .and_then(|day| day.parse::<Date>().ok())
        .map_or_else(|| raw.to_owned(), |day| day.strftime("%b %-d").to_string())
}

#[cfg(test)]
mod tests {
    use jiff::Zoned;
    use serde_json::json;

    use super::*;
    use crate::todoist::sync::SyncResponse;

    fn state() -> State {
        let now: Zoned = "2026-11-23T09:00:00+01:00[Europe/Madrid]".parse().unwrap();
        let mut state = State::new(now);
        let sync: SyncResponse = serde_json::from_value(json!({
            "full_sync": true,
            "sync_token": "t",
            "user": { "id": "u-me", "full_name": "Mara Quill" },
            "collaborators": [{ "id": "u-teo", "full_name": "Teo Varga" }],
            "projects": [
                { "id": "p-home", "name": "Home" },
                { "id": "p-work", "name": "Work" },
            ],
            "sections": [{ "id": "s-chores", "project_id": "p-home", "name": "Chores" }],
            "items": [{ "id": "t-1", "project_id": "p-work", "content": "Buy milk" }],
        }))
        .unwrap();
        state.store.merge(sync, |_| false);
        state
    }

    fn event(object_type: &str, event_type: &str, extra: Value) -> Activity {
        Activity {
            object_type: object_type.to_owned(),
            object_id: "t-1".to_owned(),
            event_type: event_type.to_owned(),
            event_date: "2026-11-20T13:02:00Z".to_owned(),
            extra_data: Some(extra),
            ..Activity::default()
        }
    }

    fn task() -> ActivityObject {
        ActivityObject::Task("t-1".to_owned())
    }

    fn on_task(event: &Activity) -> Option<String> {
        describe(&state(), &task(), event)
    }

    #[test]
    fn plain_events_name_the_verb() {
        let extra = json!({ "content": "Buy milk" });
        for (event_type, said) in [
            ("added", "You added"),
            ("completed", "You completed"),
            ("uncompleted", "You reopened"),
            ("deleted", "You deleted"),
            ("moved", "You moved"),
            ("updated", "You updated"),
        ] {
            assert_eq!(
                on_task(&event("item", event_type, extra.clone())).as_deref(),
                Some(said)
            );
        }
    }

    #[test]
    fn other_event_types_are_left_out() {
        for event_type in ["archived", "unarchived", "shared", "left"] {
            assert_eq!(on_task(&event("item", event_type, json!({}))), None);
        }
        assert_eq!(on_task(&event("section", "added", json!({}))), None);
        assert_eq!(on_task(&event("note", "updated", json!({}))), None);
    }

    #[test]
    fn a_move_names_the_project_it_went_to() {
        let moved = event(
            "item",
            "moved",
            json!({ "source_project_id": "p-work", "destination_project_id": "p-home" }),
        );
        assert_eq!(on_task(&moved).as_deref(), Some("You moved to Home"));
        let to_section = event("item", "moved", json!({ "section_id": "s-chores" }));
        assert_eq!(on_task(&to_section).as_deref(), Some("You moved to Chores"));
        let unknown = event(
            "item",
            "moved",
            json!({ "destination_project_id": "p-gone" }),
        );
        assert_eq!(on_task(&unknown).as_deref(), Some("You moved"));
    }

    #[test]
    fn a_comment_quotes_its_start() {
        let short = event(
            "note",
            "added",
            json!({ "content": "They open at 8:30.\nCall early" }),
        );
        assert_eq!(
            on_task(&short).as_deref(),
            Some("You commented \"They open at 8:30.\"")
        );
        let long = event(
            "note",
            "added",
            json!({ "content": "Our old plumber is quick, I will send you the number tonight" }),
        );
        assert_eq!(
            on_task(&long).as_deref(),
            Some("You commented \"Our old plumber is quick, I will send y…\"")
        );
    }

    #[test]
    fn an_update_names_the_content_and_due_changes() {
        let content = event(
            "item",
            "updated",
            json!({ "content": "b", "last_content": "a" }),
        );
        assert_eq!(
            on_task(&content).as_deref(),
            Some("You updated content \"a\" → \"b\"")
        );
        let due = event(
            "item",
            "updated",
            json!({ "content": "x", "due_date": "2026-11-21T10:00:00", "last_due_date": "2026-11-20" }),
        );
        assert_eq!(
            on_task(&due).as_deref(),
            Some("You updated due Nov 20 → Nov 21")
        );
        let added_due = event(
            "item",
            "updated",
            json!({ "due_date": "2026-11-21", "last_due_date": null }),
        );
        assert_eq!(
            on_task(&added_due).as_deref(),
            Some("You updated due none → Nov 21")
        );
    }

    #[test]
    fn the_initiator_is_you_a_collaborator_or_someone() {
        let mut by = event("item", "completed", json!({}));
        by.initiator_id = Some("u-me".to_owned());
        assert_eq!(on_task(&by).as_deref(), Some("You completed"));
        by.initiator_id = Some("u-teo".to_owned());
        assert_eq!(on_task(&by).as_deref(), Some("Teo Varga completed"));
        by.initiator_id = Some("u-stranger".to_owned());
        assert_eq!(on_task(&by).as_deref(), Some("Someone completed"));
    }

    #[test]
    fn another_object_than_the_subject_is_named() {
        let state = state();
        let project = ActivityObject::Project("p-work".to_owned());
        let done = event("item", "completed", json!({ "content": "Buy milk" }));
        assert_eq!(
            describe(&state, &project, &done).as_deref(),
            Some("You completed \"Buy milk\"")
        );
        let renamed = event(
            "item",
            "updated",
            json!({ "content": "b", "last_content": "a" }),
        );
        assert_eq!(
            describe(&state, &project, &renamed).as_deref(),
            Some("You updated \"b\": content \"a\" → \"b\"")
        );
        let moved = event(
            "item",
            "moved",
            json!({ "content": "Buy milk", "destination_project_id": "p-home" }),
        );
        assert_eq!(
            describe(&state, &project, &moved).as_deref(),
            Some("You moved \"Buy milk\" to Home")
        );
        let mut created = event("project", "added", json!({ "name": "Work" }));
        created.object_id = "p-work".to_owned();
        assert_eq!(
            describe(&state, &project, &created).as_deref(),
            Some("You added the project")
        );
    }

    #[test]
    fn the_time_reads_in_the_zone_of_now() {
        let state = state();
        assert_eq!(
            when(&state, &event("item", "added", json!({}))).as_deref(),
            Some("Nov 20 14:02")
        );
    }
}
