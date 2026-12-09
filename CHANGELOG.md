# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.1](https://github.com/cxrlos/ratatoist/compare/v1.0.0...v1.0.1) - 2026-12-09

### Fixed

- *(deps)* replace yanked serde and wasm-bindgen releases ([#130](https://github.com/cxrlos/ratatoist/pull/130))

## [1.0.0](https://github.com/cxrlos/ratatoist/compare/v0.10.0...v1.0.0) - 2026-12-08

### Added

- Descriptions and comments render their Markdown: headings, bold,
italic, ~~strikethrough~~, `code` and code blocks, quotes, lists and
links (shown with their URL). A single line break stays a line break, as
in Todoist.
- `o` opens the focused task in Todoist's web app, or the focused
project on the Projects screen. `yu` copies its link, `yt` its text and
`ym` a Markdown link, through your terminal (OSC 52), so copying works
over SSH; inside tmux, ratatoist tells you when `set -s set-clipboard
on` is missing.
- Shell completions and a man page: `ratatoist completions
bash|zsh|fish` prints the script, and release archives carry the scripts
and `man ratatoist` under `completions/` and `man/`.
- Nix: `nix run github:cxrlos/ratatoist` (builds `main`).
- Triage's card scrolls: `C-e`/`C-y` a row and `C-d`/`C-u` half a page,
so Activity and Details are reachable on small terminals.
- Filters & labels shows each saved filter's task count without opening
it, and keeps the counts current as your tasks change.
- Filter queries are sent in your Todoist language, so `F` understands
queries written in it.
- Below 40x10 ratatoist says the terminal is too small instead of
drawing a broken screen; `q` still quits.
- The cache format changed, so the first start after upgrading runs one
full sync.

## [0.10.0](https://github.com/cxrlos/ratatoist/compare/v0.9.0...v0.10.0) - 2026-12-08

### Added

- Filters & labels (tab 5, formerly Labels) lists your saved Todoist
filters first; Enter opens one as a task list, with one group for each
comma-separated part of its query. `F` runs any filter query from
anywhere (`today | overdue, @phone`) and shows Todoist's message when it
does not understand the query. Filter lists update as your tasks change.
- Change several tasks at once: `V` marks the focused task, then `V` or
Space marks more and Esc clears. `x`, `p`, `L`, `m`, `d` and the `t`
keys apply to every marked task, and one `u` undoes the whole change.
The label picker shows `[-]` for a label only some of them have.
- Triage: `T` on any task list steps through its tasks one at a time on
a full-width card, with the keys you already use (`x`, `t…`, `m`, `p`,
`L`, `D`, `e`, `c`). `j` and `k` move between tasks, completing, moving
or rescheduling moves on, and Esc keeps your place for when you come
back.
- Analytics (tab 6): karma and its trend, today's and this week's goals,
current and longest streaks, the last 7 days, 4 weeks as a sparkline,
and a 12-week heatmap of completed tasks. Karma is hidden when you
turned it off in Todoist.
- Activity: a task's detail (Enter) ends with what changed on it and who
changed it, and `A` on the Projects screen shows a project's activity.
Older entries load as you scroll; your plan's limit is shown where the
log ends.
- Writes made offline are no longer rolled back: they stay on screen,
the sync indicator counts them (`offline, 3 queued`), and they are sent
in order once Todoist answers again, even after a restart. Your newest
change to a field always wins. `q` quits at once and keeps them for the
next start. Quick add still needs a connection.
- The release notice now shows at 120 columns, the tab titles shrinking
to their numbers to make room.
- The cache format changed, so the first start after upgrading runs one
full sync.

## [0.9.0](https://github.com/cxrlos/ratatoist/compare/v0.8.0...v0.9.0) - 2026-12-03

### Added

- Quick add: `a` takes Todoist's own syntax (`Buy milk tomorrow p2
@errands #Home /Shop {fri} !30m // note`) and shows how the project,
section, labels, priority, deadline, reminders and description read
before you press Enter; Todoist parses the dates. Typing `#`, `@` or `/`
offers your projects, labels and sections, and Tab inserts one. The old
add-task form is gone.
- Upcoming plans your week: Overdue first, then every day of the next 14
(`[ui] upcoming-days`), empty days included, deadlines on their day, and
`]` / `[` to move a week.
- Reschedule in two keys: `tt` today, `tm` tomorrow, `tw` next Monday,
`tn` no date, `td` type a date, and `to` moves every overdue task to
today at once. Recurring tasks keep their recurrence.
- Edit more of a task: `L` labels (mark several, Tab to mark, Enter to
apply), `m` move to another project or section, `D` deadline (`fri`,
`+3d`, `2026-12-24`, `clear`), `r` reminders (add `30m`, `1h` or `fri
9:00`, remove with Enter; location reminders are shown).
- `u` undoes your last change, and again for the one before: completing,
reopening, priority, due date, deadline, labels, content, description
and moves.
- `/` searches the content and description of every loaded task, grouped
by project; `Ctrl-t` includes the completed tasks already loaded, and
Enter takes you to the task.
- `c` writes a comment and `E` the description in `$EDITOR`, so they can
span several lines.
- `,` shows every setting in force and where it came from
(`config.toml`, the old settings file, or the default), with any
problems in the file; `e` opens `config.toml` in `$EDITOR` and applies
the theme, icons, keys, layout, idle timeout and Upcoming's days as soon
as you save.
- Popups keep their border over Chinese, Japanese and emoji text in the
list behind them.
- The cache format changed, so the first start after upgrading runs one
full sync.

## [0.8.0](https://github.com/cxrlos/ratatoist/compare/v0.7.0...v0.8.0) - 2026-12-01

### Added

- complete ratatoist 0.8.0 ([#107](https://github.com/cxrlos/ratatoist/pull/107))

## [0.7.0](https://github.com/cxrlos/ratatoist/compare/v0.6.0...v0.7.0) - 2026-11-24

### Added

- complete ratatoist 0.7.0 ([#94](https://github.com/cxrlos/ratatoist/pull/94))

## ratatoist-core 0.4.0 / ratatoist-tui 0.5.0 -- 2026-06-16

### Added

- Today view — sidebar entry below Inbox shows all tasks due today plus overdue tasks; navigate with `j`/`k` in Projects pane; `Space` in the Today task list toggles the Overdue section collapsed/expanded

## ratatoist-core 0.3.2 / ratatoist-tui 0.3.2 -- 2026-06-16

### Added

- Force full re-sync — `R` (Vim and Standard modes) discards local optimistic state and refetches everything from the server; a recovery path for a suspected sync-token desync

### Changed

- Minimum supported Rust version is now **1.88** (corrected from the previously claimed but unenforced 1.85; required by `ratatui` 0.30, `time`, and `darling`), now enforced by a dedicated CI job
- HTTP client gained a 30 s request timeout and 10 s connect timeout, so a stalled connection no longer wedges the background sync indefinitely
- Sync-token persistence is now an atomic write (temp file + rename), preventing a truncated `sync_state.json` if the process dies mid-save
- `Task` deserialization tolerates missing scalar fields (`content`, `description`, `child_order`, `priority`, `project_id`), so one drifted item no longer aborts the whole sync delta

### Fixed

- Failed command flush no longer silently drops the change — the optimistic mutation is reverted and an error is surfaced, instead of leaving the UI and server quietly diverged
- A racing background sync delta no longer clobbers a task being edited optimistically; the edit is preserved until its command resolves
- Comments and completed-tasks fetches now follow `next_cursor` across pages (capped at 50 with a truncation warning) instead of silently returning only the first page

### Internal

- Seeded the test suite: unit tests for sync-state round-trip / corrupt-fallback and the date-bucket math
- CI now runs an MSRV (1.88) job alongside fmt / clippy / build / test

### References

- PR #15: Phase 1 — sync correctness (command-loss revert, racing-delta guard, force-resync, pagination, resilient parsing)

## ratatoist-core 0.3.0 / ratatoist-tui 0.3.0 -- 2026-02-24

### Added

- Sync API transport — all reads and writes now go through `POST /api/v1/sync`; incremental delta sync with sync token persisted to `~/.config/ratatoist/sync_state.json`; exponential-backoff retry with jitter on 429
- Completed tasks — `f` cycles Active → Done → Both; Done/Both fetches from `GET /api/v1/tasks/completed` and caches per project
- StatsDock — interactive stats pane (overdue / today / week / P1–P4) with `Projects → Tasks → StatsDock` pane cycle; `h`/`l` scroll items, `Enter` applies filter, `Esc` clears
- Dynamic theming — 10 built-in Base16 themes (Rose Pine, Gruvbox Dark, Dracula, Nord, One Dark, Solarized Dark, Catppuccin Mocha, Tokyo Night, Monokai, Material Dark); custom themes via `~/.config/ratatoist/themes/*.json`; theme persisted across sessions
- Workspace and folder navigation — Projects pane renders full org tree with workspace headers, folders, and folder expand/collapse (`Space`)
- New-user onboarding — `--new-user` flag: guided token entry with live validation, optional shell alias setup written to rc file
- Optimistic mutations — complete, add, update, and comment operations apply locally immediately with revert snapshots on server error
- Settings pane expanded — mode toggle, theme picker, and idle timeout cycling (60 s → 30 min)
- WebSocket infrastructure — URL fetched from user endpoint; background task with exponential-backoff reconnect
- `SyncCommand` / `SyncResponse` types in `ratatoist-core::api::sync` for type-safe Sync API framing
- `Workspace` and `Folder` models; `CompletedRecord` and `CompletedTasksResponse` for completed tasks endpoint
- `--idle-forcer` debug flag adds 5 s idle timeout option for testing

### Changed

- `ratatoist-core` client stripped down to `sync()`, `get_user()`, `get_comments()`, and `get_completed_tasks()` — all CRUD previously done via REST now goes through Sync API commands
- Theme system rewritten from static Rose Pine constants to dynamic `Theme` struct loaded from Base16 JSON; all render functions receive `&Theme` at call time
- `App::new()` now accepts `idle_forcer` and `ephemeral` flags
- Task filter cycling (`f`) replaces the old single-state active-only view

### Fixed

- Task list scroll position clamped after completing a task when selected index would exceed new visible count

### References

- PR #8: StatsDock filtering, visual modifications
- PR #9: Sync API transport rewrite, WebSocket, real-time refresh

## ratatoist-core 0.1.0 / ratatoist-tui 0.1.0 -- 2026-02-21

### Added

- Cargo workspace with three crates: `ratatoist-core`, `ratatoist-tui`, `ratatoist-nvim` (placeholder)
- Async Todoist API v1 client with pagination and structured logging
- Config module: API token from env var or `~/.config/ratatoist/config.toml` with permission validation
- Dual input modes: Vim (Normal/Visual/Insert) and Standard (arrows/Enter)
- Project list with favorites pinned to top, auto-loading tasks on navigation
- Task hierarchy with foldable subtask trees (Space, za/zR/zM)
- Task detail pane with inline field editing and priority picker popup
- Multi-user comment threads with per-user colors, consecutive message collapsing, and attachment display
- Task operations: complete/uncomplete (x), quick-add (a) with multi-field form, star projects (s)
- Content parsing: extracts p1-p4 priority, natural language dates, structured dates (YYYY-MM-DD, DD/MM/YYYY, DD-MM-YYYY) with validation
- Overview dashboard with overdue/today/week counts and weekly progress bar
- Sort cycling: default/priority/due/created (o)
- Splash screen with ASCII art logo and terminal-adaptive progress bar
- Structured error system with context, suggestions, and dimmed popup background
- In-memory task cache with async background refresh via tokio channels
- Structured JSON logging to file with --debug flag
- Keybinding cheatsheet popup (?)
- Settings pane for mode toggle
- GitHub Actions CI (format, clippy, build, test) and release workflow

### Fixed

- Switched `reqwest` from `native-tls` to `rustls-tls` to remove OpenSSL system dependency (fixes Linux CI builds) -- PR #4
- Independent per-crate versioning with per-crate tags (`ratatoist-core-v0.1.0`, `ratatoist-tui-v0.1.0`) -- PR #3
- Unified release workflow: version bump, CI validation, build, GitHub Release, and crates.io publish in a single pipeline -- PR #2, #3
- Removed test examples and `.ai/` references from tracked files -- PR #2

### References

- PR #1: Initial scaffold, workspace restructure, release infrastructure
- PR #2: Workflow fixes, independent versioning
- PR #3: Switch to rustls-tls, retrigger v0.1.0 release
