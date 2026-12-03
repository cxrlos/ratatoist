#![cfg(test)]

//! `m` moves the focused task to another project or section through the
//! picker, on the demo account: one `item_move` naming only the project or
//! only the section, the task and its open subtasks in the new place at
//! once, and back together when Todoist refuses.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, Picker, State};
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo;
use ratatoist::todoist::model::Task;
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

/// The demo account with the task whose content is `content` focused in
/// its project's list, found through the palette.
fn focused_on(content: &str) -> App<TestBackend> {
    let mut app = demo();
    send(&mut app, [key(':')]);
    send(&mut app, typed(content));
    send(&mut app, [enter()]);
    assert_eq!(
        app.state()
            .selected_task()
            .map(|task| task.content.as_str()),
        Some(content)
    );
    app
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn enter() -> Event {
    Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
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

fn labels(app: &App<TestBackend>) -> Vec<String> {
    picker(app)
        .visible()
        .iter()
        .map(|(_, entry)| entry.label.clone())
        .collect()
}

fn current(app: &App<TestBackend>) -> Option<String> {
    let picker = picker(app);
    picker
        .visible()
        .iter()
        .find(|(index, _)| picker.is_current(*index))
        .map(|(_, entry)| entry.label.clone())
}

/// Opens the move picker and chooses the entry labelled `place`.
fn move_to(app: &mut App<TestBackend>, place: &str) -> Vec<SyncCommand> {
    send(app, [key('m')]);
    let at = labels(app).iter().position(|label| label == place).unwrap();
    let from = picker(app).selected_position().unwrap();
    // Letters type into the filter, so the arrow keys move.
    let arrow = if at > from {
        KeyCode::Down
    } else {
        KeyCode::Up
    };
    let mut events: Vec<Event> = (0..at.abs_diff(from))
        .map(|_| Event::Key(KeyEvent::new(arrow, KeyModifiers::NONE)))
        .collect();
    events.push(enter());
    commands(&send(app, events))
}

fn task<'a>(state: &'a State, id: &str) -> &'a Task {
    state.store.tasks.by_id(id).unwrap()
}

fn reject(app: &mut App<TestBackend>, command: &SyncCommand) {
    let rejection = format!(
        r#"{{"full_sync":false,"sync_token":"demo-token-2",
            "sync_status":{{"{}":{{"error_code":21,"error":"Project not found"}}}}}}"#,
        command.uuid
    );
    let response: SyncResponse = serde_json::from_str(&rejection).unwrap();
    app.handle(Event::CommandsSent {
        uuids: vec![command.uuid.clone()],
        result: Ok(Box::new(response)),
    })
    .unwrap();
}

#[test]
fn m_lists_the_inbox_then_the_projects_tree_with_sections_under_their_project() {
    let mut app = demo();
    let task = app.state().selected_task().cloned().unwrap();

    send(&mut app, [key('m')]);

    assert_eq!(picker(&app).title, format!("Move {} to", task.content));
    assert_eq!(
        labels(&app),
        [
            "Inbox",
            "Home",
            "Chores",
            "Repairs",
            "Kitchen renovation",
            "Reading",
            "Fitness",
            "Running",
            "Garden",
            "Atlas redesign",
            "Research",
            "Design",
            "Build",
            "Harbor app",
        ]
    );
    assert_eq!(current(&app).as_deref(), Some("Inbox"));
}

#[test]
fn the_task_s_section_is_its_current_place() {
    let mut app = focused_on("Replace the hallway bulb");

    send(&mut app, [key('m')]);

    assert_eq!(current(&app).as_deref(), Some("Repairs"));
}

#[test]
fn a_project_sends_one_item_move_with_only_the_project() {
    let mut app = demo();
    let id = app.state().selected_task().unwrap().id.clone();

    let sent = move_to(&mut app, "Home");

    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].r#type, "item_move");
    assert_eq!(
        sent[0].args,
        serde_json::json!({ "id": id, "project_id": "p-home" })
    );
    let moved = task(app.state(), &id);
    assert_eq!(moved.project_id, "p-home");
    assert_eq!(moved.section_id, None);
    assert!(app.state().visible_tasks().iter().all(|t| t.id != id));
    assert_eq!(app.state().notice.as_deref(), Some("Moved to Home"));
}

#[test]
fn a_section_sends_one_item_move_with_only_the_section() {
    let mut app = demo();
    let id = app.state().selected_task().unwrap().id.clone();

    let sent = move_to(&mut app, "Chores");

    assert_eq!(
        sent[0].args,
        serde_json::json!({ "id": id, "section_id": "s-chores" })
    );
    let moved = task(app.state(), &id);
    assert_eq!(moved.project_id, "p-home");
    assert_eq!(moved.section_id.as_deref(), Some("s-chores"));
    assert_eq!(
        app.state().notice.as_deref(),
        Some("Moved to Home / Chores")
    );
}

#[test]
fn the_current_place_sends_nothing() {
    let mut app = focused_on("Replace the hallway bulb");

    assert!(move_to(&mut app, "Repairs").is_empty());
    assert!(app.state().modals.is_empty());
}

#[test]
fn the_subtasks_move_along_and_roll_back_together() {
    let mut app = focused_on("Pick the tiles");

    let sent = move_to(&mut app, "Reading");

    assert_eq!(sent.len(), 1);
    for id in ["t-tiles", "t-samples", "t-grout", "t-worktop"] {
        assert_eq!(task(app.state(), id).project_id, "p-reading", "{id}");
    }
    assert_eq!(
        task(app.state(), "t-grout").parent_id.as_deref(),
        Some("t-samples")
    );

    reject(&mut app, &sent[0]);

    for id in ["t-tiles", "t-samples", "t-grout", "t-worktop"] {
        assert_eq!(task(app.state(), id).project_id, "p-kitchen", "{id}");
    }
    assert!(app.state().rollback_reason("t-tiles").is_some());
}

#[test]
fn a_moved_subtask_becomes_a_top_level_task_last_in_its_new_place() {
    let mut app = focused_on("Order tile samples");

    move_to(&mut app, "Home");

    let moved = task(app.state(), "t-samples");
    assert_eq!(moved.parent_id, None);
    assert_eq!(moved.project_id, "p-home");
    let last = app
        .state()
        .store
        .tasks
        .iter()
        .filter(|t| {
            t.project_id == "p-home"
                && t.section_id.is_none()
                && t.parent_id.is_none()
                && t.id != "t-samples"
        })
        .map(|t| t.child_order)
        .max()
        .unwrap();
    assert!(moved.child_order > last);
    let grout = task(app.state(), "t-grout");
    assert_eq!(grout.parent_id.as_deref(), Some("t-samples"));
    assert_eq!(grout.project_id, "p-home");
}

#[test]
fn a_sync_waits_to_change_a_subtask_until_the_move_settles() {
    let mut app = focused_on("Pick the tiles");
    let sent = move_to(&mut app, "Reading");
    let mut renamed = task(app.state(), "t-grout").clone();
    renamed.content = "Compare grout colours".to_owned();
    renamed.project_id = "p-kitchen".to_owned();
    let delta = serde_json::json!({
        "full_sync": false,
        "sync_token": "demo-token-2",
        "items": [renamed],
    });
    let delta: SyncResponse = serde_json::from_value(delta).unwrap();

    app.handle(Event::Synced(Ok(Box::new(delta)))).unwrap();
    assert_eq!(task(app.state(), "t-grout").project_id, "p-reading");

    reject(&mut app, &sent[0]);
    assert_eq!(
        task(app.state(), "t-grout").content,
        "Compare grout colours"
    );
}

#[test]
fn the_move_picker_at_80x24() {
    let mut app = demo();
    send(&mut app, [key('m')]);
    assert_snapshot!(app.backend());
}

#[test]
fn the_move_picker_at_120x36() {
    let mut app = demo_at(120, 36);
    send(&mut app, [key('m')]);
    assert_snapshot!(app.backend());
}
