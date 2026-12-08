//! Todoist's web app one key away: `o` opens the focused task or project
//! in the browser, and `yu`, `yt` and `ym` copy its link, its text and a
//! Markdown link through the terminal, on the demo account.

#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::tz::TimeZone;
use ratatoist::app::{App, CopyFailure, Effect, Event, Modal, TreeItem};
use ratatoist::keys::Key;
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::SyncResponse;
use ratatui::backend::TestBackend;
use ratatui::style::Color;

/// Monday 23 November 2026, 09:00.
fn now() -> Zoned {
    demo::NOW.to_zoned(TimeZone::UTC).unwrap()
}

/// The demo account's Inbox at 120x36.
fn demo() -> App<TestBackend> {
    let config = ratatoist::config::parse("", &[]);
    let state = initial_state_from(
        &config,
        &UiSettings::default(),
        "*".to_owned(),
        now(),
        false,
    );
    let mut app = App::new(TestBackend::new(120, 36), state).unwrap();
    let sync: Box<SyncResponse> =
        Box::new(serde_json::from_value(demo::account(&now()).sync).unwrap());
    app.handle(Event::Synced(Ok(sync))).unwrap();
    send(&mut app, [key('1')]);
    app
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

fn focused(app: &App<TestBackend>) -> (String, String) {
    let task = app.state().selected_task().unwrap();
    (task.id.clone(), task.content.clone())
}

fn notice(app: &App<TestBackend>) -> Option<&str> {
    app.state().notice.as_deref()
}

/// The Projects screen with its focus on the project named `name`.
fn projects_on(name: &str) -> App<TestBackend> {
    let mut app = demo();
    keys(&mut app, "4");
    for _ in 0..40 {
        if app
            .state()
            .tree_project()
            .is_some_and(|project| project.name == name)
            && matches!(app.state().tree_focused(), Some(TreeItem::Project(_)))
        {
            return app;
        }
        keys(&mut app, "j");
    }
    panic!("{name} is not in the tree");
}

#[test]
fn o_opens_the_focused_task_s_page() {
    let mut app = demo();
    let (id, content) = focused(&app);

    let effects = keys(&mut app, "o");

    assert_eq!(
        effects,
        [Effect::OpenUrl(format!(
            "https://app.todoist.com/app/task/{id}"
        ))]
    );
    assert_eq!(
        notice(&app),
        Some(format!("Opened \"{content}\" in the browser").as_str())
    );
}

#[test]
fn o_opens_the_task_in_the_detail_and_on_triage_s_card() {
    let mut app = demo();
    keys(&mut app, "j");
    send(&mut app, [press(KeyCode::Enter)]);
    let (id, _) = focused(&app);
    let opened = keys(&mut app, "o");
    assert!(
        opened.contains(&Effect::OpenUrl(format!(
            "https://app.todoist.com/app/task/{id}"
        ))),
        "{opened:?}"
    );

    let mut app = demo();
    keys(&mut app, "T");
    assert!(app.state().triage.is_some());
    let (id, _) = focused(&app);
    let opened = keys(&mut app, "o");
    assert!(
        opened.contains(&Effect::OpenUrl(format!(
            "https://app.todoist.com/app/task/{id}"
        ))),
        "{opened:?}"
    );
}

#[test]
fn o_on_a_projects_row_opens_the_project_s_page() {
    let mut app = projects_on("Home");

    let effects = keys(&mut app, "o");

    assert_eq!(
        effects,
        [Effect::OpenUrl(
            "https://app.todoist.com/app/project/p-home".to_owned()
        )]
    );
    assert_eq!(notice(&app), Some("Opened \"Home\" in the browser"));
}

#[test]
fn o_does_nothing_on_a_folder_or_on_filters_and_labels() {
    let mut app = demo();
    keys(&mut app, "4");
    for _ in 0..40 {
        if matches!(app.state().tree_focused(), Some(TreeItem::Folder(_))) {
            break;
        }
        keys(&mut app, "j");
    }
    assert!(matches!(
        app.state().tree_focused(),
        Some(TreeItem::Folder(_))
    ));
    assert_eq!(keys(&mut app, "o"), []);

    let mut app = demo();
    keys(&mut app, "5");
    assert_eq!(keys(&mut app, "o"), []);
    assert_eq!(keys(&mut app, "yu"), []);
}

#[test]
fn y_copies_the_link_the_content_and_a_markdown_link() {
    let mut app = demo();
    let (id, content) = focused(&app);
    let url = format!("https://app.todoist.com/app/task/{id}");

    assert_eq!(keys(&mut app, "yu"), [Effect::Copy(url.clone())]);
    assert_eq!(
        notice(&app),
        Some(format!("Copied the link to \"{content}\"").as_str())
    );

    assert_eq!(keys(&mut app, "yt"), [Effect::Copy(content.clone())]);
    assert_eq!(notice(&app), Some(format!("Copied \"{content}\"").as_str()));

    assert_eq!(
        keys(&mut app, "ym"),
        [Effect::Copy(format!("[{content}]({url})"))]
    );
    assert_eq!(
        notice(&app),
        Some(format!("Copied a Markdown link to \"{content}\"").as_str())
    );
}

#[test]
fn y_on_a_projects_row_copies_the_project() {
    let mut app = projects_on("Home");
    let url = "https://app.todoist.com/app/project/p-home".to_owned();

    assert_eq!(keys(&mut app, "yu"), [Effect::Copy(url.clone())]);
    assert_eq!(keys(&mut app, "yt"), [Effect::Copy("Home".to_owned())]);
    assert_eq!(
        keys(&mut app, "ym"),
        [Effect::Copy(format!("[Home]({url})"))]
    );
}

#[test]
fn with_tasks_marked_o_and_y_do_nothing_and_the_y_popup_mutes_the_copies() {
    let mut app = demo();
    keys(&mut app, "V");
    assert!(!app.state().selection.is_empty());

    assert_eq!(keys(&mut app, "o"), []);
    assert_eq!(keys(&mut app, "yu"), []);
    assert!(!app.state().selection.is_empty());

    keys(&mut app, "y");
    let muted = Some(app.state().theme().muted);
    for copy in COPIES {
        assert_eq!(fg_of(&app, copy), muted, "{}", screen(&app));
    }
}

#[test]
fn with_nothing_marked_the_y_popup_shows_the_copies_available() {
    let mut app = demo();

    keys(&mut app, "y");

    let muted = Some(app.state().theme().muted);
    for copy in COPIES {
        let fg = fg_of(&app, copy);
        assert!(
            fg.is_some() && fg != muted,
            "{copy}: {fg:?}\n{}",
            screen(&app)
        );
    }
}

/// The descriptions the which-key popup lists after `y`.
const COPIES: [&str; 3] = [
    "Copy the link to the task or project",
    "Copy the task's content or the project's name",
    "Copy a Markdown link to the task or project",
];

/// The colour of the first cell of `text` on screen.
fn fg_of(app: &App<TestBackend>, text: &str) -> Option<Color> {
    let buffer = app.backend().buffer();
    (0..buffer.area.height).find_map(|y| {
        let line: String = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol().to_owned())
            .collect();
        let x = line[..line.find(text)?].chars().count();
        Some(buffer[(u16::try_from(x).ok()?, y)].fg)
    })
}

#[test]
fn a_task_being_added_has_no_page_yet() {
    let mut app = demo();
    keys(&mut app, "a");
    keys(&mut app, "Brand new task");
    send(&mut app, [press(KeyCode::Enter)]);
    keys(&mut app, "gg");
    for _ in 0..40 {
        if focused(&app).1 == "Brand new task" {
            break;
        }
        keys(&mut app, "j");
    }
    assert_eq!(focused(&app).1, "Brand new task");

    assert_eq!(keys(&mut app, "o"), []);
    assert_eq!(keys(&mut app, "yu"), []);
}

#[test]
fn a_copy_tmux_drops_is_reported_with_its_fix() {
    let mut app = demo();
    keys(&mut app, "yu");

    send(
        &mut app,
        [Event::CopyFailed(CopyFailure::Tmux(
            "tmux ignores the copy while set-clipboard is external: \
             add `set -s set-clipboard on` to tmux.conf"
                .to_owned(),
        ))],
    );

    let failure = app.state().failures.newest().unwrap();
    assert_eq!(
        failure.notice(),
        "Could not copy to the clipboard: tmux drops copies from applications. \
         Add `set -s set-clipboard on` to tmux.conf, then copy again."
    );
    assert!(app.state().show_failure);
    assert_eq!(notice(&app), None);
    assert!(
        screen(&app).contains("tmux drops copies"),
        "{}",
        screen(&app)
    );
}

#[test]
fn after_y_the_popup_lists_the_three_copies() {
    let mut app = demo();

    keys(&mut app, "y");

    assert_eq!(
        app.state().modals,
        [Modal::WhichKey {
            prefix: vec![Key::char('y')]
        }]
    );
    assert_snapshot!("which_key_after_y_at_120x36", screen(&app));
}
