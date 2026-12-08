use super::Screen;

/// Something the user can ask ratatoist to do. Keys, the palette and the
/// cheatsheet all name actions; `perform` carries them out. Every action is
/// listed once in [`crate::keys::ACTIONS`] with its keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Quit,
    /// Hide the release notice until a newer release ships.
    SkipRelease,
    /// Open the GitHub page of the release the notice shows.
    ShowReleaseNotes,
    ShowScreen(Screen),
    MoveDown,
    MoveUp,
    MoveToTop,
    MoveToBottom,
    HalfPageDown,
    HalfPageUp,
    /// Scroll the task detail one row.
    LineDown,
    LineUp,
    FocusLeft,
    FocusRight,
    /// Open the focused task's detail.
    Open,
    /// Open the task list of the focused project or label.
    OpenList,
    /// Close the top overlay, or step back: from the detail to its list,
    /// from a filtered list to the whole list, from an opened list to the
    /// screen it was opened from.
    Close,
    ShowCheatsheet,
    /// Open the palette, to find an action, a loaded task or a project.
    ShowPalette,
    /// Open the messages log.
    ShowMessages,
    /// Sync everything again from scratch (sync token `*`).
    Resync,
    /// Move an overlay's highlight, or scroll it, one row.
    ScrollDown,
    ScrollUp,
    /// Run or choose what an overlay has highlighted, or submit its text.
    Accept,
    /// Choose the entry with this number, from 1 to 9, counted among the
    /// entries the picker's filter leaves.
    PickNumber(u8),
    /// Run what the confirmation on top asks about.
    Confirm,
    /// Close the confirmation on top without running anything.
    Decline,
    /// Complete the focused task, or reopen it when it is completed.
    ToggleComplete,
    /// Open the quick-add line.
    AddTask,
    /// Change a field of the focused task.
    Edit(Editable),
    /// Write a comment on the focused task.
    Comment,
    /// Fold or unfold the focused task's subtasks, the focused group header
    /// or the focused folder.
    ToggleFold,
    OpenAllFolds,
    CloseAllFolds,
    /// Pick what the task list on screen shows.
    FilterList,
    /// Pick how the task list on screen is sorted.
    SortList,
    /// Mark the focused project as a favourite, or unmark it.
    ToggleFavourite,
    /// Pick the theme, kept in `config.toml`.
    ChooseTheme,
    /// Load the listed project's tasks completed in the window before the
    /// oldest one loaded.
    LoadOlderCompleted,
    /// Move the focused task's due date to `RescheduleTo`.
    Reschedule(RescheduleTo),
    /// Move every overdue open task to today, in flushes of at most 100.
    PostponeOverdue,
    /// Move the focused task to another project or section.
    MoveTask,
    /// List, add and remove the focused task's reminders.
    EditReminders,
    /// Mark or unmark the highlighted entry of a multi-select picker.
    ToggleEntry,
    /// Reverse the newest write of the session that Todoist accepted.
    Undo,
    /// Search the content and description of the loaded tasks.
    Search,
    /// Also search the completed tasks already loaded, or stop.
    ToggleSearchCompleted,
    /// Show the next or previous week on Upcoming.
    NextWeek,
    PreviousWeek,
    /// Show the settings in force and where each came from.
    ShowSettings,
    /// Open `config.toml` in `$EDITOR`.
    EditConfig,
    /// Put the highlighted completion into the quick-add line.
    AcceptCompletion,
    /// Open the prompt for a filter query, whose tasks Todoist lists.
    QueryFilter,
    /// Mark the focused task and start selecting.
    StartSelection,
    /// Mark or unmark the focused task.
    ToggleMark,
    /// Unmark every task.
    ClearSelection,
    /// Step through the list on screen one task at a time.
    StartTriage,
    /// Step triage to the next or previous task.
    NextTask,
    PreviousTask,
    /// Open the focused project's activity log.
    ShowActivity,
    /// Load the page of activity before the oldest one loaded.
    LoadOlderActivity,
    /// Open the focused task, or the focused project, in Todoist's web app.
    OpenInBrowser,
    /// Copy something about the focused task or project to the clipboard.
    Copy(CopyWhat),
}

/// What [`Action::Copy`] copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CopyWhat {
    /// Its web app URL.
    Url,
    /// The task's content, or the project's name.
    Content,
    /// `[content](url)`.
    MarkdownLink,
}

/// Where [`Action::Reschedule`] moves a due date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RescheduleTo {
    Today,
    Tomorrow,
    /// The next Monday after today.
    NextWeek,
    /// No due date.
    NoDate,
}

/// A field of a task that [`Action::Edit`] changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Editable {
    Content,
    Description,
    DueDate,
    Priority,
    Labels,
    Deadline,
}
