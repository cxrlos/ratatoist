use super::compose::Writing;
use crate::release::Record;
use crate::todoist::sync::{SyncCommand, SyncRequest};
use crate::todoist::{ActivityQuery, CompletedQuery};

/// A request to the outside world. The runtime carries it out and, where
/// noted, sends the answer back as an [`super::Event`].
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Read from Todoist. Answered by [`super::Event::Synced`].
    Sync(SyncRequest),
    /// Write these commands, one flush. Answered by
    /// [`super::Event::CommandsSent`].
    SendCommands(Vec<SyncCommand>),
    /// Add the task `text` describes in Todoist's Quick Add syntax, as its
    /// own request outside the sync lane. Answered by
    /// [`super::Event::QuickAdded`] with the same `request`.
    QuickAdd {
        request: String,
        text: String,
    },
    /// Answered by [`super::Event::Comments`].
    FetchComments {
        task_id: String,
        fetch_seq: u64,
    },
    /// Answered by [`super::Event::CompletedTasks`].
    FetchCompletedTasks(CompletedQuery),
    /// Ask Todoist for the tasks of part `part` (one comma-free query) of
    /// run `seq` of a filter list, written in `lang` when the user's
    /// language is known. Answered by [`super::Event::FilterResults`].
    FetchFilter {
        seq: u64,
        part: usize,
        query: String,
        lang: Option<String>,
    },
    /// Ask for the completion stats. Answered by [`super::Event::Stats`].
    FetchStats,
    /// Ask for one page of an activity log. Answered by
    /// [`super::Event::Activity`].
    FetchActivity(ActivityQuery),
    /// Open the live-updates connection. Each message arrives as
    /// [`super::Event::Live`].
    OpenLive {
        url: String,
    },
    /// Wait `after`, then answer with [`super::Event::LiveSyncDue`].
    ScheduleLiveSync {
        after: std::time::Duration,
    },
    /// Write the store and the sync token to the cache, or delete it when
    /// there is nothing worth keeping. Nothing comes back.
    SaveCache,
    /// Delete the sync token versions before 0.8.0 kept, which the cache
    /// supersedes. Nothing comes back.
    ForgetOldSyncState,
    /// Ask Todoist who is signed in. Answered by
    /// [`super::Event::UserFetched`].
    FetchUser,
    /// Ask GitHub for the latest release. Answered by
    /// [`super::Event::ReleaseChecked`].
    CheckRelease,
    /// Write what the release checks found to the release cache. Nothing
    /// comes back.
    SaveRelease(Record),
    /// Keep the theme with this slug as `[theme] name` in `config.toml`.
    /// Answered by [`super::Event::ThemeSaved`], or by nothing when there is
    /// no config folder (`--demo`).
    SaveTheme(String),
    /// Open this page in the user's browser. Nothing comes back.
    OpenUrl(String),
    /// Put this text on the system clipboard through the terminal (OSC 52).
    /// Nothing comes back.
    Copy(String),
    /// Hand the terminal to the user's editor on a temporary file holding
    /// `text`, for `writing`. Answered by [`super::Event::EditorClosed`].
    OpenEditor {
        writing: Writing,
        text: String,
    },
    /// Hand the terminal to the user's editor on `config.toml` in `dir`,
    /// created with a header of comments when missing, and read it again.
    /// Answered by [`super::Event::ConfigEdited`].
    EditConfig {
        dir: std::path::PathBuf,
    },
    Quit,
}
