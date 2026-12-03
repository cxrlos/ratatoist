#![cfg(test)]

//! The settings overlay: every `config.toml` key with its value in force
//! and its source, the config's warnings under their section, and `e`
//! asking for the editor where there is a config folder.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, SETTINGS, State, section_of};
use ratatoist::config;
use ratatoist::runtime::{UiSettings, initial_state_from};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::SyncResponse;
use ratatui::backend::TestBackend;

/// A config with a value from the file in most sections, a bad binding and
/// an unknown key, and a theme left to the old settings file.
const CONFIG: &str = "\
[ui]
icons = \"nerd\"
wide-layout-columns = 140
upcoming-days = 21
colour = \"blue\"

[keys]
preset = \"standard\"

[keys.global]
quit = \"Q\"

[keys.list]
move-down = \"<Nope>\"

[sync]
idle-timeout = 600
";

/// The demo account at `columns` x `rows`, with `state`'s settings.
fn app_from(state: State, columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now).sync).unwrap();
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app
}

/// A real account whose config folder holds [`CONFIG`], and whose old
/// settings file names a theme.
fn configured(columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let ui = UiSettings {
        theme: Some("Dracula".to_owned()),
        ..UiSettings::default()
    };
    let mut state =
        initial_state_from(&config::parse(CONFIG, &[]), &ui, "*".to_owned(), now, false);
    state.notice = None;
    state.settings.dir = Some(PathBuf::from("/home/me/.config/ratatoist"));
    app_from(state, columns, rows)
}

/// The demo account, which reads no config.
fn demo_app(columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    app_from(State::new(now), columns, rows)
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

/// The row of `screen` holding `text`.
fn row_with<'a>(screen: &'a str, text: &str) -> &'a str {
    screen.lines().find(|row| row.contains(text)).unwrap_or("")
}

#[test]
fn comma_opens_the_settings_and_esc_closes_them() {
    let mut app = configured(120, 36);

    send(&mut app, [key(',')]);
    assert_eq!(app.state().modals, [Modal::Settings { scroll: 0 }]);

    send(&mut app, [Event::Key(KeyEvent::from(KeyCode::Esc))]);
    assert!(app.state().modals.is_empty());
}

#[test]
fn every_documented_key_shows_with_its_value_and_source() {
    let mut app = configured(120, 36);
    send(&mut app, [key(',')]);
    let shown = screen(&app);

    for (key, value, source) in [
        ("icons", "nerd", "config.toml"),
        ("wide-layout-columns", "140", "config.toml"),
        ("upcoming-days", "21", "config.toml"),
        ("name", "dracula", "ui_settings.json"),
        ("preset", "standard", "config.toml"),
        ("overrides", "1 change", "config.toml"),
        ("idle-timeout", "600 s", "config.toml"),
        ("check", "true", "default"),
    ] {
        let row = row_with(&shown, &format!(" {key} "));
        assert!(
            row.contains(value) && row.contains(source),
            "{key}: {row:?}"
        );
    }
    assert_eq!(SETTINGS.len(), 8);
}

#[test]
fn warnings_show_under_their_section() {
    let mut app = configured(120, 36);
    send(&mut app, [key(',')]);
    let shown = screen(&app);
    let line = |text: &str| shown.lines().position(|row| row.contains(text)).unwrap();

    let unknown = line("unknown key `colour`");
    let binding = line("<Nope>");
    assert!(line("[ui]") < unknown && unknown < line("[theme]"));
    assert!(line("[keys]") < binding && binding < line("[sync]"));
}

#[test]
fn a_warning_belongs_to_the_table_its_line_is_in() {
    let tables = config::parse(CONFIG, &[]).tables;

    assert_eq!(
        section_of("config.toml:4:1: unknown key", &tables),
        Some("ui")
    );
    assert_eq!(
        section_of("config.toml:13:13: bad key", &tables),
        Some("keys")
    );
    assert_eq!(section_of("themes/x.json:1:1: bad", &tables), Some("theme"));
    assert_eq!(section_of("config.toml: could not read it", &tables), None);
}

#[test]
fn e_asks_for_the_editor_on_the_config_folder() {
    let mut app = configured(120, 36);

    let effects = send(&mut app, [key(','), key('e')]);

    assert_eq!(
        effects,
        [Effect::EditConfig {
            dir: PathBuf::from("/home/me/.config/ratatoist")
        }]
    );
}

#[test]
fn the_demo_shows_the_defaults_and_opens_no_editor() {
    let mut app = demo_app(120, 36);
    send(&mut app, [key(',')]);
    assert!(screen(&app).contains("The demo account reads no config.toml"));
    assert!(!screen(&app).contains("edit config.toml"));

    let effects = send(&mut app, [key('e')]);

    assert!(effects.is_empty());
    assert!(
        !row_with(&screen(&app), " icons ").is_empty(),
        "the overlay stays open"
    );
}

#[test]
fn a_short_terminal_scrolls_the_settings() {
    let mut app = configured(80, 24);
    send(&mut app, [key(',')]);

    // The config picks the standard preset, which scrolls with the arrows.
    let down = || Event::Key(KeyEvent::from(KeyCode::Down));
    send(&mut app, [down(), down()]);

    assert_eq!(app.state().modals, [Modal::Settings { scroll: 2 }]);
}

#[test]
fn settings_at_120x36() {
    let mut app = configured(120, 36);
    send(&mut app, [key(',')]);
    assert_snapshot!(app.backend());
}

#[test]
fn settings_at_80x24() {
    let mut app = configured(80, 24);
    send(&mut app, [key(',')]);
    assert_snapshot!(app.backend());
}

#[test]
fn demo_settings_at_80x24() {
    let mut app = demo_app(80, 24);
    send(&mut app, [key(',')]);
    assert_snapshot!(app.backend());
}
