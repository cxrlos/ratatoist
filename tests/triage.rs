//! Triage: `T` steps through a task list one task at a time on a card of
//! its own, `j` and `k` step, the task edits apply to the card's task, and
//! completing, moving and rescheduling step on.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{
    Action, App, Effect, Event, Modal, Pane, Screen, State, triage_card_task, triage_tally,
};
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo::{self, DemoClient};
use ratatoist::todoist::model::Task;
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatoist::todoist::{ActivityObject, ActivityQuery, TodoistClient};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

/// Monday 23 November 2026, 09:00.
fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn app_with(config: &str, columns: u16, rows: u16) -> App<TestBackend> {
    let config = ratatoist::config::parse(config, &[]);
    let state = initial_state_from(
        &config,
        &UiSettings::default(),
        "*".to_owned(),
        now(),
        false,
    );
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    let sync: Box<SyncResponse> =
        Box::new(serde_json::from_value(demo::account(&now()).sync).unwrap());
    app.handle(Event::Synced(Ok(sync))).unwrap();
    send(&mut app, [key('1')]);
    app
}

/// The demo account at `columns` x `rows`, on the Inbox.
fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    app_with("", columns, rows)
}

fn demo() -> App<TestBackend> {
    demo_at(120, 36)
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

fn keys(app: &mut App<TestBackend>, typed: &str) -> Vec<Effect> {
    send(app, typed.chars().map(key))
}

/// The screen drawn afresh, without what an earlier frame's wide
/// characters leave in the test backend.
fn fresh_screen(app: &mut App<TestBackend>) -> String {
    app.redraw_all().unwrap();
    screen(app)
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

fn shows(app: &App<TestBackend>, text: &str) -> bool {
    screen(app).contains(text)
}

/// The open tasks of the list on screen, in row order, each once.
fn open_ids(app: &App<TestBackend>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for task in app.state().visible_tasks() {
        if !task.checked && !ids.contains(&task.id) {
            ids.push(task.id.clone());
        }
    }
    ids
}

fn card(app: &App<TestBackend>) -> Option<String> {
    triage_card_task(app.state()).map(|task| task.id.clone())
}

fn focused_id(app: &App<TestBackend>) -> String {
    app.state()
        .selected_task()
        .map(|task| task.id.clone())
        .unwrap_or_default()
}

fn task<'a>(app: &'a App<TestBackend>, id: &str) -> &'a Task {
    app.state().store.tasks.by_id(id).unwrap()
}

/// Every command `effects` send.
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

/// The answer to `commands`, each ok.
fn accepted(commands: &[SyncCommand]) -> Event {
    let statuses: serde_json::Map<String, Value> = commands
        .iter()
        .map(|command| (command.uuid.clone(), json!("ok")))
        .collect();
    let body = json!({ "full_sync": false, "sync_token": "after", "sync_status": statuses });
    Event::CommandsSent {
        uuids: commands.iter().map(|c| c.uuid.clone()).collect(),
        result: Ok(Box::new(serde_json::from_value(body).unwrap())),
    }
}

/// Todoist rejecting `commands`.
fn rejected(commands: &[SyncCommand]) -> Event {
    let statuses: serde_json::Map<String, Value> = commands
        .iter()
        .map(|command| {
            let error = json!({ "error_code": 22, "error": "Item not found" });
            (command.uuid.clone(), error)
        })
        .collect();
    let body = json!({ "full_sync": false, "sync_token": "after", "sync_status": statuses });
    Event::CommandsSent {
        uuids: commands.iter().map(|c| c.uuid.clone()).collect(),
        result: Ok(Box::new(serde_json::from_value(body).unwrap())),
    }
}

/// A delta sync carrying `items`.
fn delta(items: Value) -> Event {
    let body = json!({ "full_sync": false, "sync_token": "delta", "items": items });
    Event::Synced(Ok(Box::new(serde_json::from_value(body).unwrap())))
}

fn counts(app: &App<TestBackend>) -> (usize, usize, usize) {
    let tally = triage_tally(app.state());
    (tally.completed, tally.moved, tally.skipped)
}

fn place(app: &App<TestBackend>) -> (usize, usize) {
    let triage = app.state().triage.as_ref().unwrap();
    (triage.position(), triage.len())
}

#[test]
fn t_on_the_inbox_steps_through_its_open_tasks_in_row_order() {
    let mut app = demo();
    let ids = open_ids(&app);
    assert!(ids.len() >= 3);

    keys(&mut app, "T");

    let triage = app.state().triage.as_ref().expect("triage started");
    assert_eq!(triage.task_ids(), ids.as_slice());
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));
    assert!(shows(&app, &format!("Triage Inbox · 1 of {}", ids.len())));

    keys(&mut app, "jj");
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));
    assert_eq!(place(&app), (3, ids.len()));
    assert_eq!(counts(&app), (0, 0, 2));

    keys(&mut app, "k");
    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));
    assert_eq!(counts(&app), (0, 0, 2), "stepping back changes no count");
    assert!(shows(
        &app,
        &format!("2 of {} · 0 completed · 0 moved · 2 skipped", ids.len())
    ));
}

#[test]
fn t_opens_triage_on_today_upcoming_a_project_and_a_label() {
    for (open, title) in [
        ("2", "Today"),
        ("3", "Upcoming"),
        ("4", "Home"),
        ("5", "@errand"),
    ] {
        let mut app = demo();
        keys(&mut app, open);
        if app.state().screen == Screen::Projects || app.state().screen == Screen::Labels {
            for _ in 0..40 {
                if shows_focused_row(&app, title) {
                    break;
                }
                keys(&mut app, "j");
            }
            send(&mut app, [press(KeyCode::Enter)]);
        }
        let ids = open_ids(&app);
        assert!(!ids.is_empty(), "{title} has open tasks");

        keys(&mut app, "T");

        let triage = app.state().triage.as_ref().expect(title);
        assert_eq!(triage.title(), title);
        assert_eq!(triage.task_ids(), ids.as_slice(), "{title}");
    }
}

fn shows_focused_row(app: &App<TestBackend>, name: &str) -> bool {
    screen(app)
        .lines()
        .any(|row| row.contains('›') && row.contains(name))
}

#[tokio::test]
async fn t_opens_triage_on_a_filter_query() {
    let client: DemoClient = demo::client(&now());
    let mut app = demo();
    keys(&mut app, "F");
    let effects = send(
        &mut app,
        "today | overdue"
            .chars()
            .map(key)
            .chain([press(KeyCode::Enter)]),
    );
    for effect in &effects {
        if let Effect::FetchFilter {
            seq, part, query, ..
        } = effect
        {
            let result = client.filter_tasks(query, None).await;
            send(
                &mut app,
                [Event::FilterResults {
                    seq: *seq,
                    part: *part,
                    result,
                }],
            );
        }
    }
    let ids = open_ids(&app);
    assert!(!ids.is_empty());

    keys(&mut app, "T");

    let triage = app.state().triage.as_ref().unwrap();
    assert_eq!(triage.title(), "today | overdue");
    assert_eq!(triage.task_ids(), ids.as_slice());
}

#[test]
fn x_completes_the_card_s_task_and_steps_on() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");

    let sent = commands(&keys(&mut app, "x"));

    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].args["id"], json!(ids[0]));
    assert!(
        task(&app, &ids[0]).checked || app.state().pending_due(&ids[0]).is_some(),
        "completed"
    );
    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));
    assert_eq!(counts(&app), (1, 0, 0));
}

#[test]
fn tt_and_a_move_step_on_and_count_as_moved() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");

    let sent = commands(&keys(&mut app, "tm"));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].args["id"], json!(ids[0]));
    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));

    keys(&mut app, "m");
    assert!(matches!(app.state().top_modal(), Some(Modal::Picker(_))));
    let sent = commands(&send(
        &mut app,
        "Home".chars().map(key).chain([press(KeyCode::Enter)]),
    ));
    assert_eq!(sent.len(), 1, "one item_move");
    assert_eq!(sent[0].r#type, "item_move");
    assert_eq!(task(&app, &ids[1]).project_id, "p-home");
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));
    assert_eq!(counts(&app), (0, 2, 0));
}

#[test]
fn p_l_and_d_stay_on_the_card() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");

    keys(&mut app, "p");
    let sent = commands(&keys(&mut app, "1"));
    assert_eq!(sent.len(), 1);
    assert_eq!(task(&app, &ids[0]).priority, 4);
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));

    keys(&mut app, "L");
    send(&mut app, [press(KeyCode::Tab)]);
    let sent = commands(&send(&mut app, [press(KeyCode::Enter)]));
    assert_eq!(sent.len(), 1, "one label change");
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));

    keys(&mut app, "D");
    let sent = commands(&send(
        &mut app,
        "tomorrow".chars().map(key).chain([press(KeyCode::Enter)]),
    ));
    assert_eq!(sent.len(), 1);
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));

    keys(&mut app, "j");
    assert_eq!(counts(&app), (0, 0, 0), "an edited task is not skipped");
}

#[test]
fn a_rejected_write_rolls_back_on_the_card_with_the_failed_mark() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    let before = task(&app, &ids[0]).priority;

    keys(&mut app, "p");
    let sent = commands(&keys(&mut app, "1"));
    send(&mut app, [rejected(&sent)]);

    assert_eq!(task(&app, &ids[0]).priority, before);
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));
    assert!(shows(&app, "✘ Could not"), "{}", screen(&app));
}

#[test]
fn a_rejected_completion_counts_for_nothing() {
    let mut app = demo();
    keys(&mut app, "T");
    let sent = commands(&keys(&mut app, "x"));
    assert_eq!(counts(&app), (1, 0, 0));

    send(&mut app, [rejected(&sent)]);

    assert_eq!(counts(&app), (0, 0, 0));
}

#[test]
fn esc_returns_to_the_list_on_the_card_s_task_and_t_resumes_there() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    keys(&mut app, "jj");

    send(&mut app, [press(KeyCode::Esc)]);

    assert!(app.state().triage.is_none());
    assert_eq!(focused_id(&app), ids[2]);

    keys(&mut app, "gg");
    keys(&mut app, "T");
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));
    assert_eq!(counts(&app), (0, 0, 2));
}

#[test]
fn another_list_keeps_its_own_place() {
    let mut app = demo();
    keys(&mut app, "T");
    keys(&mut app, "j");
    send(&mut app, [press(KeyCode::Esc)]);

    keys(&mut app, "2");
    let today = open_ids(&app);
    keys(&mut app, "T");
    assert_eq!(card(&app).as_deref(), Some(today[0].as_str()));
}

#[test]
fn a_number_key_shows_its_screen_and_keeps_the_place() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    keys(&mut app, "j");

    keys(&mut app, "2");

    assert!(app.state().triage.is_none());
    assert_eq!(app.state().screen, Screen::Today);
    keys(&mut app, "1T");
    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));
}

#[test]
fn after_the_last_task_the_end_card_shows_the_tally_and_k_goes_back() {
    let mut app = demo();
    let ids = open_ids(&app);
    let total = ids.len();
    keys(&mut app, "T");
    keys(&mut app, "x");
    for _ in 1..total {
        keys(&mut app, "j");
    }

    assert!(app.state().triage.as_ref().unwrap().is_done());
    assert!(
        shows(&app, &format!("All {total} triaged")),
        "{}",
        screen(&app)
    );
    assert!(shows(
        &app,
        &format!(
            "{total} of {total} · 1 completed · 0 moved · {} skipped",
            total - 1
        )
    ));

    keys(&mut app, "k");
    assert_eq!(card(&app).as_deref(), Some(ids[total - 1].as_str()));
}

#[test]
fn a_task_deleted_meanwhile_is_passed_over_and_one_completed_elsewhere_shows_completed() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    let second = task(&app, &ids[1]).clone();
    let third = task(&app, &ids[2]).clone();

    let mut gone = serde_json::to_value(&second).unwrap();
    gone["is_deleted"] = json!(true);
    let mut done = serde_json::to_value(&third).unwrap();
    done["checked"] = json!(true);
    send(&mut app, [delta(json!([gone, done]))]);

    keys(&mut app, "j");
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));
    assert!(shows(&app, "Completed"), "{}", screen(&app));
}

#[test]
fn the_card_s_task_deleted_while_it_shows_passes_on_to_the_next() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    let mut gone = serde_json::to_value(task(&app, &ids[0])).unwrap();
    gone["is_deleted"] = json!(true);

    send(&mut app, [delta(json!([gone]))]);

    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));
    assert_eq!(place(&app).0, 2);
}

#[test]
fn undo_reopens_a_completed_task_and_takes_it_off_the_tally() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    let sent = commands(&keys(&mut app, "x"));
    send(&mut app, [accepted(&sent)]);
    assert_eq!(counts(&app), (1, 0, 0));

    let sent = commands(&keys(&mut app, "u"));

    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].args["id"], json!(ids[0]));
    assert_eq!(counts(&app), (0, 0, 0));
}

#[test]
fn opening_a_card_loads_its_comments_and_activity() {
    let mut app = demo();
    let ids = open_ids(&app);
    let effects = keys(&mut app, "T");

    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::FetchComments { task_id, .. } if *task_id == ids[0])
    ));
    let effects = keys(&mut app, "j");
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::FetchComments { task_id, .. } if *task_id == ids[1])
    ));
}

/// The activity logs `effects` ask for, by task id.
fn activity_asked(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::FetchActivity(ActivityQuery {
                object: ActivityObject::Task(id),
                cursor: None,
            }) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_card_loads_its_task_s_activity() {
    let mut app = demo();
    let ids = open_ids(&app);

    let effects = keys(&mut app, "T");
    assert_eq!(activity_asked(&effects), [ids[0].clone()]);

    let effects = keys(&mut app, "j");
    assert_eq!(activity_asked(&effects), [ids[1].clone()]);
}

/// Feeds the app what `client` answers to each filter request of `effects`.
async fn answer_filters(app: &mut App<TestBackend>, client: &DemoClient, effects: &[Effect]) {
    for effect in effects {
        if let Effect::FetchFilter {
            seq, part, query, ..
        } = effect
        {
            let result = client.filter_tasks(query, None).await;
            send(
                app,
                [Event::FilterResults {
                    seq: *seq,
                    part: *part,
                    result,
                }],
            );
        }
    }
}

/// Moves the focus on Projects or Filters & labels to the row `name`.
fn focus_row(app: &mut App<TestBackend>, name: &str) {
    for _ in 0..40 {
        if shows_focused_row(app, name) {
            return;
        }
        keys(app, "j");
    }
    panic!("no row {name}");
}

#[tokio::test]
async fn t_opens_triage_on_a_saved_filter() {
    let client: DemoClient = demo::client(&now());
    let mut app = demo();
    keys(&mut app, "5");
    focus_row(&mut app, "Calls and errands");
    let effects = send(&mut app, [press(KeyCode::Enter)]);
    answer_filters(&mut app, &client, &effects).await;
    let ids = open_ids(&app);
    assert!(!ids.is_empty());

    keys(&mut app, "T");

    let triage = app.state().triage.as_ref().expect("triage started");
    assert_eq!(triage.title(), "Calls and errands");
    assert_eq!(triage.task_ids(), ids.as_slice());
}

#[test]
fn triage_leaves_out_the_subtasks_of_a_folded_task() {
    let mut app = demo();
    keys(&mut app, "4");
    focus_row(&mut app, "Kitchen renovation");
    send(&mut app, [press(KeyCode::Enter)]);
    keys(&mut app, "gg");
    assert_eq!(focused_id(&app), "t-tiles");
    assert!(open_ids(&app).contains(&"t-samples".to_owned()));
    keys(&mut app, " ");
    let ids = open_ids(&app);
    assert!(!ids.contains(&"t-samples".to_owned()), "{ids:?}");

    keys(&mut app, "T");

    let triage = app.state().triage.as_ref().expect("triage started");
    assert_eq!(triage.task_ids(), ids.as_slice());
}

#[test]
fn tt_and_a_due_date_step_on_and_count_as_moved() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    // The first task is due today already, so `tt` would change nothing.
    keys(&mut app, "j");

    let sent = commands(&keys(&mut app, "tt"));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].args["id"], json!(ids[1]));
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));

    keys(&mut app, "d");
    assert!(matches!(app.state().top_modal(), Some(Modal::Prompt(_))));
    let sent = commands(&send(
        &mut app,
        "next friday"
            .chars()
            .map(key)
            .chain([press(KeyCode::Enter)]),
    ));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].args["id"], json!(ids[2]));
    assert_eq!(sent[0].args["due_string"], json!("next friday"));
    assert_eq!(card(&app).as_deref(), Some(ids[3].as_str()));
    assert_eq!(counts(&app), (0, 2, 1));
}

#[test]
fn esc_from_the_end_card_returns_to_the_list_and_t_starts_afresh() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    for _ in 0..ids.len() {
        keys(&mut app, "j");
    }
    assert!(app.state().triage.as_ref().unwrap().is_done());

    send(&mut app, [press(KeyCode::Esc)]);

    assert!(app.state().triage.is_none());
    assert_eq!(app.state().active_pane, Pane::Tasks);
    assert_eq!(focused_id(&app), ids[ids.len() - 1]);
    keys(&mut app, "T");
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));
    assert_eq!(counts(&app), (0, 0, 0));
}

#[test]
fn t_is_muted_while_tasks_are_marked() {
    let mut app = demo();
    keys(&mut app, "V");

    keys(&mut app, "T");

    assert!(app.state().triage.is_none());
}

#[test]
fn t_from_a_list_s_detail_starts_triage_on_that_list() {
    for (columns, rows) in [(120, 36), (80, 24)] {
        let mut app = demo_at(columns, rows);
        let ids = open_ids(&app);
        send(&mut app, [press(KeyCode::Enter)]);
        assert_eq!(app.state().active_pane, Pane::Detail);

        keys(&mut app, "T");

        let triage = app.state().triage.as_ref().expect("triage started");
        assert_eq!(triage.task_ids(), ids.as_slice());
        assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));
    }
}

#[test]
fn the_standard_preset_steps_with_down_and_up() {
    let mut app = app_with("[keys]\npreset = \"standard\"\n", 120, 36);
    let ids = open_ids(&app);
    keys(&mut app, "T");

    send(&mut app, [press(KeyCode::Down), press(KeyCode::Down)]);
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));
    send(&mut app, [press(KeyCode::Up)]);
    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));
}

/// The card of the task with a description and a comment, two steps in.
fn card_with_comments(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = demo_at(columns, rows);
    let ids = open_ids(&app);
    keys(&mut app, "T");
    while card(&app).as_deref() != Some("t-plumber") {
        keys(&mut app, "j");
        assert!(!app.state().triage.as_ref().unwrap().is_done(), "{ids:?}");
    }
    app
}

#[test]
fn a_card_with_a_description_and_comments_at_120x36() {
    assert_snapshot!(fresh_screen(&mut card_with_comments(120, 36)));
}

#[test]
fn a_card_with_a_description_and_comments_at_80x24() {
    assert_snapshot!(fresh_screen(&mut card_with_comments(80, 24)));
}

fn end_card(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = demo_at(columns, rows);
    let total = open_ids(&app).len();
    keys(&mut app, "T");
    keys(&mut app, "x");
    keys(&mut app, "tm");
    for _ in 2..total {
        keys(&mut app, "j");
    }
    app
}

#[test]
fn the_end_card_at_120x36() {
    assert_snapshot!(fresh_screen(&mut end_card(120, 36)));
}

#[test]
fn the_end_card_at_80x24() {
    assert_snapshot!(fresh_screen(&mut end_card(80, 24)));
}

#[test]
fn x_then_k_then_x_reopens_the_completed_card() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    let sent = commands(&keys(&mut app, "x"));
    send(&mut app, [accepted(&sent)]);
    assert!(
        task(&app, &ids[0]).checked,
        "a plain task completes for good"
    );

    keys(&mut app, "k");
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));
    let sent = commands(&keys(&mut app, "x"));

    assert_eq!(sent.len(), 1, "x reopens the card's task");
    assert_eq!(sent[0].r#type, "item_reopen");
    assert_eq!(sent[0].args["id"], json!(ids[0]));
    assert!(!task(&app, &ids[0]).checked);
}

#[test]
fn k_back_onto_a_task_moved_off_the_list_then_p_sets_its_priority() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "T");
    keys(&mut app, "m");
    send(
        &mut app,
        "Home".chars().map(key).chain([press(KeyCode::Enter)]),
    );
    assert_eq!(task(&app, &ids[0]).project_id, "p-home");
    assert_eq!(card(&app).as_deref(), Some(ids[1].as_str()));

    keys(&mut app, "k");
    assert_eq!(card(&app).as_deref(), Some(ids[0].as_str()));
    keys(&mut app, "p");
    let sent = commands(&keys(&mut app, "1"));

    assert_eq!(sent.len(), 1, "p edits the card's task");
    assert_eq!(sent[0].args["id"], json!(ids[0]));
    assert_eq!(task(&app, &ids[0]).priority, 4);
}

/// The demo account at 120 x 36, painted from a cache another user wrote.
fn cached_for_someone_else() -> App<TestBackend> {
    let cached = demo().state().store.clone();
    let mut state = State::new(now());
    state.paint_from_cache(cached, "cached-token".to_owned(), "someone-else".to_owned());
    let mut app = App::new(TestBackend::new(120, 36), state).unwrap();
    send(&mut app, [key('1')]);
    app
}

fn demo_sync() -> Event {
    let sync: Box<SyncResponse> =
        Box::new(serde_json::from_value(demo::account(&now()).sync).unwrap());
    Event::Synced(Ok(sync))
}

#[test]
fn r_ends_triage_and_forgets_every_kept_place() {
    let mut app = demo();
    let ids = open_ids(&app);
    keys(&mut app, "Tj");
    send(&mut app, [press(KeyCode::Esc)]);
    keys(&mut app, "Tj");
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));

    keys(&mut app, "R");

    assert!(app.state().triage.is_none());
    keys(&mut app, "T");
    assert_eq!(
        card(&app).as_deref(),
        Some(ids[0].as_str()),
        "T starts afresh"
    );
}

#[test]
fn a_cache_dropped_for_another_user_ends_triage_and_forgets_every_kept_place() {
    let mut app = cached_for_someone_else();
    let ids = open_ids(&app);
    keys(&mut app, "Tj");
    send(&mut app, [press(KeyCode::Esc)]);
    keys(&mut app, "Tj");
    assert_eq!(card(&app).as_deref(), Some(ids[2].as_str()));

    send(&mut app, [demo_sync()]);
    assert!(app.state().triage.is_none());
    send(&mut app, [demo_sync()]);

    keys(&mut app, "T");
    assert_eq!(
        card(&app).as_deref(),
        Some(ids[0].as_str()),
        "T starts afresh"
    );
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

fn scroll(app: &App<TestBackend>) -> u16 {
    app.state().detail_scroll
}

fn can_run(app: &App<TestBackend>, action: Action) -> bool {
    ratatoist::keys::spec(action)
        .unwrap()
        .availability(app.state())
        .can_run()
}

#[test]
fn the_card_at_80x24_scrolled_to_details_after_ctrl_d() {
    let mut app = card_with_comments(80, 24);
    send(&mut app, [ctrl('d')]);
    let shown = fresh_screen(&mut app);
    assert!(shown.contains("Details"), "{shown}");
    assert!(shown.contains("Created"), "{shown}");
    assert_snapshot!(shown);
}

#[test]
fn ctrl_e_and_ctrl_y_scroll_the_card_a_row_and_never_past_its_last_line() {
    let mut app = card_with_comments(80, 24);
    send(&mut app, [ctrl('e')]);
    assert_eq!(scroll(&app), 1);
    send(&mut app, (0..30).map(|_| ctrl('e')));
    let bottom = scroll(&app);
    assert!(fresh_screen(&mut app).contains("Created"));
    assert!(!can_run(&app, Action::LineDown));
    assert!(!can_run(&app, Action::HalfPageDown));
    send(&mut app, [ctrl('d')]);
    assert_eq!(scroll(&app), bottom);

    send(&mut app, [ctrl('y')]);
    assert_eq!(scroll(&app), bottom - 1);
    send(&mut app, [ctrl('u'), ctrl('u')]);
    assert_eq!(scroll(&app), 0);
    assert!(!can_run(&app, Action::LineUp));
    assert!(!can_run(&app, Action::HalfPageUp));
    assert!(can_run(&app, Action::LineDown));
}

#[test]
fn a_card_that_fits_does_not_scroll() {
    let mut app = card_with_comments(120, 36);
    assert!(!can_run(&app, Action::LineDown));
    assert!(!can_run(&app, Action::HalfPageDown));
    send(&mut app, [ctrl('d'), ctrl('e')]);
    assert_eq!(scroll(&app), 0);
}

#[test]
fn the_card_at_80x24_back_at_the_top_after_j() {
    let mut app = card_with_comments(80, 24);
    send(&mut app, [ctrl('d')]);
    assert!(scroll(&app) > 0);
    keys(&mut app, "j");
    assert_eq!(scroll(&app), 0);
    assert_snapshot!(fresh_screen(&mut app));
}

#[test]
fn k_shows_the_card_before_from_its_top() {
    let mut app = card_with_comments(80, 24);
    send(&mut app, [ctrl('d')]);
    keys(&mut app, "j");
    send(&mut app, [ctrl('e')]);
    keys(&mut app, "k");
    assert_eq!(card(&app).as_deref(), Some("t-plumber"));
    assert_eq!(scroll(&app), 0);
    assert!(fresh_screen(&mut app).contains("Call the plumber"));
}

#[test]
fn completing_the_card_shows_the_next_from_its_top() {
    let mut app = card_with_comments(80, 24);
    send(&mut app, [ctrl('d')]);
    keys(&mut app, "x");
    assert_ne!(card(&app).as_deref(), Some("t-plumber"));
    assert_eq!(scroll(&app), 0);
}

#[test]
fn a_prompt_in_place_on_a_scrolled_card_keeps_its_line_in_view() {
    let mut app = card_with_comments(80, 24);
    send(&mut app, [ctrl('d')]);
    keys(&mut app, "e");
    assert!(matches!(app.state().top_modal(), Some(Modal::Prompt(_))));
    let shown = fresh_screen(&mut app);
    assert!(shown.contains("> Call the plumber"), "{shown}");
}
