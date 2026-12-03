//! The activity log: a project's overlay.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{ActivityOverlay, App, Event, Modal, State};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::SyncResponse;
use ratatui::backend::TestBackend;

fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

/// The demo account at `columns` x `rows` with the activity overlay of the
/// Inbox open over it.
fn overlay_at(columns: u16, rows: u16) -> App<TestBackend> {
    let mut state = State::new(now());
    state.modals.push(Modal::Activity(ActivityOverlay {
        project_id: "p-inbox".to_owned(),
        scroll: 0,
    }));
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now()).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app
}

#[test]
fn activity_overlay_at_120x36() {
    assert_snapshot!(overlay_at(120, 36).backend());
}

#[test]
fn activity_overlay_at_80x24() {
    assert_snapshot!(overlay_at(80, 24).backend());
}

#[test]
fn esc_closes_the_activity_overlay() {
    let mut app = overlay_at(120, 36);

    app.handle(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)))
        .unwrap();

    assert_eq!(app.state().modals, []);
}
