#![cfg(test)]

//! `r` lists the focused task's reminders in the picker: `Add a reminder`
//! first, time reminders that Enter removes, location ones muted and
//! read-only. Adding and removing are optimistic and roll back when
//! refused; the plan decides what can be added.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::tz::TimeZone;
use ratatoist::app::{
    Action, App, Choice, Effect, Event, Modal, Picker, PickerKind, Prompt, PromptField, State,
};
use ratatoist::todoist::demo;
use ratatoist::todoist::model::ReminderKind;
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

const PLAN_LIMITS: &str = include_str!("fixtures/todoist/HYPOTHETICAL_plan_limits.json");

/// The demo account at `columns` x `rows`, on the Inbox's task list.
fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now.clone())).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    send(&mut app, [key('1')]);
    app
}

fn demo() -> App<TestBackend> {
    demo_at(80, 24)
}

/// The demo account after a full sync that says the plan is `limits`:
/// the fixture's free plan with its `current` fields replaced by these.
fn on_plan(limits: Value) -> App<TestBackend> {
    let mut app = demo();
    let mut body: Value = serde_json::from_str(PLAN_LIMITS).unwrap();
    for (field, value) in limits.as_object().unwrap() {
        body["user_plan_limits"]["current"][field] = value.clone();
    }
    let sync: SyncResponse = serde_json::from_value(body).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn typed(text: &str) -> Vec<Event> {
    text.chars().map(key).collect()
}

fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
    events
        .into_iter()
        .flat_map(|event| app.handle(event).unwrap())
        .collect()
}

fn commands(effects: &[Effect]) -> Vec<SyncCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendCommands(commands) => Some(commands.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Moves the focus down to the task `id`.
fn focus(app: &mut App<TestBackend>, id: &str) {
    for _ in 0..20 {
        if app.state().selected_task().map(|t| t.id.as_str()) == Some(id) {
            return;
        }
        send(app, [key('j')]);
    }
    panic!("{id} is not on the list");
}

fn picker(app: &App<TestBackend>) -> Option<&Picker> {
    match app.state().top_modal() {
        Some(Modal::Picker(picker)) => Some(picker),
        _ => None,
    }
}

fn prompt(app: &App<TestBackend>) -> Option<&Prompt> {
    match app.state().top_modal() {
        Some(Modal::Prompt(prompt)) => Some(prompt),
        _ => None,
    }
}

/// The reminders picker's entries, as label and value.
fn entries(app: &App<TestBackend>) -> Vec<(String, Choice)> {
    let picker = picker(app).unwrap();
    assert_eq!(picker.kind, PickerKind::Reminders);
    picker
        .visible()
        .into_iter()
        .map(|(_, entry)| (entry.label.clone(), entry.value.clone()))
        .collect()
}

fn reminder_ids(app: &App<TestBackend>, task_id: &str) -> Vec<String> {
    app.state()
        .store
        .reminders_of(task_id)
        .map(|r| r.id.clone())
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

/// `r` on `id`, Enter on `Add a reminder`, `text` and Enter.
fn add_reminder(app: &mut App<TestBackend>, id: &str, text: &str) -> Vec<SyncCommand> {
    focus(app, id);
    send(app, [key('r'), press(KeyCode::Enter)]);
    assert_eq!(prompt(app).map(|p| p.field), Some(PromptField::Reminder));
    send(
        app,
        [KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)].map(Event::Key),
    );
    send(app, typed(text));
    commands(&send(app, [press(KeyCode::Enter)]))
}

/// Todoist's answer to the command `uuid`: `status` and the temp ids it
/// mapped.
fn answer(app: &mut App<TestBackend>, uuid: &str, status: Value, mapping: Value) {
    let body: SyncResponse = serde_json::from_value(json!({
        "sync_token": "after-write",
        "full_sync": false,
        "sync_status": { uuid: status },
        "temp_id_mapping": mapping,
    }))
    .unwrap();
    app.handle(Event::CommandsSent {
        uuids: vec![uuid.to_owned()],
        result: Ok(Box::new(body)),
    })
    .unwrap();
}

fn refused() -> Value {
    json!({ "error_code": 20, "error": "Invalid argument value" })
}

fn edit_reminders_can_run(app: &App<TestBackend>) -> bool {
    ratatoist::keys::spec(Action::EditReminders)
        .unwrap()
        .availability(app.state())
        .can_run()
}

#[test]
fn r_lists_the_time_reminders_after_add() {
    let mut app = demo();
    focus(&mut app, "t-cake");

    send(&mut app, [key('r')]);

    assert_eq!(
        entries(&app),
        [
            ("Add a reminder".to_owned(), Choice::AddReminder),
            (
                "1 h before".to_owned(),
                Choice::Reminder("r-cake".to_owned())
            ),
        ]
    );
    assert!(screen(&app).contains("Reminders of"));
}

/// The word the bottom bar says after Enter's key now.
fn enter_word(app: &App<TestBackend>) -> &'static str {
    ratatoist::keys::spec(Action::Accept)
        .unwrap()
        .hint_in(app.state())
        .unwrap()
        .word
}

#[test]
fn the_bar_says_enter_adds_on_add_and_removes_on_a_reminder() {
    let mut app = demo();
    focus(&mut app, "t-cake");

    send(&mut app, [key('r')]);
    assert_eq!(enter_word(&app), "add");

    send(&mut app, [press(KeyCode::Down)]);
    assert_eq!(enter_word(&app), "remove");
}

#[test]
fn a_location_reminder_shows_read_only() {
    let mut app = demo();
    focus(&mut app, "t-library");

    send(&mut app, [key('r')]);

    assert_eq!(
        entries(&app)[1],
        ("at Library (on enter)".to_owned(), Choice::Inert)
    );
    let effects = send(&mut app, [press(KeyCode::Down), press(KeyCode::Enter)]);
    assert!(commands(&effects).is_empty());
    assert_eq!(reminder_ids(&app, "t-library"), ["r-library"]);
    assert!(
        picker(&app).is_some(),
        "a read-only row keeps the list open"
    );
}

#[test]
fn the_reminders_of_a_task_with_a_location_one_at_80x24() {
    let mut app = demo_at(80, 24);
    focus(&mut app, "t-library");
    send(&mut app, [key('r')]);

    assert_snapshot!(app.backend());
}

#[test]
fn the_reminders_of_a_task_with_a_location_one_at_120x36() {
    let mut app = demo_at(120, 36);
    focus(&mut app, "t-library");
    send(&mut app, [key('r')]);

    assert_snapshot!(app.backend());
}

#[test]
fn the_reminder_prompt_at_80x24() {
    let mut app = demo_at(80, 24);
    focus(&mut app, "t-cake");
    send(&mut app, [key('r'), press(KeyCode::Enter)]);
    send(&mut app, typed("30m"));

    assert_snapshot!(app.backend());
}

#[test]
fn the_reminder_prompt_in_the_detail_at_120x36() {
    let mut app = demo_at(120, 36);
    focus(&mut app, "t-cake");
    send(&mut app, [key('r'), press(KeyCode::Enter)]);
    send(&mut app, typed("30m"));

    assert_snapshot!(app.backend());
}

#[test]
fn minutes_before_a_timed_due_add_a_relative_reminder_at_once() {
    for (text, minutes) in [("30m", 30), ("1h", 60), ("2h30m", 150), ("0", 0)] {
        let mut app = demo();

        let sent = add_reminder(&mut app, "t-cake", text);

        assert_eq!(sent.len(), 1, "{text}");
        assert_eq!(sent[0].r#type, "reminder_add");
        assert_eq!(
            sent[0].args,
            json!({ "item_id": "t-cake", "type": "relative", "minute_offset": minutes })
        );
        let temp_id = sent[0].temp_id.clone().unwrap();
        let added = app.state().store.reminders.by_id(&temp_id).unwrap();
        assert_eq!(added.kind, ReminderKind::Relative);
        assert_eq!(added.minute_offset, Some(minutes));
        assert_eq!(added.item_id, "t-cake");
        assert!(prompt(&app).is_none());
    }
}

#[test]
fn a_day_and_a_time_add_an_absolute_reminder_in_the_local_zone() {
    let mut app = demo();

    let sent = add_reminder(&mut app, "t-plumber", "tomorrow 9:00");

    assert_eq!(
        sent[0].args,
        json!({
            "item_id": "t-plumber",
            "type": "absolute",
            "due": { "date": "2026-11-24T09:00:00Z", "timezone": "UTC" },
        })
    );
    let temp_id = sent[0].temp_id.clone().unwrap();
    let added = app.state().store.reminders.by_id(&temp_id).unwrap();
    assert_eq!(added.kind, ReminderKind::Absolute);
}

#[test]
fn before_the_due_time_needs_a_due_time() {
    let mut app = demo();

    let sent = add_reminder(&mut app, "t-plumber", "30m");

    assert!(sent.is_empty());
    let prompt = prompt(&app).unwrap();
    assert_eq!(
        prompt.error.as_deref(),
        Some("Before the due time needs a due date with a time")
    );
    assert_eq!(reminder_ids(&app, "t-plumber"), ["r-plumber"]);
}

#[test]
fn text_naming_no_reminder_keeps_the_prompt_open_with_the_reason() {
    let mut app = demo();

    let sent = add_reminder(&mut app, "t-cake", "soon");

    assert!(sent.is_empty());
    assert!(prompt(&app).unwrap().error.is_some());
}

#[test]
fn the_answer_gives_the_added_reminder_its_real_id() {
    let mut app = demo();
    let sent = add_reminder(&mut app, "t-cake", "30m");
    let temp_id = sent[0].temp_id.clone().unwrap();

    answer(
        &mut app,
        &sent[0].uuid,
        json!("ok"),
        json!({ temp_id: "r-new" }),
    );

    assert_eq!(reminder_ids(&app, "t-cake"), ["r-cake", "r-new"]);
    assert!(app.state().rollback_reason("t-cake").is_none());
}

#[test]
fn a_reminder_being_added_shows_but_is_not_removable_until_its_id_comes() {
    let mut app = demo();
    let sent = add_reminder(&mut app, "t-cake", "30m");
    let temp_id = sent[0].temp_id.clone().unwrap();
    if picker(&app).is_none() {
        send(&mut app, [key('r')]);
    }

    let listed = entries(&app);
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert_eq!(listed[2], ("30 min before".to_owned(), Choice::Inert));
    send(&mut app, [press(KeyCode::Down), press(KeyCode::Down)]);
    assert!(commands(&send(&mut app, [press(KeyCode::Enter)])).is_empty());
    assert_eq!(reminder_ids(&app, "t-cake"), ["r-cake", temp_id.as_str()]);

    answer(
        &mut app,
        &sent[0].uuid,
        json!("ok"),
        json!({ temp_id: "r-new" }),
    );

    assert_eq!(entries(&app)[2].1, Choice::Reminder("r-new".to_owned()));
}

#[test]
fn add_a_reminder_adds_to_the_task_the_list_opened_on_after_a_sync_moves_focus() {
    let mut app = demo();
    focus(&mut app, "t-cake");
    send(&mut app, [key('r')]);
    let mut cake = serde_json::to_value(app.state().store.tasks.by_id("t-cake").unwrap()).unwrap();
    cake["checked"] = json!(true);
    let delta: SyncResponse = serde_json::from_value(json!({
        "sync_token": "remote",
        "full_sync": false,
        "items": [cake],
    }))
    .unwrap();
    app.handle(Event::Synced(Ok(Box::new(delta)))).unwrap();
    assert_ne!(
        app.state().selected_task().map(|t| t.id.as_str()),
        Some("t-cake")
    );

    send(&mut app, [press(KeyCode::Enter)]);

    assert_eq!(prompt(&app).map(|p| p.task_id.as_str()), Some("t-cake"));
}

#[test]
fn a_refused_reminder_is_taken_back_with_the_failed_mark() {
    let mut app = demo();
    let sent = add_reminder(&mut app, "t-cake", "30m");

    answer(&mut app, &sent[0].uuid, refused(), json!({}));

    assert_eq!(reminder_ids(&app, "t-cake"), ["r-cake"]);
    let reason = app.state().rollback_reason("t-cake").unwrap();
    assert_eq!(
        reason.action,
        "add a reminder to \"🎂 Order a cake for Saturday\""
    );
}

#[test]
fn enter_on_a_time_reminder_removes_it_and_keeps_the_list_open() {
    let mut app = demo();
    focus(&mut app, "t-cake");
    send(&mut app, [key('r'), press(KeyCode::Down)]);
    assert_eq!(picker(&app).unwrap().accept_word(), Some("remove"));

    let sent = commands(&send(&mut app, [press(KeyCode::Enter)]));

    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].r#type, "reminder_delete");
    assert_eq!(sent[0].args, json!({ "id": "r-cake" }));
    assert!(reminder_ids(&app, "t-cake").is_empty());
    assert_eq!(
        entries(&app),
        [("Add a reminder".to_owned(), Choice::AddReminder)]
    );
}

#[test]
fn a_refused_removal_puts_the_reminder_back() {
    let mut app = demo();
    focus(&mut app, "t-cake");
    send(&mut app, [key('r'), press(KeyCode::Down)]);
    let sent = commands(&send(&mut app, [press(KeyCode::Enter)]));

    answer(&mut app, &sent[0].uuid, refused(), json!({}));

    assert_eq!(reminder_ids(&app, "t-cake"), ["r-cake"]);
    let reason = app.state().rollback_reason("t-cake").unwrap();
    assert_eq!(
        reason.action,
        "remove a reminder from \"🎂 Order a cake for Saturday\""
    );
}

#[test]
fn the_fixture_s_plan_limits_reach_the_store() {
    let app = on_plan(json!({}));

    let limits = app.state().store.plan_limits.unwrap();
    assert!(!limits.reminders);
    assert!(limits.reminders_at_due);
}

#[test]
fn a_plan_without_reminders_mutes_the_action_and_says_why() {
    let mut app = on_plan(json!({ "reminders": false, "reminders_at_due": false }));
    focus(&mut app, "t-cake");
    assert!(!edit_reminders_can_run(&app));

    send(&mut app, [key('r')]);

    assert_eq!(
        entries(&app)[0],
        (
            "Your Todoist plan has no reminders".to_owned(),
            Choice::Inert
        )
    );
    send(&mut app, [press(KeyCode::Enter)]);
    assert!(prompt(&app).is_none());
}

#[test]
fn a_plan_with_reminders_at_the_due_time_only_offers_0() {
    let mut app = on_plan(json!({}));
    focus(&mut app, "t-cake");
    assert!(edit_reminders_can_run(&app));

    send(&mut app, [key('r')]);
    assert_eq!(
        entries(&app)[0],
        (
            "Add a reminder at the due time".to_owned(),
            Choice::AddReminder
        )
    );
    send(&mut app, [press(KeyCode::Enter)]);
    assert_eq!(app.state().input.text(), "0");
    send(&mut app, [press(KeyCode::Esc)]);

    let refused = add_reminder(&mut app, "t-cake", "30m");
    assert!(refused.is_empty());
    assert_eq!(
        prompt(&app).unwrap().error.as_deref(),
        Some("Your plan allows only 0, at the due time")
    );
    send(&mut app, [press(KeyCode::Esc)]);

    let sent = add_reminder(&mut app, "t-cake", "0");
    assert_eq!(sent[0].args["minute_offset"], 0);
}

#[test]
fn a_full_plan_allows_any_reminder() {
    let app = on_plan(json!({ "reminders": true }));

    assert!(edit_reminders_can_run(&app));
}
