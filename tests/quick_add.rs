#![cfg(test)]

//! Adding a task with quick add: `a` opens one line in Todoist's syntax,
//! the preview resolves its tokens against the store, Enter shows a temp
//! row at once and sends one quick add, and the answer replaces the row.
//! Typing `#`, `@` or `/` offers names from the store to complete.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::tz::TimeZone;
use ratatoist::app::{
    Action, App, Editable, Effect, Event, Modal, PaletteEntry, QuickAdd, RescheduleTo, State,
    completions, palette_matches,
};
use ratatoist::keys;
use ratatoist::todoist::demo;
use ratatoist::todoist::model::Task;
use ratatoist::todoist::sync::{SyncRequest, SyncResponse};
use ratatoist::todoist::{ClientError, TodoistClient};
use ratatoist::ui;
use ratatui::Terminal;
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

fn demo() -> App<TestBackend> {
    demo_at(80, 24)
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

fn enter() -> Event {
    press(KeyCode::Enter)
}

fn esc() -> Event {
    press(KeyCode::Esc)
}

fn tab() -> Event {
    press(KeyCode::Tab)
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

/// The quick adds in `effects`, as (request, text).
fn quick_adds(effects: &[Effect]) -> Vec<(String, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::QuickAdd { request, text } => Some((request.clone(), text.clone())),
            _ => None,
        })
        .collect()
}

fn line(app: &App<TestBackend>) -> Option<&QuickAdd> {
    match app.state().top_modal() {
        Some(Modal::QuickAdd(quick_add)) => Some(quick_add),
        _ => None,
    }
}

fn input(app: &App<TestBackend>) -> &str {
    app.state().input.text()
}

fn offered(app: &App<TestBackend>) -> Vec<String> {
    completions(app.state())
        .into_iter()
        .map(|completion| completion.name)
        .collect()
}

/// Opens the line, types `text` and presses Enter; the one quick add sent.
fn add(app: &mut App<TestBackend>, text: &str) -> (String, String) {
    send(app, [key('a')]);
    send(app, typed(text));
    let effects = send(app, [enter()]);
    let sent = quick_adds(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SendCommands(_)))
    );
    sent[0].clone()
}

fn answer(app: &mut App<TestBackend>, request: &str, task: serde_json::Value) {
    let task: Task = serde_json::from_value(task).unwrap();
    app.handle(Event::QuickAdded {
        request: request.to_owned(),
        result: Ok(Box::new(task)),
    })
    .unwrap();
}

fn tasks_named<'a>(app: &'a App<TestBackend>, content: &str) -> Vec<&'a Task> {
    app.state()
        .store
        .tasks
        .iter()
        .filter(|task| task.content == content)
        .collect()
}

/// The app's state drawn on a fresh terminal of the same size, so a cell
/// hidden behind a wide character carries nothing from an earlier frame.
fn drawn(app: &App<TestBackend>) -> TestBackend {
    let area = app.backend().buffer().area;
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal.draw(|frame| ui::draw(frame, app.state())).unwrap();
    terminal.backend().clone()
}

fn screen(app: &App<TestBackend>) -> String {
    drawn(app).to_string()
}

/// The Projects screen with `name`'s list open.
fn on_project(app: &mut App<TestBackend>, name: &str) {
    send(app, [key('4')]);
    let focused = |app: &App<TestBackend>| app.state().tree_project().map(|p| p.name.clone());
    for _ in 0..app.state().tree_rows().len() {
        if focused(app).as_deref() == Some(name) {
            break;
        }
        send(app, [key('j')]);
    }
    assert_eq!(focused(app).as_deref(), Some(name));
    send(app, [enter()]);
}

fn available(app: &App<TestBackend>, action: Action) -> bool {
    keys::spec(action)
        .unwrap()
        .availability(app.state())
        .can_run()
}

#[test]
fn a_opens_the_quick_add_line_on_every_task_list_screen() {
    for screen in ['1', '2', '3'] {
        let mut app = demo();
        send(&mut app, [key(screen), key('a')]);
        assert!(line(&app).is_some(), "screen {screen}");
        assert!(screen_text_has(&app, "Quick add"));
    }
    let mut app = demo();
    on_project(&mut app, "Garden");
    send(&mut app, [key('a')]);
    assert!(line(&app).is_some());
}

fn screen_text_has(app: &App<TestBackend>, text: &str) -> bool {
    screen(app).contains(text)
}

#[test]
fn enter_shows_a_temp_row_at_once_and_sends_the_line() {
    let mut app = demo();
    let (_, text) = add(&mut app, "Buy milk tomorrow p2 @errand #Home /Chores");

    assert_eq!(text, "Buy milk tomorrow p2 @errand #Home /Chores");
    assert!(line(&app).is_none());
    let row = tasks_named(&app, "Buy milk tomorrow");
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].project_id, "p-home");
    assert_eq!(row[0].section_id.as_deref(), Some("s-chores"));
    assert_eq!(row[0].labels, ["errand"]);
    assert_eq!(row[0].priority, 3);
}

#[test]
fn on_a_project_s_list_the_line_adds_to_that_project() {
    let mut app = demo();
    on_project(&mut app, "Kitchen renovation");
    let (_, text) = add(&mut app, "Order tiles");

    assert_eq!(text, r"Order tiles #Kitchen\ renovation");
    assert!(
        app.state()
            .visible_tasks()
            .iter()
            .any(|task| task.content == "Order tiles")
    );
}

#[test]
fn the_project_in_view_goes_before_the_description() {
    let mut app = demo();
    on_project(&mut app, "Home");
    let (_, text) = add(&mut app, "Pack bag // passport");

    assert_eq!(text, "Pack bag #Home // passport");
    assert_eq!(tasks_named(&app, "Pack bag")[0].description, "passport");
}

#[test]
fn on_the_inbox_the_line_goes_as_typed() {
    let mut app = demo();
    let (_, text) = add(&mut app, "Call mum");
    assert_eq!(text, "Call mum");
    assert_eq!(tasks_named(&app, "Call mum")[0].project_id, "p-inbox");
}

#[test]
fn the_answer_replaces_the_temp_row_and_the_notice_names_todoist_s_parse() {
    let mut app = demo();
    let (request, _) = add(&mut app, "Buy milk tomorrow p2 @errand #Home");
    let temp_id = tasks_named(&app, "Buy milk tomorrow")[0].id.clone();

    answer(
        &mut app,
        &request,
        json!({
            "id": "t-milk",
            "content": "Buy milk",
            "project_id": "p-home",
            "labels": ["errand"],
            "priority": 3,
            "due": { "date": "2026-11-24", "string": "tomorrow", "is_recurring": false },
        }),
    );

    let rows = tasks_named(&app, "Buy milk");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "t-milk");
    assert!(app.state().store.tasks.by_id(&temp_id).is_none());
    assert!(tasks_named(&app, "Buy milk tomorrow").is_empty());
    assert_eq!(
        app.state().notice.as_deref(),
        Some(r#"Added "Buy milk" to Home, due tomorrow, p2, @errand"#)
    );
    assert!(screen(&app).contains(r#"Added "Buy milk" to Home"#));
}

#[test]
fn an_answer_after_a_sync_that_brought_the_task_leaves_one_row() {
    let mut app = demo();
    let (request, _) = add(&mut app, "Buy milk");
    let task = json!({ "id": "t-milk", "content": "Buy milk", "project_id": "p-inbox" });
    let delta: SyncResponse = serde_json::from_value(json!({
        "full_sync": false,
        "sync_token": "demo-2",
        "items": [task.clone()],
    }))
    .unwrap();
    app.handle(Event::Synced(Ok(Box::new(delta)))).unwrap();

    answer(&mut app, &request, task);

    let ids: Vec<&str> = tasks_named(&app, "Buy milk")
        .iter()
        .map(|task| task.id.as_str())
        .collect();
    assert_eq!(ids, ["t-milk"]);
}

#[test]
fn a_failed_request_removes_the_row_and_reports_the_line() {
    let mut app = demo();
    let (request, _) = add(&mut app, "Buy milk tomorrow");
    assert_eq!(tasks_named(&app, "Buy milk tomorrow").len(), 1);

    app.handle(Event::QuickAdded {
        request,
        result: Err(ClientError::Http {
            status: 400,
            message: "Invalid argument value".to_owned(),
        }),
    })
    .unwrap();

    assert!(tasks_named(&app, "Buy milk tomorrow").is_empty());
    let failure = app.state().failures.newest().unwrap();
    assert_eq!(failure.action, r#"add "Buy milk tomorrow""#);
    assert_eq!(
        failure.message,
        "Todoist answered 400: Invalid argument value"
    );
    assert!(app.state().show_failure);
}

#[test]
fn an_empty_line_keeps_the_prompt_open_with_the_reason() {
    for text in ["", "   ", "#Home @errand p1"] {
        let mut app = demo();
        send(&mut app, [key('a')]);
        send(&mut app, typed(text));
        let effects = send(&mut app, [enter()]);

        assert!(quick_adds(&effects).is_empty(), "{text:?}");
        assert_eq!(line(&app).unwrap().error, Some("A task needs content"));
        assert!(screen(&app).contains("A task needs content"));
        send(&mut app, typed("x"));
        assert_eq!(line(&app).unwrap().error, None);
    }
}

#[test]
fn writes_to_a_temp_row_are_unavailable_until_its_answer() {
    let mut app = demo();
    on_project(&mut app, "Garden");
    let (request, _) = add(&mut app, "Prune roses");
    send(&mut app, [key('G')]);
    assert_eq!(
        app.state().selected_task().map(|t| t.content.as_str()),
        Some("Prune roses")
    );

    for action in [Action::ToggleComplete, Action::Comment, Action::Open] {
        assert!(!available(&app, action), "{action:?}");
    }
    let found = palette_matches(app.state(), "complete");
    assert!(!found.iter().any(|entry| matches!(
        entry,
        PaletteEntry::Action(spec) if spec.action == Action::ToggleComplete
    )));
    let effects = send(&mut app, [key('x'), key('p'), key('e')]);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(app.state().top_modal().is_none());
    assert!(!tasks_named(&app, "Prune roses")[0].checked);

    answer(
        &mut app,
        &request,
        json!({ "id": "t-roses", "content": "Prune roses", "project_id": "p-garden" }),
    );
    assert_eq!(
        app.state().selected_task().map(|t| t.id.as_str()),
        Some("t-roses")
    );
    assert!(available(&app, Action::ToggleComplete));
}

#[test]
fn every_edit_of_a_temp_row_is_muted_and_does_nothing() {
    let mut app = demo();
    on_project(&mut app, "Garden");
    add(&mut app, "Prune roses tomorrow");
    send(&mut app, [key('G')]);
    assert_eq!(
        app.state().selected_task().map(|t| t.content.as_str()),
        Some("Prune roses tomorrow")
    );

    let edits = [
        Action::ToggleComplete,
        Action::Comment,
        Action::Edit(Editable::Content),
        Action::Edit(Editable::Description),
        Action::Edit(Editable::DueDate),
        Action::Edit(Editable::Priority),
        Action::Edit(Editable::Labels),
        Action::Edit(Editable::Deadline),
        Action::MoveTask,
        Action::EditReminders,
        Action::Reschedule(RescheduleTo::Today),
        Action::Reschedule(RescheduleTo::Tomorrow),
        Action::Reschedule(RescheduleTo::NextWeek),
        Action::Reschedule(RescheduleTo::NoDate),
    ];
    for action in edits {
        assert!(!available(&app, action), "{action:?}");
        let mut state = app.state().clone();
        let update = ratatoist::app::perform(&mut state, action);
        assert!(
            update.effects.is_empty(),
            "{action:?}: {:?}",
            update.effects
        );
        assert!(state.top_modal().is_none(), "{action:?}");
    }
}

#[test]
fn esc_closes_the_completion_list_then_the_line() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Call #"));
    assert!(!offered(&app).is_empty());

    send(&mut app, [esc()]);
    assert!(line(&app).is_some());
    assert!(offered(&app).is_empty());
    assert_eq!(input(&app), "Call #");

    send(&mut app, [esc()]);
    assert!(line(&app).is_none());
}

#[test]
fn typing_after_a_sigil_narrows_the_list() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Call #"));
    let all = offered(&app);
    assert_eq!(all.len(), 8);
    assert!(all.contains(&"Kitchen renovation".to_owned()));

    send(&mut app, typed("gar"));
    assert_eq!(offered(&app)[0], "Garden");

    send(&mut app, [press(KeyCode::Backspace)]);
    send(&mut app, typed("rz"));
    assert!(offered(&app).is_empty());
}

#[test]
fn at_offers_labels() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Call @ph"));
    assert_eq!(offered(&app)[0], "phone");
}

#[test]
fn tab_inserts_the_escaped_name_and_a_space() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Tiles #kitch"));
    send(&mut app, [tab()]);

    assert_eq!(input(&app), r"Tiles #Kitchen\ renovation ");
    assert!(offered(&app).is_empty());
    send(&mut app, typed("p2"));
    let effects = send(&mut app, [enter()]);
    assert_eq!(quick_adds(&effects)[0].1, r"Tiles #Kitchen\ renovation p2");
    assert_eq!(tasks_named(&app, "Tiles")[0].project_id, "p-kitchen");
}

#[test]
fn tab_over_the_line_is_accept_completion_and_the_bar_shows_it() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Tiles #kitch"));
    let state = app.state();

    let resolved = state.keymap.resolve(
        &keys::active_contexts(state),
        keys::active_overlay(state),
        &[keys::Key::named(KeyCode::Tab)],
    );

    assert_eq!(resolved, keys::Resolution::Action(Action::AcceptCompletion));
    assert!(screen_text_has(&app, "Tab insert"));
}

#[test]
fn down_and_up_are_available_only_while_the_completion_list_shows() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Call mum"));
    assert!(!available(&app, Action::ScrollDown));
    assert!(!available(&app, Action::ScrollUp));

    send(&mut app, typed(" #"));

    assert!(available(&app, Action::ScrollDown));
    assert!(available(&app, Action::ScrollUp));
}

#[test]
fn tab_in_the_middle_of_the_line_replaces_the_whole_token() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Call #Gar mum"));
    for _ in 0.." mum".len() {
        send(&mut app, [press(KeyCode::Left)]);
    }
    send(&mut app, [tab()]);
    assert_eq!(input(&app), "Call #Garden mum");
    assert_eq!(app.state().input.after_cursor(), "mum");
}

#[test]
fn down_and_up_move_the_highlight_and_enter_ignores_the_list() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Run @"));
    let list = offered(&app);
    send(&mut app, [press(KeyCode::Down), ctrl('n'), ctrl('p')]);
    send(&mut app, [tab()]);
    assert_eq!(input(&app), format!("Run @{} ", list[1]));

    send(&mut app, [key('#'), key('G'), key('a')]);
    let effects = send(&mut app, [enter()]);
    assert_eq!(quick_adds(&effects)[0].1, format!("Run @{} #Ga", list[1]));
}

#[test]
fn sections_follow_the_typed_project_else_the_project_in_view() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Run #Fitness /"));
    assert_eq!(offered(&app), ["Running"]);

    let mut app = demo();
    send(&mut app, [key('a')]);
    send(&mut app, typed("Fix /"));
    assert!(offered(&app).is_empty());

    let mut app = demo();
    on_project(&mut app, "Home");
    send(&mut app, [key('a')]);
    send(&mut app, typed("Fix /"));
    assert_eq!(offered(&app), ["Chores", "Repairs"]);
}

#[test]
fn the_preview_resolves_tokens_and_marks_unknown_ones() {
    let app = filled(120, 36);
    let screen = screen(&app);
    assert!(screen.contains("Kitchen renovation"));
    assert!(screen.contains("@phone"));
    assert!(screen.contains("@newthing (new or unknown)"));
    assert!(screen.contains("Todoist reads dates"));
}

/// The line with every kind of token, the project escaped.
fn filled(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = demo_at(columns, rows);
    send(&mut app, [key('a')]);
    send(
        &mut app,
        typed(
            r"Tile quote friday #Kitchen\ renovation @phone @newthing p2 {dec 1} !30m // two colours",
        ),
    );
    app
}

fn completing(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = demo_at(columns, rows);
    send(&mut app, [key('a')]);
    send(&mut app, typed("Call the plumber #"));
    send(&mut app, [press(KeyCode::Down)]);
    app
}

#[test]
fn the_empty_line_at_120x36() {
    let mut app = demo_at(120, 36);
    send(&mut app, [key('a')]);
    assert_snapshot!(drawn(&app));
}

#[test]
fn the_empty_line_at_80x24() {
    let mut app = demo();
    send(&mut app, [key('a')]);
    assert_snapshot!(drawn(&app));
}

#[test]
fn the_preview_at_120x36() {
    assert_snapshot!(drawn(&filled(120, 36)));
}

#[test]
fn the_preview_at_80x24() {
    assert_snapshot!(drawn(&filled(80, 24)));
}

#[test]
fn the_completion_list_at_120x36() {
    assert_snapshot!(drawn(&completing(120, 36)));
}

#[test]
fn the_completion_list_at_80x24() {
    assert_snapshot!(drawn(&completing(80, 24)));
}

#[tokio::test]
async fn the_demo_adds_the_task_with_the_preview_s_parse() {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let client = demo::client(&now);

    let task = client
        .quick_add(r"Buy milk tomorrow p2 @errand @new\ one #Home /Chores {2026-12-01} // semi")
        .await
        .unwrap();

    assert_eq!(task.content, "Buy milk");
    assert_eq!(task.project_id, "p-home");
    assert_eq!(task.section_id.as_deref(), Some("s-chores"));
    assert_eq!(task.labels, ["errand", "new one"]);
    assert_eq!(task.priority, 3);
    assert_eq!(task.description, "semi");
    assert_eq!(task.due.as_ref().unwrap().date, "2026-11-24");
    assert_eq!(task.deadline.as_ref().unwrap().date, "2026-12-01");

    let full = client
        .sync(SyncRequest {
            sync_token: "*".to_owned(),
            resource_types: vec!["all".to_owned()],
            commands: vec![],
        })
        .await
        .unwrap();
    assert!(full.items.unwrap().iter().any(|item| item.id == task.id));
    assert!(
        full.labels
            .unwrap()
            .iter()
            .any(|label| label.name == "new one")
    );
}

#[test]
fn the_demo_puts_a_line_without_a_project_in_the_inbox() {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let client = demo::client(&now);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let task = runtime.block_on(client.quick_add("Call mum")).unwrap();
    assert_eq!(task.project_id, "p-inbox");
    assert_eq!(task.content, "Call mum");
    assert!(task.due.is_none());
}
