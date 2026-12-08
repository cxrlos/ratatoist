//! Marked tasks: `V` marks, `V` and Space mark and unmark while any task
//! is marked, Esc clears, and completing, the priority, the labels, the due
//! date and moving apply to every marked task as one batch.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{Action, App, Effect, Event, Modal, Picker};
use ratatoist::keys::{self, Context, Key, Resolution};
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo;
use ratatoist::todoist::model::Task;
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

/// Monday 23 November 2026, 09:00.
fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn app_at(sync: Value, columns: u16, rows: u16) -> App<TestBackend> {
    let config = ratatoist::config::parse("", &[]);
    let state = initial_state_from(
        &config,
        &UiSettings::default(),
        "*".to_owned(),
        now(),
        false,
    );
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    let sync: Box<SyncResponse> = Box::new(serde_json::from_value(sync).unwrap());
    app.handle(Event::Synced(Ok(sync))).unwrap();
    send(&mut app, [key('1')]);
    app
}

/// The demo account at `columns` x `rows`, on the Inbox.
fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    app_at(demo::account(&now()).sync, columns, rows)
}

fn demo() -> App<TestBackend> {
    demo_at(120, 36)
}

/// `item` in the Inbox.
fn item(id: &str, content: &str) -> Value {
    json!({
        "id": id, "project_id": "p-inbox", "content": content, "priority": 1,
        "child_order": 1, "checked": false, "is_deleted": false,
    })
}

/// An account whose Inbox holds `items`, with a Home project beside it.
fn account(items: Vec<Value>) -> Value {
    json!({
        "full_sync": true,
        "sync_token": "marks",
        "user": { "id": "u-mara", "full_name": "Mara Quill" },
        "projects": [
            { "id": "p-inbox", "name": "Inbox", "child_order": 0, "inbox_project": true },
            { "id": "p-home", "name": "Home", "child_order": 1 },
        ],
        "items": items,
    })
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
    events
        .into_iter()
        .flat_map(|event| app.handle(event).unwrap())
        .collect()
}

fn keys(app: &mut App<TestBackend>, typed: &str) -> Vec<Effect> {
    send(app, typed.chars().map(key))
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

fn focused_id(app: &App<TestBackend>) -> String {
    app.state()
        .selected_task()
        .map(|task| task.id.clone())
        .unwrap_or_default()
}

/// Moves the focus to task `id`, from the top of the list.
fn focus(app: &mut App<TestBackend>, id: &str) {
    keys(app, "gg");
    for _ in 0..200 {
        if focused_id(app) == id {
            return;
        }
        keys(app, "j");
    }
    panic!("{id} is not on this list");
}

/// Marks each of `ids`, `V` first and Space after it.
fn mark(app: &mut App<TestBackend>, ids: &[&str]) {
    for id in ids {
        focus(app, id);
        let typed = if app.state().selection.is_empty() {
            'V'
        } else {
            ' '
        };
        send(app, [key(typed)]);
    }
}

fn task<'a>(app: &'a App<TestBackend>, id: &str) -> &'a Task {
    app.state().store.tasks.by_id(id).unwrap()
}

/// The flushes among `effects`, each its commands.
fn flushes(effects: &[Effect]) -> Vec<Vec<SyncCommand>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendCommands(commands) => Some(commands.clone()),
            _ => None,
        })
        .collect()
}

fn commands(effects: &[Effect]) -> Vec<SyncCommand> {
    flushes(effects).into_iter().flatten().collect()
}

/// The answer to `commands`: each ok but the ones `rejected` names.
fn answer(commands: &[SyncCommand], rejected: &[&str]) -> Event {
    let statuses: serde_json::Map<String, Value> = commands
        .iter()
        .map(|command| {
            let status = if rejected.contains(&command.args["id"].as_str().unwrap_or("")) {
                json!({ "error_code": 22, "error": "Item not found", "error_tag": "ITEM_NOT_FOUND" })
            } else {
                json!("ok")
            };
            (command.uuid.clone(), status)
        })
        .collect();
    let body = json!({
        "full_sync": false,
        "sync_token": "after-marks",
        "sync_status": statuses,
    });
    Event::CommandsSent {
        uuids: commands
            .iter()
            .map(|command| command.uuid.clone())
            .collect(),
        result: Ok(Box::new(serde_json::from_value(body).unwrap())),
    }
}

fn picker(app: &App<TestBackend>) -> &Picker {
    match app.state().top_modal() {
        Some(Modal::Picker(picker)) => picker,
        other => panic!("no picker on top: {other:?}"),
    }
}

fn resolve(app: &App<TestBackend>, key: Key) -> Resolution {
    let state = app.state();
    state.keymap.resolve(
        &keys::active_contexts(state),
        keys::active_overlay(state),
        &[key],
    )
}

#[test]
fn v_marks_v_and_space_toggle_and_esc_clears() {
    let mut app = demo();

    mark(&mut app, &["t-plumber"]);
    assert!(app.state().selection.contains("t-plumber"));
    assert_eq!(keys::active_contexts(app.state())[0], Context::Selection);

    focus(&mut app, "t-library");
    keys(&mut app, " ");
    focus(&mut app, "t-cake");
    keys(&mut app, "V");
    assert_eq!(app.state().selection.len(), 3);

    keys(&mut app, " ");
    assert!(!app.state().selection.contains("t-cake"));
    assert_eq!(app.state().selection.len(), 2);

    send(&mut app, [press(KeyCode::Esc)]);
    assert!(app.state().selection.is_empty());
    assert_ne!(keys::active_contexts(app.state())[0], Context::Selection);
}

#[test]
fn space_folds_with_nothing_marked_and_marks_with_marks() {
    let mut parent = item("t-parent", "Plan the trip");
    parent["child_order"] = json!(1);
    let mut child = item("t-child", "Book the train");
    child["parent_id"] = json!("t-parent");
    let mut app = app_at(account(vec![parent, child]), 120, 36);

    assert_eq!(
        resolve(&app, Key::char(' ')),
        Resolution::Action(Action::ToggleFold)
    );
    keys(&mut app, " ");
    assert!(app.state().is_collapsed("t-parent"));
    keys(&mut app, " ");

    keys(&mut app, "V");
    assert_eq!(
        resolve(&app, Key::char(' ')),
        Resolution::Action(Action::ToggleMark)
    );
    assert_eq!(
        resolve(&app, Key::named(KeyCode::Esc)),
        Resolution::Action(Action::ClearSelection)
    );
    keys(&mut app, "j ");
    assert!(app.state().selection.contains("t-child"));
    assert!(!app.state().is_collapsed("t-parent"));
}

#[test]
fn showing_another_screen_drops_the_marks() {
    let mut app = demo();
    mark(&mut app, &["t-plumber", "t-library"]);

    keys(&mut app, "2");

    assert!(app.state().selection.is_empty());
}

#[test]
fn showing_another_week_of_upcoming_drops_the_marks() {
    let mut app = demo();
    keys(&mut app, "3");
    keys(&mut app, "V");
    assert_eq!(app.state().selection.len(), 1);

    keys(&mut app, "]");

    assert_eq!(app.state().upcoming_week, 1);
    assert!(app.state().selection.is_empty());
}

#[test]
fn a_full_sync_drops_the_marks_and_a_deleted_task_its_own() {
    let mut app = demo();
    mark(&mut app, &["t-plumber", "t-library"]);

    let delta = json!({
        "full_sync": false,
        "sync_token": "deleted",
        "items": [{ "id": "t-library", "project_id": "inbox", "content": "x", "is_deleted": true }],
    });
    app.handle(Event::Synced(Ok(Box::new(
        serde_json::from_value(delta).unwrap(),
    ))))
    .unwrap();
    assert!(app.state().selection.contains("t-plumber"));
    assert!(!app.state().selection.contains("t-library"));

    let full: SyncResponse = serde_json::from_value(demo::account(&now()).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(full)))).unwrap();
    assert!(app.state().selection.is_empty());
}

#[test]
fn marked_rows_show_the_marked_glyph_and_the_title_the_count() {
    let mut app = demo();
    mark(&mut app, &["t-plumber", "t-cake"]);

    let text = screen(&app);

    assert!(text.contains("Inbox · 2 selected"), "{text}");
    assert_eq!(text.matches("■ ").count(), 2, "{text}");
    assert!(text.contains("■ Call the plumber"), "{text}");
    assert!(text.contains("○ Return the library books"), "{text}");
}

#[test]
fn x_completes_every_marked_task_in_list_order_and_clears_the_marks() {
    let mut app = demo();
    mark(&mut app, &["t-cake", "t-plumber", "t-library"]);

    let sent = flushes(&keys(&mut app, "x"));

    assert_eq!(sent.len(), 1);
    let ids: Vec<&str> = sent[0]
        .iter()
        .map(|command| command.args["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["t-plumber", "t-library", "t-cake"]);
    assert!(sent[0].iter().all(|command| command.r#type == "item_close"));
    assert!(task(&app, "t-cake").checked);
    assert!(app.state().selection.is_empty());
    assert_eq!(app.state().notice.as_deref(), Some("Completed 3 tasks"));
}

#[test]
fn x_reopens_the_marked_tasks_when_every_one_is_completed() {
    let mut done = item("t-done", "Water the plants");
    done["checked"] = json!(true);
    let mut also = item("t-also", "Feed the cat");
    also["checked"] = json!(true);
    let mut app = app_at(account(vec![item("t-open", "Sweep"), done, also]), 120, 36);
    keys(&mut app, "f3");
    mark(&mut app, &["t-done", "t-also"]);

    let sent = commands(&keys(&mut app, "x"));

    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|command| command.r#type == "item_reopen"));
    assert_eq!(app.state().notice.as_deref(), Some("Reopened 2 tasks"));
}

/// An Inbox of `count` tasks, `t-0` first.
fn many(count: usize) -> Value {
    account(
        (0..count)
            .map(|n| {
                let mut task = item(&format!("t-{n}"), &format!("Chore {n}"));
                task["child_order"] = json!(n);
                task
            })
            .collect(),
    )
}

#[test]
fn a_hundred_and_fifty_marked_tasks_complete_in_two_flushes_and_one_u_reopens_them() {
    let mut app = app_at(many(150), 120, 36);
    keys(&mut app, "V");
    for _ in 1..150 {
        keys(&mut app, "j ");
    }
    assert_eq!(app.state().selection.len(), 150);

    let sent = flushes(&keys(&mut app, "x"));

    let sizes: Vec<usize> = sent.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
    let mut ids: Vec<&str> = sent
        .iter()
        .flatten()
        .map(|command| command.args["id"].as_str().unwrap())
        .collect();
    ids.dedup();
    assert_eq!(ids.len(), 150);
    for flush in &sent {
        app.handle(answer(flush, &[])).unwrap();
    }

    let undone = flushes(&keys(&mut app, "u"));

    let sizes: Vec<usize> = undone.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
    assert!(
        undone
            .iter()
            .flatten()
            .all(|command| command.r#type == "item_uncomplete")
    );
    assert!(!task(&app, "t-149").checked);
}

#[test]
fn a_rejected_command_in_a_batch_rolls_back_only_its_task() {
    let mut app = demo();
    mark(&mut app, &["t-library", "t-insurance", "t-weekend"]);
    keys(&mut app, "p");
    assert_eq!(picker(&app).title, "Priority of 3 tasks");

    let sent = commands(&keys(&mut app, "1"));
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|command| command.args["priority"] == 4));
    app.handle(answer(&sent, &["t-insurance"])).unwrap();

    assert_eq!(task(&app, "t-library").priority, 4);
    assert_eq!(task(&app, "t-weekend").priority, 4);
    assert_eq!(task(&app, "t-insurance").priority, 1);
    assert!(app.state().rollback_reason("t-insurance").is_some());
    assert!(app.state().rollback_reason("t-library").is_none());
}

#[test]
fn the_tri_state_label_picker_keeps_the_labels_left_alone_on_each_task() {
    let mut app = demo();
    mark(&mut app, &["t-plumber", "t-library", "t-insurance"]);
    keys(&mut app, "L");
    let shown = |app: &App<TestBackend>, name: &str| {
        let picker = picker(app);
        let index = picker
            .visible()
            .iter()
            .find(|(_, entry)| entry.label == name)
            .map(|(index, _)| *index)
            .unwrap();
        (picker.is_marked(index), picker.is_partial(index))
    };
    assert_eq!(picker(&app).title, "Labels of 3 tasks");
    assert_eq!(shown(&app, "errand"), (false, true));
    assert_eq!(shown(&app, "phone"), (false, true));
    assert_eq!(shown(&app, "waiting"), (false, false));

    keys(&mut app, "errand");
    send(&mut app, [press(KeyCode::Tab)]);
    assert_eq!(shown(&app, "errand"), (true, false));
    let sent = commands(&send(&mut app, [press(KeyCode::Enter)]));

    let labels: Vec<(&str, &Value)> = sent
        .iter()
        .map(|command| {
            (
                command.args["id"].as_str().unwrap(),
                &command.args["labels"],
            )
        })
        .collect();
    assert_eq!(
        labels,
        [
            ("t-plumber", &json!(["phone", "errand"])),
            ("t-insurance", &json!(["computer", "errand"])),
        ]
    );
    assert_eq!(
        app.state().notice.as_deref(),
        Some("Changed the labels of 2 tasks")
    );
}

#[test]
fn tab_cycles_a_partly_marked_label_to_marked_to_unmarked_and_back() {
    let mut app = demo();
    mark(&mut app, &["t-plumber", "t-library"]);
    keys(&mut app, "Lphone");
    let state_of = |app: &App<TestBackend>| {
        let picker = picker(app);
        let index = picker.visible()[0].0;
        (picker.is_marked(index), picker.is_partial(index))
    };

    let mut seen = vec![state_of(&app)];
    for _ in 0..3 {
        send(&mut app, [press(KeyCode::Tab)]);
        seen.push(state_of(&app));
    }

    assert_eq!(
        seen,
        [(false, true), (true, false), (false, false), (false, true)]
    );
}

fn family() -> Value {
    let mut child = item("t-child", "Book the train");
    child["parent_id"] = json!("t-parent");
    let mut grandchild = item("t-grandchild", "Pick a seat");
    grandchild["parent_id"] = json!("t-child");
    account(vec![
        item("t-parent", "Plan the trip"),
        child,
        grandchild,
        item("t-other", "Pack"),
    ])
}

#[test]
fn a_marked_parent_and_its_marked_subtask_move_with_one_item_move() {
    let mut app = app_at(family(), 120, 36);
    mark(&mut app, &["t-parent", "t-child", "t-other"]);
    keys(&mut app, "m");
    assert_eq!(picker(&app).title, "Move 3 tasks to");

    keys(&mut app, "Home");
    let sent = commands(&send(&mut app, [press(KeyCode::Enter)]));

    let moves: Vec<(&str, &Value)> = sent
        .iter()
        .map(|command| {
            (
                command.args["id"].as_str().unwrap(),
                &command.args["project_id"],
            )
        })
        .collect();
    assert_eq!(
        moves,
        [
            ("t-parent", &json!("p-home")),
            ("t-other", &json!("p-home"))
        ]
    );
    assert!(sent.iter().all(|command| command.r#type == "item_move"));
    assert_eq!(task(&app, "t-grandchild").project_id, "p-home");
    assert_eq!(app.state().notice.as_deref(), Some("Moved 3 tasks to Home"));
}

#[test]
fn d_asks_one_due_date_for_every_marked_task() {
    let mut app = demo();
    mark(&mut app, &["t-plumber", "t-library", "t-cake"]);

    keys(&mut app, "d");
    assert!(screen(&app).contains("Due date of 3 tasks"));
    keys(&mut app, "fri");
    let sent = commands(&send(&mut app, [press(KeyCode::Enter)]));

    assert_eq!(sent.len(), 3);
    assert!(
        sent.iter()
            .all(|command| command.args["due_string"] == "fri")
    );
    assert!(app.state().selection.is_empty());
}

#[test]
fn tt_moves_every_marked_task_to_today() {
    let mut app = demo();
    mark(&mut app, &["t-library", "t-insurance"]);

    let sent = commands(&keys(&mut app, "tt"));

    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter()
            .all(|command| command.args["due"]["date"] == "2026-11-23")
    );
    assert_eq!(
        app.state().notice.as_deref(),
        Some("Moved 2 tasks to today")
    );
}

#[test]
fn the_edits_of_one_task_are_muted_while_tasks_are_marked() {
    let mut app = demo();
    mark(&mut app, &["t-plumber"]);

    for id in [
        "edit-content",
        "edit-description",
        "comment",
        "edit-deadline",
        "edit-reminders",
        "add-task",
    ] {
        let spec = keys::by_id(id).unwrap();
        assert!(!spec.availability(app.state()).can_run(), "{id}");
    }
    for typed in ["e", "E", "c", "D", "r", "a"] {
        let effects = keys(&mut app, typed);
        assert!(effects.is_empty(), "{typed}: {effects:?}");
        assert!(app.state().top_modal().is_none(), "{typed}");
    }
    assert_eq!(app.state().selection.len(), 1);
}

#[test]
fn marked_rows_and_the_selection_bar_at_120x36() {
    let mut app = demo_at(120, 36);
    mark(&mut app, &["t-plumber", "t-insurance", "t-cake"]);
    assert_snapshot!(app.backend());
}

#[test]
fn marked_rows_and_the_selection_bar_at_80x24() {
    let mut app = demo_at(80, 24);
    mark(&mut app, &["t-plumber", "t-insurance", "t-cake"]);
    assert_snapshot!(app.backend());
}

#[test]
fn the_tri_state_label_picker_at_120x36() {
    let mut app = demo_at(120, 36);
    mark(&mut app, &["t-plumber", "t-library", "t-cake"]);
    keys(&mut app, "L");
    send(&mut app, [press(KeyCode::Tab)]);
    assert_snapshot!(app.backend());
}

#[test]
fn the_tri_state_label_picker_at_80x24() {
    let mut app = demo_at(80, 24);
    mark(&mut app, &["t-plumber", "t-library", "t-cake"]);
    keys(&mut app, "L");
    send(&mut app, [press(KeyCode::Tab)]);
    assert_snapshot!(app.backend());
}

/// Each task named by `commands`, in order.
fn ids(commands: &[SyncCommand]) -> Vec<&str> {
    commands
        .iter()
        .map(|command| command.args["id"].as_str().unwrap())
        .collect()
}

#[test]
fn completing_a_marked_parent_and_subtask_closes_the_parent_and_one_u_reopens_each_once() {
    let mut app = app_at(family(), 120, 36);
    mark(&mut app, &["t-parent", "t-child"]);

    let sent = commands(&keys(&mut app, "x"));

    assert_eq!(ids(&sent), ["t-parent"]);
    assert_eq!(sent[0].r#type, "item_close");
    assert_eq!(app.state().notice.as_deref(), Some("Completed 2 tasks"));
    app.handle(answer(&sent, &[])).unwrap();

    let undone = flushes(&keys(&mut app, "u"));

    assert_eq!(undone.len(), 1);
    let mut reopened = ids(&undone[0]);
    reopened.sort_unstable();
    assert_eq!(reopened, ["t-child", "t-grandchild", "t-parent"]);
    assert!(
        undone[0]
            .iter()
            .all(|command| command.r#type == "item_uncomplete")
    );
}

#[test]
fn a_marked_recurring_parent_completes_alone_so_its_marked_subtask_gets_its_own_command() {
    let mut parent = item("t-parent", "Water the plants");
    parent["due"] = json!({ "date": "2026-11-23", "string": "every day", "is_recurring": true });
    let mut child = item("t-child", "Fill the can");
    child["parent_id"] = json!("t-parent");
    let mut app = app_at(account(vec![parent, child]), 120, 36);
    mark(&mut app, &["t-parent", "t-child"]);

    let sent = commands(&keys(&mut app, "x"));

    let sent: Vec<(&str, &str)> = sent
        .iter()
        .map(|command| {
            (
                command.args["id"].as_str().unwrap(),
                command.r#type.as_str(),
            )
        })
        .collect();
    assert_eq!(
        sent,
        [("t-parent", "item_complete"), ("t-child", "item_close")]
    );
}

#[test]
fn reopening_a_marked_parent_and_subtask_sends_one_command_each_and_one_u_closes_each_once() {
    let mut parent = item("t-parent", "Plan the trip");
    parent["checked"] = json!(true);
    let mut child = item("t-child", "Book the train");
    child["parent_id"] = json!("t-parent");
    child["checked"] = json!(true);
    let mut app = app_at(
        account(vec![item("t-open", "Pack"), parent, child]),
        120,
        36,
    );
    keys(&mut app, "f3");
    mark(&mut app, &["t-parent", "t-child"]);

    let sent = commands(&keys(&mut app, "x"));

    assert_eq!(ids(&sent), ["t-parent", "t-child"]);
    assert!(sent.iter().all(|command| command.r#type == "item_reopen"));
    app.handle(answer(&sent, &[])).unwrap();
    let undone = flushes(&keys(&mut app, "u"));
    assert_eq!(undone.len(), 1);
    let mut closed = ids(&undone[0]);
    closed.sort_unstable();
    closed.dedup();
    assert_eq!(closed.len(), undone[0].len());
}

#[test]
fn opening_another_list_on_the_same_screen_drops_the_marks() {
    let mut app = demo();
    keys(&mut app, "4");
    send(&mut app, [press(KeyCode::Enter)]);
    let first = app.state().list_title();
    keys(&mut app, "V");
    assert_eq!(app.state().selection.len(), 1);

    send(&mut app, [ctrl('k')]);
    keys(&mut app, "Kitchen renovation");
    send(&mut app, [press(KeyCode::Enter)]);

    assert_eq!(app.state().list_title(), "Kitchen renovation");
    assert_ne!(first, "Kitchen renovation");
    assert!(app.state().selection.is_empty());
}

#[test]
fn a_priority_for_a_hundred_and_fifty_marked_tasks_goes_in_two_flushes_and_one_u_undoes_it() {
    let mut app = app_at(many(150), 120, 36);
    keys(&mut app, "V");
    for _ in 1..150 {
        keys(&mut app, "j ");
    }
    assert_eq!(app.state().selection.len(), 150);

    keys(&mut app, "p");
    let sent = flushes(&keys(&mut app, "1"));

    let sizes: Vec<usize> = sent.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
    assert!(sent.iter().flatten().all(|command| {
        command.r#type == "item_update" && command.args["priority"] == json!(4)
    }));
    assert_eq!(task(&app, "t-149").priority, 4);
    for flush in &sent {
        app.handle(answer(flush, &[])).unwrap();
    }

    let undone = flushes(&keys(&mut app, "u"));

    let sizes: Vec<usize> = undone.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
    assert!(
        undone
            .iter()
            .flatten()
            .all(|command| command.args["priority"] == json!(1))
    );
    assert_eq!(task(&app, "t-0").priority, 1);
    assert_eq!(task(&app, "t-149").priority, 1);
}
