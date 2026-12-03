#![cfg(test)]

//! Comments and descriptions written in `$EDITOR`: `c` and `E` ask the
//! runtime for the editor, and what it saved comes back as one command, or
//! as nothing with the reason.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use jiff::tz::TimeZone;
use ratatoist::app::{App, Effect, Event, State, Writing};
use ratatoist::todoist::demo;
use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
use ratatui::backend::TestBackend;

/// The demo account at 80x24 on the Inbox's task list.
fn demo() -> App<TestBackend> {
    let now = demo::NOW.to_zoned(TimeZone::UTC).unwrap();
    let sync: SyncResponse = serde_json::from_value(demo::account(&now).sync).unwrap();
    let mut app = App::new(TestBackend::new(80, 24), State::new(now)).unwrap();
    app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
    app.handle(key('1')).unwrap();
    app
}

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn send(app: &mut App<TestBackend>, event: Event) -> Vec<Effect> {
    app.handle(event).unwrap()
}

/// The editor `effects` open, as the text it opens on and what it writes.
fn opened(effects: &[Effect]) -> (String, Writing) {
    match effects {
        [Effect::OpenEditor { writing, text }] => (text.clone(), writing.clone()),
        _ => panic!("no editor in {effects:?}"),
    }
}

fn closed(writing: Writing, result: Result<&str, &str>) -> Event {
    Event::EditorClosed {
        writing,
        result: result.map(str::to_owned).map_err(str::to_owned),
    }
}

fn commands(effects: &[Effect]) -> Vec<&SyncCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendCommands(commands) => Some(commands),
            _ => None,
        })
        .flatten()
        .collect()
}

fn screen(app: &App<TestBackend>) -> String {
    let buffer = app.backend().buffer();
    buffer.content().iter().map(|cell| cell.symbol()).collect()
}

fn focused(app: &App<TestBackend>) -> (String, String, String) {
    let task = app.state().selected_task().unwrap();
    (
        task.id.clone(),
        task.content.clone(),
        task.description.clone(),
    )
}

#[test]
fn c_opens_the_editor_empty_for_a_comment_on_the_focused_task() {
    let mut app = demo();
    let (id, content, _) = focused(&app);

    let (text, writing) = opened(&send(&mut app, key('c')));

    assert_eq!(text, "");
    assert_eq!(
        writing,
        Writing::Comment {
            task_id: id,
            subject: content
        }
    );
    assert!(app.state().modals.is_empty());
}

#[test]
fn a_multi_line_comment_arrives_as_one_note_add_with_its_line_breaks() {
    let mut app = demo();
    let (id, _, _) = focused(&app);
    let (_, writing) = opened(&send(&mut app, key('c')));

    let effects = send(
        &mut app,
        closed(writing, Ok("First line\n\n- a point\n- another\n")),
    );

    let sent = commands(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].r#type, "note_add");
    assert_eq!(sent[0].args["item_id"], id.as_str());
    assert_eq!(
        sent[0].args["content"],
        "First line\n\n- a point\n- another"
    );
}

#[test]
fn an_empty_comment_sends_nothing_and_says_why() {
    let mut app = demo();
    let (_, writing) = opened(&send(&mut app, key('c')));

    let effects = send(&mut app, closed(writing, Ok(" \n\n")));

    assert!(commands(&effects).is_empty());
    assert!(screen(&app).contains("the file was empty"));
}

#[test]
fn an_editor_that_fails_sends_nothing_and_shows_why() {
    for open in ['c', 'E'] {
        let mut app = demo();
        let (_, writing) = opened(&send(&mut app, key(open)));

        let effects = send(
            &mut app,
            closed(writing, Err("`vi` exited with exit status: 1")),
        );

        assert!(commands(&effects).is_empty());
        assert_eq!(app.state().failures.len(), 1);
        assert!(screen(&app).contains("run the editor"));
    }
}

#[test]
fn e_opens_the_editor_on_the_focused_task_s_description() {
    let mut app = demo();
    send(&mut app, key('j'));
    let (id, content, description) = focused(&app);

    let (text, writing) = opened(&send(&mut app, key('E')));

    assert_eq!(text, description);
    assert_eq!(
        writing,
        Writing::Description {
            task_id: id,
            subject: content,
            before: description,
        }
    );
}

#[test]
fn a_changed_description_goes_out_as_one_item_update_and_shows_at_once() {
    let mut app = demo();
    let (id, _, _) = focused(&app);
    let (_, writing) = opened(&send(&mut app, key('E')));

    let effects = send(
        &mut app,
        closed(writing, Ok("Bring the form.\n\nAnd a pen.\n")),
    );

    let sent = commands(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].r#type, "item_update");
    assert_eq!(sent[0].args["id"], id.as_str());
    assert_eq!(sent[0].args["description"], "Bring the form.\n\nAnd a pen.");
    assert_eq!(
        app.state().selected_task().unwrap().description,
        "Bring the form.\n\nAnd a pen."
    );
}

#[test]
fn an_unchanged_description_sends_nothing_even_with_a_final_newline() {
    let mut app = demo();
    let (_, _, description) = focused(&app);
    let (_, writing) = opened(&send(&mut app, key('E')));

    let effects = send(&mut app, closed(writing, Ok(&format!("{description}\n"))));

    assert!(commands(&effects).is_empty());
    assert!(screen(&app).contains("did not change"));
}

#[test]
fn an_emptied_description_clears_it() {
    let mut app = demo();
    let task = app
        .state()
        .visible_tasks()
        .into_iter()
        .position(|task| !task.description.is_empty())
        .unwrap();
    for _ in 0..task {
        send(&mut app, key('j'));
    }
    let (_, writing) = opened(&send(&mut app, key('E')));

    let effects = send(&mut app, closed(writing, Ok("\n")));

    assert_eq!(commands(&effects)[0].args["description"], "");
}
