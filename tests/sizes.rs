//! Every screen and every kind of overlay draws at every size from 1x1 to
//! 60x16 without a panic.

#![cfg(test)]
// clippy's allow-*-in-tests settings do not cover helpers outside #[test] functions.
#![allow(clippy::unwrap_used)]

use std::cell::Cell;
use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::rc::Rc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Zoned};
use ratatoist::app::{App, Effect, Event, Modal, ReleaseState, Screen, State, command_request};
use ratatoist::release::{Channel, Record};
use ratatoist::todoist::TodoistClient;
use ratatoist::todoist::demo::{self, DemoClient};
use ratatui::backend::{Backend, ClearType, TestBackend, WindowSize};
use ratatui::buffer::Cell as BufferCell;
use ratatui::layout::{Position, Size};

const MAX_COLUMNS: u16 = 60;
const MAX_ROWS: u16 = 16;

/// A [`TestBackend`] whose size the test sets between frames, so one
/// [`App`] is drawn at every size.
struct Resizable {
    inner: TestBackend,
    size: Rc<Cell<Size>>,
}

impl Resizable {
    fn new(size: Rc<Cell<Size>>) -> Self {
        let Size { width, height } = size.get();
        Self {
            inner: TestBackend::new(width, height),
            size,
        }
    }

    fn follow(&mut self) {
        let size = self.size.get();
        if self.inner.size().unwrap() != size {
            self.inner.resize(size.width, size.height);
        }
    }
}

impl Backend for Resizable {
    type Error = <TestBackend as Backend>::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a BufferCell)>,
    {
        self.follow();
        self.inner.draw(content)
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Self::Error> {
        self.follow();
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> Result<(), Self::Error> {
        self.follow();
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), Self::Error> {
        self.follow();
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> Result<Size, Self::Error> {
        Ok(self.size.get())
    }

    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        self.follow();
        self.inner.window_size()
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.inner.flush()
    }
}

fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

/// Starting, then `typed` once the demo account loaded.
fn keys(typed: &str) -> Vec<Event> {
    std::iter::once(Event::Start)
        .chain(typed.chars().map(key))
        .collect()
}

fn keys_then(typed: &str, last: Event) -> Vec<Event> {
    let mut events = keys(typed);
    events.push(last);
    events
}

/// Feeds `events` to the app and answers every request from `client`, as
/// the runtime would, each answer arriving before the next event.
async fn drive(app: &mut App<TestBackend>, client: &DemoClient, events: Vec<Event>) {
    let mut queue: VecDeque<Event> = events.into();
    while let Some(event) = queue.pop_front() {
        let mut answers = Vec::new();
        for effect in app.handle(event).unwrap() {
            answers.push(match effect {
                Effect::Sync(request) => Event::Synced(client.sync(request).await.map(Box::new)),
                Effect::SendCommands(commands) => {
                    let uuids = commands.iter().map(|c| c.uuid.clone()).collect();
                    let request = command_request(&app.state().sync_token, commands);
                    let result = client.sync(request).await.map(Box::new);
                    Event::CommandsSent { uuids, result }
                }
                Effect::FetchComments { task_id, fetch_seq } => {
                    let result = client.comments(&task_id).await;
                    Event::Comments {
                        task_id,
                        fetch_seq,
                        result,
                    }
                }
                Effect::QuickAdd { request, text } => {
                    let result = client.quick_add(&text).await.map(Box::new);
                    Event::QuickAdded { request, result }
                }
                Effect::FetchCompletedTasks(query) => {
                    let result = client.completed_tasks(query.clone()).await;
                    Event::CompletedTasks { query, result }
                }
                Effect::FetchFilter {
                    seq, part, query, ..
                } => {
                    let result = client.filter_tasks(&query, None).await;
                    Event::FilterResults { seq, part, result }
                }
                Effect::FetchStats => Event::Stats(client.completed_stats().await.map(Box::new)),
                Effect::FetchActivity(query) => {
                    let result = client.activities(query.clone()).await;
                    Event::Activity { query, result }
                }
                Effect::FetchUser => Event::UserFetched(client.user().await),
                _ => continue,
            });
        }
        for answer in answers.into_iter().rev() {
            queue.push_front(answer);
        }
    }
}

/// The app at 60x16 in `state`, after `events` and every answer to them
/// from the demo account; `then` is fed with nothing answered.
async fn scenario(state: State, events: Vec<Event>, then: Vec<Event>) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(MAX_COLUMNS, MAX_ROWS), state).unwrap();
    let client = demo::client(&now());
    drive(&mut app, &client, events).await;
    for event in then {
        app.handle(event).unwrap();
    }
    app
}

fn with_release_notice() -> State {
    let mut state = State::new(now());
    state.release = ReleaseState::new(
        false,
        Channel::CargoBin,
        Record {
            checked_at: Some(now().timestamp() - SignedDuration::from_hours(1)),
            latest: Some(semver::Version::new(99, 0, 0)),
            skipped: None,
        },
    );
    state
}

#[tokio::test]
async fn every_screen_and_overlay_draws_at_every_size_up_to_60x16() {
    let open = || State::new(now());
    let enter = || press(KeyCode::Enter);
    let cases: Vec<(&str, State, Vec<Event>, Vec<Event>)> = vec![
        ("loading", open(), vec![], vec![]),
        ("Inbox", open(), keys("1"), vec![]),
        ("Today", open(), keys("2"), vec![]),
        ("Upcoming", open(), keys("3"), vec![]),
        ("Projects", open(), keys("4"), vec![]),
        ("Filters & labels", open(), keys("5"), vec![]),
        (
            "a saved filter's list",
            open(),
            keys_then("5", enter()),
            vec![],
        ),
        ("Analytics", open(), keys("6"), vec![]),
        ("a task's detail", open(), keys_then("1", enter()), vec![]),
        ("triage", open(), keys("1T"), vec![]),
        (
            "the release notice",
            with_release_notice(),
            keys("2"),
            vec![],
        ),
        ("cheatsheet", open(), keys("2?"), vec![]),
        ("palette", open(), keys(":to"), vec![]),
        ("search", open(), keys("/mil"), vec![]),
        ("picker", open(), keys("1p"), vec![]),
        ("prompt", open(), keys("1D"), vec![]),
        ("quick add", open(), keys("1aBuy milk #Ho"), vec![]),
        (
            "confirm",
            open(),
            keys("1"),
            "xR".chars().map(key).collect(),
        ),
        ("which-key after t", open(), keys("1t"), vec![]),
        ("which-key after y", open(), keys("1y"), vec![]),
        ("messages", open(), keys("!"), vec![]),
        ("settings", open(), keys(","), vec![]),
        ("activity", open(), keys("4A"), vec![]),
    ];
    let mut built = Vec::new();
    for (name, state, events, then) in cases {
        let app = scenario(state, events, then).await;
        assert_shows(name, &app);
        built.push((name, app.state().clone()));
    }
    // A new size runs ratatui's layout solver, slow in a debug build. Each
    // thread draws every case at its share of the widths, and its layout
    // cache keeps what one case drew at a size for the next.
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = u16::try_from(threads).unwrap_or(1).min(MAX_COLUMNS);
    std::thread::scope(|scope| {
        for first in 1..=threads {
            let cases = built.clone();
            scope.spawn(move || {
                ratatui::layout::Layout::init_cache(NonZeroUsize::new(100_000).unwrap());
                let widths: Vec<u16> = (first..=MAX_COLUMNS)
                    .step_by(usize::from(threads))
                    .collect();
                for (name, state) in cases {
                    draw_at_every_size(name, state, &widths);
                }
            });
        }
    });
}

/// Resizes one app on `state` through every height at each of `widths`,
/// each drawn.
fn draw_at_every_size(name: &str, state: State, widths: &[u16]) {
    let size = Rc::new(Cell::new(Size::new(MAX_COLUMNS, MAX_ROWS)));
    let mut app = App::new(Resizable::new(Rc::clone(&size)), state).unwrap();
    for &width in widths {
        for height in 1..=MAX_ROWS {
            size.set(Size::new(width, height));
            app.handle(Event::Resize { width, height })
                .unwrap_or_else(|_| panic!("{name} at {width}x{height}"));
            assert_eq!(app.backend().inner.buffer().area.width, width, "{name}");
        }
    }
}

/// Checks that the case `name` built what it names.
fn assert_shows(name: &str, app: &App<TestBackend>) {
    let state = app.state();
    let top = state.top_modal();
    let shows = match name {
        "loading" => state.loading,
        "Inbox" => state.screen == Screen::Inbox,
        "Today" | "the release notice" => state.screen == Screen::Today,
        "Upcoming" => state.screen == Screen::Upcoming,
        "Projects" => state.screen == Screen::Projects,
        "Filters & labels" => state.screen == Screen::Labels,
        "a saved filter's list" => state.filter_list.is_some(),
        "Analytics" => state.screen == Screen::Analytics,
        "a task's detail" => state.active_pane == ratatoist::app::Pane::Detail,
        "triage" => state.triage.is_some(),
        "cheatsheet" => matches!(top, Some(Modal::Cheatsheet { .. })),
        "palette" => matches!(top, Some(Modal::Palette(_))),
        "search" => matches!(top, Some(Modal::Search(_))),
        "picker" => matches!(top, Some(Modal::Picker(_))),
        "prompt" => matches!(top, Some(Modal::Prompt(_))),
        "quick add" => matches!(top, Some(Modal::QuickAdd(_))),
        "confirm" => matches!(top, Some(Modal::Confirm(_))),
        "which-key after t" | "which-key after y" => matches!(top, Some(Modal::WhichKey { .. })),
        "messages" => matches!(top, Some(Modal::Messages { .. })),
        "settings" => matches!(top, Some(Modal::Settings { .. })),
        "activity" => matches!(top, Some(Modal::Activity(_))),
        _ => false,
    };
    assert!(shows, "{name} did not show");
    if name == "the release notice" {
        assert!(state.release.notice().is_some());
    }
    if name == "Analytics" {
        assert!(state.analytics.stats().is_some(), "the stats did not load");
        assert!(
            state.analytics.history().is_some(),
            "the history did not load"
        );
    }
}
