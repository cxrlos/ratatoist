//! The Upcoming screen as a planner: Overdue, then every day of
//! `[ui] upcoming-days` with empty days shown, deadlines on their day, and
//! `]`/`[` moving a week, driven through the app on the demo account on a
//! fixed Monday.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use ratatoist::app::{App, Event, GroupKind, ListRow, State};
use ratatoist::config;
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::SyncResponse;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

/// Monday 23 November 2026, 09:00.
fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

/// The demo account with a task whose only date is a deadline on
/// Thursday 26 November.
fn account() -> Value {
    let mut sync = demo::account(&now()).sync;
    sync["items"].as_array_mut().unwrap().push(json!({
        "id": "t-deadline-only", "project_id": "p-home",
        "content": "Send the rent contract back", "priority": 1,
        "child_order": 900, "checked": false, "is_deleted": false,
        "deadline": { "date": "2026-11-26", "lang": "en" },
    }));
    sync
}

/// The app on `state` at `columns` x `rows` after the sync, on Upcoming.
fn upcoming_on(state: State, columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    let sync: Box<SyncResponse> = Box::new(serde_json::from_value(account()).unwrap());
    app.handle(Event::Synced(Ok(sync))).unwrap();
    app.handle(Event::Resize {
        width: columns,
        height: rows,
    })
    .unwrap();
    send(&mut app, [tick(4), key('3')]);
    app
}

fn upcoming(columns: u16, rows: u16) -> App<TestBackend> {
    upcoming_on(State::new(now()), columns, rows)
}

fn configured(text: &str) -> App<TestBackend> {
    let config = config::parse(text, &[]);
    assert_eq!(config.warnings, Vec::<String>::new());
    let state = initial_state_from(
        &config,
        &UiSettings::default(),
        "*".to_owned(),
        now(),
        false,
    );
    upcoming_on(state, 120, 36)
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn tick(seconds: i64) -> Event {
    Event::Tick {
        now: now()
            .checked_add(jiff::SignedDuration::from_secs(seconds))
            .unwrap(),
    }
}

fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) {
    for event in events {
        app.handle(event).unwrap();
    }
}

fn focused_id(app: &App<TestBackend>) -> String {
    app.state()
        .selected_task()
        .map(|task| task.id.clone())
        .unwrap_or_default()
}

/// The list as text: `Overdue (n)`, `day (n)`, `- nothing due`, a task's
/// id, or `deadline <id>`.
fn outline(app: &App<TestBackend>) -> Vec<String> {
    app.state()
        .list_rows()
        .into_iter()
        .map(|row| match row {
            ListRow::Header(group) => match group.kind {
                GroupKind::Overdue => format!("Overdue ({})", group.count),
                GroupKind::Day(day) => format!("{day} ({})", group.count),
                other => format!("{other:?}"),
            },
            ListRow::Task { task, .. } => task.id.clone(),
            ListRow::Deadline(task) => format!("deadline {}", task.id),
            ListRow::NothingDue => "- nothing due".to_owned(),
        })
        .collect()
}

/// The days the headers show, in order.
fn days(app: &App<TestBackend>) -> Vec<Date> {
    app.state()
        .list_rows()
        .into_iter()
        .filter_map(|row| match row {
            ListRow::Header(group) => match group.kind {
                GroupKind::Day(day) => Some(day),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The rows under `day`'s header, up to the next header.
fn under(app: &App<TestBackend>, day: &str) -> Vec<String> {
    outline(app)
        .into_iter()
        .skip_while(|row| !row.starts_with(day))
        .skip(1)
        .take_while(|row| !row.starts_with("20") && !row.starts_with("Overdue"))
        .collect()
}

#[test]
fn upcoming_shows_overdue_then_fourteen_days_with_empty_ones() {
    let app = upcoming(120, 36);

    let outline = outline(&app);
    assert!(outline[0].starts_with("Overdue ("), "{outline:#?}");
    let days = days(&app);
    assert_eq!(days.len(), 14);
    assert_eq!(days[0], date(2026, 11, 23));
    assert_eq!(days[13], date(2026, 12, 6));
    // Nothing in the demo account is due on 4 December.
    assert_eq!(under(&app, "2026-12-04"), ["- nothing due"]);
    assert!(outline.contains(&"2026-12-04 (0)".to_owned()));
}

#[test]
fn a_deadline_shows_on_its_day_too_and_a_deadline_only_task_only_there() {
    let app = upcoming(120, 36);

    let today = under(&app, "2026-11-23");
    assert!(today.contains(&"t-shopping".to_owned()));
    assert!(under(&app, "2026-11-24").contains(&"deadline t-shopping".to_owned()));
    let thursday = under(&app, "2026-11-26");
    assert!(thursday.contains(&"deadline t-deadline-only".to_owned()));
    let everywhere = outline(&app);
    let shown = |id: &str| everywhere.iter().filter(|row| row.ends_with(id)).count();
    assert_eq!(shown("t-shopping"), 2);
    assert_eq!(shown("t-deadline-only"), 1);
    // Due three days ago with its deadline two days ago: only Overdue.
    assert_eq!(shown("t-quotes"), 1);
}

#[test]
fn a_day_header_counts_its_deadlines() {
    let app = upcoming(120, 36);

    let rows = under(&app, "2026-11-24");
    let header = outline(&app)
        .into_iter()
        .find(|row| row.starts_with("2026-11-24"))
        .unwrap();
    assert_eq!(header, format!("2026-11-24 ({})", rows.len()));
}

#[test]
fn brackets_move_a_week_and_never_before_today() {
    let mut app = upcoming(120, 36);

    send(&mut app, [key('[')]);
    assert_eq!(days(&app)[0], date(2026, 11, 23));

    send(&mut app, [key(']')]);
    assert_eq!(days(&app)[0], date(2026, 11, 30));
    assert_eq!(days(&app).len(), 14);
    assert!(!outline(&app)[0].starts_with("Overdue"));

    send(&mut app, [key(']'), key('[')]);
    assert_eq!(days(&app)[0], date(2026, 11, 30));

    send(&mut app, [key('['), key('[')]);
    assert_eq!(days(&app)[0], date(2026, 11, 23));
}

#[test]
fn switching_screens_goes_back_to_this_week() {
    let mut app = upcoming(120, 36);
    send(&mut app, [key(']'), key(']')]);
    assert_eq!(days(&app)[0], date(2026, 12, 7));

    send(&mut app, [key('2'), key('3')]);

    assert_eq!(days(&app)[0], date(2026, 11, 23));
}

#[test]
fn the_range_is_upcoming_days_long() {
    let app = configured("[ui]\nupcoming-days = 3\n");

    assert_eq!(
        days(&app),
        [date(2026, 11, 23), date(2026, 11, 24), date(2026, 11, 25)]
    );
}

#[test]
fn upcoming_days_is_read_and_checked() {
    assert_eq!(
        config::parse("[ui]\nupcoming-days = 90\n", &[]).upcoming_days,
        Some(90)
    );
    assert_eq!(
        config::parse("[ui]\nupcoming-days = 1\n", &[]).upcoming_days,
        Some(1)
    );
    for bad in ["0", "91", "\"two weeks\""] {
        let config = config::parse(&format!("[ui]\nupcoming-days = {bad}\n"), &[]);
        assert_eq!(config.upcoming_days, None, "{bad}");
        assert_eq!(config.warnings.len(), 1, "{bad}");
        assert!(
            config.warnings[0]
                .contains("`ui.upcoming-days` must be a whole number of days from 1 to 90"),
            "{:?}",
            config.warnings
        );
    }
}

#[test]
fn z_folds_overdue_on_upcoming() {
    let mut app = upcoming(120, 36);

    send(&mut app, [key('z'), key('a')]);

    let outline = outline(&app);
    assert!(outline[0].starts_with("Overdue ("));
    assert!(outline[1].starts_with("2026-11-23"), "{outline:#?}");
}

#[test]
fn a_reschedule_moves_the_row_to_its_day_with_the_focus_on_it() {
    let mut app = upcoming(120, 36);
    for _ in 0..40 {
        if focused_id(&app) == "t-library" {
            break;
        }
        send(&mut app, [key('j')]);
    }
    assert_eq!(focused_id(&app), "t-library");

    send(&mut app, [key('t'), key('w')]);

    assert_eq!(focused_id(&app), "t-library");
    assert!(under(&app, "2026-11-30").contains(&"t-library".to_owned()));
    assert!(!outline(&app).iter().any(|row| row == "Overdue (0)"));
}

#[test]
fn a_task_due_on_its_deadline_s_day_shows_once() {
    let mut sync = account();
    let items = sync["items"].as_array_mut().unwrap();
    let shopping = items.iter_mut().find(|i| i["id"] == "t-shopping").unwrap();
    shopping["deadline"] = json!({ "date": "2026-11-23", "lang": "en" });
    let mut app = App::new(TestBackend::new(120, 36), State::new(now())).unwrap();
    let sync: Box<SyncResponse> = Box::new(serde_json::from_value(sync).unwrap());
    send(&mut app, [Event::Synced(Ok(sync)), key('3')]);

    let shown = outline(&app)
        .iter()
        .filter(|row| row.ends_with("t-shopping"))
        .count();
    assert_eq!(shown, 1);
}

#[test]
fn upcoming_a_week_ahead_at_120x36() {
    let mut app = upcoming(120, 36);
    send(&mut app, [key(']')]);
    assert_snapshot!(app.backend());
}

#[test]
fn upcoming_a_week_ahead_at_80x24() {
    let mut app = upcoming(80, 24);
    send(&mut app, [key(']')]);
    assert_snapshot!(app.backend());
}
