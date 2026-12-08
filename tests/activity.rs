//! The activity log: a task's detail section and a project's overlay.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, ErrorKind, Event, Modal, Pane, State};
use ratatoist::todoist::sync::SyncResponse;
use ratatoist::todoist::{
    ActivityObject, ActivityPage, ActivityQuery, ClientError, TodoistClient, demo,
};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
    events
        .into_iter()
        .flat_map(|event| app.handle(event).unwrap())
        .collect()
}

fn screen(app: &App<TestBackend>) -> String {
    let buffer = app.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The activity queries in `effects`.
fn queries(effects: &[Effect]) -> Vec<ActivityQuery> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::FetchActivity(query) => Some(query.clone()),
            _ => None,
        })
        .collect()
}

/// The demo account at `columns` x `rows`, with its sync changed by
/// `edit`.
fn demo_with(columns: u16, rows: u16, edit: impl FnOnce(&mut Value)) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now())).unwrap();
    let mut body = demo::account(&now()).sync;
    edit(&mut body);
    let sync: SyncResponse = serde_json::from_value(body).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app.handle(Event::Resize {
        width: columns,
        height: rows,
    })
    .unwrap();
    app
}

fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    demo_with(columns, rows, |_| {})
}

/// A plan that keeps a week of activity.
fn week_of_activity(body: &mut Value) {
    body["user_plan_limits"]["current"]["activity_log_limit"] = json!(7);
}

/// Answers every activity query in `effects` from the demo account.
fn answer(app: &mut App<TestBackend>, effects: &[Effect]) -> Vec<Effect> {
    let client = demo::client(&now());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut more = Vec::new();
    for query in queries(effects) {
        let result = runtime.block_on(client.activities(query.clone()));
        more.extend(app.handle(Event::Activity { query, result }).unwrap());
    }
    more
}

/// The Inbox's first task's detail opened with Enter, its first page in.
fn detail_at(columns: u16, rows: u16, edit: impl FnOnce(&mut Value)) -> App<TestBackend> {
    let mut app = demo_with(columns, rows, edit);
    let effects = send(&mut app, [press(KeyCode::Enter)]);
    answer(&mut app, &effects);
    app
}

/// The demo account with the activity of the Home project open over the
/// Projects screen.
fn overlay_with(columns: u16, rows: u16, edit: impl FnOnce(&mut Value)) -> App<TestBackend> {
    let mut app = demo_with(columns, rows, edit);
    let effects = send(&mut app, [key('4'), key('A')]);
    answer(&mut app, &effects);
    app
}

fn overlay_at(columns: u16, rows: u16) -> App<TestBackend> {
    overlay_with(columns, rows, |_| {})
}

fn page(events: Value, next_cursor: Option<&str>) -> ActivityPage {
    ActivityPage {
        events: serde_json::from_value(events).unwrap(),
        next_cursor: next_cursor.map(str::to_owned),
    }
}

fn completed_on(task: &str, date: &str) -> Value {
    json!({
        "object_type": "item",
        "object_id": task,
        "event_type": "completed",
        "event_date": date,
        "extra_data": { "content": "x" },
    })
}

/// Runs `load-older-activity` from the palette.
fn load_older(app: &mut App<TestBackend>) -> Vec<Effect> {
    let mut events = vec![key(':')];
    events.extend("load older activity".chars().map(key));
    events.push(press(KeyCode::Enter));
    send(app, events)
}

#[test]
fn activity_overlay_at_120x36() {
    assert_snapshot!(overlay_at(120, 36).backend());
}

#[test]
fn activity_overlay_at_80x24() {
    assert_snapshot!(overlay_at(80, 24).backend());
}

#[test]
fn detail_with_activity_at_120x36() {
    assert_snapshot!(detail_at(120, 36, |_| {}).backend());
}

#[test]
fn detail_with_activity_at_80x24() {
    assert_snapshot!(detail_at(80, 24, |_| {}).backend());
}

#[test]
fn plan_limited_activity_at_120x36() {
    assert_snapshot!(overlay_with(120, 36, week_of_activity).backend());
}

#[test]
fn plan_limited_activity_at_80x24() {
    assert_snapshot!(overlay_with(80, 24, week_of_activity).backend());
}

#[test]
fn esc_closes_the_activity_overlay() {
    let mut app = overlay_at(120, 36);

    send(&mut app, [press(KeyCode::Esc)]);

    assert_eq!(app.state().modals, []);
}

#[test]
fn a_opens_the_focused_project_s_activity_and_asks_for_its_newest_page() {
    let mut app = demo_at(120, 36);

    let effects = send(&mut app, [key('4'), key('A')]);

    assert!(matches!(
        app.state().modals.as_slice(),
        [Modal::Activity(overlay)] if overlay.project_id == "p-home"
    ));
    assert_eq!(
        queries(&effects),
        [ActivityQuery {
            object: ActivityObject::Project("p-home".to_owned()),
            cursor: None,
        }]
    );
    assert!(screen(&app).contains("Loading…"));
}

#[test]
fn the_overlay_scrolls_to_its_last_row_and_no_further() {
    let mut app = overlay_at(80, 14);
    let Some(Modal::Activity(before)) = app.state().modals.last().cloned() else {
        panic!("no overlay");
    };
    assert_eq!(before.scroll, 0);

    send(&mut app, (0..200).map(|_| key('j')));

    let Some(Modal::Activity(after)) = app.state().modals.last().cloned() else {
        panic!("no overlay");
    };
    assert!(after.scroll > 0);
    assert!(screen(&app).contains("Nothing older"));
    send(&mut app, [key('k')]);
    let Some(Modal::Activity(up)) = app.state().modals.last().cloned() else {
        panic!("no overlay");
    };
    assert_eq!(up.scroll, after.scroll - 1);
}

#[test]
fn enter_loads_a_task_s_newest_page_once() {
    let mut app = demo_at(80, 24);

    let first = send(&mut app, [press(KeyCode::Enter)]);
    let task = app.state().selected_task().unwrap().id.clone();
    assert_eq!(
        queries(&first),
        [ActivityQuery {
            object: ActivityObject::Task(task.clone()),
            cursor: None,
        }]
    );
    let while_loading = send(&mut app, [press(KeyCode::Esc), press(KeyCode::Enter)]);
    assert_eq!(queries(&while_loading), []);

    answer(&mut app, &first);
    let again = send(&mut app, [press(KeyCode::Esc), press(KeyCode::Enter)]);

    assert_eq!(queries(&again), []);
    assert_eq!(app.state().active_pane, Pane::Detail);
    assert!(screen(&app).contains("Activity"));
}

#[test]
fn the_following_detail_shows_what_is_loaded_and_asks_nothing() {
    let mut app = demo_at(120, 36);
    let opened = send(&mut app, [press(KeyCode::Enter)]);
    answer(&mut app, &opened);
    send(&mut app, [press(KeyCode::Esc)]);
    assert_eq!(app.state().active_pane, Pane::Tasks);
    assert!(screen(&app).contains("Nothing older"));

    let next = send(&mut app, [key('j')]);

    assert_eq!(queries(&next), []);
    assert!(!screen(&app).contains("Activity"));
    send(&mut app, [key('k')]);
    assert!(screen(&app).contains("Nothing older"));
}

#[test]
fn load_older_activity_appends_the_next_page_then_ends() {
    let mut app = demo_at(80, 24);
    let effects = send(&mut app, [press(KeyCode::Enter)]);
    let [first] = queries(&effects).try_into().unwrap();
    let task = first.object.clone();
    let ActivityObject::Task(task_id) = &task else {
        panic!("not a task");
    };
    send(
        &mut app,
        [Event::Activity {
            query: first,
            result: Ok(page(
                json!([completed_on(task_id, "2026-11-20T13:02:00Z")]),
                Some("older.page"),
            )),
        }],
    );
    assert!(screen(&app).contains("Older activity not loaded."));

    let older = load_older(&mut app);

    let expected = ActivityQuery {
        object: task.clone(),
        cursor: Some("older.page".to_owned()),
    };
    assert_eq!(queries(&older), std::slice::from_ref(&expected));
    send(
        &mut app,
        [Event::Activity {
            query: expected,
            result: Ok(page(
                json!([completed_on(task_id, "2026-11-12T08:30:00Z")]),
                None,
            )),
        }],
    );
    let shown = screen(&app);
    assert!(shown.contains("Nov 20 13:02  You completed"));
    assert!(shown.contains("Nov 12 08:30  You completed"));
    assert!(shown.contains("Nothing older"));
    assert_eq!(queries(&load_older(&mut app)), []);
}

#[test]
fn a_limited_plan_ends_the_log_with_how_long_it_keeps_activity() {
    let app = detail_at(80, 24, week_of_activity);

    assert!(screen(&app).contains("Your plan keeps 7 days of activity"));
}

#[test]
fn a_plan_without_the_activity_log_asks_nothing_and_says_so() {
    let mut app = demo_with(80, 24, |body| {
        body["user_plan_limits"]["current"]["activity_log"] = json!(false);
    });

    let effects = send(&mut app, [press(KeyCode::Enter)]);
    let opened = send(&mut app, [press(KeyCode::Esc), key('4'), key('A')]);

    assert_eq!(queries(&effects), []);
    assert_eq!(queries(&opened), []);
    assert!(screen(&app).contains("Your Todoist plan has no activity log"));
}

#[test]
fn a_failed_page_logs_a_failure_and_shows_its_summary() {
    let mut app = demo_at(80, 24);
    let effects = send(&mut app, [press(KeyCode::Enter)]);
    let [query] = queries(&effects).try_into().unwrap();

    send(
        &mut app,
        [Event::Activity {
            query,
            result: Err(ClientError::Network("connection refused".to_owned())),
        }],
    );

    let failure = app.state().failures.newest().unwrap();
    assert_eq!(failure.kind, ErrorKind::Offline);
    assert!(failure.action.starts_with("load the activity of"));
    assert!(screen(&app).contains("Todoist could not be reached"));
}

#[test]
fn an_answer_to_a_page_no_longer_asked_for_is_dropped() {
    let mut app = demo_at(80, 24);
    send(&mut app, [press(KeyCode::Enter)]);
    let task = app.state().selected_task().unwrap().id.clone();
    let frames = app.frames_drawn();

    send(
        &mut app,
        [Event::Activity {
            query: ActivityQuery {
                object: ActivityObject::Task(task),
                cursor: Some("stale.cursor".to_owned()),
            },
            result: Ok(page(json!([]), None)),
        }],
    );

    assert_eq!(app.frames_drawn(), frames);
}

#[test]
fn the_demo_serves_a_task_s_log_newest_first_with_its_comments() {
    let client = demo::client(&now());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();

    let page = runtime
        .block_on(client.activities(ActivityQuery {
            object: ActivityObject::Task("t-plumber".to_owned()),
            cursor: None,
        }))
        .unwrap();

    let kinds: Vec<(&str, &str)> = page
        .events
        .iter()
        .map(|event| (event.object_type.as_str(), event.event_type.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [("item", "updated"), ("note", "added"), ("item", "added")]
    );
    assert_eq!(page.next_cursor, None);
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

/// A page of `count` completions of `task`, a minute apart, with an older
/// page after it.
fn long_page(task: &str, count: u32) -> ActivityPage {
    let events: Vec<Value> = (0..count)
        .map(|minute| completed_on(task, &format!("2026-11-20T13:{:02}:00Z", 59 - minute)))
        .collect();
    page(Value::Array(events), Some("older.page"))
}

/// Answers the one query in `effects` with `page`; the query.
fn answer_with(
    app: &mut App<TestBackend>,
    effects: &[Effect],
    page: ActivityPage,
) -> ActivityQuery {
    let [query] = queries(effects).try_into().unwrap();
    send(
        app,
        [Event::Activity {
            query: query.clone(),
            result: Ok(page),
        }],
    );
    query
}

fn older(object: ActivityObject) -> ActivityQuery {
    ActivityQuery {
        object,
        cursor: Some("older.page".to_owned()),
    }
}

#[test]
fn scrolling_the_overlay_to_its_end_loads_the_older_page_once() {
    let mut app = demo_at(80, 24);
    let opened = send(&mut app, [key('4'), key('A')]);
    let first = answer_with(&mut app, &opened, long_page("t-oven", 40));

    let effects = send(&mut app, (0..80).map(|_| key('j')));

    assert_eq!(queries(&effects), [older(first.object)]);
    assert!(screen(&app).contains("Loading older…"));
}

#[test]
fn scrolling_the_triage_card_to_its_end_loads_the_older_page() {
    let mut app = demo_at(80, 24);
    let opened = send(&mut app, [key('T')]);
    let first = answer_with(&mut app, &opened, long_page("t-chair", 40));
    assert_eq!(app.state().active_pane, Pane::Tasks);

    let effects = send(&mut app, (0..80).map(|_| ctrl('e')));

    assert_eq!(queries(&effects), [older(first.object)]);
}

#[test]
fn load_older_activity_runs_on_the_triage_card() {
    let mut app = demo_at(80, 24);
    let opened = send(&mut app, [key('T')]);
    let first = answer_with(&mut app, &opened, long_page("t-chair", 40));

    let effects = load_older(&mut app);

    assert_eq!(queries(&effects), [older(first.object)]);
}

#[test]
fn scrolling_the_opened_detail_to_its_end_loads_the_older_page_once() {
    let mut app = demo_at(80, 24);
    let opened = send(&mut app, [press(KeyCode::Enter)]);
    let first = answer_with(&mut app, &opened, long_page("t-chair", 40));

    let effects = send(&mut app, (0..80).map(|_| ctrl('e')));
    let again = send(&mut app, [key('G'), ctrl('d'), key('j')]);

    assert_eq!(queries(&effects), [older(first.object)]);
    assert_eq!(queries(&again), []);
    assert!(screen(&app).contains("Loading older…"));
}

#[test]
fn g_to_the_end_of_the_detail_loads_the_older_page() {
    let mut app = demo_at(80, 24);
    let opened = send(&mut app, [press(KeyCode::Enter)]);
    let first = answer_with(&mut app, &opened, long_page("t-chair", 40));

    let effects = send(&mut app, [key('G')]);

    assert_eq!(queries(&effects), [older(first.object)]);
}

#[test]
fn a_resync_drops_every_activity_log_and_the_overlay() {
    let mut app = demo_at(80, 24);
    let detail = send(&mut app, [press(KeyCode::Enter)]);
    let task = answer_with(&mut app, &detail, page(json!([]), None)).object;
    let overlay = send(&mut app, [press(KeyCode::Esc), key('4'), key('A')]);
    let project = answer_with(&mut app, &overlay, page(json!([]), None)).object;

    let resync = send(&mut app, [press(KeyCode::Esc), key('R')]);

    assert!(
        resync
            .iter()
            .any(|effect| matches!(effect, Effect::Sync(_)))
    );
    assert!(app.state().activity.log(&task).is_none());
    assert!(app.state().activity.log(&project).is_none());
}

#[test]
fn a_cache_dropped_for_another_user_drops_every_activity_log() {
    let cached = demo_at(80, 24).state().store.clone();
    let mut state = State::new(now());
    state.paint_from_cache(cached, "cached-token".to_owned(), "someone-else".to_owned());
    let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
    let opened = send(&mut app, [key('4'), key('A')]);
    let project = answer_with(&mut app, &opened, page(json!([]), None)).object;

    let sync: SyncResponse = serde_json::from_value(demo::account(&now()).sync).unwrap();
    send(&mut app, [Event::Synced(Ok(Box::new(sync)))]);

    assert!(app.state().activity.log(&project).is_none());
    assert_eq!(app.state().modals, []);
}

/// Every project but the Inbox and Home renamed to a run of wide
/// characters, every other one a column further right, so some wide
/// character straddles any column of the tree.
fn wide_project_names(body: &mut Value) {
    let projects = body["projects"].as_array_mut().unwrap();
    for (n, project) in projects
        .iter_mut()
        .filter(|project| project["inbox_project"] != json!(true) && project["id"] != "p-home")
        .enumerate()
    {
        let lead = if n % 2 == 0 { "" } else { "a" };
        project["name"] = json!(format!("{lead}{}", "庭".repeat(40)));
    }
}

#[test]
fn the_activity_overlay_blanks_a_wide_character_under_its_left_border() {
    let mut app = demo_with(120, 24, wide_project_names);
    let opened = send(&mut app, [key('4'), key('A')]);
    answer_with(&mut app, &opened, page(json!([]), None));
    // Drawn in one frame: `TestBackend` keeps the halves of wide
    // characters that earlier frames wrote.
    let app = App::new(TestBackend::new(120, 24), app.state().clone()).unwrap();
    let buffer = app.backend().buffer();
    let symbol = |x: u16, y: u16| buffer[(x, y)].symbol().to_owned();
    let top = (0..buffer.area.height)
        .find(|&y| {
            (0..buffer.area.width)
                .map(|x| symbol(x, y))
                .collect::<String>()
                .contains("Activity ·")
        })
        .expect("the overlay shows");
    let left = (1..buffer.area.width)
        .find(|&x| ["┌", "╭"].contains(&symbol(x, top).as_str()))
        .unwrap_or_else(|| panic!("no top-left corner\n{}", screen(&app)));
    let bottom = (top..buffer.area.height)
        .find(|&y| ["└", "╰"].contains(&symbol(left, y).as_str()))
        .expect("the overlay's bottom-left corner");

    for y in top..=bottom {
        assert!(
            ratatoist::ui::text::width(&symbol(left - 1, y)) <= 1,
            "row {y}: {:?} spills into the border",
            symbol(left - 1, y)
        );
    }
    for y in top + 1..bottom {
        assert_eq!(symbol(left, y), "│", "row {y}");
    }
}
