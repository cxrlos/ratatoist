#![cfg(test)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use insta::assert_snapshot;
use jiff::Zoned;
use jiff::civil::date;
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, Modal, Pane, PickerKind, State, update};
use ratatoist::keys::{Keymap, Preset};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::SyncResponse;
use ratatoist::ui::list;
use ratatui::backend::TestBackend;

const FULL_SYNC: &str = include_str!("fixtures/app/HYPOTHETICAL_full_sync.json");

/// 2026-11-22 09:00 local time, a Sunday.
fn now() -> Zoned {
    date(2026, 11, 22)
        .at(9, 0, 0, 0)
        .to_zoned(TimeZone::UTC)
        .unwrap()
}

fn response(json: &str) -> Box<SyncResponse> {
    Box::new(serde_json::from_str(json).unwrap())
}

/// The app at `columns` x `rows` after the full sync, told its size as the
/// runtime's first resize would.
fn sized(columns: u16, rows: u16) -> App<TestBackend> {
    sized_with(columns, rows, Preset::Vim)
}

fn sized_with(columns: u16, rows: u16, preset: Preset) -> App<TestBackend> {
    let mut state = State::new(now());
    state.keymap = Keymap::new(preset, &[]);
    let mut app = App::new(TestBackend::new(columns, rows), state).unwrap();
    app.handle(Event::Synced(Ok(response(FULL_SYNC)))).unwrap();
    app.handle(Event::Resize {
        width: columns,
        height: rows,
    })
    .unwrap();
    app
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

fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
    events
        .into_iter()
        .flat_map(|event| app.handle(event).unwrap())
        .collect()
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

fn shows(app: &App<TestBackend>, text: &str) -> bool {
    screen(app).iter().any(|line| line.contains(text))
}

/// Every command type sent in `effects`.
fn command_types(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendCommands(commands) => Some(commands),
            _ => None,
        })
        .flatten()
        .map(|command| command.r#type.clone())
        .collect()
}

/// Opens the detail of "Call the dentist", the second Inbox task.
fn open_call_detail(app: &mut App<TestBackend>) {
    send(app, [key('1'), key('j'), press(KeyCode::Enter)]);
    assert_eq!(app.state().active_pane, Pane::Detail);
}

/// Opens the detail of "Call the dentist" in the standard preset.
fn standard_call_detail(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = sized_with(columns, rows, Preset::Standard);
    send(
        &mut app,
        [key('1'), press(KeyCode::Down), press(KeyCode::Enter)],
    );
    assert_eq!(app.state().active_pane, Pane::Detail);
    app
}

#[test]
fn esc_cancels_a_field_edit_and_sends_nothing() {
    let mut app = sized(120, 36);
    open_call_detail(&mut app);
    send(&mut app, [key('e')]);
    send(&mut app, " soon".chars().map(key));

    let effects = send(&mut app, [press(KeyCode::Esc)]);

    assert!(command_types(&effects).is_empty(), "{effects:?}");
    assert!(app.state().modals.is_empty());
    assert!(shows(&app, "Call the dentist"));
    assert!(!shows(&app, "Call the dentist soon"));
}

#[test]
fn esc_in_the_standard_preset_cancels_a_field_edit() {
    let mut app = standard_call_detail(120, 36);

    send(&mut app, [key('d')]);
    send(&mut app, "tomorrow".chars().map(key));
    let due = send(&mut app, [press(KeyCode::Esc)]);
    send(&mut app, [key('e')]);
    send(&mut app, " soon".chars().map(key));
    let field = send(&mut app, [press(KeyCode::Esc)]);

    assert!(command_types(&due).is_empty(), "{due:?}");
    assert!(command_types(&field).is_empty(), "{field:?}");
    assert!(app.state().modals.is_empty());
}

#[test]
fn enter_submits_a_field_edit_as_one_item_update() {
    let mut app = sized(120, 36);
    open_call_detail(&mut app);
    send(&mut app, [key('e')]);
    send(&mut app, " soon".chars().map(key));

    let effects = send(&mut app, [press(KeyCode::Enter)]);

    assert_eq!(command_types(&effects), ["item_update"]);
    assert!(shows(&app, "Call the dentist soon"));
}

#[test]
fn the_due_row_shows_a_sent_due_date_with_an_ellipsis_until_todoist_answers() {
    let mut app = sized(80, 24);
    open_call_detail(&mut app);
    send(&mut app, [key('d'), ctrl('u')]);
    send(&mut app, "next friday".chars().map(key));

    send(&mut app, [press(KeyCode::Enter)]);

    let rows = screen(&app);
    let due = rows.iter().find(|row| row.contains("Due ")).unwrap();
    assert!(due.contains("next friday…"));
}

/// Presses `edit`, one of the edit keys, on "Call the dentist" in the
/// Inbox list at 80x24, where its detail does not show.
fn edit_from_the_narrow_list(edit: char) -> App<TestBackend> {
    let mut app = sized(80, 24);
    send(&mut app, [key('1'), key('j'), key(edit)]);
    app
}

/// Opens the detail and presses `edit`, one of the edit keys.
fn edit_in_the_detail(columns: u16, rows: u16, edit: char) -> App<TestBackend> {
    let mut app = sized(columns, rows);
    open_call_detail(&mut app);
    send(&mut app, [key(edit)]);
    app
}

#[test]
fn editing_the_content_from_the_narrow_list_says_so_in_the_title() {
    let app = edit_from_the_narrow_list('e');
    assert!(shows(&app, " Content of Call the dentist "));
}

#[test]
fn editing_the_priority_opens_the_priority_picker() {
    let app = edit_in_the_detail(120, 36, 'p');
    assert!(matches!(
        app.state().top_modal(),
        Some(Modal::Picker(picker)) if picker.kind == PickerKind::Priority
    ));
    assert!(shows(&app, " Priority "), "{:#?}", screen(&app));
}

#[test]
fn editing_the_due_date_from_the_narrow_list_says_so_in_the_title() {
    let app = edit_from_the_narrow_list('d');
    assert!(shows(&app, " Due date of Call the dentist "));
}

#[test]
fn each_edit_in_the_shown_detail_draws_in_place_without_a_popup_title() {
    for (columns, rows) in [(120, 36), (80, 24)] {
        for (edit, title) in [
            ('e', " Content of Call the dentist "),
            ('d', " Due date of Call the dentist "),
        ] {
            let mut app = edit_in_the_detail(columns, rows, edit);
            send(&mut app, "zq".chars().map(key));

            assert!(!shows(&app, title));
            assert!(shows(&app, "zq"));
        }
    }
}

#[test]
fn a_prompt_never_draws_in_place_while_the_lists_load_or_cannot() {
    let app = edit_in_the_detail(120, 36, 'e');
    let editing = app.state().clone();
    assert!(ratatoist::ui::list::prompt_in_place(&editing, 120).is_some());

    let mut loading = editing.clone();
    loading.loading = true;
    let mut failed = editing;
    failed.load_error = Some(ratatoist::app::LoadError::NoToken);

    for state in [loading, failed] {
        assert!(ratatoist::ui::list::prompt_in_place(&state, 120).is_none());
    }
}

#[test]
fn the_detail_takes_the_focus_while_it_edits_in_place() {
    let mut app = sized(120, 36);
    send(&mut app, [key('1'), key('j'), key('e')]);

    let lines = screen(&app);
    assert!(!shows(&app, " Content of Call the dentist "));
    // The list loses the thick border to the detail.
    assert!(lines[1].starts_with('┌'));
    assert!(lines[1].contains('┏'));
}

#[test]
fn an_in_place_edit_of_the_content_at_120x36() {
    let mut app = sized(120, 36);
    send(&mut app, [key('1'), key('j'), key('e')]);
    send(&mut app, " soon".chars().map(key));
    assert_snapshot!(app.backend());
}

/// "Call the dentist" with a description of 60 numbered lines.
fn long_description() -> Box<SyncResponse> {
    let description: Vec<String> = (1..=60).map(|n| format!("Line {n} of the notes")).collect();
    let delta = serde_json::json!({
        "full_sync": false,
        "sync_token": "fixture-token-2",
        "items": [{
            "id": "t-call",
            "content": "Call the dentist",
            "description": description.join("\n"),
            "checked": false,
            "child_order": 2,
            "priority": 3,
            "project_id": "p-inbox",
            "due": { "date": "2026-11-22", "is_recurring": false, "string": "today" },
            "added_at": "2026-11-19T08:30:00Z"
        }]
    });
    response(&delta.to_string())
}

fn long_detail_at_80x24() -> App<TestBackend> {
    let mut app = sized(80, 24);
    app.handle(Event::Synced(Ok(long_description()))).unwrap();
    open_call_detail(&mut app);
    app
}

#[test]
fn ctrl_d_scrolls_a_long_description_half_a_page() {
    let mut app = long_detail_at_80x24();
    let before = screen(&app);

    send(&mut app, [ctrl('d')]);

    assert_ne!(screen(&app), before);
    assert!(shows(&app, "Line 18 of the notes"), "{:#?}", screen(&app));
    assert_snapshot!(app.backend());
}

/// "Call the dentist" due today at 10:00, with a deadline on Tuesday, a
/// 90-minute duration and a relative, an absolute and a location reminder.
fn planned_call() -> Box<SyncResponse> {
    let delta = serde_json::json!({
        "full_sync": false,
        "sync_token": "fixture-token-2",
        "items": [{
            "id": "t-call",
            "content": "Call the dentist",
            "checked": false,
            "child_order": 2,
            "priority": 3,
            "project_id": "p-inbox",
            "due": { "date": "2026-11-22T10:00:00", "is_recurring": false },
            "deadline": { "date": "2026-11-24", "lang": "en" },
            "duration": { "amount": 90, "unit": "minute" },
            "note_count": 2,
            "added_at": "2026-11-19T08:30:00Z"
        }],
        "reminders": [
            { "id": "r1", "item_id": "t-call", "type": "relative", "minute_offset": 30 },
            {
                "id": "r2",
                "item_id": "t-call",
                "type": "absolute",
                "due": { "date": "2026-11-23T08:00:00.000000Z" }
            },
            { "id": "r3", "item_id": "t-call", "type": "location", "name": "Clinic" }
        ]
    });
    response(&delta.to_string())
}

#[test]
fn the_detail_shows_the_deadline_duration_and_time_reminders() {
    let mut app = sized(120, 36);
    app.handle(Event::Synced(Ok(planned_call()))).unwrap();
    open_call_detail(&mut app);

    assert!(shows(&app, "Deadline  ⚑ Nov 24"), "{:#?}", screen(&app));
    assert!(shows(&app, "Duration  1 h 30 min"));
    assert!(shows(&app, "Reminders 30 min before"));
    assert!(shows(&app, "          tomorrow 8:00"));
    assert!(!shows(&app, "Clinic"));
}

#[test]
fn the_detail_leaves_out_the_plan_fields_a_task_does_not_have() {
    let mut app = sized(120, 36);
    open_call_detail(&mut app);

    assert!(shows(&app, "Due"), "{:#?}", screen(&app));
    for name in ["Deadline", "Duration", "Reminders"] {
        assert!(!shows(&app, name), "{name}: {:#?}", screen(&app));
    }
}

#[test]
fn a_row_marks_its_deadline() {
    let mut app = sized(120, 36);
    app.handle(Event::Synced(Ok(planned_call()))).unwrap();
    send(&mut app, [key('1')]);

    let row = screen(&app)
        .into_iter()
        .find(|line| line.contains("Call the dentist"))
        .unwrap();
    assert!(row.contains("⚑ Nov 24"), "{row}");
}

/// The "Call the dentist" row as drawn into `room` cells.
fn planned_row(room: usize) -> String {
    let mut app = sized(120, 36);
    app.handle(Event::Synced(Ok(planned_call()))).unwrap();
    let state = app.state();
    let task = state.store.tasks.by_id("t-call").unwrap();
    let line = list::content_line(state, task, 0, state.icons(), room);
    ratatoist::ui::text::fit_line(line, room).to_string()
}

#[test]
fn a_deadline_mark_shrinks_to_its_glyph_rather_than_cut_its_date() {
    assert_eq!(
        planned_row(40).trim_end(),
        "○ Call the dentist  ⚑ Nov 24  ✉2"
    );
    assert_eq!(planned_row(26), "○ Call the dentist  ⚑  ✉2");
    // The date fits to the last cell, where the overflow's `…` would go.
    assert_eq!(planned_row(28).trim_end(), "○ Call the dentist  ⚑  ✉2");
}

#[test]
fn scrolling_stops_at_the_end_of_the_detail() {
    let mut app = long_detail_at_80x24();
    send(&mut app, (0..20).map(|_| ctrl('d')));
    let at_end = screen(&app);
    let scroll = app.state().detail_scroll;

    send(&mut app, [ctrl('d'), ctrl('e')]);

    assert_eq!(screen(&app), at_end);
    assert_eq!(app.state().detail_scroll, scroll);
    assert!(shows(&app, "Line 60 of the notes"));
    assert!(shows(&app, "Thanks, I will call after ten."));
    assert_snapshot!(app.backend());
}

#[test]
fn ctrl_u_from_the_end_moves_back_up_at_once() {
    let mut app = long_detail_at_80x24();
    send(&mut app, (0..20).map(|_| ctrl('d')));
    let at_end = screen(&app);

    send(&mut app, [ctrl('u')]);

    assert_ne!(screen(&app), at_end);
}

#[test]
fn ctrl_e_and_ctrl_y_scroll_one_line() {
    let mut app = long_detail_at_80x24();

    send(&mut app, [ctrl('e'), ctrl('e'), ctrl('e')]);
    assert_eq!(app.state().detail_scroll, 3);

    send(&mut app, [ctrl('y')]);
    assert_eq!(app.state().detail_scroll, 2);

    send(&mut app, (0..5).map(|_| ctrl('y')));
    assert_eq!(app.state().detail_scroll, 0);
}

#[test]
fn the_scroll_keys_work_in_the_standard_preset() {
    let mut app = sized_with(80, 24, Preset::Standard);
    app.handle(Event::Synced(Ok(long_description()))).unwrap();
    send(
        &mut app,
        [key('1'), press(KeyCode::Down), press(KeyCode::Enter)],
    );

    send(&mut app, [press(KeyCode::PageDown)]);
    let half = app.state().detail_scroll;
    send(&mut app, [ctrl('e')]);

    assert!(half > 0);
    assert_eq!(app.state().detail_scroll, half + 1);
}

#[test]
fn a_detail_that_fits_does_not_scroll() {
    let mut app = sized(120, 36);
    open_call_detail(&mut app);

    send(&mut app, [ctrl('d'), ctrl('e')]);

    assert_eq!(app.state().detail_scroll, 0);
}

#[test]
fn a_taller_screen_lowers_the_scroll_limit() {
    let mut state = State::new(now());
    update(&mut state, Event::Synced(Ok(response(FULL_SYNC))));
    update(&mut state, Event::Synced(Ok(long_description())));
    for event in [key('1'), key('j'), press(KeyCode::Enter)] {
        update(&mut state, event);
    }
    let scroll_to_end = |state: &mut State| {
        for _ in 0..40 {
            update(state, ctrl('d'));
        }
        state.detail_scroll
    };

    update(
        &mut state,
        Event::Resize {
            width: 80,
            height: 24,
        },
    );
    let small = scroll_to_end(&mut state);
    update(
        &mut state,
        Event::Resize {
            width: 120,
            height: 60,
        },
    );
    let tall = state.detail_scroll;

    assert!(tall < small, "{tall} < {small}");
    assert_eq!(scroll_to_end(&mut state), tall);
}

/// The app at `columns` x `rows` with a long description and the detail
/// open, told no size: the runtime sends no resize until the terminal
/// changes size.
fn long_detail_without_a_resize(columns: u16, rows: u16) -> App<TestBackend> {
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now())).unwrap();
    app.handle(Event::Synced(Ok(response(FULL_SYNC)))).unwrap();
    app.handle(Event::Synced(Ok(long_description()))).unwrap();
    open_call_detail(&mut app);
    app
}

#[test]
fn a_screen_smaller_than_80x24_scrolls_to_the_end_without_a_resize() {
    let mut app = long_detail_without_a_resize(70, 16);

    send(&mut app, (0..40).map(|_| ctrl('d')));

    assert!(shows(&app, "after ten."), "{:#?}", screen(&app));
}

#[test]
fn ctrl_u_moves_at_once_on_a_large_screen_without_a_resize() {
    let mut app = long_detail_without_a_resize(160, 50);
    send(&mut app, (0..40).map(|_| ctrl('d')));
    let at_end = screen(&app);

    send(&mut app, [ctrl('u')]);

    assert_ne!(screen(&app), at_end);
}

#[test]
fn a_shorter_description_under_a_scrolled_detail_leaves_no_blank_tail() {
    let mut app = long_detail_at_80x24();
    send(&mut app, (0..20).map(|_| ctrl('d')));
    let short = serde_json::json!({
        "full_sync": false,
        "sync_token": "fixture-token-3",
        "items": [{
            "id": "t-call",
            "content": "Call the dentist",
            "description": (1..=30)
                .map(|n| format!("Line {n} of the notes"))
                .collect::<Vec<_>>()
                .join("\n"),
            "checked": false,
            "child_order": 2,
            "priority": 3,
            "project_id": "p-inbox",
            "due": { "date": "2026-11-22", "is_recurring": false, "string": "today" },
            "added_at": "2026-11-19T08:30:00Z"
        }]
    });

    app.handle(Event::Synced(Ok(response(&short.to_string()))))
        .unwrap();

    assert!(shows(&app, "Line 30 of the notes"), "{:#?}", screen(&app));
    assert!(shows(&app, "after ten."), "{:#?}", screen(&app));
    assert!(!shows(&app, "Line 31 of the notes"));
}

#[test]
fn the_hint_bar_names_the_scroll_keys() {
    let mut app = sized(80, 24);
    open_call_detail(&mut app);

    assert!(shows(&app, "C-d/C-u page"), "{:#?}", screen(&app));
}

#[test]
fn the_cheatsheet_names_the_scroll_keys() {
    let mut app = sized(120, 60);
    open_call_detail(&mut app);

    send(&mut app, [key('?')]);

    assert!(shows(&app, "C-d/C-u"), "{:#?}", screen(&app));
    assert!(shows(&app, "C-e/C-y"), "{:#?}", screen(&app));
}

/// Every character the screen shows, without whitespace or box-drawing
/// borders.
fn screen_text(app: &App<TestBackend>) -> String {
    screen(app)
        .concat()
        .chars()
        .filter(|c| !c.is_whitespace() && !('\u{2500}'..='\u{257f}').contains(c))
        .collect()
}

#[test]
fn a_run_without_spaces_wider_than_the_detail_breaks_across_rows() {
    let sentence = "これはとても長い説明文で、スペースがまったく含まれていないので、折り返しが正しく動くか確認するためのものです。最後の言葉はおわり。";
    let url = "https://example.invalid/a/very/long/path/that/does/not/fit/in/the/detail/pane/at/eighty/columns/end";
    let delta = serde_json::json!({
        "full_sync": false,
        "sync_token": "fixture-token-2",
        "items": [{
            "id": "t-call",
            "content": "Call the dentist",
            "description": format!("{sentence}\n{url}"),
            "checked": false,
            "child_order": 2,
            "priority": 3,
            "project_id": "p-inbox",
            "due": { "date": "2026-11-22", "is_recurring": false, "string": "today" },
            "added_at": "2026-11-19T08:30:00Z"
        }]
    });
    let mut app = sized(80, 24);
    app.handle(Event::Synced(Ok(response(&delta.to_string()))))
        .unwrap();
    open_call_detail(&mut app);

    let text = screen_text(&app);

    assert!(text.contains(sentence));
    assert!(text.contains(url));
}

/// "Call the dentist" with `description`.
fn described_call(description: &str) -> Box<SyncResponse> {
    let delta = serde_json::json!({
        "full_sync": false,
        "sync_token": "fixture-token-2",
        "items": [{
            "id": "t-call",
            "content": "Call the dentist",
            "description": description,
            "checked": false,
            "child_order": 2,
            "priority": 3,
            "project_id": "p-inbox",
            "due": { "date": "2026-11-22", "is_recurring": false, "string": "today" },
            "added_at": "2026-11-19T08:30:00Z"
        }]
    });
    response(&delta.to_string())
}

#[test]
fn a_description_of_two_lines_without_a_blank_line_shows_as_two_lines() {
    let mut app = sized(120, 36);
    app.handle(Event::Synced(Ok(described_call(
        "Ask about the crown.\nBring the insurance card.",
    ))))
    .unwrap();
    open_call_detail(&mut app);

    let rows = screen(&app);
    let first = rows
        .iter()
        .position(|row| row.contains("Ask about the crown."))
        .unwrap();

    assert!(!rows[first].contains("Bring"), "{rows:#?}");
    assert!(
        rows[first + 1].contains("Bring the insurance card."),
        "{rows:#?}"
    );
}

#[test]
fn a_wrapping_markdown_description_scrolls_to_its_last_row() {
    let items: String = (1..=12)
        .map(|n| {
            format!(
                "- **Item {n}**: bring the *signed* form and the `insurance` card, \
                 and ask about [the bill](https://example.com/bill/{n})\n"
            )
        })
        .collect();
    let mut app = sized(80, 24);
    app.handle(Event::Synced(Ok(described_call(&format!(
        "## Before the visit\n{items}\n> Last line of the notes."
    )))))
    .unwrap();
    open_call_detail(&mut app);

    send(&mut app, (0..40).map(|_| ctrl('d')));
    let at_end = screen(&app);
    send(&mut app, [ctrl('e')]);

    assert_eq!(screen(&app), at_end);
    let created = at_end
        .iter()
        .position(|row| row.contains("Created"))
        .unwrap_or_else(|| panic!("{at_end:#?}"));
    assert!(
        at_end[created + 1].contains('─') || at_end[created + 1].contains('━'),
        "the last row sits on the bottom border: {at_end:#?}"
    );
    send(&mut app, (0..40).map(|_| ctrl('y')));
    assert!(shows(&app, "Before the visit"));
}

/// The demo account at `columns` x `rows` with the detail of "Release
/// notes for 2.4" open: its description uses every Markdown construct and
/// a comment holds a code block and a link.
fn release_notes_detail(columns: u16, rows: u16) -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let mut app = App::new(TestBackend::new(columns, rows), State::new(now.clone())).unwrap();
    let sync = serde_json::from_value(demo::account(&now).sync).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app.handle(Event::Resize {
        width: columns,
        height: rows,
    })
    .unwrap();
    send(&mut app, [ctrl('k')]);
    send(&mut app, "Release notes for 2.4".chars().map(key));
    send(&mut app, [press(KeyCode::Enter), press(KeyCode::Enter)]);
    assert_eq!(app.state().active_pane, Pane::Detail);
    assert_eq!(
        app.state().selected_task().map(|task| task.id.as_str()),
        Some("t-notes")
    );
    app
}

#[test]
fn a_markdown_detail_at_120x36() {
    let app = release_notes_detail(120, 36);

    assert!(shows(&app, "Harbor 2.4"), "{:#?}", screen(&app));
    assert_snapshot!(app.backend());
}

#[test]
fn a_markdown_detail_at_80x24() {
    let app = release_notes_detail(80, 24);

    assert_snapshot!(app.backend());
}

#[test]
fn a_comment_with_a_code_block_and_a_link() {
    let mut app = release_notes_detail(80, 24);

    send(&mut app, (0..40).map(|_| ctrl('d')));

    assert!(
        shows(&app, "      return Vec::new();"),
        "{:#?}",
        screen(&app)
    );
    assert!(
        shows(&app, "the crash report (https://example.com/harbor/crash)"),
        "{:#?}",
        screen(&app)
    );
    assert_snapshot!(app.backend());
}
