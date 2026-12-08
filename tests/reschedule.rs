//! Rescheduling with one key (`tt`, `tm`, `tw`, `tn`, `td`) and moving
//! every overdue task to today (`to`), driven through the app on the demo
//! account on a fixed Monday.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, PromptField, State};
use ratatoist::todoist::model::Task;
use ratatoist::todoist::sync::{SyncCommand, SyncRequest, SyncResponse};
use ratatoist::todoist::{ClientError, TodoistClient, demo};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

/// Monday 23 November 2026, 09:00.
fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn demo_account() -> Value {
    demo::account(&now()).sync
}

/// `item` as the demo account writes a task.
fn item(id: &str, content: &str, due: Value) -> Value {
    json!({
        "id": id, "project_id": "p-home", "content": content, "priority": 1,
        "child_order": 900, "checked": false, "is_deleted": false, "due": due,
    })
}

fn app_with(sync: Value) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(120, 36), State::new(now())).unwrap();
    let sync: Box<SyncResponse> = Box::new(serde_json::from_value(sync).unwrap());
    app.handle(Event::Synced(Ok(sync))).unwrap();
    app
}

fn app() -> App<TestBackend> {
    app_with(demo_account())
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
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

fn rows(app: &App<TestBackend>) -> Vec<String> {
    let buffer = app.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn focused_id(app: &App<TestBackend>) -> String {
    app.state()
        .selected_task()
        .map(|task| task.id.clone())
        .unwrap_or_default()
}

/// Moves the focus down the list until it is on task `id`.
fn focus(app: &mut App<TestBackend>, id: &str) {
    for _ in 0..80 {
        if focused_id(app) == id {
            return;
        }
        send(app, [key('j')]);
    }
    panic!("{id} is not on this list");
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

fn single_command(effects: &[Effect]) -> SyncCommand {
    let flushes = flushes(effects);
    assert_eq!(flushes.len(), 1, "{effects:?}");
    assert_eq!(flushes[0].len(), 1, "{effects:?}");
    flushes[0][0].clone()
}

/// The answer to a flush: `statuses` by uuid, and `items` as Todoist's
/// version of the tasks.
fn answer(statuses: Value, items: Value) -> Event {
    let uuids = statuses
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let body = json!({
        "full_sync": false,
        "sync_token": "after-reschedule",
        "sync_status": statuses,
        "items": items,
    });
    Event::CommandsSent {
        uuids,
        result: Ok(Box::new(serde_json::from_value(body).unwrap())),
    }
}

fn rejected() -> Value {
    json!({ "error_code": 22, "error": "Item not found", "error_tag": "ITEM_NOT_FOUND" })
}

#[test]
fn the_due_keys_are_named_for_the_due_date() {
    use ratatoist::app::{Action, RescheduleTo};
    for (id, to) in [
        ("due-today", RescheduleTo::Today),
        ("due-tomorrow", RescheduleTo::Tomorrow),
        ("due-next-week", RescheduleTo::NextWeek),
        ("due-none", RescheduleTo::NoDate),
    ] {
        let spec = ratatoist::keys::by_id(id).unwrap_or_else(|| panic!("no action {id}"));
        assert_eq!(spec.action, Action::Reschedule(to), "{id}");
    }
}

#[test]
fn t_shows_which_key_with_the_reschedule_keys() {
    let mut app = app();
    keys(&mut app, "1t");

    assert!(matches!(
        app.state().top_modal(),
        Some(Modal::WhichKey { .. })
    ));
    let text = rows(&app).join("\n");
    for label in [
        "d  Set or clear the due date",
        "t  Move the due date to today",
        "m  Move the due date to tomorrow",
        "w  Move the due date to next Monday",
        "n  Remove the due date",
        "o  Move every overdue task to today",
    ] {
        assert!(text.contains(label), "{label} missing from\n{text}");
    }
}

#[test]
fn each_reschedule_key_sends_the_due_it_names() {
    for (typed, due) in [
        ("tt", json!({ "date": "2026-11-23" })),
        ("tm", json!({ "date": "2026-11-24" })),
        ("tw", json!({ "date": "2026-11-30" })),
        ("tn", Value::Null),
    ] {
        let mut app = app();
        keys(&mut app, "1");
        focus(&mut app, "t-library");

        let command = single_command(&keys(&mut app, typed));

        assert_eq!(command.r#type, "item_update", "{typed}");
        assert_eq!(
            command.args,
            json!({ "id": "t-library", "due": due }),
            "{typed}"
        );
    }
}

#[test]
fn td_opens_the_due_prompt() {
    let mut app = app();
    keys(&mut app, "1td");

    assert!(matches!(
        app.state().top_modal(),
        Some(Modal::Prompt(prompt)) if prompt.field == PromptField::DueDate
    ));
}

#[test]
fn the_row_moves_at_once_and_keeps_the_focus() {
    let mut app = app();
    keys(&mut app, "1");
    focus(&mut app, "t-library");
    assert!(rows(&app).iter().any(|row| row.contains("Nov 21")));

    keys(&mut app, "tm");

    assert_eq!(
        task(&app, "t-library").due.as_ref().unwrap().date,
        "2026-11-24"
    );
    assert_eq!(focused_id(&app), "t-library");
    let row = rows(&app)
        .into_iter()
        .find(|row| row.contains("○ Return the library books"))
        .unwrap();
    assert!(row.contains("tomorrow"), "{row}");
}

#[test]
fn a_reschedule_to_the_day_it_is_due_sends_nothing() {
    let mut app = app();
    keys(&mut app, "1");
    focus(&mut app, "t-plumber");

    assert!(flushes(&keys(&mut app, "tt")).is_empty());
}

#[test]
fn a_timed_due_keeps_its_time() {
    let mut app = app();
    keys(&mut app, "1");
    focus(&mut app, "t-cake");

    let command = single_command(&keys(&mut app, "tm"));

    assert_eq!(
        command.args["due"],
        json!({ "date": "2026-11-24T12:00:00" })
    );
}

#[test]
fn a_recurring_task_keeps_its_due_string() {
    let mut app = app();
    keys(&mut app, "2");
    focus(&mut app, "t-seedlings");

    let command = single_command(&keys(&mut app, "tm"));

    assert_eq!(
        command.args["due"],
        json!({ "date": "2026-11-24", "string": "every 2 days", "lang": "en" })
    );
    let shown = task(&app, "t-seedlings").due.clone().unwrap();
    assert!(shown.is_recurring);
    assert_eq!(shown.string.as_deref(), Some("every 2 days"));
}

/// Todoist's answer to moving a recurring task, as its docs describe it:
/// the rule kept and the date its current occurrence. Not yet checked on a
/// real account.
#[test]
fn a_recurring_task_moved_stays_recurring_in_todoist_s_answer() {
    let mut app = app();
    keys(&mut app, "2");
    focus(&mut app, "t-seedlings");
    let command = single_command(&keys(&mut app, "tm"));

    let fixture = include_str!("fixtures/todoist/HYPOTHETICAL_reschedule_recurring.json")
        .replace("COMMAND_UUID", &command.uuid);
    let response: SyncResponse = serde_json::from_str(&fixture).unwrap();
    app.handle(Event::CommandsSent {
        uuids: vec![command.uuid],
        result: Ok(Box::new(response)),
    })
    .unwrap();

    let due = task(&app, "t-seedlings").due.clone().unwrap();
    assert_eq!(due.date, "2026-11-24");
    assert!(due.is_recurring);
    assert_eq!(due.string.as_deref(), Some("every 2 days"));
    assert!(app.state().rollback_reason("t-seedlings").is_none());
}

#[test]
fn a_completed_task_cannot_be_rescheduled() {
    let mut sync = demo_account();
    let items = sync["items"].as_array_mut().unwrap();
    let library = items.iter_mut().find(|i| i["id"] == "t-library").unwrap();
    library["checked"] = json!(true);
    let mut app = app_with(sync);
    send(&mut app, [key('1'), key('f')]);
    // The list filter picker: 3 picks "all".
    keys(&mut app, "3");
    focus(&mut app, "t-library");

    assert!(flushes(&keys(&mut app, "tt")).is_empty());
}

#[test]
fn the_reschedule_keys_are_unavailable_on_the_projects_and_labels_screens() {
    let mut app = app();
    send(&mut app, [key('1')]);
    assert!(ratatoist::app::can_reschedule(app.state()));

    for screen in ['4', '5'] {
        send(&mut app, [key(screen)]);

        assert!(!ratatoist::app::can_reschedule(app.state()), "{screen}");
    }
}

/// The open overdue tasks of the user's, subtasks included, by id.
fn overdue_ids(app: &App<TestBackend>) -> Vec<String> {
    let state = app.state();
    let mut ids: Vec<String> = state
        .store
        .tasks
        .iter()
        .filter(|task| {
            !task.checked
                && task
                    .responsible_uid
                    .as_deref()
                    .is_none_or(|uid| uid == "u-mara")
                && task
                    .due
                    .as_ref()
                    .is_some_and(|due| due.date.as_str() < "2026-11-23")
        })
        .map(|task| task.id.clone())
        .collect();
    ids.sort();
    ids
}

/// The demo account with an overdue subtask and an overdue task assigned
/// to someone else.
fn with_overdue_subtask_and_others_task() -> Value {
    let mut sync = demo_account();
    let items = sync["items"].as_array_mut().unwrap();
    let mut subtask = item(
        "t-overdue-subtask",
        "Oil the hinge",
        json!({ "date": "2026-11-20" }),
    );
    subtask["parent_id"] = json!("t-chair");
    items.push(subtask);
    let mut others = item(
        "t-others",
        "Someone else's chore",
        json!({ "date": "2026-11-20" }),
    );
    others["responsible_uid"] = json!("u-someone-else");
    items.push(others);
    sync
}

#[test]
fn to_moves_every_overdue_task_of_the_user_to_today_in_one_flush() {
    let mut app = app_with(with_overdue_subtask_and_others_task());
    let overdue = overdue_ids(&app);
    assert!(overdue.contains(&"t-overdue-subtask".to_owned()));
    assert!(!overdue.contains(&"t-others".to_owned()));

    let effects = keys(&mut app, "to");

    let flushes = flushes(&effects);
    assert_eq!(flushes.len(), 1);
    let mut moved: Vec<String> = flushes[0]
        .iter()
        .map(|command| {
            assert_eq!(command.r#type, "item_update");
            assert_eq!(command.args["due"]["date"], "2026-11-23");
            command.args["id"].as_str().unwrap().to_owned()
        })
        .collect();
    moved.sort();
    assert_eq!(moved, overdue);
    assert_eq!(
        task(&app, "t-others").due.as_ref().unwrap().date,
        "2026-11-20"
    );
    assert_eq!(
        app.state().notice.as_deref(),
        Some(format!("Moved {} overdue tasks to today", overdue.len()).as_str())
    );
    assert!(overdue_ids(&app).is_empty());
}

#[test]
fn to_with_nothing_overdue_sends_nothing() {
    let mut app = app();
    keys(&mut app, "to");
    assert!(flushes(&keys(&mut app, "to")).is_empty());
}

#[test]
fn a_hundred_and_fifty_overdue_tasks_go_in_two_flushes() {
    let mut sync = json!({
        "full_sync": true,
        "sync_token": "many",
        "user": { "id": "u-mara", "full_name": "Mara Quill" },
        "projects": [{ "id": "p-home", "name": "Home", "child_order": 1 }],
        "items": [],
    });
    let items = sync["items"].as_array_mut().unwrap();
    for n in 0..150 {
        items.push(item(
            &format!("t-{n}"),
            &format!("Chore {n}"),
            json!({ "date": "2026-11-20" }),
        ));
    }
    let mut app = app_with(sync);

    let flushes = flushes(&keys(&mut app, "to"));

    let sizes: Vec<usize> = flushes.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
}

#[test]
fn one_u_undoes_a_postpone_of_a_hundred_and_fifty_tasks_in_two_flushes() {
    let mut sync = json!({
        "full_sync": true,
        "sync_token": "many",
        "user": { "id": "u-mara", "full_name": "Mara Quill" },
        "projects": [{ "id": "p-home", "name": "Home", "child_order": 1 }],
        "items": [],
    });
    let items = sync["items"].as_array_mut().unwrap();
    for n in 0..150 {
        items.push(item(
            &format!("t-{n}"),
            &format!("Chore {n}"),
            json!({ "date": "2026-11-20" }),
        ));
    }
    let mut app = app_with(sync);
    let postponed = flushes(&keys(&mut app, "to"));
    for flush in &postponed {
        let statuses: serde_json::Map<String, Value> = flush
            .iter()
            .map(|command| (command.uuid.clone(), json!("ok")))
            .collect();
        app.handle(answer(Value::Object(statuses), json!([])))
            .unwrap();
    }

    let undone = flushes(&keys(&mut app, "u"));

    let sizes: Vec<usize> = undone.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
    assert!(undone.iter().flatten().all(|command| {
        command.r#type == "item_update" && command.args["due"]["date"] == "2026-11-20"
    }));
    assert!(!ratatoist::app::can_undo(app.state()));
    assert_eq!(task(&app, "t-149").due.as_ref().unwrap().date, "2026-11-20");
}

#[test]
fn a_rejected_command_rolls_back_only_its_task() {
    let mut app = app();
    let flush = flushes(&keys(&mut app, "to")).remove(0);
    let rejected_id = flush[0].args["id"].as_str().unwrap().to_owned();
    let mut statuses = serde_json::Map::new();
    for command in &flush {
        let status = if command.args["id"] == rejected_id.as_str() {
            rejected()
        } else {
            json!("ok")
        };
        statuses.insert(command.uuid.clone(), status);
    }

    app.handle(answer(Value::Object(statuses), json!([])))
        .unwrap();

    assert_ne!(
        task(&app, &rejected_id).due.as_ref().unwrap().date,
        "2026-11-23"
    );
    assert!(app.state().rollback_reason(&rejected_id).is_some());
    for command in flush.iter().skip(1) {
        let id = command.args["id"].as_str().unwrap();
        assert_eq!(task(&app, id).due.as_ref().unwrap().date, "2026-11-23");
        assert!(app.state().rollback_reason(id).is_none());
    }
}

#[test]
fn a_failed_flush_rolls_back_every_task() {
    let mut app = app();
    let before = overdue_ids(&app);
    let flush = flushes(&keys(&mut app, "to")).remove(0);

    app.handle(Event::CommandsSent {
        uuids: flush.iter().map(|command| command.uuid.clone()).collect(),
        result: Err(ClientError::Http {
            status: 503,
            message: "Service Unavailable".to_owned(),
        }),
    })
    .unwrap();

    assert_eq!(overdue_ids(&app), before);
}

#[tokio::test]
async fn the_demo_account_applies_the_reschedules() {
    let client = demo::client(&now());
    let mut app = app();
    keys(&mut app, "2");
    focus(&mut app, "t-seedlings");
    let recurring = single_command(&keys(&mut app, "tm"));
    focus(&mut app, "t-plumber");
    let cleared = single_command(&keys(&mut app, "tn"));

    let response = client
        .sync(SyncRequest {
            sync_token: "demo".to_owned(),
            resource_types: vec![],
            commands: vec![recurring, cleared],
        })
        .await
        .unwrap();

    let items = response.items.unwrap();
    let seedlings = items.iter().find(|t| t.id == "t-seedlings").unwrap();
    let due = seedlings.due.as_ref().unwrap();
    assert_eq!(due.date, "2026-11-24");
    assert!(due.is_recurring);
    assert_eq!(due.string.as_deref(), Some("every 2 days"));
    let plumber = items.iter().find(|t| t.id == "t-plumber").unwrap();
    assert!(plumber.due.is_none());
}

#[test]
fn the_detail_reschedules_the_task_it_shows() {
    let mut app = app();
    keys(&mut app, "1");
    focus(&mut app, "t-library");
    send(
        &mut app,
        [Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        ))],
    );

    let command = single_command(&keys(&mut app, "tt"));

    assert_eq!(
        command.args,
        json!({ "id": "t-library", "due": { "date": "2026-11-23" } })
    );
}
