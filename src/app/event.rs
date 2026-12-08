use crossterm::event::KeyEvent;

use super::compose::Writing;
use semver::Version;

use crate::config_write::ThemeNotSaved;
use crate::todoist::model::{Comment, CompletedStats, Task, UserInfo};
use crate::todoist::sync::SyncResponse;
use crate::todoist::{ActivityPage, ActivityQuery, ClientError, CompletedQuery, LiveMessage};

/// Everything that can change what ratatoist shows.
#[derive(Debug)]
pub enum Event {
    /// The runtime has started: the first sync begins.
    Start,
    Key(KeyEvent),
    /// Text pasted into the terminal, which bracketed paste delivers whole
    /// instead of as keys.
    Paste(String),
    Resize {
        width: u16,
        height: u16,
    },
    /// The clock moved on: the runtime sends the current time.
    Tick {
        now: jiff::Zoned,
    },
    /// The answer to [`super::Effect::Sync`].
    Synced(Result<Box<SyncResponse>, ClientError>),
    /// The answer to [`super::Effect::SendCommands`], for the commands with
    /// these uuids.
    CommandsSent {
        uuids: Vec<String>,
        result: Result<Box<SyncResponse>, ClientError>,
    },
    /// The answer to [`super::Effect::QuickAdd`]: the task Todoist added.
    QuickAdded {
        request: String,
        result: Result<Box<Task>, ClientError>,
    },
    /// The answer to [`super::Effect::FetchComments`].
    Comments {
        task_id: String,
        fetch_seq: u64,
        result: Result<Vec<Comment>, ClientError>,
    },
    /// The answer to [`super::Effect::FetchCompletedTasks`].
    CompletedTasks {
        query: CompletedQuery,
        result: Result<Vec<Task>, ClientError>,
    },
    /// The answer to [`super::Effect::FetchFilter`].
    FilterResults {
        seq: u64,
        part: usize,
        result: Result<Vec<Task>, ClientError>,
    },
    /// The answer to [`super::Effect::FetchStats`].
    Stats(Result<Box<CompletedStats>, ClientError>),
    /// The answer to [`super::Effect::FetchActivity`] for `query`.
    Activity {
        query: ActivityQuery,
        result: Result<ActivityPage, ClientError>,
    },
    /// The answer to [`super::Effect::FetchUser`].
    UserFetched(Result<UserInfo, ClientError>),
    /// A message from the connection [`super::Effect::OpenLive`] opened.
    Live(LiveMessage),
    /// The answer to [`super::Effect::ScheduleLiveSync`].
    LiveSyncDue,
    /// The answer to [`super::Effect::CheckRelease`]: the latest stable
    /// release, or `None` when the check failed, which the runtime logged.
    ReleaseChecked(Option<Version>),
    /// The answer to [`super::Effect::SaveTheme`] for the theme `slug`.
    ThemeSaved {
        slug: String,
        result: Result<(), ThemeNotSaved>,
    },
    /// The answer to [`super::Effect::OpenEditor`]: what the editor saved,
    /// or why it could not run or exited non-zero.
    EditorClosed {
        writing: Writing,
        result: Result<String, String>,
    },
    /// The answer to [`super::Effect::EditConfig`]: `config.toml` read
    /// again, `None` when the editor left it unchanged, or why it could not
    /// be opened or read.
    ConfigEdited(Result<Option<Box<crate::config::Config>>, String>),
    /// SIGINT, SIGTERM or SIGHUP: quit through the normal path.
    Shutdown,
    /// What [`super::Effect::Copy`] wrote did not reach the clipboard.
    CopyFailed(CopyFailure),
}

/// Why a copy did not reach the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyFailure {
    /// tmux ignores the copy, as `clipboard::tmux_problem` explains.
    Tmux(String),
    /// The terminal could not be written to.
    Write(String),
}
