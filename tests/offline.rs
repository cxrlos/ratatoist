#![cfg(test)]

//! Losing the network never loses a write: a flush that cannot reach
//! Todoist keeps its writes applied and queued, writes made meanwhile join
//! the queue, and the next sync that succeeds replays it in order with the
//! same uuids. Quitting keeps the queue in the cache for the next start.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use futures_util::StreamExt;
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::civil::date;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, OptimisticOp, QueuedWrite, State};
use ratatoist::cache::{self, Cache};
use ratatoist::config::Config;
use ratatoist::runtime::{Files, initial_state, paint_from_cache, run};
use ratatoist::todoist::ClientError;
use ratatoist::todoist::fake::FakeClient;
use ratatoist::todoist::model::{Reminder, Task};
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatui::backend::TestBackend;

const FULL_SYNC: &str = include_str!("fixtures/app/HYPOTHETICAL_full_sync.json");

/// 2026-11-22 09:00 local time, a Sunday.
fn now() -> Zoned {
    date(2026, 11, 22)
        .at(9, 0, 0, 0)
        .to_zoned(TimeZone::UTC)
        .unwrap()
}

fn full_sync() -> Box<SyncResponse> {
    Box::new(serde_json::from_str(FULL_SYNC).unwrap())
}

/// The app at `columns` x `rows` after the fixture's full sync, on the
/// Inbox with "Buy oat milk" focused.
fn sized(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now())).unwrap();
    app.handle(Event::Synced(Ok(full_sync()))).unwrap();
    send(&mut app, [key('1')]);
    app
}

fn app() -> App<TestBackend> {
    sized(120, 36)
}

/// [`app`] after a sync that could not reach Todoist.
fn offline_at(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = sized(columns, rows);
    app.handle(Event::Synced(Err(network()))).unwrap();
    app
}

fn offline() -> App<TestBackend> {
    offline_at(120, 36)
}

fn network() -> ClientError {
    ClientError::Network("connection reset".to_owned())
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

fn flushes(effects: &[Effect]) -> Vec<Vec<SyncCommand>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendCommands(commands) => Some(commands.clone()),
            _ => None,
        })
        .collect()
}

fn uuids(flush: &[SyncCommand]) -> Vec<String> {
    flush.iter().map(|c| c.uuid.clone()).collect()
}

fn task<'a>(app: &'a App<TestBackend>, id: &str) -> &'a Task {
    app.state().store.tasks.by_id(id).unwrap()
}

fn indicator(app: &App<TestBackend>) -> String {
    app.state().indicator().unwrap().text
}

fn shows(app: &App<TestBackend>, text: &str) -> bool {
    let buffer = app.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer.content().chunks(width).any(|row| {
        row.iter()
            .map(|c| c.symbol())
            .collect::<String>()
            .contains(text)
    })
}

/// An answer to `flush` with every command `ok`, and `extra` merged in.
fn accepted(flush: &[SyncCommand], extra: serde_json::Value) -> Box<SyncResponse> {
    let status: serde_json::Map<String, serde_json::Value> = flush
        .iter()
        .map(|c| (c.uuid.clone(), serde_json::json!("ok")))
        .collect();
    let mut body = serde_json::json!({
        "full_sync": false,
        "sync_token": "after-flush",
        "sync_status": status,
    });
    if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        body.extend(extra.clone());
    }
    Box::new(serde_json::from_value(body).unwrap())
}

fn synced() -> Event {
    Event::Synced(Ok(Box::new(
        serde_json::from_value(serde_json::json!({
            "full_sync": false,
            "sync_token": "back-online",
        }))
        .unwrap(),
    )))
}

#[test]
fn a_flush_that_cannot_reach_todoist_keeps_its_writes_applied_and_queued() {
    let mut app = app();
    let flush = flushes(&send(&mut app, [key('x')])).remove(0);

    app.handle(Event::CommandsSent {
        uuids: uuids(&flush),
        result: Err(network()),
    })
    .unwrap();

    assert!(task(&app, "t-milk").checked, "the write stays applied");
    assert!(app.state().is_pending(&flush[0].uuid));
    assert!(app.state().rollback_reason("t-milk").is_none());
    assert_eq!(indicator(&app), "offline, 1 queued");
    assert_eq!(app.state().failures.len(), 1, "the failure is logged");
}

#[test]
fn a_rejected_command_or_an_answered_error_still_rolls_back() {
    let mut app = app();
    let flush = flushes(&send(&mut app, [key('x')])).remove(0);
    app.handle(Event::CommandsSent {
        uuids: uuids(&flush),
        result: Err(ClientError::Http {
            status: 400,
            message: "Bad Request".to_owned(),
        }),
    })
    .unwrap();

    assert!(!task(&app, "t-milk").checked);
    assert!(!app.state().is_pending(&flush[0].uuid));
    assert_eq!(app.state().queued_count(), 0);

    let flush = flushes(&send(&mut app, [key('x')])).remove(0);
    let rejection: SyncResponse = serde_json::from_value(serde_json::json!({
        "full_sync": false,
        "sync_token": "t2",
        "sync_status": { flush[0].uuid.clone(): { "error_code": 22, "error": "Item not found" } },
    }))
    .unwrap();
    app.handle(Event::CommandsSent {
        uuids: uuids(&flush),
        result: Ok(Box::new(rejection)),
    })
    .unwrap();

    assert!(!task(&app, "t-milk").checked);
    assert_eq!(app.state().queued_count(), 0);
}

#[test]
fn writes_made_while_offline_join_the_queue_without_a_request() {
    let mut app = offline();

    let effects = send(&mut app, [key('x'), key('x')]);

    assert!(flushes(&effects).is_empty(), "{effects:?}");
    assert!(task(&app, "t-milk").checked);
    assert!(task(&app, "t-call").checked);
    assert_eq!(indicator(&app), "offline, 2 queued");
}

#[test]
fn the_next_sync_that_succeeds_replays_the_queue_in_order_with_the_same_uuids() {
    let mut app = app();
    let sent = flushes(&send(&mut app, [key('x')])).remove(0);
    app.handle(Event::CommandsSent {
        uuids: uuids(&sent),
        result: Err(network()),
    })
    .unwrap();
    send(&mut app, [key('x')]);

    let replayed = flushes(&send(&mut app, [synced()]));

    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0][0].uuid, sent[0].uuid);
    let ids: Vec<&str> = replayed[0]
        .iter()
        .map(|c| c.args["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["t-milk", "t-call"]);
    assert_eq!(indicator(&app), "polling, 2 queued", "replaying");

    app.handle(Event::CommandsSent {
        uuids: uuids(&replayed[0]),
        result: Ok(accepted(&replayed[0], serde_json::json!({}))),
    })
    .unwrap();

    assert_eq!(app.state().queued_count(), 0);
    assert!(task(&app, "t-milk").checked);
    assert!(task(&app, "t-call").checked);
    assert!(indicator(&app).ends_with("ago"), "{}", indicator(&app));
}

#[test]
fn two_offline_writes_to_one_task_go_in_two_flushes_in_order() {
    let mut app = offline();
    send(&mut app, [key('p'), key('3')]);
    send(&mut app, rename("x"));

    let replayed = flushes(&send(&mut app, [synced()]));

    let args: Vec<Vec<serde_json::Value>> = replayed
        .iter()
        .map(|flush| flush.iter().map(|c| c.args.clone()).collect())
        .collect();
    assert_eq!(
        args,
        [
            vec![serde_json::json!({ "id": "t-milk", "priority": 2 })],
            vec![serde_json::json!({ "id": "t-milk", "content": "x" })],
        ]
    );
}

#[test]
fn of_two_offline_writes_to_one_field_only_the_newest_goes() {
    let mut app = offline();
    send(&mut app, [key('p'), key('3'), key('p'), key('2')]);
    let older = Cache::of(app.state()).unwrap().queue[0]
        .command
        .uuid
        .clone();

    let replayed = flushes(&send(&mut app, [synced()]));

    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0][0].args["priority"], 3);
    assert_eq!(task(&app, "t-milk").priority, 3);
    assert!(!app.state().is_pending(&older), "settled, not rolled back");
    assert!(app.state().rollback_reason("t-milk").is_none());
    assert_eq!(indicator(&app), "polling, 1 queued");
}

#[test]
fn a_queue_of_150_commands_goes_in_two_flushes() {
    let mut state = State::new(now());
    let mut store = app().state().store.clone();
    let queue: Vec<QueuedWrite> = (0..150)
        .map(|n| {
            let id = format!("t-many-{n}");
            store.tasks.upsert(Task {
                id: id.clone(),
                content: format!("Task {n}"),
                project_id: "p-inbox".to_owned(),
                checked: true,
                ..Task::default()
            });
            QueuedWrite {
                command: SyncCommand {
                    r#type: "item_close".to_owned(),
                    temp_id: None,
                    uuid: format!("uuid-{n}"),
                    args: serde_json::json!({ "id": id }),
                },
                op: Some(OptimisticOp::TaskUpdated {
                    task_id: id.clone(),
                    before: Box::new(Task {
                        id,
                        project_id: "p-inbox".to_owned(),
                        ..Task::default()
                    }),
                }),
                action: format!("complete \"Task {n}\""),
            }
        })
        .collect();
    state.paint_from_cache(store, "cached-token".to_owned(), "u1".to_owned());
    state.restore_queue(queue, Vec::new());
    let mut app = App::new(TestBackend::new(120, 36), state).unwrap();
    assert_eq!(indicator(&app), "polling, 150 queued");

    let replayed = flushes(
        &app.handle(Event::Synced(Ok(Box::new(
            serde_json::from_value(serde_json::json!({
                "full_sync": false,
                "sync_token": "back-online",
                "user": { "id": "u1" },
            }))
            .unwrap(),
        ))))
        .unwrap(),
    );

    let sizes: Vec<usize> = replayed.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 50]);
    assert_eq!(replayed[0][0].uuid, "uuid-0");
    assert_eq!(replayed[1][49].uuid, "uuid-149");
}

#[test]
fn a_command_that_already_landed_settles_once_with_no_duplicate() {
    let mut state = State::new(now());
    let mut store = app().state().store.clone();
    store.reminders.upsert(Reminder {
        id: "temp-reminder".to_owned(),
        item_id: "t-call".to_owned(),
        minute_offset: Some(30),
        ..Reminder::default()
    });
    let queue = vec![QueuedWrite {
        command: SyncCommand {
            r#type: "reminder_add".to_owned(),
            temp_id: Some("temp-reminder".to_owned()),
            uuid: "uuid-reminder".to_owned(),
            args: serde_json::json!({ "item_id": "t-call", "minute_offset": 30 }),
        },
        op: Some(OptimisticOp::ReminderAdded {
            temp_id: "temp-reminder".to_owned(),
        }),
        action: "add a reminder to \"Call the dentist\"".to_owned(),
    }];
    state.paint_from_cache(store, "cached-token".to_owned(), "u1".to_owned());
    state.restore_queue(queue, Vec::new());
    let mut app = App::new(TestBackend::new(120, 36), state).unwrap();

    // The first attempt did land: the sync brings Todoist's reminder.
    let replayed = flushes(
        &app.handle(Event::Synced(Ok(Box::new(
            serde_json::from_value(serde_json::json!({
                "full_sync": false,
                "sync_token": "back-online",
                "user": { "id": "u1" },
                "reminders": [{
                    "id": "r-real", "item_id": "t-call", "type": "relative",
                    "minute_offset": 30,
                }],
            }))
            .unwrap(),
        ))))
        .unwrap(),
    );
    let flush = &replayed[0];
    assert_eq!(flush[0].uuid, "uuid-reminder");
    app.handle(Event::CommandsSent {
        uuids: uuids(flush),
        result: Ok(accepted(
            flush,
            serde_json::json!({ "temp_id_mapping": { "temp-reminder": "r-real" } }),
        )),
    })
    .unwrap();

    let ids: Vec<&str> = app
        .state()
        .store
        .reminders_of("t-call")
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, ["r-real"]);
    assert_eq!(app.state().queued_count(), 0);
    assert!(!app.state().is_pending("uuid-reminder"));
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

/// `e` on the focused task, its content replaced by `content`.
fn rename(content: &str) -> Vec<Event> {
    let mut events = vec![key('e'), ctrl('u')];
    events.extend(content.chars().map(key));
    events.push(press(KeyCode::Enter));
    events
}

/// Each of `events` sent online, one flush each.
fn sent_alone(app: &mut App<TestBackend>, events: Vec<Event>) -> Vec<SyncCommand> {
    let flush = flushes(&send(app, events));
    assert_eq!(flush.len(), 1);
    flush[0].clone()
}

#[test]
fn an_older_write_lost_on_replay_never_overwrites_a_newer_one_todoist_accepted() {
    let mut app = app();
    let older = sent_alone(&mut app, rename("x"));
    let newer = sent_alone(&mut app, rename("y"));

    app.handle(Event::CommandsSent {
        uuids: uuids(&older),
        result: Err(network()),
    })
    .unwrap();
    let effects = app
        .handle(Event::CommandsSent {
            uuids: uuids(&newer),
            result: Ok(accepted(&newer, serde_json::json!({}))),
        })
        .unwrap();

    assert!(flushes(&effects).is_empty(), "{effects:?}");
    assert_eq!(task(&app, "t-milk").content, "y");
    assert_eq!(app.state().queued_count(), 0);
    assert!(!app.state().is_pending(&older[0].uuid));
    assert!(app.state().rollback_reason("t-milk").is_none());
    assert_eq!(app.state().failures.len(), 1, "only the lost flush's log");

    let undone = flushes(&send(&mut app, [key('u')])).remove(0);
    assert_eq!(
        undone[0].args["content"], "Buy oat milk",
        "the accepted write undoes to what Todoist had before it"
    );
    app.handle(Event::CommandsSent {
        uuids: uuids(&undone),
        result: Ok(accepted(&undone, serde_json::json!({}))),
    })
    .unwrap();
    assert!(
        flushes(&send(&mut app, [key('u')])).is_empty(),
        "the superseded write left the undo stack"
    );
}

#[test]
fn a_lost_write_drops_what_a_newer_write_in_flight_sets() {
    let mut app = app();
    let older = sent_alone(&mut app, rename("x"));
    let priority = sent_alone(&mut app, vec![key('p'), key('2')]);
    let newer = sent_alone(&mut app, rename("y"));

    app.handle(Event::CommandsSent {
        uuids: uuids(&older),
        result: Err(network()),
    })
    .unwrap();
    let replayed = flushes(
        &app.handle(Event::CommandsSent {
            uuids: uuids(&priority),
            result: Ok(accepted(&priority, serde_json::json!({}))),
        })
        .unwrap(),
    );
    assert!(replayed.is_empty(), "the newer content edit sets all of it");
    assert!(!app.state().is_pending(&older[0].uuid));
    app.handle(Event::CommandsSent {
        uuids: uuids(&newer),
        result: Ok(accepted(&newer, serde_json::json!({}))),
    })
    .unwrap();

    assert_eq!(task(&app, "t-milk").content, "y");
    assert_eq!(task(&app, "t-milk").priority, 3);
    assert_eq!(app.state().queued_count(), 0);
}

#[test]
fn a_newer_write_rejected_after_superseding_rolls_back_to_what_todoist_has() {
    let mut app = app();
    let older = sent_alone(&mut app, rename("x"));
    let newer = sent_alone(&mut app, rename("y"));
    app.handle(Event::CommandsSent {
        uuids: uuids(&older),
        result: Err(network()),
    })
    .unwrap();
    assert!(flushes(&send(&mut app, [synced()])).is_empty());

    let rejection: SyncResponse = serde_json::from_value(serde_json::json!({
        "full_sync": false,
        "sync_token": "t2",
        "sync_status": { newer[0].uuid.clone(): { "error_code": 20, "error": "Invalid content" } },
    }))
    .unwrap();
    app.handle(Event::CommandsSent {
        uuids: uuids(&newer),
        result: Ok(Box::new(rejection)),
    })
    .unwrap();

    assert_eq!(task(&app, "t-milk").content, "Buy oat milk");
    assert!(app.state().rollback_reason("t-milk").is_some());
}

#[test]
fn a_requeued_completion_still_lands_after_a_newer_content_edit_lands() {
    let mut state = State::new(now());
    let mut store = app().state().store.clone();
    let before = store.tasks.by_id("t-milk").unwrap().clone();
    if let Some(task) = store.tasks.by_id_mut("t-milk") {
        task.checked = true;
        task.content = "Buy milk".to_owned();
    }
    let write = |kind: &str, uuid: &str, args: serde_json::Value, action: &str| QueuedWrite {
        command: SyncCommand {
            r#type: kind.to_owned(),
            temp_id: None,
            uuid: uuid.to_owned(),
            args,
        },
        op: Some(OptimisticOp::TaskUpdated {
            task_id: "t-milk".to_owned(),
            before: Box::new(before.clone()),
        }),
        action: action.to_owned(),
    };
    let queue = vec![
        write(
            "item_close",
            "uuid-close",
            serde_json::json!({ "id": "t-milk" }),
            "complete \"Buy oat milk\"",
        ),
        write(
            "item_update",
            "uuid-edit",
            serde_json::json!({ "id": "t-milk", "content": "Buy milk" }),
            "edit \"Buy oat milk\"",
        ),
    ];
    state.paint_from_cache(store, "cached-token".to_owned(), "u1".to_owned());
    state.restore_queue(queue, Vec::new());
    let mut app = App::new(TestBackend::new(120, 36), state).unwrap();
    let replayed = flushes(
        &app.handle(Event::Synced(Ok(Box::new(
            serde_json::from_value(serde_json::json!({
                "full_sync": false,
                "sync_token": "back-online",
                "user": { "id": "u1" },
            }))
            .unwrap(),
        ))))
        .unwrap(),
    );
    assert_eq!(uuids(&replayed[0]), ["uuid-close"]);
    assert_eq!(uuids(&replayed[1]), ["uuid-edit"]);

    app.handle(Event::CommandsSent {
        uuids: uuids(&replayed[0]),
        result: Err(network()),
    })
    .unwrap();
    let again = flushes(
        &app.handle(Event::CommandsSent {
            uuids: uuids(&replayed[1]),
            result: Ok(accepted(&replayed[1], serde_json::json!({}))),
        })
        .unwrap(),
    );

    assert_eq!(again.len(), 1);
    assert_eq!(again[0][0].uuid, "uuid-close");
    assert_eq!(again[0][0].args, serde_json::json!({ "id": "t-milk" }));
}

#[test]
fn a_replayed_flush_that_cannot_reach_todoist_queues_again_in_place() {
    let mut app = offline();
    send(&mut app, [key('x'), key('x')]);
    let replayed = flushes(&send(&mut app, [synced()])).remove(0);

    app.handle(Event::CommandsSent {
        uuids: uuids(&replayed),
        result: Err(network()),
    })
    .unwrap();
    let again = flushes(&send(&mut app, [synced()])).remove(0);

    assert_eq!(uuids(&again), uuids(&replayed));
}

#[test]
fn quick_add_stays_open_with_the_reason_while_offline() {
    let mut app = offline();
    send(&mut app, [key('a')]);
    for c in "Buy bread".chars() {
        send(&mut app, [key(c)]);
    }

    let effects = send(&mut app, [press(KeyCode::Enter)]);

    assert!(!effects.iter().any(|e| matches!(e, Effect::QuickAdd { .. })));
    let Some(Modal::QuickAdd(quick_add)) = app.state().top_modal() else {
        panic!("the quick-add line stays open");
    };
    assert_eq!(
        quick_add.error,
        Some("Quick add needs Todoist to read the line; try again when online")
    );
}

#[test]
fn r_with_a_queue_asks_first_and_q_quits_at_once() {
    let mut app = offline();
    send(&mut app, [key('x')]);

    send(&mut app, [key('R')]);
    let Some(Modal::Confirm(confirm)) = app.state().top_modal() else {
        panic!("R asks first");
    };
    assert_eq!(
        confirm.consequences,
        ["1 change is not sent yet and will be dropped."]
    );
    send(&mut app, [key('n')]);

    let effects = send(&mut app, [key('q')]);
    assert!(effects.iter().any(|e| matches!(e, Effect::Quit)));
}

#[test]
fn a_full_resync_drops_the_queue() {
    let mut app = offline();
    send(&mut app, [key('x')]);

    send(&mut app, [key('R'), key('y')]);

    assert_eq!(app.state().queued_count(), 0);
}

#[test]
fn the_cache_holds_the_queue_with_the_optimistic_store() {
    let mut app = offline();
    send(&mut app, [key('x')]);

    let cache = Cache::of(app.state()).unwrap();

    assert!(cache.store.tasks.by_id("t-milk").unwrap().checked);
    assert_eq!(cache.queue.len(), 1);
    assert_eq!(cache.queue[0].command.r#type, "item_close");
    assert_eq!(cache.queue[0].action, "complete \"Buy oat milk\"");
    assert!(matches!(
        cache.queue[0].op,
        Some(OptimisticOp::TaskUpdated { .. })
    ));
}

#[test]
fn the_indicator_counts_the_queue_at_120x36() {
    let mut app = offline_at(120, 36);
    send(&mut app, [key('x'), key('x'), key('x')]);
    assert!(shows(&app, "offline, 3 queued"));
    assert_snapshot!(app.backend());
}

#[test]
fn the_indicator_counts_the_queue_at_80x24() {
    let mut app = offline_at(80, 24);
    send(&mut app, [key('x'), key('x'), key('x')]);
    assert!(shows(&app, "offline, 3 queued"));
    assert_snapshot!(app.backend());
}

/// Config and cache in one empty folder for one test.
fn files(test: &str) -> Files {
    let dir = std::env::temp_dir().join(format!("ratatoist-offline-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Files {
        config: dir.join("config"),
        cache: dir.join("cache"),
    }
}

/// A cache in `files` holding one overdue task, so it shows on Today.
fn cached(files: &Files) {
    let mut store = ratatoist::app::Store::default();
    store.projects.upsert(ratatoist::todoist::model::Project {
        id: "inbox".to_owned(),
        name: "Inbox".to_owned(),
        inbox_project: Some(true),
        ..ratatoist::todoist::model::Project::default()
    });
    store.tasks.upsert(Task {
        id: "cached-task".to_owned(),
        project_id: "inbox".to_owned(),
        content: "Cached errand".to_owned(),
        due: Some(ratatoist::todoist::model::Due {
            date: "2020-01-01".to_owned(),
            ..ratatoist::todoist::model::Due::default()
        }),
        ..Task::default()
    });
    store.current_user_id = Some("1000001".to_owned());
    Cache {
        version: cache::SCHEMA_VERSION,
        user_id: "1000001".to_owned(),
        sync_token: "cached-token".to_owned(),
        store,
        queue: Vec::new(),
        parked: Vec::new(),
    }
    .save(&files.cache)
    .unwrap();
}

/// Runs the app as `main` builds it on `files` against `client`, pressing
/// `keys` one second in, until five seconds have passed on the paused
/// clock.
async fn run_for_a_while(files: &Files, client: &FakeClient, keys: &[char]) -> App<TestBackend> {
    let mut state = initial_state(&Config::default(), Some(&files.config));
    paint_from_cache(&mut state, &files.cache);
    let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
    let keys: Vec<_> = keys
        .iter()
        .map(|&c| crossterm::event::Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)))
        .collect();
    let input = futures_util::stream::once(tokio::time::sleep(Duration::from_secs(1)))
        .flat_map(move |()| futures_util::stream::iter(keys.clone().into_iter().map(Ok)))
        .chain(futures_util::stream::pending());
    let shutdown = tokio::time::sleep(Duration::from_secs(5));
    run(&mut app, client, Box::pin(input), shutdown, Some(files))
        .await
        .unwrap();
    app
}

#[tokio::test(start_paused = true)]
async fn quitting_keeps_the_queue_and_the_next_start_replays_it() {
    let files = files("restart");
    cached(&files);

    // Todoist never answers: the completion is unanswered at shutdown.
    run_for_a_while(&files, &FakeClient::new().hold_syncs(), &['x']).await;
    let saved = Cache::load(&files.cache).unwrap();
    assert_eq!(saved.queue.len(), 1, "{saved:?}");
    assert!(saved.store.tasks.by_id("cached-task").unwrap().checked);
    let uuid = saved.queue[0].command.uuid.clone();

    let online = FakeClient::new().with_incremental_sync(serde_json::json!({
        "full_sync": false,
        "sync_token": "resumed-token",
        "user": { "id": "1000001" },
    }));
    let app = run_for_a_while(&files, &online, &[]).await;
    let after = Cache::load(&files.cache).unwrap();
    let _ = std::fs::remove_dir_all(files.cache.parent().unwrap());

    let sent: Vec<String> = online.commands().iter().map(|c| c.uuid.clone()).collect();
    assert_eq!(sent, [uuid], "replayed once, with the same uuid");
    assert!(
        app.state()
            .store
            .tasks
            .by_id("cached-task")
            .unwrap()
            .checked
    );
    assert!(after.queue.is_empty());
    assert_eq!(app.state().queued_count(), 0);
}

/// The app as a restart paints it: the fixture's store with `edit` made,
/// and `queue` restored from the cache.
fn restarted(queue: Vec<QueuedWrite>, edit: impl FnOnce(&mut Task)) -> App<TestBackend> {
    let mut state = State::new(now());
    let mut store = app().state().store.clone();
    if let Some(task) = store.tasks.by_id_mut("t-milk") {
        edit(task);
    }
    state.paint_from_cache(store, "cached-token".to_owned(), "u1".to_owned());
    state.restore_queue(queue, Vec::new());
    App::new(TestBackend::new(120, 36), state).unwrap()
}

/// A queued write to "Buy oat milk", whose snapshot is `before`.
fn queued(kind: &str, args: serde_json::Value, before: Task) -> QueuedWrite {
    QueuedWrite {
        command: SyncCommand {
            r#type: kind.to_owned(),
            temp_id: None,
            uuid: format!("uuid-{kind}"),
            args,
        },
        op: Some(OptimisticOp::TaskUpdated {
            task_id: "t-milk".to_owned(),
            before: Box::new(before),
        }),
        action: "edit \"Buy oat milk\"".to_owned(),
    }
}

fn milk() -> Task {
    app().state().store.tasks.by_id("t-milk").unwrap().clone()
}

fn stats_asked(effects: &[Effect]) -> bool {
    effects.iter().any(|e| matches!(e, Effect::FetchStats))
}

#[test]
fn a_completion_replayed_after_a_restart_makes_the_analytics_stale() {
    let close = queued("item_close", serde_json::json!({ "id": "t-milk" }), milk());
    let mut app = restarted(vec![close], |task| task.checked = true);
    assert!(stats_asked(&send(&mut app, [key('6')])));
    send(
        &mut app,
        [
            Event::Stats(Ok(Box::default())),
            Event::CompletedTasks {
                query: ratatoist::todoist::CompletedQuery {
                    project_id: None,
                    window: ratatoist::todoist::CompletedWindow::latest(now().date()),
                },
                result: Ok(Vec::new()),
            },
        ],
    );
    assert!(!stats_asked(&send(&mut app, [key('1'), key('6')])));

    let replayed = flushes(
        &app.handle(Event::Synced(Ok(Box::new(
            serde_json::from_value(serde_json::json!({
                "full_sync": false,
                "sync_token": "back-online",
                "user": { "id": "u1" },
            }))
            .unwrap(),
        ))))
        .unwrap(),
    );
    app.handle(Event::CommandsSent {
        uuids: uuids(&replayed[0]),
        result: Ok(accepted(&replayed[0], serde_json::json!({}))),
    })
    .unwrap();

    assert!(stats_asked(&send(&mut app, [key('1'), key('6')])));
}

#[test]
fn a_restart_shows_a_queued_due_string_as_typed() {
    let edit = queued(
        "item_update",
        serde_json::json!({ "id": "t-milk", "due_string": "next friday" }),
        milk(),
    );

    let app = restarted(vec![edit], |_| {});

    assert_eq!(app.state().pending_due("t-milk"), Some("next friday"));
}

#[test]
fn a_restart_shows_a_queued_recurring_completion_pending() {
    let mut before = milk();
    before.due = Some(ratatoist::todoist::model::Due {
        date: "2026-11-22".to_owned(),
        is_recurring: true,
        string: Some("every day".to_owned()),
        ..ratatoist::todoist::model::Due::default()
    });
    let complete = queued(
        "item_complete",
        serde_json::json!({ "id": "t-milk" }),
        before.clone(),
    );

    let app = restarted(vec![complete], |task| *task = before);

    assert_eq!(app.state().pending_due("t-milk"), Some("every day"));
}

fn connected() -> Event {
    Event::Live(ratatoist::todoist::LiveMessage::Connected)
}

fn tick(after_secs: i64) -> Event {
    Event::Tick {
        now: now() + jiff::SignedDuration::from_secs(after_secs),
    }
}

#[test]
fn a_replay_in_flight_shows_live_with_its_count() {
    let mut app = offline();
    send(&mut app, [connected(), key('x'), key('x')]);

    send(&mut app, [synced()]);

    assert_eq!(indicator(&app), "live, 2 queued");
}

#[test]
fn queued_writes_poll_while_the_live_connection_is_up() {
    let mut app = offline();
    send(&mut app, [connected(), key('x')]);

    let effects = send(&mut app, [tick(1), tick(62)]);

    assert!(
        effects.iter().any(|e| matches!(e, Effect::Sync(_))),
        "{effects:?}"
    );
}
