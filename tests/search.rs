//! The search: `/`, a query that fuzzy-finds the loaded tasks by content
//! or description, grouped by project, and Enter to go to the task.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{Action, App, Event, ListFilter, Modal, Pane, Screen, Search, State};
use ratatoist::keys;
use ratatoist::todoist::demo;
use ratatoist::todoist::model::Task;
use ratatoist::todoist::{CompletedQuery, CompletedWindow};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

/// The app at `columns` x `rows` after a full sync of `sync`.
fn synced(columns: u16, rows: u16, sync: Value) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now())).unwrap();
    let sync = serde_json::from_value(sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app
}

/// The demo account at `columns` x `rows`, on Today.
fn demo_app(columns: u16, rows: u16) -> App<TestBackend> {
    synced(columns, rows, demo::account(&now()).sync)
}

/// Loads the demo account's completed tasks of `project_id`, as opening
/// that project's completed list does.
fn load_completed(app: &mut App<TestBackend>, project_id: &str) {
    let completed = demo::account(&now()).completed["items"].clone();
    let tasks: Vec<Task> = serde_json::from_value(completed).unwrap();
    let tasks = tasks
        .into_iter()
        .filter(|task| task.project_id == project_id)
        .collect();
    app.handle(Event::CompletedTasks {
        query: CompletedQuery {
            project_id: Some(project_id.to_owned()),
            window: CompletedWindow::latest(now().date()),
        },
        result: Ok(tasks),
    })
    .unwrap();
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

fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) {
    for event in events {
        app.handle(event).unwrap();
    }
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

fn search(app: &App<TestBackend>) -> Option<&Search> {
    match app.state().top_modal() {
        Some(Modal::Search(search)) => Some(search),
        _ => None,
    }
}

/// The search's rows under its rule, inside its border, trimmed, with the
/// query line first.
fn rows(app: &App<TestBackend>) -> Vec<String> {
    let rows = screen(app);
    let top = rows
        .iter()
        .position(|row| row.contains("┌ Search"))
        .unwrap();
    let left = rows[top].chars().position(|c| c == '┌').unwrap();
    let right = rows[top].chars().position(|c| c == '┐').unwrap();
    rows.iter()
        .skip(top + 1)
        .take_while(|row| row.chars().nth(left) != Some('└'))
        .map(|row| {
            let inside: String = row.chars().skip(left + 1).take(right - left - 1).collect();
            inside.trim().to_owned()
        })
        .filter(|row| !row.starts_with('─'))
        .collect()
}

/// The task rows among `rows`, with their content only: what follows the
/// check glyph, up to the gap before the priority.
fn task_rows(app: &App<TestBackend>) -> Vec<String> {
    rows(app)
        .into_iter()
        .skip(1)
        .filter_map(|row| {
            let row = row.trim_start_matches('›').trim_start();
            let (glyph, rest) = row.split_once(' ')?;
            matches!(glyph, "○" | "●")
                .then(|| rest.split("  ").next().unwrap_or("").trim().to_owned())
        })
        .collect()
}

#[test]
fn slash_opens_the_search_and_esc_closes_it() {
    let mut app = demo_app(120, 36);

    send(&mut app, [key('/')]);
    assert_eq!(search(&app), Some(&Search::default()));

    send(&mut app, [press(KeyCode::Esc)]);
    assert!(app.state().modals.is_empty());
}

#[test]
fn letters_type_into_the_query_rather_than_move_or_quit() {
    let mut app = demo_app(120, 36);

    send(&mut app, [key('/')]);
    send(&mut app, typed("jkq"));
    assert_eq!(search(&app).map(|s| s.query.as_str()), Some("jkq"));

    send(&mut app, [press(KeyCode::Backspace)]);
    assert_eq!(search(&app).map(|s| s.query.as_str()), Some("jk"));

    send(&mut app, [ctrl('u')]);
    assert_eq!(search(&app).map(|s| s.query.as_str()), Some(""));
}

#[test]
fn typing_narrows_the_results_grouped_by_project_best_first() {
    let mut app = demo_app(120, 36);

    send(&mut app, [key('/')]);
    send(&mut app, typed("tile"));

    let rows = rows(&app);
    let kitchen = rows
        .iter()
        .position(|row| row.starts_with("Kitchen renovation"))
        .unwrap();
    assert!(rows[kitchen + 1].contains("Pick the tiles"), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("Order tile samples")));
    assert!(!rows.iter().any(|row| row.contains("Measure the worktop")));
}

#[test]
fn a_description_only_match_is_found_and_shows_its_excerpt() {
    let mut app = demo_app(120, 36);

    send(&mut app, [key('/')]);
    send(&mut app, typed("thursday"));

    let rows = rows(&app);
    assert!(rows.iter().any(|row| row.starts_with("Inbox")));
    let plumber = rows
        .iter()
        .position(|row| row.contains("Call the plumber about the leaking tap"))
        .unwrap();
    assert!(
        rows[plumber + 1].contains("Ask whether Thursday morning works."),
        "{rows:#?}"
    );
}

#[test]
fn a_description_match_ranks_below_a_content_match_of_the_same_score() {
    let mut sync = demo::account(&now()).sync;
    let item = |id: &str, content: &str, description: &str| {
        json!({
            "id": id,
            "project_id": "p-garden",
            "content": content,
            "description": description,
            "priority": 1,
            "child_order": 100,
            "checked": false,
            "is_deleted": false,
        })
    };
    let items = sync["items"].as_array_mut().unwrap();
    items.push(item("t-by-description", "Errand", "Pick up the quince jam"));
    items.push(item("t-by-content", "Pick up the quince jam", ""));
    let mut app = synced(120, 36, sync);

    send(&mut app, [key('/')]);
    send(&mut app, typed("quince jam"));

    assert_eq!(task_rows(&app), ["Pick up the quince jam", "Errand"]);
}

#[test]
fn ctrl_t_adds_the_loaded_completed_tasks_and_the_query_line_says_so() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key('/')]);
    send(&mut app, typed("oven"));
    send(&mut app, [ctrl('t')]);
    assert_eq!(search(&app).map(|s| s.completed), Some(false));

    load_completed(&mut app, "p-home");
    send(&mut app, [press(KeyCode::Backspace), key('n')]);
    assert!(!rows(&app).iter().any(|row| row.contains("Clean the oven")));

    send(&mut app, [ctrl('t')]);

    let rows = rows(&app);
    assert!(rows[0].contains("open + completed"), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("Clean the oven")));

    send(&mut app, [ctrl('t')]);
    assert!(
        !self::rows(&app)
            .iter()
            .any(|row| row.contains("Clean the oven"))
    );
}

#[test]
fn down_up_and_ctrl_n_ctrl_p_move_the_highlight() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key('/')]);
    send(&mut app, typed("the"));

    send(&mut app, [press(KeyCode::Down), ctrl('n')]);
    assert_eq!(search(&app).map(|s| s.selected), Some(2));

    send(&mut app, [ctrl('p')]);
    assert_eq!(search(&app).map(|s| s.selected), Some(1));

    send(&mut app, [press(KeyCode::Up), press(KeyCode::Up)]);
    assert_eq!(search(&app).map(|s| s.selected), Some(0));

    send(&mut app, [key('x')]);
    assert_eq!(search(&app).map(|s| s.selected), Some(0));
}

#[test]
fn enter_focuses_the_task_in_its_project_s_list_its_parents_unfolded() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key(':')]);
    send(&mut app, typed("kitchen renovation"));
    send(&mut app, [press(KeyCode::Enter), key('z'), key('M')]);
    assert!(app.state().is_collapsed("t-tiles"));

    send(&mut app, [key('/')]);
    send(&mut app, typed("grout"));
    send(&mut app, [press(KeyCode::Enter)]);

    let state = app.state();
    assert!(state.modals.is_empty());
    assert_eq!(state.screen, Screen::Projects);
    assert_eq!(state.active_pane, Pane::Tasks);
    assert_eq!(state.selected_project_name(), "Kitchen renovation");
    assert!(!state.is_collapsed("t-tiles"));
    assert!(!state.is_collapsed("t-samples"));
    assert_eq!(
        state.selected_task().map(|task| task.id.as_str()),
        Some("t-grout")
    );
}

#[test]
fn enter_on_an_inbox_task_opens_the_inbox() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key('/')]);
    send(&mut app, typed("library books"));
    send(&mut app, [press(KeyCode::Enter)]);

    let state = app.state();
    assert_eq!(state.screen, Screen::Inbox);
    assert_eq!(
        state.selected_task().map(|task| task.id.as_str()),
        Some("t-library")
    );
}

#[test]
fn enter_on_a_completed_task_shows_it_in_its_project_s_list() {
    let mut app = demo_app(120, 36);
    load_completed(&mut app, "p-home");
    send(&mut app, [key('/'), ctrl('t')]);
    send(&mut app, typed("clean the oven"));
    send(&mut app, [press(KeyCode::Enter)]);

    let state = app.state();
    assert!(state.modals.is_empty());
    assert_eq!(state.selected_project_name(), "Home");
    assert_eq!(state.list_filter, ListFilter::All);
    assert_eq!(
        state.selected_task().map(|task| task.id.as_str()),
        Some("t-oven")
    );
}

#[test]
fn enter_with_nothing_matching_keeps_the_search_open() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key('/')]);
    send(&mut app, typed("zzzzqqq"));

    send(&mut app, [press(KeyCode::Enter)]);

    assert!(search(&app).is_some());
    assert!(rows(&app).iter().any(|row| row == "Nothing matches."));
}

#[test]
fn with_nothing_matching_enter_and_the_moves_are_unavailable() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key('/')]);
    let available = |app: &App<TestBackend>, action| {
        keys::spec(action)
            .unwrap()
            .availability(app.state())
            .can_run()
    };
    assert!(available(&app, Action::Accept));
    assert!(available(&app, Action::ScrollDown));
    assert!(!available(&app, Action::ScrollUp));

    send(&mut app, typed("zzzzqqq"));

    assert!(!available(&app, Action::Accept));
    assert!(!available(&app, Action::ScrollDown));
}

#[test]
fn a_long_description_line_shows_from_the_matching_word() {
    let mut sync = demo::account(&now()).sync;
    sync["items"].as_array_mut().unwrap().push(json!({
        "id": "t-zoo",
        "project_id": "p-garden",
        "content": "Plan the zoo trip",
        "description": "A long preamble that goes on and on about the weather and the trains \
                        before it names the quokka sanctuary at the very end",
        "priority": 1,
        "child_order": 100,
        "checked": false,
        "is_deleted": false,
    }));
    let mut app = synced(80, 24, sync);

    send(&mut app, [key('/')]);
    send(&mut app, typed("quokka"));

    let rows = rows(&app);
    assert!(
        rows.iter()
            .any(|row| row == "…quokka sanctuary at the very end"),
        "{rows:#?}"
    );
}

/// The app's screen drawn afresh. `TestBackend` keeps the second half of a
/// wide character a later frame wrote over, which a terminal clears, so a
/// screen drawn over several frames can show stale letters.
fn redrawn(app: &App<TestBackend>) -> App<TestBackend> {
    let area = app.backend().buffer().area;
    App::new(
        TestBackend::new(area.width, area.height),
        app.state().clone(),
    )
    .unwrap()
}

#[test]
fn search_typing_the_at_120x36() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key('/')]);
    send(&mut app, typed("the"));
    assert_snapshot!(redrawn(&app).backend());
}

#[test]
fn search_typing_the_at_80x24() {
    let mut app = demo_app(80, 24);
    send(&mut app, [key('/')]);
    send(&mut app, typed("the"));
    assert_snapshot!(redrawn(&app).backend());
}

#[test]
fn completed_tasks_found_at_120x36() {
    let mut app = demo_app(120, 36);
    load_completed(&mut app, "p-inbox");
    send(&mut app, [key('/'), ctrl('t')]);
    send(&mut app, typed("check"));
    assert_snapshot!(redrawn(&app).backend());
}

#[test]
fn a_description_excerpt_at_80x24() {
    let mut app = demo_app(80, 24);
    send(&mut app, [key('/')]);
    send(&mut app, typed("whether"));
    assert_snapshot!(redrawn(&app).backend());
}
