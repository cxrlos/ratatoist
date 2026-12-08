//! Below the minimum size the frame says the terminal is too small and
//! shows only the quit key; every key still works.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{Action, App, Effect, Event, Screen, State};
use ratatoist::keys::{Change, Context, Keymap, Override, Preset, Target};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::SyncResponse;
use ratatoist::ui;
use ratatui::backend::TestBackend;

fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

/// The demo account in `state` at `columns` x `rows`.
fn demo_with(state: State, columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now()).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app.handle(Event::Resize {
        width: columns,
        height: rows,
    })
    .unwrap();
    app
}

fn demo_at(columns: u16, rows: u16) -> App<TestBackend> {
    demo_with(State::new(now()), columns, rows)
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

#[test]
fn the_minimum_is_40x10() {
    assert_eq!((ui::MIN_COLUMNS, ui::MIN_ROWS), (40, 10));
}

#[test]
fn too_small_at_39x10() {
    assert_snapshot!(demo_at(39, 10).backend());
}

#[test]
fn too_small_at_30x6() {
    assert_snapshot!(demo_at(30, 6).backend());
}

#[test]
fn too_small_at_12x3() {
    assert_snapshot!(demo_at(12, 3).backend());
}

#[test]
fn too_small_at_1x1() {
    assert_snapshot!(demo_at(1, 1).backend());
}

#[test]
fn today_at_40x10() {
    assert_snapshot!(demo_at(40, 10).backend());
}

#[test]
fn one_row_short_shows_the_too_small_screen() {
    let app = demo_at(40, 9);

    let rows = rows(&app);
    assert!(rows.iter().any(|row| row.contains("Terminal too small")));
    assert!(
        rows.iter()
            .any(|row| row.contains("40x10 needed, now 40x9"))
    );
    assert!(rows.last().unwrap().contains("q quit"), "{rows:#?}");
}

#[test]
fn q_quits_while_too_small() {
    let mut app = demo_at(30, 6);

    let effects = app.handle(key('q')).unwrap();

    assert!(effects.contains(&Effect::Quit), "{effects:?}");
}

#[test]
fn other_keys_work_unseen_while_too_small() {
    let mut app = demo_at(30, 6);
    let before = rows(&app);

    app.handle(key('3')).unwrap();

    assert_eq!(app.state().screen, Screen::Upcoming);
    assert_eq!(rows(&app), before);
}

#[test]
fn over_an_overlay_the_last_row_shows_the_close_key() {
    let mut app = demo_at(30, 6);

    app.handle(key('?')).unwrap();

    assert!(app.state().top_modal().is_some());
    let rows = rows(&app);
    assert!(rows.iter().any(|row| row.contains("Terminal too small")));
    assert!(rows.last().unwrap().contains("Esc close"), "{rows:#?}");
}

#[test]
fn the_quit_row_follows_a_rebinding() {
    let mut state = State::new(now());
    state.keymap = Keymap::new(
        Preset::default(),
        &[Override {
            context: Context::Global,
            target: Target::Action(Action::Quit),
            change: Change::Replace,
            keys: vec!["<C-q>".parse().unwrap()],
        }],
    );
    let app = demo_with(state, 30, 6);

    assert!(
        rows(&app).last().unwrap().contains("C-q quit"),
        "{:#?}",
        rows(&app)
    );
}
