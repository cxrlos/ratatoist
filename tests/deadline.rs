#![cfg(test)]

//! `D` sets or clears the focused task's deadline: a day read against
//! today, sent as an optimistic `item_update` that rolls back when refused.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, Prompt, PromptField, State};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatui::backend::TestBackend;
use serde_json::json;

/// The demo account at `columns` x `rows`, on the Inbox's task list.
fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now.clone())).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    send(&mut app, [key('1')]);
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

fn prompt(app: &App<TestBackend>) -> Option<&Prompt> {
    match app.state().top_modal() {
        Some(Modal::Prompt(prompt)) => Some(prompt),
        _ => None,
    }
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

fn deadline_of(app: &App<TestBackend>, id: &str) -> Option<String> {
    let task = app.state().store.tasks.by_id(id).unwrap();
    task.deadline.as_ref().map(|d| d.date.clone())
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

/// Enter in the deadline prompt of `id` after typing `text`.
fn set_deadline(app: &mut App<TestBackend>, id: &str, text: &str) -> Vec<SyncCommand> {
    focus(app, id);
    send(app, [key('D')]);
    send(app, typed(text));
    commands(&send(app, [press(KeyCode::Enter)]))
}

#[test]
fn d_opens_the_deadline_prompt_with_the_deadline_in_force() {
    let mut app = demo_at(119, 36);
    focus(&mut app, "t-shopping");

    send(&mut app, [key('D')]);

    let prompt = prompt(&app).unwrap();
    assert_eq!(prompt.field, PromptField::Deadline);
    assert_eq!(prompt.task_id, "t-shopping");
    assert!(app.state().input.is_empty());
    let screen = screen(&app);
    assert_eq!(prompt.subject, "買い物リストを作る");
    assert!(screen.contains("Deadline of"), "{screen}");
    assert!(screen.contains("Now  tomorrow"), "{screen}");
}

#[test]
fn a_task_without_a_deadline_says_so() {
    let mut app = demo_at(119, 36);
    focus(&mut app, "t-plumber");

    send(&mut app, [key('D')]);

    assert!(screen(&app).contains("Now  no deadline"));
}

#[test]
fn a_day_sets_the_deadline_at_once_and_sends_it() {
    let mut app = demo_at(80, 24);

    let sent = set_deadline(&mut app, "t-plumber", "fri");

    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].r#type, "item_update");
    assert_eq!(
        sent[0].args,
        json!({ "id": "t-plumber", "deadline": { "date": "2026-11-27" } })
    );
    assert_eq!(
        deadline_of(&app, "t-plumber").as_deref(),
        Some("2026-11-27")
    );
    assert!(prompt(&app).is_none());
}

#[test]
fn clear_or_an_empty_line_removes_the_deadline() {
    for text in ["clear", ""] {
        let mut app = demo_at(80, 24);

        let sent = set_deadline(&mut app, "t-shopping", text);

        assert_eq!(
            sent[0].args,
            json!({ "id": "t-shopping", "deadline": null }),
            "{text:?}"
        );
        assert_eq!(deadline_of(&app, "t-shopping"), None);
    }
}

#[test]
fn text_naming_no_day_keeps_the_prompt_open_with_the_reason() {
    let mut app = demo_at(80, 24);

    let sent = set_deadline(&mut app, "t-plumber", "someday");

    assert!(sent.is_empty());
    let prompt = prompt(&app).unwrap();
    assert_eq!(prompt.field, PromptField::Deadline);
    assert!(prompt.error.is_some());
    assert!(screen(&app).contains("Not a day"));
    assert_eq!(deadline_of(&app, "t-plumber"), None);
}

#[test]
fn a_refused_deadline_rolls_back_with_the_failed_mark() {
    let mut app = demo_at(80, 24);
    let before = deadline_of(&app, "t-shopping");
    let sent = set_deadline(&mut app, "t-shopping", "+2w");
    assert_eq!(
        deadline_of(&app, "t-shopping").as_deref(),
        Some("2026-12-07")
    );

    let uuid = sent[0].uuid.clone();
    let refused: SyncResponse = serde_json::from_value(json!({
        "sync_token": "after-write",
        "full_sync": false,
        "sync_status": { uuid.clone(): { "error_code": 20, "error": "Invalid argument value" } },
    }))
    .unwrap();
    app.handle(Event::CommandsSent {
        uuids: vec![uuid],
        result: Ok(Box::new(refused)),
    })
    .unwrap();

    assert_eq!(deadline_of(&app, "t-shopping"), before);
    assert!(app.state().rollback_reason("t-shopping").is_some());
}

#[test]
fn the_deadline_prompt_at_80x24() {
    let mut app = demo_at(80, 24);
    focus(&mut app, "t-shopping");
    send(&mut app, [key('D')]);
    send(&mut app, typed("fri"));

    assert_snapshot!(app.backend());
}

#[test]
fn the_deadline_prompt_in_the_detail_at_120x36() {
    let mut app = demo_at(120, 36);
    focus(&mut app, "t-shopping");
    send(&mut app, [key('D')]);
    send(&mut app, typed("fri"));

    assert_snapshot!(app.backend());
}
