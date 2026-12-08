//! Saved filters and typed filter queries: the Filters group of Filters &
//! labels, splitting a query on its top-level commas, the requests each
//! list makes, its groups, and what a refused query shows, driven through
//! the app on the demo account.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, Pane, Prompt, Screen, State, Store, split_query};
use ratatoist::todoist::demo::{self, DemoClient, NOW};
use ratatoist::todoist::model::UserInfo;
use ratatoist::todoist::sync::{SyncRequest, SyncResponse};
use ratatoist::todoist::{ClientError, FakeClient, TodoistClient};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

fn now() -> Zoned {
    NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn demo_sync() -> Box<SyncResponse> {
    Box::new(serde_json::from_value(demo::account(&now()).sync).unwrap())
}

fn sized(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now())).unwrap();
    app.handle(Event::Synced(Ok(demo_sync()))).unwrap();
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

fn rows(app: &App<TestBackend>) -> Vec<String> {
    let buffer = app.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn shows(app: &App<TestBackend>, text: &str) -> bool {
    rows(app).iter().any(|row| row.contains(text))
}

fn row_with(app: &App<TestBackend>, text: &str) -> String {
    rows(app)
        .into_iter()
        .find(|row| row.contains(text))
        .unwrap_or_default()
}

fn focus_row(app: &mut App<TestBackend>, name: &str) {
    send(app, [key('g'), key('g')]);
    for _ in 0..30 {
        if row_with(app, name).contains('›') {
            return;
        }
        send(app, [key('j')]);
    }
    panic!("no such row");
}

fn prompt(app: &App<TestBackend>) -> Option<&Prompt> {
    match app.state().top_modal() {
        Some(Modal::Prompt(prompt)) => Some(prompt),
        _ => None,
    }
}

/// The filter requests `effects` ask for, as (run, part, query).
fn fetches(effects: &[Effect]) -> Vec<(u64, usize, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::FetchFilter {
                seq, part, query, ..
            } => Some((*seq, *part, query.clone())),
            _ => None,
        })
        .collect()
}

/// What `client` answers to each filter request of `effects`.
async fn answers(client: &impl TodoistClient, effects: &[Effect]) -> Vec<Event> {
    let mut events = Vec::new();
    for (seq, part, query) in fetches(effects) {
        let result = client.filter_tasks(&query, None).await;
        events.push(Event::FilterResults { seq, part, result });
    }
    events
}

/// Opens the saved filter `name` from Filters & labels and feeds it the
/// demo account's answers.
async fn open_filter(app: &mut App<TestBackend>, client: &DemoClient, name: &str) {
    send(app, [key('5')]);
    focus_row(app, name);
    let effects = send(app, [press(KeyCode::Enter)]);
    let events = answers(client, &effects).await;
    send(app, events);
}

/// The contents of the task rows on screen, in order.
fn listed(app: &App<TestBackend>) -> Vec<String> {
    app.state()
        .visible_tasks()
        .iter()
        .map(|task| task.content.clone())
        .collect()
}

fn rejected(message: &str) -> ClientError {
    let body: Value = serde_json::from_str(include_str!(
        "fixtures/todoist/HYPOTHETICAL_filter_rejected.json"
    ))
    .unwrap();
    let mut body = body;
    body["error"] = json!(message);
    ClientError::Http {
        status: 400,
        message: body.to_string(),
    }
}

#[test]
fn a_query_splits_on_its_top_level_commas_only() {
    assert_eq!(
        split_query("today | overdue, @phone"),
        ["today | overdue", "@phone"]
    );
    assert_eq!(split_query(r"#Work\, Home"), [r"#Work\, Home"]);
    assert_eq!(
        split_query("(today, overdue) & p1"),
        ["(today, overdue) & p1"]
    );
    assert_eq!(
        split_query(r#"search: "a, b", p1"#),
        [r#"search: "a, b""#, "p1"]
    );
    assert_eq!(split_query(" p1 ,, p2 , "), ["p1", "p2"]);
    assert!(split_query("  ").is_empty());
}

#[test]
fn filters_and_labels_lists_the_filters_first_favourites_first() {
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);

    let screen = rows(&app).join("\n");
    let at = |text: &str| screen.find(text).unwrap();
    assert!(at("Filters") < at("Focus"));
    assert!(at("Focus") < at("Calls and errands"));
    assert!(at("Calls and errands") < at("Home priorities"));
    assert!(at("Home priorities") < at("Labels"));
    assert!(at("Labels") < at("@deep-work"));
    assert!(row_with(&app, "Focus").contains('★'));
}

#[test]
fn an_incremental_sync_updates_the_filters_group() {
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "filters": [
            { "id": "f-focus", "name": "Due soon", "query": "today", "item_order": 1,
              "is_favorite": true },
            { "id": "f-out", "name": "", "query": "", "is_deleted": true },
            { "id": "f-new", "name": "Deep work", "query": "@deep-work", "item_order": 3 },
        ],
    }))
    .unwrap();

    send(&mut app, [Event::Synced(Ok(Box::new(delta)))]);

    assert!(shows(&app, "Due soon"));
    assert!(shows(&app, "Deep work"));
    assert!(!shows(&app, "Calls and errands"));
    assert!(!shows(&app, "Focus"));
}

#[tokio::test]
async fn a_saved_filter_with_a_comma_lists_one_group_per_part() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    focus_row(&mut app, "Calls and errands");

    let effects = send(&mut app, [press(KeyCode::Enter)]);
    let asked: Vec<String> = fetches(&effects).into_iter().map(|f| f.2).collect();
    assert_eq!(asked, ["@phone", "@errand & !no date"]);
    send(&mut app, answers(&client, &effects).await);

    assert_eq!(app.state().list_title(), "Calls and errands");
    let phone = row_with(&app, "@phone (");
    let errand = row_with(&app, "@errand & !no date (");
    assert!(!phone.is_empty() && !errand.is_empty());
    let screen = rows(&app).join("\n");
    assert!(screen.find("@phone (").unwrap() < screen.find("@errand & !no date (").unwrap());
}

#[tokio::test]
async fn a_filter_s_count_shows_on_its_row_once_loaded() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    assert!(
        row_with(&app, "Focus")
            .trim_end_matches(['│', ' '])
            .ends_with('★')
    );

    open_filter(&mut app, &client, "Focus").await;
    let count = app.state().visible_tasks().len();
    send(&mut app, [press(KeyCode::Esc)]);

    let row = row_with(&app, "Focus");
    assert!(row.contains('›'), "{row}");
    assert!(
        row.trim_end_matches(['│', ' '])
            .ends_with(&format!("★  {count}")),
        "{row}"
    );
}

#[test]
fn a_frozen_filter_does_not_open() {
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    focus_row(&mut app, "Home priorities");

    let effects = send(&mut app, [press(KeyCode::Enter)]);

    assert!(fetches(&effects).is_empty());
    assert_eq!(app.state().active_pane, Pane::Browse);
    assert!(shows(&app, "over the plan's filter limit"));
}

#[tokio::test]
async fn the_demo_reads_the_grammar_its_filters_use() {
    let client = demo::client(&now());
    let ids = |tasks: Vec<ratatoist::todoist::model::Task>| {
        tasks.into_iter().map(|task| task.id).collect::<Vec<_>>()
    };

    let urgent = client.filter_tasks("p1 & !#Home", None).await.unwrap();
    assert!(
        urgent
            .iter()
            .all(|t| t.priority == 4 && t.project_id != "p-home")
    );
    assert!(!urgent.is_empty());
    let home = ids(client
        .filter_tasks("#home & (p1 | p2)", None)
        .await
        .unwrap());
    assert!(home.contains(&"t-electricity".to_owned()), "{home:?}");
    let undated = client
        .filter_tasks("no date & @someday", None)
        .await
        .unwrap();
    assert!(undated.iter().all(|t| t.due.is_none()));
    assert!(!undated.is_empty());

    let refused = client
        .filter_tasks("today & bogus", None)
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, ClientError::Http { status: 400, message } if message.contains("bogus")),
        "{refused:?}"
    );
}

#[tokio::test]
async fn tasks_show_as_the_store_has_them_else_as_todoist_returned_them() {
    let client = FakeClient::new().with_filter_tasks(
        "p1",
        serde_json::from_str(include_str!(
            "fixtures/todoist/HYPOTHETICAL_filter_tasks.json"
        ))
        .unwrap(),
    );
    let mut app = sized(120, 36);
    let effects = send(&mut app, [key('F')]);
    assert!(effects.is_empty());
    let effects = send(
        &mut app,
        typed("p1").into_iter().chain([press(KeyCode::Enter)]),
    );
    send(&mut app, answers(&client, &effects).await);

    // t-cake is in the store under its own content; t-elsewhere is not.
    assert_eq!(
        listed(&app),
        ["🎂 Order a cake for Saturday", "Renew the studio lease"]
    );
}

#[tokio::test]
async fn f_runs_a_typed_query_and_opens_it_titled_with_the_query() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    send(&mut app, [key('1')]);

    send(&mut app, [key('F')]);
    assert!(prompt(&app).is_some());
    let effects = send(
        &mut app,
        typed("today | overdue, @phone")
            .into_iter()
            .chain([press(KeyCode::Enter)]),
    );
    assert_eq!(fetches(&effects).len(), 2);
    assert!(prompt(&app).is_some(), "the prompt waits for the answers");

    send(&mut app, answers(&client, &effects).await);

    assert!(prompt(&app).is_none());
    assert_eq!(app.state().screen, Screen::Labels);
    assert_eq!(app.state().list_title(), "today | overdue, @phone");
    assert!(shows(&app, "today | overdue ("));
    assert!(shows(&app, "@phone ("));
}

#[tokio::test]
async fn a_query_todoist_refuses_keeps_the_prompt_open_with_its_message() {
    let client = FakeClient::new();
    client.fail_filter_tasks("bogus", rejected("Invalid filter query: bogus"));
    let mut app = sized(120, 36);
    send(&mut app, [key('F')]);
    let effects = send(
        &mut app,
        typed("bogus").into_iter().chain([press(KeyCode::Enter)]),
    );

    send(&mut app, answers(&client, &effects).await);

    let prompt = prompt(&app).unwrap();
    assert_eq!(prompt.error.as_deref(), Some("Invalid filter query: bogus"));
    assert!(shows(&app, "Invalid filter query: bogus"));
    assert_eq!(app.state().screen, Screen::Today);
}

#[tokio::test]
async fn a_saved_filter_todoist_refuses_shows_its_message_and_logs_it() {
    let client = FakeClient::new();
    client.fail_filter_tasks("today | overdue", rejected("Filter is not valid"));
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    focus_row(&mut app, "Focus");
    let effects = send(&mut app, [press(KeyCode::Enter)]);

    send(&mut app, answers(&client, &effects).await);

    assert!(app.state().list_rows().is_empty());
    assert_eq!(app.state().empty_list_sentence(), "Filter is not valid");
    assert!(shows(&app, "Filter is not valid"));
    let logged = app.state().failures.newest().unwrap();
    assert_eq!(logged.action, "open filter \"Focus\"");
}

#[tokio::test]
async fn a_network_failure_reports_as_any_request_does() {
    let client = FakeClient::new();
    client.fail_filter_tasks(
        "today | overdue",
        ClientError::Network("connection refused".to_owned()),
    );
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    focus_row(&mut app, "Focus");
    let effects = send(&mut app, [press(KeyCode::Enter)]);

    send(&mut app, answers(&client, &effects).await);

    assert!(shows(&app, "Could not open filter \"Focus\""));
}

#[tokio::test]
async fn completing_a_task_hides_it_at_once_and_a_later_sync_runs_the_query_again() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    open_filter(&mut app, &client, "Focus").await;
    let first = listed(&app)[0].clone();
    let id = app.state().selected_task().unwrap().id.clone();

    let effects = send(&mut app, [key('x')]);
    assert!(!listed(&app).contains(&first));

    let Some(Effect::SendCommands(commands)) = effects
        .iter()
        .find(|effect| matches!(effect, Effect::SendCommands(_)))
    else {
        panic!("no command sent");
    };
    let uuids = commands.iter().map(|c| c.uuid.clone()).collect();
    let request = SyncRequest {
        sync_token: "demo".to_owned(),
        resource_types: vec![],
        commands: commands.clone(),
    };
    let result = client.sync(request).await.map(Box::new);
    send(&mut app, [Event::CommandsSent { uuids, result }]);
    assert!(!listed(&app).contains(&first));

    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "items": [{ "id": id, "content": first, "project_id": "p-inbox", "checked": true }],
    }))
    .unwrap();
    let rerun = send(&mut app, [Event::Synced(Ok(Box::new(delta)))]);

    assert_eq!(fetches(&rerun).len(), 1);
    send(&mut app, answers(&client, &rerun).await);
    assert!(!listed(&app).contains(&first));
    assert!(!listed(&app).is_empty());
}

#[tokio::test]
async fn an_answer_for_an_older_run_is_dropped() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    open_filter(&mut app, &client, "Focus").await;
    let before = listed(&app);
    let stale = Event::FilterResults {
        seq: 0,
        part: 0,
        result: Ok(Vec::new()),
    };
    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "items": [{ "id": "t-new", "content": "A new task", "project_id": "p-inbox" }],
    }))
    .unwrap();
    let rerun = send(&mut app, [Event::Synced(Ok(Box::new(delta)))]);
    let (seq, ..) = fetches(&rerun)[0];
    let older = Event::FilterResults {
        seq: seq - 1,
        part: 0,
        result: Ok(Vec::new()),
    };

    send(&mut app, [stale, older]);

    assert_eq!(listed(&app), before);
}

#[tokio::test]
async fn esc_on_a_filter_list_returns_to_the_same_row() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    open_filter(&mut app, &client, "Calls and errands").await;

    send(&mut app, [press(KeyCode::Esc)]);

    assert_eq!(app.state().active_pane, Pane::Browse);
    assert_eq!(app.state().screen, Screen::Labels);
    assert!(row_with(&app, "Calls and errands").contains('›'));
}

async fn two_groups(columns: u16, rows: u16) -> App<TestBackend> {
    let client = demo::client(&now());
    let mut app = sized(columns, rows);
    open_filter(&mut app, &client, "Calls and errands").await;
    app
}

#[tokio::test]
async fn a_filter_list_with_two_groups_at_120x36() {
    assert_snapshot!(two_groups(120, 36).await.backend());
}

#[tokio::test]
async fn a_filter_list_with_two_groups_at_80x24() {
    assert_snapshot!(two_groups(80, 24).await.backend());
}

fn query_prompt(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = sized(columns, rows);
    send(&mut app, [key('F')]);
    send(&mut app, typed("today | overdue, @phone"));
    app
}

#[test]
fn the_filter_query_prompt_at_120x36() {
    assert_snapshot!(query_prompt(120, 36).backend());
}

#[test]
fn the_filter_query_prompt_at_80x24() {
    assert_snapshot!(query_prompt(80, 24).backend());
}

async fn refused_query(columns: u16, rows: u16) -> App<TestBackend> {
    let client = demo::client(&now());
    let mut app = sized(columns, rows);
    send(&mut app, [key('F')]);
    let effects = send(
        &mut app,
        typed("today & #Nowhere")
            .into_iter()
            .chain([press(KeyCode::Enter)]),
    );
    send(&mut app, answers(&client, &effects).await);
    app
}

#[tokio::test]
async fn a_refused_query_at_120x36() {
    assert_snapshot!(refused_query(120, 36).await.backend());
}

#[tokio::test]
async fn a_refused_query_at_80x24() {
    assert_snapshot!(refused_query(80, 24).await.backend());
}

#[tokio::test]
async fn marks_on_a_filter_list_survive_its_query_running_again() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    open_filter(&mut app, &client, "Focus").await;
    send(&mut app, [key('V')]);
    assert_eq!(app.state().selection.len(), 1);

    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "items": [{ "id": "t-new", "content": "A new task", "project_id": "p-inbox" }],
    }))
    .unwrap();
    let rerun = send(&mut app, [Event::Synced(Ok(Box::new(delta)))]);
    assert_eq!(fetches(&rerun).len(), 1);
    send(&mut app, answers(&client, &rerun).await);

    assert_eq!(app.state().selection.len(), 1);
}

#[tokio::test]
async fn a_saved_filter_whose_first_run_fails_shows_why_and_a_rerun_fills_it() {
    let client = FakeClient::new();
    client.fail_filter_tasks(
        "today | overdue",
        ClientError::Network("connection refused".to_owned()),
    );
    let mut app = sized(120, 36);
    send(&mut app, [key('5')]);
    focus_row(&mut app, "Focus");
    let effects = send(&mut app, [press(KeyCode::Enter)]);

    send(&mut app, answers(&client, &effects).await);

    let list = app.state().shown_filter_list().unwrap();
    assert!(!list.is_loading(), "the failed part counts as answered");
    assert_eq!(
        app.state().empty_list_sentence(),
        "Todoist could not be reached"
    );
    assert!(!shows(&app, "Running the filter"));

    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "items": [{ "id": "t-new", "content": "A new task", "project_id": "p-inbox" }],
    }))
    .unwrap();
    let rerun = send(&mut app, [Event::Synced(Ok(Box::new(delta)))]);
    assert_eq!(fetches(&rerun).len(), 1);
    send(&mut app, answers(&demo::client(&now()), &rerun).await);

    assert!(!listed(&app).is_empty());
    assert!(
        app.state()
            .shown_filter_list()
            .unwrap()
            .rejected()
            .is_none()
    );
}

#[tokio::test]
async fn quick_add_runs_the_filter_list_again() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    open_filter(&mut app, &client, "Focus").await;
    send(&mut app, [key('a')]);
    send(&mut app, typed("Buy bread today"));
    let effects = send(&mut app, [press(KeyCode::Enter)]);
    let Some(Effect::QuickAdd { request, text }) = effects
        .iter()
        .find(|effect| matches!(effect, Effect::QuickAdd { .. }))
    else {
        panic!("no quick add: {effects:?}");
    };
    let result = client.quick_add(text).await.map(Box::new);

    let rerun = send(
        &mut app,
        [Event::QuickAdded {
            request: request.clone(),
            result,
        }],
    );

    assert_eq!(fetches(&rerun).len(), 1, "{rerun:?}");
}

/// The language each filter request of `effects` names.
fn langs(effects: &[Effect]) -> Vec<Option<String>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::FetchFilter { lang, .. } => Some(lang.clone()),
            _ => None,
        })
        .collect()
}

fn run_query(app: &mut App<TestBackend>, query: &str) -> Vec<Effect> {
    send(
        app,
        [key('F')]
            .into_iter()
            .chain(typed(query))
            .chain([press(KeyCode::Enter)]),
    )
}

#[test]
fn filter_queries_carry_the_language_of_the_synced_user() {
    let mut sync = demo::account(&now()).sync;
    sync["user"]["lang"] = json!("es");
    let mut app = App::new(TestBackend::new(120, 36), State::new(now())).unwrap();
    app.handle(Event::Synced(Ok(Box::new(
        serde_json::from_value(sync).unwrap(),
    ))))
    .unwrap();

    let effects = run_query(&mut app, "hoy, vencidas");

    assert_eq!(app.state().store.user_lang.as_deref(), Some("es"));
    assert_eq!(
        langs(&effects),
        [Some("es".to_owned()), Some("es".to_owned())]
    );
}

#[test]
fn filter_queries_carry_the_language_of_the_fetched_user() {
    let mut app = sized(120, 36);
    app.handle(Event::UserFetched(Ok(UserInfo {
        id: demo::account(&now()).sync["user"]["id"]
            .as_str()
            .unwrap()
            .to_owned(),
        lang: Some("pt".to_owned()),
        ..UserInfo::default()
    })))
    .unwrap();

    let effects = run_query(&mut app, "hoje");

    assert_eq!(langs(&effects), [Some("pt".to_owned())]);
}

#[test]
fn filter_queries_name_no_language_while_none_is_known() {
    let mut app = sized(120, 36);

    let effects = run_query(&mut app, "today");

    assert_eq!(langs(&effects), [None]);
}

fn queries(effects: &[Effect]) -> Vec<String> {
    fetches(effects).into_iter().map(|fetch| fetch.2).collect()
}

const COUNTED: [&str; 3] = ["today | overdue", "@phone", "@errand & !no date"];

fn task_changed() -> Event {
    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "items": [{ "id": "t-new", "content": "Call the plumber", "project_id": "p-inbox",
                    "labels": ["phone"] }],
    }))
    .unwrap();
    Event::Synced(Ok(Box::new(delta)))
}

fn count_of(app: &App<TestBackend>, name: &str) -> Option<usize> {
    let rows = app.state().filter_rows();
    rows.iter().find(|row| row.name == name).unwrap().count
}

/// Shows Filters & labels and feeds the counts it asks for the demo
/// account's answers.
async fn counted(columns: u16, rows: u16) -> App<TestBackend> {
    let client = demo::client(&now());
    let mut app = sized(columns, rows);
    let effects = send(&mut app, [key('5')]);
    send(&mut app, answers(&client, &effects).await);
    app
}

#[tokio::test]
async fn showing_filters_and_labels_counts_the_saved_filters_without_opening_them() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);

    let effects = send(&mut app, [key('5')]);
    assert_eq!(queries(&effects), COUNTED);
    send(&mut app, answers(&client, &effects).await);

    assert!(app.state().filter_list.is_none());
    assert_eq!(app.state().active_pane, Pane::Browse);
    assert!(count_of(&app, "Focus").is_some_and(|n| n > 0));
    assert!(count_of(&app, "Calls and errands").is_some_and(|n| n > 0));
    assert_eq!(count_of(&app, "Home priorities"), None);
}

#[tokio::test]
async fn the_saved_filters_counted_at_120x36() {
    assert_snapshot!(counted(120, 36).await.backend());
}

#[tokio::test]
async fn showing_filters_and_labels_again_with_nothing_changed_asks_for_nothing() {
    let mut app = counted(120, 36).await;
    send(&mut app, [key('1')]);

    let effects = send(&mut app, [key('5')]);

    assert!(fetches(&effects).is_empty());
}

#[tokio::test]
async fn a_store_change_reruns_the_counts_when_the_screen_next_shows() {
    let mut app = counted(120, 36).await;
    send(&mut app, [key('1')]);

    let synced = send(&mut app, [task_changed()]);
    let effects = send(&mut app, [key('5')]);

    assert!(fetches(&synced).is_empty());
    assert_eq!(queries(&effects), COUNTED);
    assert!(
        count_of(&app, "Focus").is_some(),
        "the stale count shows meanwhile"
    );
}

#[tokio::test]
async fn a_store_change_reruns_the_counts_while_the_screen_shows() {
    let mut app = counted(120, 36).await;

    let effects = send(&mut app, [task_changed()]);

    assert_eq!(queries(&effects), COUNTED);
}

#[tokio::test]
async fn a_changed_query_is_counted_again() {
    let mut app = counted(120, 36).await;
    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "next",
        "filters": [{ "id": "f-focus", "name": "Focus", "query": "today", "item_order": 1,
                      "is_favorite": true }],
    }))
    .unwrap();

    let effects = send(&mut app, [Event::Synced(Ok(Box::new(delta)))]);

    assert_eq!(queries(&effects), ["today"]);
}

#[tokio::test]
async fn a_refused_filter_keeps_a_blank_count_and_logs_one_failure() {
    let client = FakeClient::new();
    client.fail_filter_tasks("@errand & !no date", rejected("Filter is not valid"));
    let mut app = sized(120, 36);
    let logged = app.state().failures.len();

    let effects = send(&mut app, [key('5')]);
    send(&mut app, answers(&client, &effects).await);

    assert_eq!(count_of(&app, "Calls and errands"), None);
    assert_eq!(count_of(&app, "Focus"), Some(0));
    assert_eq!(app.state().failures.len(), logged + 1);
    let failure = app.state().failures.newest().unwrap();
    assert_eq!(failure.action, "count filter \"Calls and errands\"");
    assert!(!app.state().show_failure);
    assert!(app.state().notice.is_none());
}

#[tokio::test]
async fn a_network_failure_leaves_the_count_blank_and_logs_it() {
    let client = FakeClient::new();
    client.fail_filter_tasks(
        "today | overdue",
        ClientError::Network("connection refused".to_owned()),
    );
    let mut app = sized(120, 36);
    let logged = app.state().failures.len();

    let effects = send(&mut app, [key('5')]);
    send(&mut app, answers(&client, &effects).await);

    assert_eq!(count_of(&app, "Focus"), None);
    assert_eq!(app.state().failures.len(), logged + 1);
    assert!(!app.state().show_failure);
}

#[test]
fn nothing_is_counted_before_the_first_sync() {
    let mut store = Store::default();
    store.merge(*demo_sync(), |_| false);
    let mut state = State::new(now());
    state.paint_from_cache(store, "cached".to_owned(), "u".to_owned());
    let mut app = App::new(TestBackend::new(120, 36), state).unwrap();

    let effects = send(&mut app, [key('5')]);

    assert!(fetches(&effects).is_empty());
}

#[test]
fn nothing_is_counted_while_offline() {
    let mut app = sized(120, 36);
    send(
        &mut app,
        [Event::Synced(Err(ClientError::Network(
            "connection refused".to_owned(),
        )))],
    );

    let effects = send(&mut app, [key('5')]);

    assert!(fetches(&effects).is_empty());
}

#[tokio::test]
async fn a_count_answer_leaves_an_open_filter_list_alone() {
    let client = demo::client(&now());
    let mut app = sized(120, 36);
    let counts = send(&mut app, [key('5')]);
    focus_row(&mut app, "Calls and errands");
    let opened = send(&mut app, [press(KeyCode::Enter)]);
    send(&mut app, answers(&client, &opened).await);
    let listed_before = listed(&app);

    send(&mut app, answers(&client, &counts).await);

    assert_eq!(listed(&app), listed_before);
    assert_eq!(app.state().list_title(), "Calls and errands");
    assert!(count_of(&app, "Focus").is_some());
}

#[tokio::test]
async fn counts_wait_while_a_filter_list_shows_and_run_on_esc_back_to_the_rows() {
    let client = demo::client(&now());
    let mut app = counted(120, 36).await;
    open_filter(&mut app, &client, "Focus").await;

    let synced = send(&mut app, [task_changed()]);
    assert_eq!(queries(&synced), ["today | overdue"]);
    send(&mut app, answers(&client, &synced).await);
    let effects = send(&mut app, [press(KeyCode::Esc)]);

    assert_eq!(queries(&effects), COUNTED);
}
