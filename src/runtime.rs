//! The async loop: terminal input, the shutdown signal, a clock tick and
//! effects carried out against a [`TodoistClient`], each answer fed back as
//! an [`Event`]. The one place that reads the clock.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::Event as TerminalEvent;
use futures_util::{Stream, StreamExt};
use jiff::Zoned;
use ratatui::backend::Backend;
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tracing::{info, warn};

use anyhow::Context;

use crate::app::{
    App, CopyFailure, Effect, Event, OldSettings, State, Writing, apply_settings, command_request,
};
use crate::browser;
use crate::cache::{self, Cache};
use crate::clipboard;
use crate::config::Config;
use crate::config_write;
use crate::release::{Record, ReleaseCache, ReleaseCheck};
use crate::terminal;
use crate::todoist::TodoistClient;
use crate::ui::theme::{self, Theme};

/// How often the clock moves on. Ticks redraw only when they change what
/// shows (the idle state or the date).
const TICK: Duration = Duration::from_secs(1);

const UI_SETTINGS: &str = "ui_settings.json";

/// What versions before 0.7.0 saved in `ui_settings.json`. ratatoist reads
/// it once at startup, to carry its values into a session and say which
/// `config.toml` lines replace it, and never writes or deletes it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
pub struct UiSettings {
    pub theme: Option<String>,
    pub idle_timeout_secs: Option<u64>,
    /// Written by older versions.
    pub idle_timeout_mins: Option<u64>,
}

impl UiSettings {
    /// Reads `ui_settings.json` in `dir`; missing or broken reads as empty.
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(UI_SETTINGS))
            .ok()
            .and_then(|src| serde_json::from_str(&src).ok())
            .unwrap_or_default()
    }

    fn idle_timeout(&self) -> Option<u64> {
        self.idle_timeout_secs
            .or(self.idle_timeout_mins.map(|mins| mins * 60))
    }
}

/// The folders a run on a real account reads and writes: the config folder
/// (the old settings, the old sync token) and the cache folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    pub config: PathBuf,
    pub cache: PathBuf,
}

/// The first state, with "now" read from the clock, `NO_COLOR` from the
/// environment, and the old saved settings read from `config_dir`. With
/// `None` nothing is read.
pub fn initial_state(config: &Config, config_dir: Option<&Path>) -> State {
    let no_color = theme::no_color_requested(std::env::var_os(theme::NO_COLOR_VAR).as_deref());
    initial_state_read(config, config_dir, no_color)
}

/// [`initial_state`] with `no_color` given instead of read.
fn initial_state_read(config: &Config, config_dir: Option<&Path>, no_color: bool) -> State {
    let ui = config_dir.map(UiSettings::load).unwrap_or_default();
    let mut state = initial_state_from(config, &ui, "*".to_owned(), clock(), no_color);
    state.settings.dir = config_dir.map(Path::to_owned);
    state
}

/// Paints `state` from the cache in `cache_dir`, so the first sync asks only
/// for what changed, with the writes Todoist had not answered queued, sent
/// again once that sync succeeds. A cache that is missing, unreadable or
/// from another schema version leaves `state` as it was, to start with a
/// full sync.
pub fn paint_from_cache(state: &mut State, cache_dir: &Path) {
    match Cache::load(cache_dir) {
        Some(cache) => {
            info!(
                tasks = cache.store.tasks.len(),
                queued = cache.queue.len(),
                "painting from the cache"
            );
            state.paint_from_cache(cache.store, cache.sync_token, cache.user_id);
            state.restore_queue(cache.queue, cache.parked);
        }
        None => info!("no usable cache"),
    }
}

/// The first state from what was read. Where `config` and `ui` both set the
/// theme or the idle timeout, `config` wins; a value only `ui` sets applies
/// for this session, and the notice names the `config.toml` line that keeps
/// it. With `no_color` the one theme is [`Theme::no_color`].
pub fn initial_state_from(
    config: &Config,
    ui: &UiSettings,
    sync_token: String,
    now: Zoned,
    no_color: bool,
) -> State {
    let mut state = State::new(now);
    state.sync_token = sync_token;
    state.settings.config = config.clone();
    state.settings.old = OldSettings {
        theme: ui.theme.clone(),
        idle_timeout_secs: ui.idle_timeout(),
    };
    apply_settings(&mut state);
    let mut lines = Vec::new();
    if config.theme.is_none()
        && let Some(name) = ui.theme.as_deref()
        && theme::slug(name) == theme::slug(&state.theme().name)
    {
        lines.push(format!(
            "[theme] name = \"{}\"",
            theme::slug(&state.theme().name)
        ));
    }
    if config.idle_timeout.is_none()
        && let Some(secs) = ui.idle_timeout()
    {
        lines.push(format!("[sync] idle-timeout = {secs}"));
    }
    if !lines.is_empty() {
        state.notice = Some(format!(
            "{UI_SETTINGS} is read until config.toml sets these; to keep them, add to config.toml: {}",
            lines.join(" and ")
        ));
    }
    if no_color {
        state.themes = vec![Theme::no_color()];
        state.theme_idx = 0;
        state.no_color = true;
    }
    state
}

/// Runs until the app asks to quit, `shutdown` resolves or terminal input
/// ends, saving the cache in `files`, or nowhere when it is `None`. It never asks for a newer release.
pub async fn run<B, C, I, S>(
    app: &mut App<B>,
    client: &C,
    input: I,
    shutdown: S,
    files: Option<&Files>,
) -> anyhow::Result<()>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
    C: TodoistClient,
    I: Stream<Item = io::Result<TerminalEvent>> + Unpin,
    S: Future<Output = ()>,
{
    run_checking(app, client, input, shutdown, files, None).await
}

/// [`run`], asking `releases` for a newer release when the app's release
/// state says a check is due.
pub async fn run_checking<B, C, I, S>(
    app: &mut App<B>,
    client: &C,
    input: I,
    shutdown: S,
    files: Option<&Files>,
    releases: Option<&ReleaseCheck>,
) -> anyhow::Result<()>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
    C: TodoistClient,
    I: Stream<Item = io::Result<TerminalEvent>> + Unpin,
    S: Future<Output = ()>,
{
    let writer = Writer::start(Save::write);
    run_writing(app, client, input, shutdown, files, releases, writer).await
}

/// [`run_checking`] with files saved by `writer`. It returns once the writer
/// has saved everything it was sent, so the last cache is on disk.
async fn run_writing<B, C, I, S>(
    app: &mut App<B>,
    client: &C,
    input: I,
    shutdown: S,
    files: Option<&Files>,
    releases: Option<&ReleaseCheck>,
    writer: Writer,
) -> anyhow::Result<()>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
    C: TodoistClient,
    I: Stream<Item = io::Result<TerminalEvent>> + Unpin,
    S: Future<Output = ()>,
{
    let result = run_loop(app, client, input, shutdown, files, releases, writer.saves).await;
    if let Err(error) = writer.done.await {
        warn!("the file writer stopped: {error}");
    }
    result
}

async fn run_loop<B, C, I, S>(
    app: &mut App<B>,
    client: &C,
    input: I,
    shutdown: S,
    files: Option<&Files>,
    releases: Option<&ReleaseCheck>,
    saves: mpsc::UnboundedSender<Save>,
) -> anyhow::Result<()>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
    C: TodoistClient,
    I: Stream<Item = io::Result<TerminalEvent>> + Unpin,
    S: Future<Output = ()>,
{
    let (tx, answers) = mpsc::unbounded_channel();
    let outside = Outside {
        client,
        syncs: sync_lane(tx.clone()),
        answers: tx,
        files: files.cloned(),
        saves,
        releases,
    };
    let result = drive(app, &outside, &mut System, answers, input, shutdown).await;
    // However the loop ended, what the store gained since the last write
    // goes to the writer, which `run` waits for.
    if let Some(effect) = app.state().unsaved_cache() {
        let _ = outside.execute(app.state(), effect);
    }
    result
}

/// Feeds events to the app and carries out its effects until it quits,
/// `shutdown` resolves or terminal input ends.
async fn drive<B, C, I, S>(
    app: &mut App<B>,
    outside: &Outside<'_, C>,
    editor: &mut (impl Editor + Clipboard),
    mut answers: mpsc::UnboundedReceiver<Event>,
    mut input: I,
    shutdown: S,
) -> anyhow::Result<()>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
    C: TodoistClient,
    I: Stream<Item = io::Result<TerminalEvent>> + Unpin,
    S: Future<Output = ()>,
{
    let mut shutdown = std::pin::pin!(shutdown);
    let mut ticks = tokio::time::interval(TICK);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);

    let mut next = VecDeque::from([Event::Start]);
    loop {
        while let Some(event) = next.pop_front() {
            for effect in app.handle(event)? {
                match effect {
                    Effect::OpenEditor { writing, text } => {
                        let dir = outside.editing_dir();
                        next.push_back(hand_to_editor(app, editor, &dir, writing, &text)?);
                    }
                    Effect::EditConfig { dir } => {
                        next.push_back(edit_config(app, editor, &dir)?);
                    }
                    Effect::Copy(text) => next.extend(copy(editor, &text)),
                    effect => {
                        if outside.execute(app.state(), effect).is_break() {
                            return Ok(());
                        }
                    }
                }
            }
        }
        next.extend(tokio::select! {
            () = &mut shutdown => Some(Event::Shutdown),
            Some(answer) = answers.recv() => Some(answer),
            read = input.next() => match read {
                None => return Ok(()),
                Some(read) => from_terminal(read?),
            },
            _ = ticks.tick() => Some(Event::Tick { now: clock() }),
        });
    }
}

/// The user's editor, which [`Effect::OpenEditor`] hands the terminal to.
/// Tests swap in a fake.
trait Editor {
    /// Runs the editor on a new file holding `text` in `dir` until it exits,
    /// and returns what it saved.
    fn edit(&mut self, text: &str, dir: &Path) -> anyhow::Result<String>;
    /// Runs the editor on the file at `path` until it exits.
    fn edit_file(&mut self, path: &Path) -> anyhow::Result<()>;
}

/// The terminal's clipboard, which [`Effect::Copy`] writes to. Tests swap
/// in a fake.
trait Clipboard {
    /// Writes the OSC 52 sequence that copies `text` to the terminal.
    fn copy(&mut self, text: &str) -> io::Result<()>;
    /// Inside tmux, why the copy will not reach the clipboard.
    fn tmux_problem(&self) -> Option<String>;
}

/// Copies `text` through `clipboard`, and returns the event that says why
/// it did not land, if it did not. The sequence goes between frames, so it
/// never splits one; it moves no cursor and draws nothing.
fn copy(clipboard: &mut impl Clipboard, text: &str) -> Option<Event> {
    let failure = match clipboard.copy(text) {
        Err(error) => CopyFailure::Write(format!("could not write to the terminal: {error}")),
        Ok(()) => CopyFailure::Tmux(clipboard.tmux_problem()?),
    };
    warn!("the copy did not reach the clipboard: {failure:?}");
    Some(Event::CopyFailed(failure))
}

/// `$EDITOR` and the clipboard in the real terminal.
struct System;

impl Clipboard for System {
    fn copy(&mut self, text: &str) -> io::Result<()> {
        clipboard::copy(&mut io::stdout(), text)
    }

    fn tmux_problem(&self) -> Option<String> {
        clipboard::tmux_problem()
    }
}

impl Editor for System {
    fn edit(&mut self, text: &str, dir: &Path) -> anyhow::Result<String> {
        terminal::edit(text, dir)
    }

    fn edit_file(&mut self, path: &Path) -> anyhow::Result<()> {
        terminal::edit_file(path)
    }
}

/// What a `config.toml` ratatoist creates for the editor says: comments
/// only, so creating it changes no setting.
pub const CONFIG_HEADER: &str = "\
# ratatoist settings. Every key, its values and its default:
# https://github.com/cxrlos/ratatoist/blob/main/docs/config.md
#
# Saving applies the theme, icons, keys, wide-layout columns, Upcoming's
# days and idle timeout at once; [updates] takes effect at the next start.
# A key with a problem is reported in the settings (,) and its section
# keeps what was in force.
#
# [ui]
# icons = \"unicode\"          # or \"nerd\", for a patched Nerd Font
# wide-layout-columns = 120  # from this width on, the detail shows beside the list
# upcoming-days = 14         # how many days Upcoming shows, 1 to 90
#
# [theme]
# name = \"nord\"              # a built-in, or the name inside a themes/*.json file
#
# [keys]
# preset = \"vim\"             # or \"standard\"
#
# [keys.global]
# quit = \"Q\"
#
# [sync]
# idle-timeout = 300         # seconds without a key press before the session is idle
#
# [updates]
# check = true               # ask GitHub once a day for a newer release
";

/// Opens `config.toml` in `dir` in the editor, then draws the whole screen
/// again and returns the event that answers it, as [`hand_to_editor`]
/// does.
fn edit_config<B>(app: &mut App<B>, editor: &mut impl Editor, dir: &Path) -> anyhow::Result<Event>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
{
    info!("handing the terminal to the editor for config.toml");
    let result = open_config(editor, dir).map_err(|error| format!("{error:#}"));
    if let Err(error) = &result {
        warn!("editing config.toml failed: {error}");
    }
    app.redraw_all()?;
    Ok(Event::ConfigEdited(result))
}

/// Runs the editor on `config.toml` in `dir`, first creating it holding
/// [`CONFIG_HEADER`] with mode 0600 when there is none, and reads the
/// config again when the file changed; `None` when it did not.
fn open_config(editor: &mut impl Editor, dir: &Path) -> anyhow::Result<Option<Box<Config>>> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let path = dir.join(crate::config::FILE);
    std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(mut file) => file
            .write_all(CONFIG_HEADER.as_bytes())
            .with_context(|| format!("could not write {}", path.display()))?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(error).with_context(|| format!("could not create {}", path.display()));
        }
    }
    let read =
        || std::fs::read(&path).with_context(|| format!("could not read {}", path.display()));
    let before = read()?;
    editor.edit_file(&path)?;
    if read()? == before {
        return Ok(None);
    }
    Ok(Some(Box::new(crate::config::load_from(dir, None))))
}

/// Runs the editor for `writing` on `text`, then draws the whole screen,
/// which the editor drew over, and returns the event that answers it. The
/// editor owns the terminal until it exits, so the loop waits for it here:
/// nothing is read or drawn meanwhile. Input is read only between events,
/// and this one came from a key, so no reader is waiting on the terminal.
fn hand_to_editor<B>(
    app: &mut App<B>,
    editor: &mut impl Editor,
    dir: &Path,
    writing: Writing,
    text: &str,
) -> anyhow::Result<Event>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
{
    info!("handing the terminal to the editor");
    let result = editor.edit(text, dir).map_err(|error| format!("{error:#}"));
    if let Err(error) = &result {
        warn!("the editor failed: {error}");
    }
    app.redraw_all()?;
    Ok(Event::EditorClosed { writing, result })
}

/// Whether `error`, from resolving the token, says there is none, so the
/// app starts on its Not logged in screen instead of failing.
pub fn is_missing_token(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<crate::auth::AuthError>(),
        Some(crate::auth::AuthError::NoToken)
    )
}

/// The wall clock: the one read the `disallowed_methods` lint lets through.
#[allow(clippy::disallowed_methods)]
fn clock() -> Zoned {
    Zoned::now()
}

fn from_terminal(event: TerminalEvent) -> Option<Event> {
    match event {
        TerminalEvent::Key(key) => Some(Event::Key(key)),
        TerminalEvent::Resize(width, height) => Some(Event::Resize { width, height }),
        TerminalEvent::Paste(text) => Some(Event::Paste(text)),
        _ => None,
    }
}

/// A file for the [`Writer`] to save or delete.
enum Save {
    /// The cache to write in `dir`, or `None` to delete it.
    Cache {
        dir: PathBuf,
        cache: Option<Box<Cache>>,
    },
    /// The sync token versions before 0.8.0 kept in the config folder `dir`.
    ForgetOldSyncState {
        dir: PathBuf,
    },
    Release {
        cache: ReleaseCache,
        record: Record,
    },
    /// `[theme] name` to set in `config.toml` in the config folder `dir`;
    /// the result goes back over `answers`.
    Theme {
        dir: PathBuf,
        slug: String,
        answers: mpsc::UnboundedSender<Event>,
    },
}

impl Save {
    /// Writes the file. A failure is logged, and reaches the screen only for
    /// the theme, which the user asked to keep.
    fn write(self) {
        match self {
            Self::Cache {
                dir,
                cache: Some(cache),
            } => {
                if let Err(error) = cache.save(&dir) {
                    warn!("could not save the cache: {error:#}");
                }
            }
            Self::Cache { dir, cache: None } => {
                if let Err(error) = Cache::remove(&dir) {
                    warn!("could not delete the cache: {error}");
                }
            }
            Self::ForgetOldSyncState { dir } => {
                if let Err(error) = cache::remove_old_sync_state(&dir) {
                    warn!("could not delete the old sync token: {error}");
                }
            }
            Self::Release { cache, record } => {
                if let Err(error) = cache.save(&record) {
                    warn!("could not save the release cache: {error:#}");
                }
            }
            Self::Theme { dir, slug, answers } => {
                let result = config_write::save_theme(&dir, &slug);
                if let Err(error) = &result {
                    warn!(?error, "could not keep the theme in config.toml");
                }
                // After a quit nothing is listening, and nothing needs to.
                let _ = answers.send(Event::ThemeSaved { slug, result });
            }
        }
    }
}

/// The one writer of files: a task that runs each [`Save`] sent to `saves`
/// on the blocking pool, one at a time and in the order sent, so a slow disk
/// never holds up the loop and a later save never lands before an earlier
/// one. `done` finishes once `saves` is dropped and everything sent is saved.
struct Writer {
    saves: mpsc::UnboundedSender<Save>,
    done: JoinHandle<()>,
}

impl Writer {
    fn start(write: impl Fn(Save) + Send + Sync + 'static) -> Self {
        let write = Arc::new(write);
        let (saves, mut queue) = mpsc::unbounded_channel();
        let done = tokio::spawn(async move {
            while let Some(save) = queue.recv().await {
                let write = Arc::clone(&write);
                if let Err(error) = tokio::task::spawn_blocking(move || write(save)).await {
                    warn!("a file save stopped: {error}");
                }
            }
        });
        Self { saves, done }
    }
}

/// A `/sync` request on its way, which ends with the event that answers it.
type SyncRequest = Pin<Box<dyn Future<Output = Event> + Send>>;

/// Runs every `/sync` request, reads and command flushes alike, one at a
/// time in the order sent. Each answer carries a sync token and the changes
/// up to it, so answers must reach the loop in the order Todoist handled
/// them: an older answer landing after a newer one would take the store and
/// the token back.
fn sync_lane(answers: mpsc::UnboundedSender<Event>) -> mpsc::UnboundedSender<SyncRequest> {
    let (syncs, mut queue) = mpsc::unbounded_channel::<SyncRequest>();
    tokio::spawn(async move {
        while let Some(request) = queue.recv().await {
            // The loop has stopped if this fails; nothing is waiting.
            let _ = answers.send(request.await);
        }
    });
    syncs
}

/// What effects reach: the client, the way back for answers, the folder
/// files are saved in and the writer that saves them, and GitHub's releases
/// with their cache.
struct Outside<'a, C> {
    client: &'a C,
    syncs: mpsc::UnboundedSender<SyncRequest>,
    answers: mpsc::UnboundedSender<Event>,
    files: Option<Files>,
    saves: mpsc::UnboundedSender<Save>,
    releases: Option<&'a ReleaseCheck>,
}

impl<C: TodoistClient> Outside<'_, C> {
    /// Where the editor's temporary file goes: the cache folder, or the
    /// system's temporary folder when there is none (`--demo`), which
    /// ratatoist must not write in.
    fn editing_dir(&self) -> PathBuf {
        self.files
            .as_ref()
            .map_or_else(std::env::temp_dir, |files| files.cache.clone())
    }

    /// Carries out `effect`. A request runs in its own task and comes back
    /// as an event; a file to save goes to the writer.
    fn execute(&self, state: &State, effect: Effect) -> ControlFlow<()> {
        match effect {
            Effect::Quit => return ControlFlow::Break(()),
            Effect::Sync(request) => {
                let client = self.client.clone();
                let _ = self.syncs.send(Box::pin(async move {
                    Event::Synced(client.sync(request).await.map(Box::new))
                }));
            }
            Effect::SendCommands(commands) => {
                let uuids = commands.iter().map(|c| c.uuid.clone()).collect();
                let request = command_request(&state.sync_token, commands);
                let client = self.client.clone();
                let _ = self.syncs.send(Box::pin(async move {
                    let result = client.sync(request).await.map(Box::new);
                    Event::CommandsSent { uuids, result }
                }));
            }
            Effect::FetchComments { task_id, fetch_seq } => {
                self.spawn(|client| async move {
                    let result = client.comments(&task_id).await;
                    Event::Comments {
                        task_id,
                        fetch_seq,
                        result,
                    }
                });
            }
            Effect::QuickAdd { request, text } => {
                self.spawn(|client| async move {
                    let result = client.quick_add(&text).await.map(Box::new);
                    Event::QuickAdded { request, result }
                });
            }
            Effect::FetchCompletedTasks(query) => {
                self.spawn(|client| async move {
                    let result = client.completed_tasks(query.clone()).await;
                    Event::CompletedTasks { query, result }
                });
            }
            Effect::FetchFilter {
                seq,
                part,
                query,
                lang,
            } => {
                self.spawn(|client| async move {
                    let result = client.filter_tasks(&query, lang.as_deref()).await;
                    Event::FilterResults { seq, part, result }
                });
            }
            Effect::FetchStats => {
                self.spawn(|client| async move {
                    Event::Stats(client.completed_stats().await.map(Box::new))
                });
            }
            Effect::FetchActivity(query) => {
                self.spawn(|client| async move {
                    let result = client.activities(query.clone()).await;
                    Event::Activity { query, result }
                });
            }
            Effect::FetchUser => {
                self.spawn(|client| async move { Event::UserFetched(client.user().await) });
            }
            Effect::OpenLive { url } => {
                let messages = self.client.live_events(&url);
                let answers = self.answers.clone();
                tokio::spawn(async move {
                    let mut messages = std::pin::pin!(messages);
                    while let Some(message) = messages.next().await {
                        if answers.send(Event::Live(message)).is_err() {
                            break;
                        }
                    }
                });
            }
            Effect::ScheduleLiveSync { after } => {
                let answers = self.answers.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(after).await;
                    // The loop has ended when the send fails; nothing to do.
                    let _ = answers.send(Event::LiveSyncDue);
                });
            }
            Effect::SaveCache => {
                if let Some(files) = &self.files {
                    // The writer outlives the loop, so this send cannot fail.
                    let _ = self.saves.send(Save::Cache {
                        dir: files.cache.clone(),
                        cache: Cache::of(state).map(Box::new),
                    });
                }
            }
            Effect::ForgetOldSyncState => {
                if let Some(files) = &self.files {
                    let _ = self.saves.send(Save::ForgetOldSyncState {
                        dir: files.config.clone(),
                    });
                }
            }
            Effect::CheckRelease => {
                let releases = self.releases.cloned();
                let answers = self.answers.clone();
                tokio::spawn(async move {
                    let _ = answers.send(check_release(releases.as_ref()).await);
                });
            }
            Effect::SaveRelease(record) => {
                if let Some(releases) = self.releases {
                    let _ = self.saves.send(Save::Release {
                        cache: releases.cache.clone(),
                        record,
                    });
                }
            }
            Effect::SaveTheme(slug) => {
                if let Some(files) = &self.files {
                    let _ = self.saves.send(Save::Theme {
                        dir: files.config.clone(),
                        slug,
                        answers: self.answers.clone(),
                    });
                }
            }
            Effect::OpenUrl(url) => {
                if let Err(error) = browser::open(&url) {
                    warn!("{error:#}");
                }
            }
            // `drive` runs the editor itself, as it needs the app to redraw,
            // and copies itself, as the answer goes straight back to the app.
            Effect::OpenEditor { .. } | Effect::EditConfig { .. } | Effect::Copy(_) => {}
        }
        ControlFlow::Continue(())
    }

    /// Runs `request` against a clone of the client in its own task and
    /// sends the event it ends with back to the loop.
    fn spawn<F, Fut>(&self, request: F)
    where
        F: FnOnce(C) -> Fut,
        Fut: Future<Output = Event> + Send + 'static,
    {
        let answer = request(self.client.clone());
        let answers = self.answers.clone();
        tokio::spawn(async move {
            // The loop has stopped if this fails; nothing is waiting.
            let _ = answers.send(answer.await);
        });
    }
}

/// The latest release, or `None`, logged, when it could not be read. A
/// failed check is quiet: no notice and no entry in the messages log.
async fn check_release(releases: Option<&ReleaseCheck>) -> Event {
    let Some(releases) = releases else {
        return Event::ReleaseChecked(None);
    };
    match releases.source.latest().await {
        Ok(latest) => {
            info!(%latest, "checked for a newer release");
            Event::ReleaseChecked(Some(latest))
        }
        Err(error) => {
            warn!("could not check for a newer release: {error:#}");
            Event::ReleaseChecked(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jiff::civil::date;
    use jiff::tz::TimeZone;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::todoist::FakeClient;

    fn now() -> Zoned {
        date(2026, 11, 22)
            .at(9, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .unwrap()
    }

    fn ui(theme: &str, idle_timeout_secs: u64) -> UiSettings {
        UiSettings {
            theme: Some(theme.to_owned()),
            idle_timeout_secs: Some(idle_timeout_secs),
            idle_timeout_mins: None,
        }
    }

    fn start(config: &Config, ui: &UiSettings) -> State {
        initial_state_from(config, ui, "*".to_owned(), now(), false)
    }

    #[tokio::test(start_paused = true)]
    async fn sync_requests_answer_in_the_order_sent_however_long_each_takes() {
        let (answers, mut received) = mpsc::unbounded_channel();
        let syncs = sync_lane(answers);
        let slow: SyncRequest = Box::pin(async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Event::Start
        });
        let fast: SyncRequest = Box::pin(async { Event::LiveSyncDue });
        syncs.send(slow).unwrap();
        syncs.send(fast).unwrap();
        assert!(matches!(received.recv().await, Some(Event::Start)));
        assert!(matches!(received.recv().await, Some(Event::LiveSyncDue)));
    }

    #[test]
    fn config_values_win_over_ui_settings() {
        let config = Config {
            theme: Some("Nord".to_owned()),
            idle_timeout: Some(Duration::from_secs(900)),
            ..Config::default()
        };

        let state = start(&config, &ui("Dracula", 120));

        assert_eq!(state.theme().name, "Nord");
        assert_eq!(state.idle_timeout_secs, 900);
    }

    #[test]
    fn ui_settings_fill_in_what_config_leaves_out() {
        let state = initial_state_from(
            &Config::default(),
            &ui("Dracula", 120),
            "saved-token".to_owned(),
            now(),
            false,
        );

        assert_eq!(state.theme().name, "Dracula");
        assert_eq!(state.idle_timeout_secs, 120);
        assert_eq!(state.sync_token, "saved-token");
    }

    #[test]
    fn ui_settings_values_come_with_a_notice_naming_the_config_lines() {
        let state = start(&Config::default(), &ui("Rose Pine", 120));

        assert_eq!(
            state.notice.as_deref(),
            Some(
                "ui_settings.json is read until config.toml sets these; to keep them, add to \
                 config.toml: [theme] name = \"rose-pine\" and [sync] idle-timeout = 120"
            )
        );
    }

    #[test]
    fn the_notice_names_only_what_config_toml_leaves_out() {
        let config = Config {
            theme: Some("Nord".to_owned()),
            ..Config::default()
        };

        let state = start(&config, &ui("Dracula", 120));

        assert_eq!(state.theme().name, "Nord");
        assert_eq!(
            state.notice.as_deref(),
            Some(
                "ui_settings.json is read until config.toml sets these; to keep them, add to \
                 config.toml: [sync] idle-timeout = 120"
            )
        );
    }

    #[test]
    fn there_is_no_notice_when_config_toml_sets_both_or_there_is_no_file() {
        let config = Config {
            theme: Some("Nord".to_owned()),
            idle_timeout: Some(Duration::from_secs(900)),
            ..Config::default()
        };

        assert_eq!(start(&config, &ui("Dracula", 120)).notice, None);
        assert_eq!(
            start(&Config::default(), &UiSettings::default()).notice,
            None
        );
    }

    #[test]
    fn a_saved_theme_that_no_longer_exists_is_left_out_of_the_notice() {
        let state = start(&Config::default(), &ui("Paper", 60));

        assert_eq!(state.theme(), &Theme::default());
        assert_eq!(
            state.notice.as_deref(),
            Some(
                "ui_settings.json is read until config.toml sets these; to keep them, add to \
                 config.toml: [sync] idle-timeout = 60"
            )
        );
    }

    #[test]
    fn ui_settings_json_is_read_from_the_folder_given_and_left_in_place() {
        let dir =
            std::env::temp_dir().join(format!("ratatoist-ui-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let json = r#"{"theme":"Nord","idle_timeout_secs":120}"#;
        std::fs::write(dir.join(UI_SETTINGS), json).unwrap();

        let state = initial_state_read(&Config::default(), Some(&dir), false);
        let left = std::fs::read_to_string(dir.join(UI_SETTINGS)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(state.theme().name, "Nord");
        assert_eq!(state.idle_timeout_secs, 120);
        assert!(state.notice.is_some());
        assert_eq!(left, json);
    }

    #[test]
    fn no_color_draws_with_the_no_color_theme_whatever_the_config_picks() {
        let config = Config {
            theme: Some("Nord".to_owned()),
            ..Config::default()
        };

        let state =
            initial_state_from(&config, &UiSettings::default(), "*".to_owned(), now(), true);

        assert_eq!(state.theme(), &Theme::no_color());
    }

    #[test]
    fn a_user_theme_from_config_can_be_chosen() {
        let mut custom = Theme::built_in("nord").unwrap();
        custom.name = "Mine".to_owned();
        let config = Config {
            theme: Some("Mine".to_owned()),
            user_themes: vec![custom],
            ..Config::default()
        };

        let state = start(&config, &UiSettings::default());

        assert_eq!(state.theme().name, "Mine");
        assert_eq!(
            state.idle_timeout_secs,
            crate::app::DEFAULT_IDLE_TIMEOUT_SECS
        );
    }

    #[test]
    fn ui_settings_read_the_older_minutes_field() {
        let settings: UiSettings =
            serde_json::from_str(r#"{"theme":"Nord","idle_timeout_mins":10}"#).unwrap();

        assert_eq!(settings.idle_timeout(), Some(600));
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_sync_runs_against_the_client_and_comes_back() {
        let state = start(&Config::default(), &UiSettings::default());
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
        assert!(app.state().loading);

        let shutdown = tokio::time::sleep(Duration::from_secs(5));
        let no_input = futures_util::stream::pending();
        run(&mut app, &FakeClient::new(), no_input, shutdown, None)
            .await
            .unwrap();

        assert!(!app.state().loading);
        assert!(app.state().failures.is_empty());
    }

    const FULL_SYNC: &str = include_str!("../tests/fixtures/todoist/HYPOTHETICAL_full_sync.json");

    /// A client serving the fixture account, whose full sync is dated, so
    /// one incremental sync follows it.
    fn account() -> FakeClient {
        FakeClient::new()
            .with_full_sync(serde_json::from_str(FULL_SYNC).unwrap())
            .with_incremental_sync(serde_json::json!({
                "full_sync": false,
                "sync_token": "incremental-token",
            }))
    }

    /// Config and cache in one empty folder for one test.
    fn files(test: &str) -> Files {
        let dir = temp_dir(test);
        Files {
            config: dir.join("config"),
            cache: dir.join("cache"),
        }
    }

    fn remove(files: &Files) {
        if let Some(dir) = files.cache.parent() {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// The state `main` builds for a real account with `files`.
    fn started_with(files: &Files) -> State {
        let mut state = initial_state(&Config::default(), Some(&files.config));
        paint_from_cache(&mut state, &files.cache);
        state
    }

    /// A cache in `files` for user `user_id` holding one task.
    fn cached(files: &Files, user_id: &str, content: &str) {
        let mut store = crate::app::Store::default();
        store.projects.upsert(crate::todoist::model::Project {
            id: "inbox".to_owned(),
            name: "Inbox".to_owned(),
            inbox_project: Some(true),
            ..crate::todoist::model::Project::default()
        });
        store.tasks.upsert(crate::todoist::model::Task {
            id: "cached-task".to_owned(),
            project_id: "inbox".to_owned(),
            content: content.to_owned(),
            // Overdue, so it shows on Today, the first screen, whatever day
            // the test runs.
            due: Some(crate::todoist::model::Due {
                date: "2020-01-01".to_owned(),
                ..crate::todoist::model::Due::default()
            }),
            ..crate::todoist::model::Task::default()
        });
        store.current_user_id = Some(user_id.to_owned());
        Cache {
            version: cache::SCHEMA_VERSION,
            user_id: user_id.to_owned(),
            sync_token: "cached-token".to_owned(),
            store,
            queue: Vec::new(),
            parked: Vec::new(),
        }
        .save(&files.cache)
        .unwrap();
    }

    /// Runs the app from `state` against `client` until five seconds have
    /// passed on the paused clock.
    async fn run_for_a_while(
        state: State,
        client: &FakeClient,
        files: Option<&Files>,
    ) -> App<TestBackend> {
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
        let shutdown = tokio::time::sleep(Duration::from_secs(5));
        let no_input = futures_util::stream::pending();
        run(&mut app, client, no_input, shutdown, files)
            .await
            .unwrap();
        app
    }

    fn screen(app: &App<TestBackend>) -> String {
        let buffer = app.backend().buffer();
        buffer.content().iter().map(|cell| cell.symbol()).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn the_cache_is_written_only_in_the_folders_given() {
        let files = files("written");
        std::fs::create_dir_all(&files.config).unwrap();
        let old = cache::old_sync_state_path(&files.config);
        std::fs::write(&old, r#"{"sync_token":"old"}"#).unwrap();

        run_for_a_while(started_with(&files), &account(), None).await;
        let without_files = (Cache::path(&files.cache).exists(), old.exists());
        run_for_a_while(started_with(&files), &account(), Some(&files)).await;
        let saved = Cache::load(&files.cache);
        let old_left = old.exists();
        remove(&files);

        assert_eq!(without_files, (false, true));
        let saved = saved.unwrap();
        assert_eq!(saved.user_id, "1000001");
        assert_eq!(saved.sync_token, "incremental-token");
        assert!(saved.store.tasks.iter().any(|t| t.content == "Buy compost"));
        assert!(!old_left, "the old sync token is deleted");
    }

    #[tokio::test(start_paused = true)]
    async fn the_cache_paints_the_tasks_before_the_first_sync_answers() {
        let files = files("paint");
        cached(&files, "1000001", "Cached errand");
        let state = started_with(&files);
        assert!(!state.loading);
        assert_eq!(state.sync_token, "cached-token");

        let app = run_for_a_while(state, &account().hold_syncs(), Some(&files)).await;
        remove(&files);

        assert!(app.state().last_sync_at.is_none(), "no sync answered");
        assert!(screen(&app).contains("Cached errand"), "{}", screen(&app));
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_from_the_cache_asks_only_for_what_changed() {
        let files = files("resume");
        cached(&files, "1000001", "Cached errand");
        let client = FakeClient::new().with_incremental_sync(serde_json::json!({
            "full_sync": false,
            "sync_token": "resumed-token",
            "user": { "id": "1000001" },
        }));

        let app = run_for_a_while(started_with(&files), &client, Some(&files)).await;
        let saved = Cache::load(&files.cache).unwrap();
        remove(&files);

        assert_eq!(app.state().sync_token, "resumed-token");
        assert!(screen(&app).contains("Cached errand"), "{}", screen(&app));
        assert_eq!(saved.sync_token, "resumed-token");
        assert!(saved.store.tasks.by_id("cached-task").is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_of_live_changes_runs_one_sync_two_seconds_later() {
        use crate::todoist::LiveMessage;

        let quiet = account().with_live(vec![(Duration::ZERO, LiveMessage::Connected)]);
        let mut burst = vec![(Duration::ZERO, LiveMessage::Connected)];
        burst.extend((0..10).map(|_| (Duration::from_millis(100), LiveMessage::Changed)));
        let busy = account().with_live(burst);
        let held = account().with_live(vec![
            (Duration::ZERO, LiveMessage::Connected),
            (Duration::from_millis(3_500), LiveMessage::Changed),
        ]);

        run_for_a_while(initial_state(&Config::default(), None), &quiet, None).await;
        run_for_a_while(initial_state(&Config::default(), None), &busy, None).await;
        run_for_a_while(initial_state(&Config::default(), None), &held, None).await;

        assert_eq!(busy.reads(), quiet.reads() + 1);
        assert_eq!(
            held.reads(),
            quiet.reads(),
            "the sync waits out the debounce"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_first_answer_without_the_user_asks_todoist_who_it_is() {
        let files = files("no-user");
        cached(&files, "1000001", "Cached errand");
        let client = FakeClient::new()
            .with_incremental_sync(serde_json::json!({
                "full_sync": false,
                "sync_token": "resumed-token",
            }))
            .with_user(serde_json::json!({
                "id": "1000001",
                "websocket_url": "wss://ws.example.com/ws",
            }));

        let app = run_for_a_while(started_with(&files), &client, Some(&files)).await;
        remove(&files);

        assert!(app.state().live_opened);
        assert!(app.state().store.tasks.by_id("cached-task").is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_corrupt_cache_falls_back_to_a_full_sync() {
        let files = files("corrupt");
        std::fs::create_dir_all(&files.cache).unwrap();
        std::fs::write(Cache::path(&files.cache), "{ not json").unwrap();
        let state = started_with(&files);
        assert!(state.loading);
        assert_eq!(state.sync_token, "*");

        let app = run_for_a_while(state, &account(), Some(&files)).await;
        let saved = Cache::load(&files.cache);
        remove(&files);

        assert!(
            app.state()
                .store
                .tasks
                .iter()
                .any(|t| t.content == "Buy compost")
        );
        assert!(saved.is_some(), "the corrupt file is replaced");
    }

    #[tokio::test(start_paused = true)]
    async fn a_cache_of_another_user_is_discarded_for_a_full_sync() {
        let files = files("other-user");
        cached(&files, "someone-else", "Their errand");
        let client = account().with_incremental_sync(serde_json::json!({
            "full_sync": false,
            "sync_token": "incremental-token",
            "user": { "id": "1000001" },
        }));

        let app = run_for_a_while(started_with(&files), &client, Some(&files)).await;
        let saved = Cache::load(&files.cache).unwrap();
        remove(&files);

        let tasks = &app.state().store.tasks;
        assert!(tasks.by_id("cached-task").is_none());
        assert!(tasks.iter().any(|t| t.content == "Buy compost"));
        assert_eq!(saved.user_id, "1000001");
        assert!(saved.store.tasks.by_id("cached-task").is_none());
    }

    /// An empty folder for one test.
    fn temp_dir(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ratatoist-runtime-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn two_cache_saves_in_a_row_leave_the_second_on_disk() {
        let files = files("order");
        let client = FakeClient::new();
        let writer = Writer::start(|save| {
            // Were saves run side by side, the first would land last.
            if matches!(&save, Save::Cache { cache: Some(c), .. } if c.sync_token == "first") {
                std::thread::sleep(Duration::from_millis(50));
            }
            save.write();
        });
        let (answers, _) = mpsc::unbounded_channel();
        let outside = Outside {
            client: &client,
            syncs: sync_lane(answers.clone()),
            answers,
            files: Some(files.clone()),
            saves: writer.saves,
            releases: None,
        };
        let mut state = State::new(now());
        state.store.current_user_id = Some("1000001".to_owned());

        for sync_token in ["first", "second"] {
            state.sync_token = sync_token.to_owned();
            let flow = outside.execute(&state, Effect::SaveCache);
            assert!(flow.is_continue());
        }
        drop(outside);
        writer.done.await.unwrap();

        let saved = Cache::load(&files.cache).map(|c| c.sync_token);
        remove(&files);
        assert_eq!(saved.as_deref(), Some("second"));
    }

    #[tokio::test]
    async fn a_theme_picked_is_written_to_config_toml_and_answered() {
        let files = files("theme");
        let client = FakeClient::new();
        let writer = Writer::start(Save::write);
        let (answers, mut answered) = mpsc::unbounded_channel();
        let outside = Outside {
            client: &client,
            syncs: sync_lane(answers.clone()),
            answers,
            files: Some(files.clone()),
            saves: writer.saves,
            releases: None,
        };

        let flow = outside.execute(&State::new(now()), Effect::SaveTheme("nord".to_owned()));
        assert!(flow.is_continue());
        drop(outside);
        writer.done.await.unwrap();

        let written = std::fs::read_to_string(files.config.join("config.toml"));
        remove(&files);
        assert_eq!(written.unwrap(), "[theme]\nname = \"nord\"\n");
        assert!(matches!(
            answered.recv().await,
            Some(Event::ThemeSaved { result: Ok(()), .. })
        ));
    }

    #[tokio::test]
    async fn with_no_config_folder_a_theme_picked_writes_nothing() {
        let files = files("theme-demo");
        let client = FakeClient::new();
        let writer = Writer::start(Save::write);
        let (answers, mut answered) = mpsc::unbounded_channel();
        let outside = Outside {
            client: &client,
            syncs: sync_lane(answers.clone()),
            answers,
            files: None,
            saves: writer.saves,
            releases: None,
        };

        let flow = outside.execute(&State::new(now()), Effect::SaveTheme("nord".to_owned()));
        assert!(flow.is_continue());
        drop(outside);
        writer.done.await.unwrap();

        let written = files.config.exists();
        remove(&files);
        assert!(!written);
        assert!(answered.recv().await.is_none());
    }

    #[tokio::test]
    async fn the_cache_is_on_disk_when_run_returns_after_a_quit() {
        let files = files("quit");
        let (started, first_started) = tokio::sync::oneshot::channel();
        let started = std::sync::Mutex::new(Some(started));
        let writer = Writer::start(move |save| {
            if let Some(started) = started.lock().unwrap().take() {
                let _ = started.send(());
            }
            std::thread::sleep(Duration::from_millis(100));
            save.write();
        });
        // The first save is the old sync token's deletion, after the first
        // sync; the quit comes long before the cache's debounce would.
        let q = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char('q'));
        let input = futures_util::stream::once(async move {
            first_started.await.unwrap();
            Ok(TerminalEvent::Key(q))
        })
        .chain(futures_util::stream::pending());
        let mut app = App::new(TestBackend::new(80, 24), started_with(&files)).unwrap();

        let client = account();
        let shutdown = std::future::pending();
        run_writing(
            &mut app,
            &client,
            Box::pin(input),
            shutdown,
            Some(&files),
            None,
            writer,
        )
        .await
        .unwrap();

        let saved = Cache::load(&files.cache).map(|c| c.user_id);
        remove(&files);
        assert_eq!(saved.as_deref(), Some("1000001"));
    }

    #[tokio::test]
    async fn the_release_record_found_before_quit_is_on_disk_when_run_returns() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let github = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/latest"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "tag_name": "v99.0.0" })),
            )
            .mount(&github)
            .await;
        let dir = temp_dir("release");
        let check = ReleaseCheck {
            source: crate::release::ReleaseSource::new(format!("{}/latest", github.uri())).unwrap(),
            cache: ReleaseCache::new(&dir),
        };
        let (started, first_started) = tokio::sync::oneshot::channel();
        let started = std::sync::Mutex::new(Some(started));
        let writer = Writer::start(move |save| {
            if let Some(started) = started.lock().unwrap().take() {
                let _ = started.send(());
            }
            std::thread::sleep(Duration::from_millis(100));
            save.write();
        });
        let q = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char('q'));
        let input = futures_util::stream::once(async move {
            first_started.await.unwrap();
            Ok(TerminalEvent::Key(q))
        })
        .chain(futures_util::stream::pending());
        let mut state = State::new(now());
        state.release = crate::app::ReleaseState::new(
            true,
            crate::release::Channel::CargoBin,
            Record::default(),
        );
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();

        let client = FakeClient::new();
        let shutdown = std::future::pending();
        let releases = Some(&check);
        run_writing(
            &mut app,
            &client,
            Box::pin(input),
            shutdown,
            None,
            releases,
            writer,
        )
        .await
        .unwrap();

        let saved = check.cache.load();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            saved.latest.map(|v| v.to_string()).as_deref(),
            Some("99.0.0")
        );
    }

    #[tokio::test]
    async fn a_held_up_save_does_not_stop_keys_or_redraws() {
        let files = files("held");
        std::fs::create_dir_all(&files.config).unwrap();
        let old = cache::old_sync_state_path(&files.config);
        std::fs::write(&old, r#"{"sync_token":"old"}"#).unwrap();
        let (started, first_started) = tokio::sync::oneshot::channel();
        let started = std::sync::Mutex::new(Some(started));
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        let writer = Writer::start(move |save| {
            if let Some(started) = started.lock().unwrap().take() {
                let _ = started.send(());
            }
            let _ = gate.lock().unwrap().recv();
            save.write();
        });
        let help = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char('?'));
        let still_there = old.clone();
        let key_while_held = futures_util::stream::once(async move {
            first_started.await.unwrap();
            Ok(TerminalEvent::Key(help))
        });
        // The loop asks for the next input only once it has handled and
        // drawn the key, so the save must still be held here.
        let then_open_the_gate = futures_util::stream::once(async move {
            assert!(still_there.exists(), "the save finished before the key");
            open.send(()).unwrap();
        })
        .filter_map(|()| std::future::ready(None::<io::Result<TerminalEvent>>));
        let input = Box::pin(key_while_held.chain(then_open_the_gate));
        let mut app = App::new(TestBackend::new(80, 24), started_with(&files)).unwrap();

        let client = account();
        let shutdown = std::future::pending();
        run_writing(
            &mut app,
            &client,
            input,
            shutdown,
            Some(&files),
            None,
            writer,
        )
        .await
        .unwrap();

        let old_left = old.exists();
        let saved = Cache::load(&files.cache).is_some();
        remove(&files);
        assert!(matches!(
            app.state().top_modal(),
            Some(crate::app::Modal::Cheatsheet { .. })
        ));
        assert!(app.frames_drawn() > 1);
        assert!(!old_left);
        assert!(saved);
    }

    #[test]
    fn only_a_missing_token_starts_the_app_logged_out() {
        use crate::auth::AuthError;

        assert!(is_missing_token(&AuthError::NoToken.into()));
        assert!(!is_missing_token(&AuthError::LoginRejected.into()));
        assert!(!is_missing_token(&anyhow::anyhow!("no config folder")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_logged_out_start_asks_todoist_for_nothing() {
        let mut state = start(&Config::default(), &UiSettings::default());
        state.not_loaded(crate::app::LoadError::NoToken);
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
        let client = FakeClient::new();

        let shutdown = tokio::time::sleep(Duration::from_secs(5));
        let no_input = futures_util::stream::pending();
        run(&mut app, &client, no_input, shutdown, None)
            .await
            .unwrap();

        assert!(client.commands().is_empty());
        assert!(app.state().last_sync_at.is_none());
    }

    #[test]
    fn pasted_text_reaches_the_app_whole() {
        let pasted = from_terminal(TerminalEvent::Paste("two\nlines".to_owned()));

        assert!(matches!(pasted, Some(Event::Paste(text)) if text == "two\nlines"));
    }

    #[test]
    fn the_keymap_comes_from_the_config() {
        let config = crate::config::parse("[keys]\npreset = \"standard\"\n", &[]);

        let state = start(&config, &UiSettings::default());

        assert_eq!(state.keymap.preset(), crate::keys::Preset::Standard);
    }

    #[tokio::test(start_paused = true)]
    async fn a_quit_key_ends_the_loop() {
        let state = start(&Config::default(), &UiSettings::default());
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
        let q = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char('q'));
        let input = futures_util::stream::iter([Ok(TerminalEvent::Key(q))])
            .chain(futures_util::stream::pending());

        run(
            &mut app,
            &FakeClient::new(),
            input,
            std::future::pending(),
            None,
        )
        .await
        .unwrap();
    }

    /// Records what each editor opened on and where, and saves `saves`;
    /// keeps what a copy writes to the terminal, and reports `tmux` as
    /// tmux's problem with it.
    struct FakeEditor {
        opened: Vec<(String, PathBuf)>,
        saves: Result<String, &'static str>,
        terminal: Vec<u8>,
        tmux: Option<&'static str>,
    }

    impl FakeEditor {
        fn saving(saves: Result<&str, &'static str>) -> Self {
            Self {
                opened: Vec::new(),
                saves: saves.map(str::to_owned),
                terminal: Vec::new(),
                tmux: None,
            }
        }
    }

    impl Clipboard for FakeEditor {
        fn copy(&mut self, text: &str) -> io::Result<()> {
            clipboard::copy(&mut self.terminal, text)
        }

        fn tmux_problem(&self) -> Option<String> {
            self.tmux.map(str::to_owned)
        }
    }

    impl Editor for FakeEditor {
        fn edit(&mut self, text: &str, dir: &Path) -> anyhow::Result<String> {
            self.opened.push((text.to_owned(), dir.to_owned()));
            self.saves.clone().map_err(|error| anyhow::anyhow!(error))
        }

        /// Records the file as it found it, then overwrites it with what it
        /// saves, unless that is empty, which leaves it as it was.
        fn edit_file(&mut self, path: &Path) -> anyhow::Result<()> {
            let found = std::fs::read_to_string(path)?;
            self.opened.push((found, path.to_owned()));
            let saves = self.saves.clone().map_err(|error| anyhow::anyhow!(error))?;
            if !saves.is_empty() {
                std::fs::write(path, saves)?;
            }
            Ok(())
        }
    }

    /// Drives the app on the fixture account with `editor`, pressing `keys`
    /// once the first sync is in, until five seconds have passed.
    async fn drive_with_editor(
        keys: &str,
        editor: &mut FakeEditor,
        files: Option<Files>,
    ) -> (App<TestBackend>, FakeClient) {
        let state = start(&Config::default(), &UiSettings::default());
        drive_from(state, keys, editor, files).await
    }

    /// [`drive_with_editor`] from `state`.
    async fn drive_from(
        state: State,
        keys: &str,
        editor: &mut FakeEditor,
        files: Option<Files>,
    ) -> (App<TestBackend>, FakeClient) {
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
        let client = account();
        let writer = Writer::start(|_| {});
        let (answers, receiver) = mpsc::unbounded_channel();
        let outside = Outside {
            client: &client,
            syncs: sync_lane(answers.clone()),
            answers,
            files,
            saves: writer.saves,
            releases: None,
        };
        let presses: Vec<io::Result<TerminalEvent>> = keys
            .chars()
            .map(|c| {
                let key = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char(c));
                Ok(TerminalEvent::Key(key))
            })
            .collect();
        let input = futures_util::stream::once(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            futures_util::stream::iter(presses)
        })
        .flatten()
        .chain(futures_util::stream::pending());
        let shutdown = tokio::time::sleep(Duration::from_secs(5));
        drive(
            &mut app,
            &outside,
            editor,
            receiver,
            Box::pin(input),
            shutdown,
        )
        .await
        .unwrap();
        (app, client)
    }

    #[tokio::test(start_paused = true)]
    async fn the_editor_s_comment_is_sent() {
        let mut editor = FakeEditor::saving(Ok("Line one\n\nLine two\n"));

        let (app, client) = drive_with_editor("c", &mut editor, None).await;

        assert_eq!(editor.opened, [(String::new(), std::env::temp_dir())]);
        let sent = client.commands();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].r#type, "note_add");
        assert_eq!(sent[0].args["content"], "Line one\n\nLine two");
        assert!(app.state().failures.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn the_editor_s_file_goes_in_the_cache_folder_of_a_real_account() {
        let files = files("editor-dir");
        let mut editor = FakeEditor::saving(Ok(""));

        drive_with_editor("c", &mut editor, Some(files.clone())).await;
        remove(&files);

        assert_eq!(editor.opened, [(String::new(), files.cache.clone())]);
    }

    #[test]
    fn the_whole_screen_is_drawn_again_after_the_editor() {
        let state = start(&Config::default(), &UiSettings::default());
        let mut app = App::new(TestBackend::new(80, 24), state).unwrap();
        let frames = app.frames_drawn();
        let writing = Writing::Comment {
            task_id: "t".to_owned(),
            subject: "Task".to_owned(),
        };

        let event = hand_to_editor(
            &mut app,
            &mut FakeEditor::saving(Ok("done")),
            Path::new("/nowhere"),
            writing,
            "",
        )
        .unwrap();

        assert!(
            app.frames_drawn() > frames,
            "the screen was not drawn again"
        );
        assert!(matches!(event, Event::EditorClosed { result: Ok(text), .. } if text == "done"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_copy_writes_the_osc_52_sequence_to_the_terminal() {
        let mut terminal = FakeEditor::saving(Ok(""));

        let (app, _) = drive_with_editor("yu", &mut terminal, None).await;

        let id = &app.state().selected_task().unwrap().id;
        let url = format!("https://app.todoist.com/app/task/{id}");
        let written = String::from_utf8(terminal.terminal).unwrap();
        assert!(written.starts_with("\x1b]52;c;"), "{written:?}");
        assert!(written.ends_with('\x07'), "{written:?}");
        assert_eq!(written, clipboard::osc52(&url));
        assert!(app.state().failures.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_copy_tmux_drops_is_reported() {
        let mut terminal = FakeEditor::saving(Ok(""));
        terminal.tmux = Some("tmux ignores the copy while set-clipboard is external");

        let (app, _) = drive_with_editor("yt", &mut terminal, None).await;

        let failure = app.state().failures.newest().unwrap();
        assert_eq!(failure.kind, crate::app::ErrorKind::TmuxClipboard);
        assert_eq!(
            failure.message,
            "tmux ignores the copy while set-clipboard is external"
        );
        assert!(app.state().show_failure);
    }

    #[tokio::test(start_paused = true)]
    async fn an_editor_that_fails_sends_nothing() {
        let mut editor = FakeEditor::saving(Err("`vi` exited with exit status: 1"));

        let (app, client) = drive_with_editor("c", &mut editor, None).await;

        assert_eq!(editor.opened.len(), 1);
        assert!(client.commands().is_empty());
        assert_eq!(app.state().failures.len(), 1);
    }

    /// The state `main` builds for a real account whose config folder is
    /// `dir`, holding `config_toml` when given.
    fn configured(dir: &Path, config_toml: Option<&str>) -> State {
        std::fs::create_dir_all(dir).unwrap();
        if let Some(text) = config_toml {
            std::fs::write(dir.join("config.toml"), text).unwrap();
        }
        initial_state_read(&crate::config::load_from(dir, None), Some(dir), false)
    }

    #[tokio::test(start_paused = true)]
    async fn a_saved_config_toml_applies_its_theme_icons_and_keys_at_once() {
        let files = files("config-live");
        let state = configured(&files.config, Some("[ui]\nicons = \"unicode\"\n"));
        let mut editor = FakeEditor::saving(Ok(
            "[ui]\nicons = \"nerd\"\nupcoming-days = 21\n[theme]\nname = \"nord\"\n[keys.global]\nquit = \"Q\"\n",
        ));

        let (app, _) = drive_from(state, ",e", &mut editor, None).await;
        remove(&files);

        let state = app.state();
        assert_eq!(editor.opened.len(), 1);
        assert_eq!(state.icon_set, crate::ui::icons::IconSet::Nerd);
        assert_eq!(state.upcoming_days, 21);
        assert_eq!(state.theme().name, "Nord");
        let quit = state
            .keymap
            .keys_for(crate::app::Action::Quit, &[crate::keys::Context::Global]);
        assert_eq!(
            quit.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["Q"]
        );
        assert_eq!(state.notice.as_deref(), Some("Applied config.toml"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_missing_config_toml_is_created_with_comments_only_before_the_editor_opens() {
        let files = files("config-new");
        let state = configured(&files.config, None);
        let mut editor = FakeEditor::saving(Ok(""));

        let (app, _) = drive_from(state, ",e", &mut editor, None).await;
        let created = std::fs::read_to_string(files.config.join("config.toml")).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(files.config.join("config.toml"))
                .unwrap()
                .permissions(),
        );
        remove(&files);

        assert_eq!(editor.opened[0].0, CONFIG_HEADER);
        assert_eq!(created, CONFIG_HEADER);
        assert!(
            created
                .lines()
                .all(|line| line.is_empty() || line.starts_with('#'))
        );
        assert_eq!(mode & 0o777, 0o600);
        assert!(crate::config::parse(CONFIG_HEADER, &[]).warnings.is_empty());
        assert_eq!(
            app.state().notice.as_deref(),
            Some("config.toml did not change")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_unchanged_file_or_a_failed_editor_changes_nothing() {
        for saves in [Ok(""), Err("`vi` exited with exit status: 1")] {
            let files = files("config-same");
            let state = configured(&files.config, Some("[ui]\nicons = \"nerd\"\n"));
            let before = (state.icon_set, state.theme_idx);
            let mut editor = FakeEditor::saving(saves);

            let (app, _) = drive_from(state, ",e", &mut editor, None).await;
            remove(&files);

            assert_eq!((app.state().icon_set, app.state().theme_idx), before);
            assert_eq!(app.state().failures.len(), usize::from(saves.is_err()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_section_left_with_a_problem_keeps_what_was_in_force() {
        let files = files("config-broken");
        let state = configured(
            &files.config,
            Some("[ui]\nicons = \"nerd\"\nupcoming-days = 21\n[sync]\nidle-timeout = 60\n"),
        );
        let mut editor =
            FakeEditor::saving(Ok("[ui]\nicons = \"sparkly\"\n[sync]\nidle-timeout = 90\n"));

        let (app, _) = drive_from(state, ",e", &mut editor, None).await;
        remove(&files);

        let state = app.state();
        assert_eq!(state.icon_set, crate::ui::icons::IconSet::Nerd);
        assert_eq!(state.upcoming_days, 21);
        assert_eq!(state.idle_timeout_secs, 90);
        assert_eq!(state.settings.config.warnings.len(), 1);
        assert_eq!(
            state.notice.as_deref(),
            Some("Applied config.toml; 1 problem, shown in the settings")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_changed_update_check_needs_a_restart() {
        let files = files("config-restart");
        let state = configured(&files.config, None);
        let mut editor = FakeEditor::saving(Ok("[updates]\ncheck = false\n"));

        let (app, _) = drive_from(state, ",e", &mut editor, None).await;
        remove(&files);

        assert_eq!(
            app.state().notice.as_deref(),
            Some("Applied config.toml; [updates] check takes effect at the next start")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_demo_opens_no_editor_for_config_toml() {
        let mut editor = FakeEditor::saving(Ok("[ui]\nicons = \"nerd\"\n"));

        let (app, _) = drive_with_editor(",e", &mut editor, None).await;

        assert!(editor.opened.is_empty());
        assert!(
            app.state()
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("demo"))
        );
    }
}
