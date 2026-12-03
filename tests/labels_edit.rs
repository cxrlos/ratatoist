#![cfg(test)]

//! `L` sets the focused task's labels from the picker in multi-select mode,
//! on the demo account: Tab and 1 to 9 mark and unmark, Enter sends one
//! `item_update` with the full list, Esc discards.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, Picker, State};
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatui::backend::TestBackend;

/// The demo account at `columns` x `rows`, on the Inbox's task list.
fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let config = ratatoist::config::parse("", &[]);
    let state = initial_state_from(
        &config,
        &UiSettings::default(),
        "*".to_owned(),
        now.clone(),
        false,
    );
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    send(&mut app, [key('1')]);
    app
}

fn demo() -> App<TestBackend> {
    demo_at(80, 24)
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

fn picker(app: &App<TestBackend>) -> &Picker {
    match app.state().top_modal() {
        Some(Modal::Picker(picker)) => picker,
        _ => panic!("no picker on top"),
    }
}

/// The labels the picker's filter leaves, in order.
fn labels(app: &App<TestBackend>) -> Vec<String> {
    picker(app)
        .visible()
        .iter()
        .map(|(_, entry)| entry.label.clone())
        .collect()
}

/// The labels the picker marks, in its order.
fn marked(app: &App<TestBackend>) -> Vec<String> {
    let picker = picker(app);
    picker
        .visible()
        .iter()
        .filter(|(index, _)| picker.is_marked(*index))
        .map(|(_, entry)| entry.label.clone())
        .collect()
}

fn screen(app: &App<TestBackend>) -> Vec<String> {
    let buffer = app.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn shows(app: &App<TestBackend>, text: &str) -> bool {
    screen(app).iter().any(|line| line.contains(text))
}

fn focused(state: &State) -> (String, Vec<String>) {
    let task = state.selected_task().unwrap();
    (task.id.clone(), task.labels.clone())
}

fn task_labels(state: &State, id: &str) -> Vec<String> {
    state.store.tasks.by_id(id).unwrap().labels.clone()
}

#[test]
fn l_opens_the_label_picker_with_the_task_s_labels_marked() {
    let mut app = demo();
    let task = app.state().selected_task().cloned().unwrap();

    send(&mut app, [key('L')]);

    assert!(picker(&app).is_multi());
    assert_eq!(picker(&app).title, format!("Labels of {}", task.content));
    assert_eq!(marked(&app), task.labels);
    let all = labels(&app);
    assert_eq!(all[0], "deep-work", "favourites come first");
    assert_eq!(all.len(), 12);
    assert!(shows(&app, "[x] "));
    assert!(shows(&app, "[ ] "));
}

#[test]
fn enter_over_the_label_picker_says_apply() {
    let mut app = demo();
    send(&mut app, [key('L')]);

    let word = ratatoist::keys::spec(ratatoist::app::Action::Accept)
        .unwrap()
        .hint_in(app.state())
        .unwrap()
        .word;

    assert_eq!(word, "apply");
    assert_eq!(picker(&app).accept_word(), Some("apply"));
}

#[test]
fn a_label_no_personal_label_names_is_listed_after_them() {
    let mut app = demo();
    let (id, _) = focused(app.state());
    let mut task = app.state().store.tasks.by_id(&id).cloned().unwrap();
    task.labels.push("from-a-teammate".to_owned());
    let delta = serde_json::json!({
        "full_sync": false,
        "sync_token": "demo-token-2",
        "items": [task],
    });
    let delta: SyncResponse = serde_json::from_value(delta).unwrap();
    app.handle(Event::Synced(Ok(Box::new(delta)))).unwrap();

    send(&mut app, [key('L')]);

    assert_eq!(labels(&app).last().unwrap(), "from-a-teammate");
    assert!(marked(&app).contains(&"from-a-teammate".to_owned()));
}

#[test]
fn tab_and_numbers_toggle_and_enter_sends_the_full_list_once() {
    let mut app = demo();
    let (id, before) = focused(app.state());
    send(&mut app, [key('L')]);
    let first = labels(&app)[0].clone();
    let second = labels(&app)[1].clone();

    let effects = send(&mut app, [press(KeyCode::Tab), key('2')]);
    assert!(commands(&effects).is_empty(), "toggling sends nothing");
    assert!(
        app.state().top_modal().is_some(),
        "a number toggles, not chooses"
    );
    let effects = send(&mut app, [press(KeyCode::Enter)]);

    let mut expected = before.clone();
    for label in [&first, &second] {
        match expected.iter().position(|l| l == label) {
            Some(at) => {
                expected.remove(at);
            }
            None => expected.push(label.clone()),
        }
    }
    let sent = commands(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].r#type, "item_update");
    assert_eq!(sent[0].args["id"], id.as_str());
    assert_eq!(sent[0].args["labels"], serde_json::json!(expected));
    assert_eq!(sent[0].args.as_object().unwrap().len(), 2);
    assert_eq!(task_labels(app.state(), &id), expected);
    assert!(app.state().modals.is_empty());
}

#[test]
fn typing_filters_and_numbers_count_what_is_left() {
    let mut app = demo();
    send(&mut app, [key('L')]);

    send(&mut app, typed("work"));
    assert_eq!(labels(&app), ["deep-work"]);
    send(&mut app, [key('1')]);

    assert_eq!(picker(&app).query(), "work");
    assert!(marked(&app).contains(&"deep-work".to_owned()));
}

#[test]
fn enter_with_no_change_sends_nothing() {
    let mut app = demo();
    send(&mut app, [key('L')]);

    let effects = send(&mut app, [press(KeyCode::Tab), press(KeyCode::Tab)]);
    let effects = [effects, send(&mut app, [press(KeyCode::Enter)])].concat();

    assert!(commands(&effects).is_empty());
    assert!(app.state().modals.is_empty());
}

#[test]
fn esc_discards_the_marks() {
    let mut app = demo();
    let (id, before) = focused(app.state());
    send(&mut app, [key('L')]);

    let effects = send(&mut app, [press(KeyCode::Tab), press(KeyCode::Esc)]);

    assert!(commands(&effects).is_empty());
    assert!(app.state().modals.is_empty());
    assert_eq!(task_labels(app.state(), &id), before);
}

#[test]
fn a_rejected_update_rolls_the_labels_back_with_the_failed_mark() {
    let mut app = demo();
    let (id, before) = focused(app.state());
    send(&mut app, [key('L'), press(KeyCode::Tab)]);
    let effects = send(&mut app, [press(KeyCode::Enter)]);
    let command = commands(&effects)[0].clone();
    assert_ne!(task_labels(app.state(), &id), before);

    let rejection = format!(
        r#"{{"full_sync":false,"sync_token":"demo-token-2",
            "sync_status":{{"{}":{{"error_code":20,"error":"Label not found"}}}}}}"#,
        command.uuid
    );
    let response: SyncResponse = serde_json::from_str(&rejection).unwrap();
    app.handle(Event::CommandsSent {
        uuids: vec![command.uuid.clone()],
        result: Ok(Box::new(response)),
    })
    .unwrap();

    assert_eq!(task_labels(app.state(), &id), before);
    assert!(app.state().rollback_reason(&id).is_some());
}

#[test]
fn the_label_picker_at_80x24() {
    let mut app = demo();
    send(&mut app, [key('L')]);
    assert_snapshot!(app.backend());
}

#[test]
fn the_label_picker_at_120x36() {
    let mut app = demo_at(120, 36);
    send(&mut app, [key('L')]);
    assert_snapshot!(app.backend());
}
