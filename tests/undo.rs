#![cfg(test)]

//! `u` undoes the user's writes this session that Todoist accepted, newest
//! first, driven through the app on the demo account on a fixed Monday.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, Picker, State, can_undo};
use ratatoist::todoist::model::Task;
use ratatoist::todoist::sync::{SyncCommand, SyncRequest, SyncResponse};
use ratatoist::todoist::{ClientError, TodoistClient, demo};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

/// Monday 23 November 2026, 09:00.
fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn app_with(sync: Value) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(120, 36), State::new(now())).unwrap();
    let sync: Box<SyncResponse> = Box::new(serde_json::from_value(sync).unwrap());
    app.handle(Event::Synced(Ok(sync))).unwrap();
    app
}

fn app() -> App<TestBackend> {
    app_with(demo::account(&now()).sync)
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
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

fn keys(app: &mut App<TestBackend>, typed: &str) -> Vec<Effect> {
    send(app, typed.chars().map(key))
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

fn single_command(effects: &[Effect]) -> SyncCommand {
    let flushes = flushes(effects);
    assert_eq!(flushes.len(), 1, "{effects:?}");
    assert_eq!(flushes[0].len(), 1, "{effects:?}");
    flushes[0][0].clone()
}

/// Todoist's answer to `commands`: each accepted, or rejected when
/// `rejected`, with `items` as its version of the tasks.
fn answer(app: &mut App<TestBackend>, commands: &[SyncCommand], rejected: bool, items: Value) {
    let status = if rejected {
        json!({ "error_code": 22, "error": "Item not found", "error_tag": "ITEM_NOT_FOUND" })
    } else {
        json!("ok")
    };
    let statuses: serde_json::Map<String, Value> = commands
        .iter()
        .map(|command| (command.uuid.clone(), status.clone()))
        .collect();
    let body = json!({
        "full_sync": false,
        "sync_token": "after-write",
        "sync_status": statuses,
        "items": items,
    });
    app.handle(Event::CommandsSent {
        uuids: commands
            .iter()
            .map(|command| command.uuid.clone())
            .collect(),
        result: Ok(Box::new(serde_json::from_value(body).unwrap())),
    })
    .unwrap();
}

fn accept(app: &mut App<TestBackend>, command: &SyncCommand) {
    answer(app, std::slice::from_ref(command), false, json!([]));
}

/// Focuses the task whose content is `content` in its project's list,
/// through the palette.
fn focus_on(app: &mut App<TestBackend>, content: &str) {
    send(app, [key(':')]);
    send(app, typed(content));
    send(app, [press(KeyCode::Enter)]);
    assert_eq!(
        app.state()
            .selected_task()
            .map(|task| task.content.as_str()),
        Some(content)
    );
}

fn focused_on(content: &str) -> App<TestBackend> {
    let mut app = app();
    focus_on(&mut app, content);
    app
}

fn task<'a>(app: &'a App<TestBackend>, id: &str) -> &'a Task {
    app.state().store.tasks.by_id(id).unwrap()
}

fn notice(app: &App<TestBackend>) -> Option<&str> {
    app.state().notice.as_deref()
}

/// `u`, which must send exactly one command.
fn undo(app: &mut App<TestBackend>) -> SyncCommand {
    assert!(can_undo(app.state()));
    single_command(&keys(app, "u"))
}

fn picker(app: &App<TestBackend>) -> &Picker {
    match app.state().top_modal() {
        Some(Modal::Picker(picker)) => picker,
        _ => panic!("no picker on top"),
    }
}

/// Opens the move picker and chooses the entry labelled `place`.
fn move_to(app: &mut App<TestBackend>, place: &str) -> SyncCommand {
    send(app, [key('m')]);
    let labels: Vec<String> = picker(app)
        .visible()
        .iter()
        .map(|(_, entry)| entry.label.clone())
        .collect();
    let at = labels.iter().position(|label| label == place).unwrap();
    let from = picker(app).selected_position().unwrap();
    let arrow = if at > from {
        KeyCode::Down
    } else {
        KeyCode::Up
    };
    let mut events: Vec<Event> = (0..at.abs_diff(from)).map(|_| press(arrow)).collect();
    events.push(press(KeyCode::Enter));
    single_command(&send(app, events))
}

#[test]
fn an_empty_stack_mutes_u_and_u_sends_nothing() {
    let mut app = app();

    assert!(!can_undo(app.state()));
    assert!(flushes(&keys(&mut app, "u")).is_empty());
}

#[test]
fn undoing_a_completion_reopens_the_task() {
    let mut app = focused_on("Return the library books");
    let complete = single_command(&keys(&mut app, "x"));
    accept(&mut app, &complete);

    let undone = undo(&mut app);

    assert_eq!(undone.r#type, "item_uncomplete");
    assert_eq!(undone.args, json!({ "id": "t-library" }));
    assert!(!task(&app, "t-library").checked);
    assert_eq!(
        notice(&app),
        Some("Undid: complete \"Return the library books\"")
    );
}

#[test]
fn undoing_a_completion_reopens_the_subtasks_todoist_completed_with_it() {
    let mut app = focused_on("Pick the tiles");
    let complete = single_command(&keys(&mut app, "x"));
    let family = ["t-tiles", "t-samples", "t-worktop", "t-grout"];
    let completed: Vec<Value> = family
        .iter()
        .map(|id| {
            let mut item = serde_json::to_value(task(&app, id)).unwrap();
            item["checked"] = json!(true);
            item
        })
        .collect();
    answer(
        &mut app,
        std::slice::from_ref(&complete),
        false,
        json!(completed),
    );
    assert!(family.iter().all(|id| task(&app, id).checked));

    let flushes = flushes(&keys(&mut app, "u"));

    assert_eq!(flushes.len(), 1, "{flushes:?}");
    let undone: Vec<(&str, &Value)> = flushes[0]
        .iter()
        .map(|command| (command.r#type.as_str(), &command.args))
        .collect();
    let expected: Vec<Value> = family.iter().map(|id| json!({ "id": id })).collect();
    assert_eq!(
        undone,
        expected
            .iter()
            .map(|args| ("item_uncomplete", args))
            .collect::<Vec<_>>()
    );
    assert!(family.iter().all(|id| !task(&app, id).checked));
}

#[test]
fn a_subtask_already_done_stays_done_when_its_parent_s_completion_is_undone() {
    let mut app = focused_on("Order tile samples");
    let grout = {
        send(&mut app, [press(KeyCode::Down)]);
        assert_eq!(
            app.state().selected_task().map(|t| t.id.as_str()),
            Some("t-grout")
        );
        single_command(&keys(&mut app, "x"))
    };
    accept(&mut app, &grout);
    send(&mut app, [press(KeyCode::Up)]);
    let samples = single_command(&keys(&mut app, "x"));
    accept(&mut app, &samples);

    let flushes = flushes(&keys(&mut app, "u"));

    assert_eq!(flushes.len(), 1);
    assert_eq!(flushes[0].len(), 1);
    assert_eq!(flushes[0][0].args, json!({ "id": "t-samples" }));
    assert!(task(&app, "t-grout").checked);
}

#[test]
fn undoing_a_recurring_completion_moves_the_date_back() {
    let mut app = focused_on("Read 20 pages");
    let complete = single_command(&keys(&mut app, "x"));
    assert_eq!(complete.r#type, "item_complete");
    let mut next = demo::account(&now()).sync["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "t-pages")
        .unwrap()
        .clone();
    next["due"]["date"] = json!("2026-11-24");
    answer(&mut app, &[complete], false, json!([next]));
    assert_eq!(
        task(&app, "t-pages").due.as_ref().unwrap().date,
        "2026-11-24"
    );

    let undone = undo(&mut app);

    assert_eq!(undone.r#type, "item_update_date_complete");
    assert_eq!(
        undone.args,
        json!({
            "id": "t-pages",
            "due": {
                "date": "2026-11-23",
                "string": "every day",
                "lang": "en",
                "is_recurring": true,
            },
            "is_forward": false,
        })
    );
    assert_eq!(
        task(&app, "t-pages").due.as_ref().unwrap().date,
        "2026-11-23"
    );
    assert_eq!(notice(&app), Some("Undid: complete \"Read 20 pages\""));
}

#[test]
fn undoing_a_reopen_completes_the_task_again() {
    let mut sync = demo::account(&now()).sync;
    let items = sync["items"].as_array_mut().unwrap();
    let library = items.iter_mut().find(|i| i["id"] == "t-library").unwrap();
    library["checked"] = json!(true);
    let mut app = app_with(sync);
    keys(&mut app, "1f3");
    for _ in 0..20 {
        if app.state().selected_task().map(|t| t.id.as_str()) == Some("t-library") {
            break;
        }
        keys(&mut app, "j");
    }
    let reopen = single_command(&keys(&mut app, "x"));
    assert_eq!(reopen.r#type, "item_reopen");
    accept(&mut app, &reopen);

    let undone = undo(&mut app);

    assert_eq!(undone.r#type, "item_close");
    assert_eq!(undone.args, json!({ "id": "t-library" }));
    assert!(task(&app, "t-library").checked);
    assert_eq!(
        notice(&app),
        Some("Undid: reopen \"Return the library books\"")
    );
}

#[test]
fn undoing_a_priority_restores_it() {
    let mut app = focused_on("Return the library books");
    let before = task(&app, "t-library").priority;
    let edit = single_command(&send(&mut app, [key('p'), key('1')]));
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(undone.r#type, "item_update");
    assert_eq!(
        undone.args,
        json!({ "id": "t-library", "priority": before })
    );
    assert_eq!(task(&app, "t-library").priority, before);
    assert_eq!(
        notice(&app),
        Some("Undid: edit \"Return the library books\"")
    );
}

#[test]
fn undoing_a_content_edit_restores_the_content() {
    let mut app = focused_on("Return the library books");
    let mut events = vec![key('e'), ctrl('u')];
    events.extend(typed("Return the books"));
    events.push(press(KeyCode::Enter));
    let edit = single_command(&send(&mut app, events));
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-library", "content": "Return the library books" })
    );
    assert_eq!(task(&app, "t-library").content, "Return the library books");
}

#[test]
fn undoing_a_typed_due_date_restores_the_due_it_replaced() {
    let mut app = focused_on("Return the library books");
    let mut events = vec![key('d')];
    events.extend(typed("tomorrow"));
    events.push(press(KeyCode::Enter));
    let edit = single_command(&send(&mut app, events));
    assert!(edit.args.get("due_string").is_some());
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-library", "due": { "date": "2026-11-21" } })
    );
    assert_eq!(
        task(&app, "t-library").due.as_ref().unwrap().date,
        "2026-11-21"
    );
}

#[test]
fn undoing_a_reschedule_of_a_recurring_task_keeps_its_rule() {
    let mut app = focused_on("Read 20 pages");
    let edit = single_command(&keys(&mut app, "tm"));
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({
            "id": "t-pages",
            "due": { "date": "2026-11-23", "string": "every day", "lang": "en" },
        })
    );
}

#[test]
fn undoing_a_reschedule_to_no_date_restores_the_date() {
    let mut app = focused_on("Return the library books");
    let edit = single_command(&keys(&mut app, "tn"));
    accept(&mut app, &edit);
    assert!(task(&app, "t-library").due.is_none());

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-library", "due": { "date": "2026-11-21" } })
    );
    assert!(task(&app, "t-library").due.is_some());
}

#[test]
fn undoing_a_new_deadline_clears_it() {
    let mut app = focused_on("Return the library books");
    let mut events = vec![key('D')];
    events.extend(typed("fri"));
    events.push(press(KeyCode::Enter));
    let edit = single_command(&send(&mut app, events));
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(undone.args, json!({ "id": "t-library", "deadline": null }));
    assert!(task(&app, "t-library").deadline.is_none());
}

#[test]
fn undoing_a_cleared_deadline_restores_it() {
    let mut app = focused_on("Get three quotes for the plumbing");
    let mut events = vec![key('D')];
    events.extend(typed("clear"));
    events.push(press(KeyCode::Enter));
    let edit = single_command(&send(&mut app, events));
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-quotes", "deadline": { "date": "2026-11-21" } })
    );
    assert_eq!(
        task(&app, "t-quotes").deadline.as_ref().unwrap().date,
        "2026-11-21"
    );
}

#[test]
fn undoing_a_label_change_restores_the_labels() {
    let mut app = focused_on("Return the library books");
    let edit = single_command(&send(&mut app, [key('L'), key('2'), press(KeyCode::Enter)]));
    assert_ne!(edit.args["labels"], json!(["errand"]));
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-library", "labels": ["errand"] })
    );
    assert_eq!(task(&app, "t-library").labels, ["errand"]);
}

#[test]
fn undoing_a_move_to_a_project_moves_the_task_back_to_its_project() {
    let mut app = focused_on("Return the library books");
    let moved = move_to(&mut app, "Home");
    accept(&mut app, &moved);

    let undone = undo(&mut app);

    assert_eq!(undone.r#type, "item_move");
    assert_eq!(
        undone.args,
        json!({ "id": "t-library", "project_id": "p-inbox" })
    );
    assert_eq!(task(&app, "t-library").project_id, "p-inbox");
    assert_eq!(
        notice(&app),
        Some("Undid: move \"Return the library books\"")
    );
}

#[test]
fn undoing_a_move_out_of_a_section_moves_the_task_back_to_it() {
    let mut app = focused_on("Replace the hallway bulb");
    let moved = move_to(&mut app, "Inbox");
    accept(&mut app, &moved);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-bulb", "section_id": "s-repairs" })
    );
    let bulb = task(&app, "t-bulb");
    assert_eq!(bulb.project_id, "p-home");
    assert_eq!(bulb.section_id.as_deref(), Some("s-repairs"));
}

#[test]
fn undoing_a_move_of_a_subtask_puts_it_back_under_its_parent_with_its_own() {
    let mut app = focused_on("Order tile samples");
    let moved = move_to(&mut app, "Home");
    accept(&mut app, &moved);
    assert_eq!(task(&app, "t-grout").project_id, "p-home");

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-samples", "parent_id": "t-tiles" })
    );
    let samples = task(&app, "t-samples");
    assert_eq!(samples.parent_id.as_deref(), Some("t-tiles"));
    assert_eq!(samples.project_id, "p-kitchen");
    assert_eq!(task(&app, "t-grout").project_id, "p-kitchen");
}

/// The overdue open tasks and their due dates.
fn overdue(app: &App<TestBackend>) -> Vec<(String, String)> {
    let mut due: Vec<(String, String)> = app
        .state()
        .store
        .tasks
        .iter()
        .filter_map(|task| Some((task.id.clone(), task.due.as_ref()?.date.clone())))
        .filter(|(_, date)| date.as_str() < "2026-11-23")
        .collect();
    due.sort();
    due
}

#[test]
fn undoing_a_postpone_of_every_overdue_task_sends_one_flush() {
    let mut app = app();
    let before = overdue(&app);
    let flush = flushes(&keys(&mut app, "to")).remove(0);
    assert!(flush.len() > 1);
    answer(&mut app, &flush, false, json!([]));
    assert!(overdue(&app).is_empty());

    let undo = flushes(&keys(&mut app, "u"));

    assert_eq!(undo.len(), 1);
    assert_eq!(undo[0].len(), flush.len());
    assert!(
        undo[0]
            .iter()
            .all(|command| command.r#type == "item_update")
    );
    assert_eq!(overdue(&app), before);
    assert_eq!(
        notice(&app),
        Some(format!("Undid: edit {} tasks", flush.len()).as_str())
    );
}

#[test]
fn u_twice_undoes_two_writes_newest_first() {
    let mut app = focused_on("Return the library books");
    let priority = single_command(&send(&mut app, [key('p'), key('1')]));
    accept(&mut app, &priority);
    focus_on(&mut app, "Renew the bike insurance");
    let complete = single_command(&keys(&mut app, "x"));
    accept(&mut app, &complete);

    let first = undo(&mut app);
    assert_eq!(first.r#type, "item_uncomplete");
    assert_eq!(first.args["id"], "t-insurance");
    assert_eq!(
        notice(&app),
        Some("Undid: complete \"Renew the bike insurance\"")
    );
    accept(&mut app, &first);

    let second = undo(&mut app);
    assert_eq!(second.args, json!({ "id": "t-library", "priority": 2 }));
    assert_eq!(
        notice(&app),
        Some("Undid: edit \"Return the library books\"")
    );
    accept(&mut app, &second);

    assert!(!can_undo(app.state()));
}

#[test]
fn a_write_still_in_flight_cannot_be_undone_yet() {
    let mut app = focused_on("Return the library books");
    let priority = single_command(&send(&mut app, [key('p'), key('1')]));
    accept(&mut app, &priority);
    let complete = single_command(&keys(&mut app, "x"));

    assert!(!can_undo(app.state()));
    assert!(flushes(&keys(&mut app, "u")).is_empty());

    accept(&mut app, &complete);
    assert_eq!(undo(&mut app).r#type, "item_uncomplete");
}

#[test]
fn a_rolled_back_write_never_joins_the_stack() {
    let mut app = focused_on("Return the library books");
    let priority = single_command(&send(&mut app, [key('p'), key('1')]));
    accept(&mut app, &priority);
    let complete = single_command(&keys(&mut app, "x"));
    answer(&mut app, &[complete], true, json!([]));

    let undone = undo(&mut app);

    assert_eq!(undone.args, json!({ "id": "t-library", "priority": 2 }));
}

#[test]
fn a_write_whose_flush_failed_never_joins_the_stack() {
    let mut app = focused_on("Return the library books");
    let complete = single_command(&keys(&mut app, "x"));
    app.handle(Event::CommandsSent {
        uuids: vec![complete.uuid.clone()],
        result: Err(ClientError::Network("offline".to_owned())),
    })
    .unwrap();

    assert!(!can_undo(app.state()));
}

#[test]
fn a_rejected_undo_rolls_back_with_the_failed_mark() {
    let mut app = focused_on("Return the library books");
    let complete = single_command(&keys(&mut app, "x"));
    accept(&mut app, &complete);
    let undone = undo(&mut app);
    assert!(!task(&app, "t-library").checked);

    answer(&mut app, &[undone], true, json!([]));

    assert!(task(&app, "t-library").checked);
    assert!(app.state().rollback_reason("t-library").is_some());
}

#[test]
fn an_undo_is_not_undone_by_the_next_u() {
    let mut app = focused_on("Return the library books");
    let complete = single_command(&keys(&mut app, "x"));
    accept(&mut app, &complete);
    let undone = undo(&mut app);
    accept(&mut app, &undone);

    assert!(!can_undo(app.state()));
}

/// Writes `text` in the editor `key` opens.
fn write_in_editor(app: &mut App<TestBackend>, key_pressed: char, text: &str) -> SyncCommand {
    let effects = keys(app, &key_pressed.to_string());
    let [Effect::OpenEditor { writing, .. }] = effects.as_slice() else {
        panic!("no editor in {effects:?}");
    };
    let closed = Event::EditorClosed {
        writing: writing.clone(),
        result: Ok(text.to_owned()),
    };
    single_command(&send(app, [closed]))
}

#[test]
fn undoing_a_description_edit_restores_the_description() {
    let mut app = focused_on("Call the plumber about the leaking tap");
    let before = task(&app, "t-plumber").description.clone();
    let edit = write_in_editor(&mut app, 'E', "Fixed already?");
    accept(&mut app, &edit);

    let undone = undo(&mut app);

    assert_eq!(
        undone.args,
        json!({ "id": "t-plumber", "description": before })
    );
    assert_eq!(task(&app, "t-plumber").description, before);
}

#[test]
fn comments_are_not_undoable() {
    let mut app = focused_on("Return the library books");
    let comment = write_in_editor(&mut app, 'c', "Due on Friday");
    assert_eq!(comment.r#type, "note_add");
    accept(&mut app, &comment);

    assert!(!can_undo(app.state()));
}

#[test]
fn a_full_resync_clears_the_stack() {
    let mut app = focused_on("Return the library books");
    let complete = single_command(&keys(&mut app, "x"));
    accept(&mut app, &complete);

    keys(&mut app, "R");

    assert!(!can_undo(app.state()));
}

#[tokio::test]
async fn the_demo_account_applies_the_undos() {
    let client = demo::client(&now());
    let command = |r#type: &str, args: Value| SyncCommand {
        r#type: r#type.to_owned(),
        temp_id: None,
        uuid: r#type.to_owned(),
        args,
    };
    let run = |commands: Vec<SyncCommand>| {
        client.sync(SyncRequest {
            sync_token: "demo".to_owned(),
            resource_types: vec![],
            commands,
        })
    };
    run(vec![
        command("item_complete", json!({ "id": "t-pages" })),
        command("item_close", json!({ "id": "t-library" })),
        command(
            "item_move",
            json!({ "id": "t-samples", "project_id": "p-home" }),
        ),
    ])
    .await
    .unwrap();

    let response = run(vec![
        command(
            "item_update_date_complete",
            json!({
                "id": "t-pages",
                "due": { "date": "2026-11-23", "string": "every day", "lang": "en", "is_recurring": true },
                "is_forward": false,
            }),
        ),
        command("item_uncomplete", json!({ "id": "t-library" })),
        command("item_move", json!({ "id": "t-samples", "parent_id": "t-tiles" })),
    ])
    .await
    .unwrap();

    let items = response.items.unwrap();
    let find = |id: &str| items.iter().find(|t| t.id == id).unwrap();
    let pages = find("t-pages").due.as_ref().unwrap();
    assert_eq!(pages.date, "2026-11-23");
    assert!(pages.is_recurring);
    assert!(!find("t-library").checked);
    let samples = find("t-samples");
    assert_eq!(samples.parent_id.as_deref(), Some("t-tiles"));
    assert_eq!(samples.project_id, "p-kitchen");
    assert_eq!(find("t-grout").project_id, "p-kitchen");
}
