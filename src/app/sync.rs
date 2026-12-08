//! Merging sync responses into [`State`], and optimistic writes with their
//! rollback.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use tracing::{error, info};

use super::failure::{ErrorKind, Failure, LoadError};
use super::state::{Pane, State, SyncHealth};
use super::store::{Store, Table};
use super::undo::UndoEntry;
use super::view::{cycles, parents};
use super::{Effect, activity, selection};
use crate::todoist::model::{Folder, Project, Reminder, Task, UserInfo};
use crate::todoist::sync::{SyncCommand, SyncCommandResult, SyncRequest, SyncResponse};
use crate::todoist::{ClientError, CompletedQuery};

/// What local state looked like before an optimistic write, so it can be
/// rolled back if Todoist rejects the command. Serde, so the cache keeps
/// it with its queued write.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OptimisticOp {
    TaskAdded {
        temp_id: String,
    },
    TaskUpdated {
        task_id: String,
        before: Box<crate::todoist::model::Task>,
    },
    CommentAdded {
        temp_id: String,
        task_id: String,
    },
    ProjectUpdated {
        project_id: String,
        before: Box<Project>,
    },
    /// A move of `task_id`, which took its open subtasks along: `before`
    /// holds each of them as it was, the moved task first.
    TasksMoved {
        task_id: String,
        before: Vec<Task>,
    },
    ReminderAdded {
        temp_id: String,
    },
    ReminderDeleted {
        before: Box<Reminder>,
    },
}

impl OptimisticOp {
    /// The tasks whose rows a pending sync delta must not overwrite.
    fn tasks(&self) -> Vec<&str> {
        match self {
            OptimisticOp::TaskUpdated { task_id, .. } => vec![task_id],
            OptimisticOp::TaskAdded { temp_id } => vec![temp_id],
            OptimisticOp::TasksMoved { before, .. } => {
                before.iter().map(|task| task.id.as_str()).collect()
            }
            OptimisticOp::CommentAdded { .. }
            | OptimisticOp::ProjectUpdated { .. }
            | OptimisticOp::ReminderAdded { .. }
            | OptimisticOp::ReminderDeleted { .. } => Vec::new(),
        }
    }

    /// Whether the write holds the row of the task `id`.
    fn holds(&self, id: &str) -> bool {
        self.tasks().contains(&id)
    }

    /// The tasks as they were before the write.
    fn snapshots(&self) -> &[Task] {
        match self {
            OptimisticOp::TaskUpdated { before, .. } => std::slice::from_ref(before),
            OptimisticOp::TasksMoved { before, .. } => before,
            _ => &[],
        }
    }

    fn snapshots_mut(&mut self) -> &mut [Task] {
        match self {
            OptimisticOp::TaskUpdated { before, .. } => std::slice::from_mut(before),
            OptimisticOp::TasksMoved { before, .. } => before,
            _ => &mut [],
        }
    }
}

/// What a full sync reads: at startup and on a forced re-sync.
const FULL_SYNC_RESOURCES: [&str; 12] = [
    "items",
    "projects",
    "sections",
    "labels",
    "filters",
    "notes",
    "collaborators",
    "workspaces",
    "folders",
    "reminders",
    "user",
    "user_plan_limits",
];

/// What an incremental sync reads.
const INCREMENTAL_SYNC_RESOURCES: [&str; 7] = [
    "items",
    "projects",
    "sections",
    "labels",
    "filters",
    "notes",
    "reminders",
];

/// The most commands one flush carries, as the Sync API allows.
pub(crate) const MAX_COMMANDS_PER_FLUSH: usize = 100;

/// How long after a merge the cache is written, so a burst of merges
/// writes it once.
pub const CACHE_DEBOUNCE: jiff::SignedDuration = jiff::SignedDuration::from_secs(2);

/// Everything, from sync token `*`.
pub(crate) fn full_sync_request() -> SyncRequest {
    startup_sync_request("*")
}

/// What the first sync reads: everything a full sync does, since
/// `sync_token`, which is `*` unless the cache painted the screen.
pub(crate) fn startup_sync_request(sync_token: &str) -> SyncRequest {
    SyncRequest {
        sync_token: sync_token.to_owned(),
        resource_types: FULL_SYNC_RESOURCES.map(String::from).to_vec(),
        commands: vec![],
    }
}

/// What changed since `sync_token`.
pub(crate) fn incremental_sync_request(sync_token: &str) -> SyncRequest {
    SyncRequest {
        sync_token: sync_token.to_owned(),
        resource_types: INCREMENTAL_SYNC_RESOURCES.map(String::from).to_vec(),
        commands: vec![],
    }
}

/// A flush of `commands`, which also reads what changed since
/// `sync_token`: the answer carries the changes made elsewhere and
/// Todoist's own version of each command's result, and its token is taken
/// as an incremental sync's is.
pub fn command_request(sync_token: &str, commands: Vec<SyncCommand>) -> SyncRequest {
    SyncRequest {
        commands,
        ..incremental_sync_request(sync_token)
    }
}

/// A random version 4 uuid, so a command never repeats one Todoist has seen.
pub(crate) fn new_uuid() -> String {
    let bits: u128 = rand::random();
    let bits = (bits & !(0xf << 76)) | (0x4 << 76);
    let bits = (bits & !(0x3 << 62)) | (0x2 << 62);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        bits >> 96,
        (bits >> 80) & 0xffff,
        (bits >> 64) & 0xffff,
        (bits >> 48) & 0xffff,
        bits & 0xffff_ffff_ffff
    )
}

impl State {
    /// Records `op` under the command's uuid and asks the runtime to send the
    /// command, alone: [`State::send_commands`] with one write.
    pub(crate) fn send_command(
        &mut self,
        command: SyncCommand,
        op: Option<OptimisticOp>,
        effects: &mut Vec<Effect>,
    ) {
        self.send_commands(vec![(command, op)], effects);
    }

    /// Records each write's `op` under its command's uuid and asks the
    /// runtime to send the commands in one flush. Every command names a
    /// different task: the rollback snapshots are absolute `before` values
    /// that do not compose when two edits of the same task share a flush.
    /// A rejected command rolls back only its own write; a flush that
    /// failed with an answer rolls back all of them, and one that never
    /// reached Todoist queues them. A new write to a task clears its
    /// failed mark.
    /// The undoable writes among them join the undo stack as one entry.
    pub(crate) fn send_commands(
        &mut self,
        writes: Vec<(SyncCommand, Option<OptimisticOp>)>,
        effects: &mut Vec<Effect>,
    ) {
        self.record_undo(&writes);
        self.send_unrecorded(writes, effects);
    }

    /// Sends `writes` in order, in flushes of at most
    /// [`MAX_COMMANDS_PER_FLUSH`] commands, each flush as
    /// [`State::send_unrecorded`] sends it: for writes to many tasks, one
    /// command per task. The undoable writes among all of them join the
    /// undo stack as one entry, so one `u` reverses the whole batch.
    pub(crate) fn send_batch(
        &mut self,
        writes: Vec<(SyncCommand, Option<OptimisticOp>)>,
        effects: &mut Vec<Effect>,
    ) {
        self.record_undo(&writes);
        self.send_in_flushes(writes, effects);
    }

    /// [`State::send_unrecorded`] in flushes of at most
    /// [`MAX_COMMANDS_PER_FLUSH`] commands, in order.
    pub(crate) fn send_in_flushes(
        &mut self,
        writes: Vec<(SyncCommand, Option<OptimisticOp>)>,
        effects: &mut Vec<Effect>,
    ) {
        let mut writes = writes.into_iter().peekable();
        while writes.peek().is_some() {
            let flush = writes.by_ref().take(MAX_COMMANDS_PER_FLUSH).collect();
            self.send_unrecorded(flush, effects);
        }
    }

    /// Pushes the undo entry of the undoable writes among `writes`, if any.
    fn record_undo(&mut self, writes: &[(SyncCommand, Option<OptimisticOp>)]) {
        let actions: Vec<String> = writes
            .iter()
            .map(|(command, op)| self.describe(command, op.as_ref()))
            .collect();
        let named: Vec<_> = writes
            .iter()
            .zip(&actions)
            .map(|((command, op), action)| (command, op.as_ref(), action.as_str()))
            .collect();
        if let Some(entry) = UndoEntry::of(self, &named) {
            self.undo_stack.push(entry);
        }
    }

    /// [`State::send_commands`] for writes that never join the undo stack:
    /// an undo's own. While writes queue ([`State::writes_queue`]) they
    /// join the queue instead of going out.
    pub(crate) fn send_unrecorded(
        &mut self,
        writes: Vec<(SyncCommand, Option<OptimisticOp>)>,
        effects: &mut Vec<Effect>,
    ) {
        debug_assert!(
            {
                let mut seen = HashSet::new();
                writes
                    .iter()
                    .filter_map(|(command, _)| command_task(command))
                    .all(|task| seen.insert(task))
            },
            "two commands of one flush name the same task"
        );
        let mut commands = Vec::with_capacity(writes.len());
        for (command, op) in writes {
            let action = self.describe(&command, op.as_ref());
            if let Some(task_id) = command_task(&command) {
                self.rolled_back.remove(task_id);
            }
            self.pending_actions.insert(command.uuid.clone(), action);
            if matches!(command.r#type.as_str(), "item_close" | "item_complete") {
                super::analytics::completion_sent(self, &command.uuid);
            }
            if let Some(op) = op {
                self.temp_id_pending.insert(command.uuid.clone(), op);
                self.pending_order.push(command.uuid.clone());
            }
            if self.track(&command) {
                commands.push(command);
            }
        }
        self.mark_cache_dirty();
        if !commands.is_empty() {
            effects.push(Effect::SendCommands(commands));
        }
    }

    /// Takes the write with `uuid` out of the pending ones, with the place
    /// it held among them, oldest first.
    pub(crate) fn take_pending(&mut self, uuid: &str) -> Option<(usize, OptimisticOp)> {
        let op = self.temp_id_pending.remove(uuid)?;
        let at = self.pending_order.iter().position(|u| u == uuid);
        if let Some(at) = at {
            self.pending_order.remove(at);
        }
        Some((at.unwrap_or(self.pending_order.len()), op))
    }

    /// The writes sent after the rolled-back `op`, to the same tasks or
    /// project, now start from `op`'s snapshots: `op` never happened.
    fn rebase_later_writes(&mut self, from: usize, op: &OptimisticOp) {
        for uuid in self.pending_order.iter().skip(from) {
            let Some(later) = self.temp_id_pending.get_mut(uuid) else {
                continue;
            };
            for before in later.snapshots_mut() {
                if let Some(snapshot) = op.snapshots().iter().find(|s| s.id == before.id) {
                    before.clone_from(snapshot);
                }
            }
            if let (
                OptimisticOp::ProjectUpdated { project_id, before },
                OptimisticOp::ProjectUpdated {
                    project_id: rolled_back,
                    before: snapshot,
                },
            ) = (later, op)
                && project_id == rolled_back
            {
                before.clone_from(snapshot);
            }
        }
    }

    /// The writes sent after the write `uuid`, to the same tasks, now
    /// start from its snapshot of `fields`: Todoist will not have those
    /// from it.
    fn rebase_fields(&mut self, uuid: &str, fields: &[String]) {
        let Some(op) = self.temp_id_pending.get(uuid).cloned() else {
            return;
        };
        let Some(from) = self.pending_order.iter().position(|u| u == uuid) else {
            return;
        };
        for later in self.pending_order.iter().skip(from + 1) {
            let Some(later) = self.temp_id_pending.get_mut(later) else {
                continue;
            };
            for before in later.snapshots_mut() {
                if let Some(snapshot) = op.snapshots().iter().find(|s| s.id == before.id) {
                    for field in fields {
                        copy_field(before, snapshot, field);
                    }
                }
            }
        }
    }

    /// Whether a command with `uuid` is still waiting for Todoist.
    pub fn is_pending(&self, uuid: &str) -> bool {
        self.temp_id_pending.contains_key(uuid)
    }

    pub(crate) fn synced(
        &mut self,
        result: Result<Box<SyncResponse>, ClientError>,
        effects: &mut Vec<Effect>,
    ) {
        let loading = std::mem::replace(&mut self.loading, false);
        let first_answer = !std::mem::replace(&mut self.sync_answered, true) || loading;
        let never_synced = self.last_sync_at.is_none();
        self.sync_health = match &result {
            Ok(_) => SyncHealth::Fine,
            Err(ClientError::Network(_)) => SyncHealth::Offline,
            Err(_) => SyncHealth::Failing,
        };
        match result {
            Ok(resp) => {
                if let Some(cached) = self.cache_user_id.take() {
                    match &resp.user {
                        Some(user) if user.id != cached => {
                            info!("the cache belongs to another user; full sync starting");
                            self.discard_cache(effects);
                            return;
                        }
                        Some(_) => {}
                        // Todoist does not promise the user in an
                        // incremental answer: ask for it once.
                        None => {
                            self.user_to_confirm = Some(cached);
                            effects.push(Effect::FetchUser);
                        }
                    }
                }
                // A big account's full sync may carry data generated a while
                // before; one incremental sync catches up.
                let dated = resp.full_sync && resp.full_sync_date_utc.is_some();
                self.apply_sync_delta(*resp, effects);
                if dated {
                    effects.push(Effect::Sync(incremental_sync_request(&self.sync_token)));
                }
                if never_synced {
                    effects.push(Effect::ForgetOldSyncState);
                }
                self.open_live(effects);
                // Another user's queue must not reach this account: it
                // waits for the user to be confirmed.
                if self.user_to_confirm.is_none() {
                    self.replay(effects);
                }
            }
            Err(e) if never_synced && ErrorKind::of(&e, &self.now) == ErrorKind::TokenRejected => {
                error!("todoist rejected the token");
                self.not_loaded(LoadError::TokenRejected);
            }
            Err(e) if first_answer => {
                self.report(Failure::from_client("load your tasks", &e, &self.now));
            }
            Err(e) => self.log_failure(Failure::from_client("sync with Todoist", &e, &self.now)),
        }
    }

    /// Opens the live connection once its URL is known, the first time.
    fn open_live(&mut self, effects: &mut Vec<Effect>) {
        if !self.live_opened
            && let Some(url) = self.websocket_url.clone()
        {
            self.live_opened = true;
            effects.push(Effect::OpenLive { url });
        }
    }

    /// The sync a poll, a live change or the end of idle asks for: what
    /// changed since the token, or everything the startup sync reads while
    /// no sync has brought the account and its user.
    pub(crate) fn background_sync_request(&self) -> SyncRequest {
        if self.sync_token == "*" || self.store.current_user_id.is_none() {
            startup_sync_request(&self.sync_token)
        } else {
            incremental_sync_request(&self.sync_token)
        }
    }

    pub(crate) fn apply_sync_delta(&mut self, mut resp: SyncResponse, effects: &mut Vec<Effect>) {
        let focused = self.selected_task().map(|task| task.id.clone());
        let full = resp.full_sync;
        let token = std::mem::take(&mut resp.sync_token);
        if let Some(user) = &resp.user {
            self.websocket_url = user.websocket_url.clone();
        }
        let ops = &self.temp_id_pending;
        let in_flight = |id: &str| !full && ops.values().any(|op| op.holds(id));
        let mut merged = self.store.merge(resp, in_flight);
        if let Some(before) = &merged.replaced_tasks {
            self.parked.clear();
            self.keep_writes_in_flight(before);
        }
        for task in std::mem::take(&mut merged.parked) {
            self.parked.insert(task.id.clone(), task);
        }
        if merged.projects {
            self.sort_projects();
        }
        if let Some(before) = &merged.replaced_tasks {
            self.keep_marks_of_unchanged_tasks(before);
            // A full sync carries every due date as Todoist parsed it, but
            // for a task still in flight.
            let ops = &self.temp_id_pending;
            self.pending_due
                .retain(|id, _| ops.values().any(|op| op.holds(id)));
        }
        for id in &merged.tasks {
            self.rolled_back.remove(id);
            self.pending_due.remove(id);
        }
        if let Some(task_id) = focused.as_ref()
            && merged.comments.contains(task_id)
            && let Some(updated) = self.store.comments_by_task.get(task_id)
        {
            self.comments = updated.clone();
        }
        self.report_cycles();
        selection::merged(self, full);

        self.take_sync_token(token);
        self.last_sync_at = Some(self.now.clone());
        self.keep_focus_on(focused, effects);
    }

    /// A full sync replaced the tasks, `before` being the old ones: each
    /// task with a write in flight keeps its local version, and what the
    /// sync brought for it is parked as a delta's would be, so a rejection
    /// lands the full sync's state rather than the older snapshot. A task
    /// the sync left out parks as deleted, unless it is one being added,
    /// which Todoist does not know yet.
    fn keep_writes_in_flight(&mut self, before: &Table<Task>) {
        let ops = &self.temp_id_pending;
        let held: HashSet<&str> = ops.values().flat_map(OptimisticOp::tasks).collect();
        for id in held {
            let Some(local) = before.by_id(id) else {
                continue;
            };
            let adding = ops
                .values()
                .any(|op| matches!(op, OptimisticOp::TaskAdded { temp_id } if temp_id == id));
            match self.store.tasks.by_id(id) {
                Some(incoming) => {
                    self.parked.insert(id.to_owned(), incoming.clone());
                }
                None if !adding => {
                    let mut gone = local.clone();
                    gone.is_deleted = true;
                    self.parked.insert(id.to_owned(), gone);
                }
                None => {}
            }
            self.store.apply_task(local.clone());
        }
    }

    /// Logs each loop in the parents of the tasks or of the projects that
    /// was not there after the last merge. The tasks and projects on it show
    /// at top level.
    fn report_cycles(&mut self) {
        let tasks = &self.store.tasks;
        let projects = &self.store.projects;
        let mut found: Vec<(String, String)> = Vec::new();
        for cycle in cycles(&parents(tasks, |task| task.parent_id.as_deref())) {
            let members: Vec<&str> = cycle
                .iter()
                .filter_map(|&at| tasks.get(at))
                .map(|task| task.id.as_str())
                .collect();
            if let Some(first) = cycle.first().and_then(|&at| tasks.get(at)) {
                found.push((
                    members.join(","),
                    format!("show \"{}\" under its parent task", first.content),
                ));
            }
        }
        for cycle in cycles(&parents(projects, |project| project.parent_id.as_deref())) {
            let members: Vec<&str> = cycle
                .iter()
                .filter_map(|&at| projects.get(at))
                .map(|project| project.id.as_str())
                .collect();
            if let Some(first) = cycle.first().and_then(|&at| projects.get(at)) {
                found.push((
                    members.join(","),
                    format!("show project \"{}\" under its parent", first.name),
                ));
            }
        }
        let now: HashSet<String> = found.iter().map(|(members, _)| members.clone()).collect();
        for (members, action) in found {
            if !self.reported_cycles.contains(&members) {
                let message = format!("the parents of {members} loop back to each other");
                self.log_failure(Failure::new(
                    ErrorKind::ParentCycle,
                    action,
                    message,
                    &self.now,
                ));
            }
        }
        self.reported_cycles = now;
    }

    /// Focuses the task `focused` again when it is still visible, else the
    /// nearest row. When the detail shows and now shows another task, its
    /// comments load as opening it would.
    pub(crate) fn keep_focus_on(&mut self, focused: Option<String>, effects: &mut Vec<Effect>) {
        let position = focused.as_ref().and_then(|id| self.task_row(id));
        match position {
            Some(position) => self.selected_task = position,
            None => self.clamp_selected_task(),
        }
        let detail_shows = self.shows_panes() || self.active_pane == Pane::Detail;
        let now = self.selected_task().map(|task| task.id.clone());
        if !detail_shows || focused.is_none() || now == focused {
            return;
        }
        let Some(task_id) = now else {
            return;
        };
        self.detail_scroll = 0;
        match self.store.comments_by_task.get(&task_id) {
            Some(cached) => self.comments = cached.clone(),
            None => self.comments.clear(),
        }
        self.fetch_comments(task_id, effects);
    }

    fn take_sync_token(&mut self, token: String) {
        if !token.is_empty() {
            self.sync_token = token;
        }
        self.mark_cache_dirty();
    }

    pub(crate) fn mark_cache_dirty(&mut self) {
        self.cache_dirty_since
            .get_or_insert_with(|| self.now.timestamp());
    }

    /// Shows what the cache holds at once, before the first sync answers;
    /// that sync then asks only for what changed since `sync_token`, and
    /// is checked against `user_id`.
    pub fn paint_from_cache(&mut self, store: Store, sync_token: String, user_id: String) {
        self.store = store;
        self.sync_token = sync_token;
        self.cache_user_id = Some(user_id);
        self.loading = false;
    }

    /// Drops what the cache painted, which belongs to another user, and
    /// reads everything again behind the loading screen.
    fn discard_cache(&mut self, effects: &mut Vec<Effect>) {
        self.store = Store::default();
        self.comments.clear();
        self.completed_cache.clear();
        self.oldest_completed.clear();
        self.analytics = super::AnalyticsState::default();
        self.rolled_back.clear();
        self.pending_due.clear();
        self.drop_unanswered();
        self.undo_stack.clear();
        activity::clear(self);
        selection::clear(self);
        super::triage::clear(self);
        self.loading = true;
        self.selected_task = 0;
        let request = full_sync_request();
        self.sync_token = request.sync_token.clone();
        self.mark_cache_dirty();
        effects.push(Effect::Sync(request));
    }

    /// The cache write due by `now`: once [`CACHE_DEBOUNCE`] has passed
    /// since a merge or a write changed the store. A command Todoist has
    /// not answered goes in with it, to be sent again on the next start.
    pub(crate) fn cache_save_due(&mut self, now: jiff::Timestamp) -> Option<Effect> {
        let since = self.cache_dirty_since?;
        if now.duration_since(since) < CACHE_DEBOUNCE {
            return None;
        }
        let save = self.unsaved_cache();
        if save.is_some() {
            self.cache_dirty_since = None;
        }
        save
    }

    /// The cache write the store still needs, whatever the debounce says:
    /// the runtime asks when the app stops.
    pub fn unsaved_cache(&self) -> Option<Effect> {
        self.cache_dirty_since
            .is_some()
            .then_some(Effect::SaveCache)
    }

    /// The answer to [`Effect::FetchUser`], asked when the first sync that
    /// succeeded from the cache came back without the user: the same check
    /// as that answer would have had, then the live connection from its
    /// URL. A failure is only logged, and the cached data and syncing carry
    /// on; the next sync that succeeds asks again.
    pub(crate) fn user_fetched(
        &mut self,
        result: Result<UserInfo, ClientError>,
        effects: &mut Vec<Effect>,
    ) {
        let cached = self.user_to_confirm.take();
        let user = match result {
            Ok(user) => user,
            Err(e) => {
                self.log_failure(Failure::from_client(
                    "check who is signed in",
                    &e,
                    &self.now,
                ));
                // The next sync that succeeds asks again.
                if self.cache_user_id.is_none() {
                    self.cache_user_id = cached;
                }
                return;
            }
        };
        if cached.is_some_and(|cached| cached != user.id) {
            info!("the cache belongs to another user; full sync starting");
            self.discard_cache(effects);
            return;
        }
        if user.lang.is_some() {
            self.store.user_lang = user.lang;
        }
        self.websocket_url = user.websocket_url;
        self.open_live(effects);
        self.replay(effects);
    }

    pub(crate) fn clamp_selected_task(&mut self) {
        let visible_len = self.visible_tasks().len();
        if visible_len == 0 {
            self.selected_task = 0;
        } else if self.selected_task >= visible_len {
            self.selected_task = visible_len - 1;
        }
    }

    pub(crate) fn commands_sent(
        &mut self,
        uuids: &[String],
        result: Result<Box<SyncResponse>, ClientError>,
        effects: &mut Vec<Effect>,
    ) {
        match result {
            Ok(resp) => {
                for uuid in uuids {
                    if matches!(resp.sync_status.get(uuid), Some(SyncCommandResult::Ok(_))) {
                        self.supersede_older(uuid);
                    }
                }
                for uuid in uuids {
                    self.answered(uuid);
                }
                self.command_results(*resp, effects);
                // The flush reached Todoist, so the queue can follow it.
                if self.sync_health == SyncHealth::Offline {
                    self.sync_health = SyncHealth::Fine;
                }
                self.replay(effects);
            }
            Err(ClientError::Network(message)) => self.commands_queued(uuids, &message),
            Err(e) => {
                for uuid in uuids {
                    self.answered(uuid);
                }
                self.command_failed(uuids, &e);
            }
        }
    }

    /// The flush carrying `uuids` never reached Todoist: its writes stay
    /// applied and queued, and the writes after them queue too until a
    /// sync succeeds. Each is logged, not shown: the indicator says so.
    fn commands_queued(&mut self, uuids: &[String], message: &str) {
        self.sync_health = SyncHealth::Offline;
        self.requeue(uuids);
        let error = ClientError::Network(message.to_owned());
        for uuid in uuids {
            let action = self
                .pending_actions
                .get(uuid)
                .cloned()
                .unwrap_or_else(|| "send a change".to_owned());
            self.log_failure(Failure::from_client(action, &error, &self.now));
        }
    }

    /// Settles each command in `resp` (a rejected one rolls back) and maps
    /// the temp ids before merging the delta the answer carries, so the
    /// delta lands on the tasks those commands no longer hold.
    fn command_results(&mut self, mut resp: SyncResponse, effects: &mut Vec<Effect>) {
        let mut refresh_comments_for: Option<String> = None;
        let mut rejected = Vec::new();
        let statuses = std::mem::take(&mut resp.sync_status);
        for (uuid, status) in &statuses {
            let action = self.pending_actions.remove(uuid);
            let accepted = matches!(status, SyncCommandResult::Ok(_));
            super::analytics::settled(self, uuid, accepted);
            match status {
                SyncCommandResult::Err(error) => {
                    let action = action.unwrap_or_else(|| "send a change".to_owned());
                    rejected.push((
                        uuid.clone(),
                        Failure::from_command(action, error, &self.now),
                    ));
                }
                SyncCommandResult::Ok(_) => {
                    let Some((_, op)) = self.take_pending(uuid) else {
                        continue;
                    };
                    self.undo_accepted(uuid, &op);
                    if let OptimisticOp::CommentAdded { task_id, .. } = &op {
                        let current = self.selected_task().map(|t| t.id.clone());
                        if current.as_deref() == Some(task_id.as_str()) {
                            refresh_comments_for = Some(task_id.clone());
                        }
                    }
                    for task_id in op.tasks() {
                        self.release_parked(task_id);
                    }
                }
            }
        }
        for (uuid, failure) in rejected {
            self.roll_back(&uuid, &failure);
            self.report(failure);
        }
        for (temp_id, real_id) in std::mem::take(&mut resp.temp_id_mapping) {
            self.apply_temp_id_mapping(&temp_id, &real_id);
        }
        self.apply_sync_delta(resp, effects);
        super::reminders::relist(self);
        if let Some(tid) = refresh_comments_for {
            self.fetch_comments(tid, effects);
        }
    }

    /// The flush carrying `uuids` failed with `error`: each of its writes
    /// rolls back and becomes the notice and a log entry.
    fn command_failed(&mut self, uuids: &[String], error: &ClientError) {
        self.mark_cache_dirty();
        let mut failures = Vec::new();
        for uuid in uuids {
            super::analytics::settled(self, uuid, false);
            let action = self
                .pending_actions
                .remove(uuid)
                .unwrap_or_else(|| "send a change".to_owned());
            let failure = Failure::from_client(action, error, &self.now);
            self.roll_back(uuid, &failure);
            failures.push(failure);
        }
        if failures.is_empty() {
            failures.push(Failure::from_client("send a change", error, &self.now));
        }
        for failure in failures {
            self.report(failure);
        }
        super::reminders::relist(self);
    }

    /// Restores what the write with `uuid` changed, and marks its task or
    /// project with `failure`. A state parked for the task while the write
    /// was in flight is newer than the snapshot, so it wins.
    fn roll_back(&mut self, uuid: &str, failure: &Failure) {
        self.undo_dropped(uuid);
        let Some((at, op)) = self.take_pending(uuid) else {
            return;
        };
        self.rebase_later_writes(at, &op);
        if let OptimisticOp::ProjectUpdated { project_id, .. } = &op {
            self.rolled_back_projects
                .insert(project_id.clone(), failure.clone());
        }
        let parked_for: Vec<String> = op.tasks().into_iter().map(str::to_owned).collect();
        if let Some(task_id) = self.roll_back_optimistic(op) {
            self.pending_due.remove(&task_id);
            self.rolled_back.insert(task_id, failure.clone());
        }
        for task_id in parked_for {
            self.release_parked(&task_id);
        }
    }

    /// The queued write `uuid` has nothing left to send: newer writes
    /// Todoist accepted set all of it. It settles as an accepted write
    /// does, with no failure, and leaves the undo stack.
    fn superseded(&mut self, uuid: &str) {
        self.answered(uuid);
        self.pending_actions.remove(uuid);
        super::analytics::settled(self, uuid, false);
        self.undo_dropped(uuid);
        if let Some((_, op)) = self.take_pending(uuid) {
            for task_id in op.tasks() {
                self.release_parked(task_id);
            }
        }
    }

    /// Applies the state an incremental sync parked for `task_id`, once no
    /// write to it is in flight.
    fn release_parked(&mut self, task_id: &str) {
        if self.temp_id_pending.values().any(|op| op.holds(task_id)) {
            return;
        }
        if let Some(task) = self.parked.remove(task_id) {
            self.pending_due.remove(task_id);
            self.store.apply_task(task);
        }
    }

    /// The command as the log names it, such as `complete "Buy oat milk"`,
    /// from the task or project as it was before `op` changed it.
    fn describe(&self, command: &SyncCommand, op: Option<&OptimisticOp>) -> String {
        let quoted = |name: &str| format!("\"{name}\"");
        if command.r#type == "project_update" {
            let name = match op {
                Some(OptimisticOp::ProjectUpdated { before, .. }) => Some(before.name.clone()),
                _ => command
                    .args
                    .get("id")
                    .and_then(|id| id.as_str())
                    .and_then(|id| self.store.projects.by_id(id))
                    .map(|p| p.name.clone()),
            };
            return name.map_or_else(
                || "edit a project".to_owned(),
                |name| format!("edit project {}", quoted(&name)),
            );
        }
        let verb = match command.r#type.as_str() {
            "item_close" | "item_complete" => "complete",
            "item_reopen" | "item_uncomplete" | "item_update_date_complete" => "reopen",
            "item_update" => "edit",
            "item_delete" => "delete",
            "item_move" => "move",
            "note_add" => "comment on",
            "reminder_add" => "add a reminder to",
            "reminder_delete" => "remove a reminder from",
            other => return other.replace('_', " "),
        };
        let task_id = match op {
            Some(OptimisticOp::ReminderDeleted { before }) => Some(before.item_id.as_str()),
            _ => command_task(command),
        };
        let content = match op {
            Some(OptimisticOp::TaskUpdated { before, .. }) => Some(before.content.clone()),
            Some(OptimisticOp::TasksMoved { before, .. }) => {
                before.first().map(|task| task.content.clone())
            }
            _ => task_id
                .and_then(|id| self.store.tasks.by_id(id))
                .map(|t| t.content.clone()),
        };
        match content {
            Some(content) => format!("{verb} {}", quoted(&content)),
            None => format!("{verb} a task"),
        }
    }

    /// Gives the comment or reminder under `temp_id` its real id: only
    /// `note_add` and `reminder_add` create one under a temp id (quick add
    /// is settled by its own answer).
    fn apply_temp_id_mapping(&mut self, temp_id: &str, real_id: &str) {
        let reminders = &mut self.store.reminders;
        if reminders.by_id(temp_id).is_some() {
            if reminders.by_id(real_id).is_some() {
                reminders.retain(|reminder| reminder.id != temp_id);
            } else {
                reminders.rekey(temp_id, real_id, |reminder, id| {
                    id.clone_into(&mut reminder.id)
                });
            }
        }
        for c in &mut self.comments {
            if c.id == temp_id {
                c.id = real_id.to_string();
            }
        }
    }

    /// Rolls back `op`; the task whose row it changed, if it still has one.
    fn roll_back_optimistic(&mut self, op: OptimisticOp) -> Option<String> {
        match op {
            OptimisticOp::TaskAdded { temp_id } => {
                self.store.tasks.retain(|t| t.id != temp_id);
                None
            }
            OptimisticOp::TaskUpdated { task_id, before } => {
                if let Some(t) = self.store.tasks.by_id_mut(&task_id) {
                    *t = *before;
                }
                Some(task_id)
            }
            OptimisticOp::TasksMoved { task_id, before } => {
                for snapshot in before {
                    if let Some(t) = self.store.tasks.by_id_mut(&snapshot.id) {
                        *t = snapshot;
                    }
                }
                Some(task_id)
            }
            OptimisticOp::CommentAdded { temp_id, task_id } => {
                let current = self.selected_task().map(|t| t.id.clone());
                if current.as_deref() == Some(&task_id) {
                    self.comments.retain(|c| c.id != temp_id);
                }
                Some(task_id)
            }
            OptimisticOp::ProjectUpdated { project_id, before } => {
                if let Some(p) = self.store.projects.by_id_mut(&project_id) {
                    *p = *before;
                }
                self.sort_projects();
                None
            }
            OptimisticOp::ReminderAdded { temp_id } => self
                .store
                .reminders
                .remove(&temp_id)
                .map(|reminder| reminder.item_id),
            OptimisticOp::ReminderDeleted { before } => {
                let task_id = before.item_id.clone();
                self.store.reminders.upsert(*before);
                Some(task_id)
            }
        }
    }

    /// Drops the failed mark of every task a full sync changed or removed,
    /// comparing each task with its copy in `before`.
    fn keep_marks_of_unchanged_tasks(&mut self, before: &Table<Task>) {
        let tasks = &self.store.tasks;
        self.rolled_back.retain(|id, _| {
            let old = before.by_id(id);
            let new = tasks.by_id(id);
            match (old, new) {
                (Some(old), Some(new)) => {
                    serde_json::to_value(old).ok() == serde_json::to_value(new).ok()
                }
                _ => false,
            }
        });
    }

    /// Recovery path for a suspected desync: abandon any in-flight optimistic
    /// state and read everything the startup sync reads. Dropping
    /// `temp_id_pending` is deliberate: the incoming full sync replaces the
    /// task list wholesale, so a late command result must not revert against it.
    pub(crate) fn force_full_resync(&mut self, effects: &mut Vec<Effect>) {
        self.drop_unanswered();
        self.undo_stack.clear();
        activity::clear(self);
        selection::clear(self);
        super::triage::clear(self);
        let request = full_sync_request();
        self.sync_token = request.sync_token.clone();
        // Written with token `*`, the cache is deleted: what it holds may be
        // what `R` was pressed to get rid of.
        self.mark_cache_dirty();
        effects.push(Effect::Sync(request));
    }

    pub(crate) fn fetch_comments(&mut self, task_id: String, effects: &mut Vec<Effect>) {
        self.comments_fetch_seq += 1;
        effects.push(Effect::FetchComments {
            task_id,
            fetch_seq: self.comments_fetch_seq,
        });
    }

    pub(crate) fn comments_loaded(
        &mut self,
        task_id: String,
        fetch_seq: u64,
        result: Result<Vec<crate::todoist::model::Comment>, ClientError>,
    ) {
        match result {
            Ok(c) => {
                let count = i32::try_from(c.len()).unwrap_or(i32::MAX);
                if let Some(t) = self.store.tasks.by_id_mut(&task_id) {
                    t.note_count = Some(count);
                }
                self.store
                    .comments_by_task
                    .insert(task_id.clone(), c.clone());
                let current_tid = self.selected_task().map(|t| t.id.clone());
                if current_tid.as_deref() == Some(&task_id) && fetch_seq == self.comments_fetch_seq
                {
                    self.comments = c;
                }
            }
            Err(e) => {
                let action = match self.store.tasks.by_id(&task_id) {
                    Some(task) => format!("load the comments on \"{}\"", task.content),
                    None => "load comments".to_owned(),
                };
                self.log_failure(Failure::from_client(action, &e, &self.now));
            }
        }
    }

    /// Adds the tasks of one window to the project's completed tasks, and
    /// says how far back they go when the window is an older one.
    pub(crate) fn completed_loaded(
        &mut self,
        query: CompletedQuery,
        result: Result<Vec<crate::todoist::model::Task>, ClientError>,
    ) {
        if query.project_id.is_none() {
            return super::analytics::history_loaded(self, query.window, result);
        }
        match result {
            Ok(loaded) => {
                let pid = query.project_id.unwrap_or_default();
                let tasks = self.completed_cache.entry(pid.clone()).or_default();
                for task in loaded {
                    if !tasks.iter().any(|t| t.id == task.id) {
                        tasks.push(task);
                    }
                }
                let oldest = self.oldest_completed.entry(pid).or_insert(query.window);
                if query.window.since < oldest.since {
                    *oldest = query.window;
                    self.notice = Some(format!(
                        "Completed tasks loaded back to {}",
                        query.window.since
                    ));
                }
            }
            Err(e) => {
                self.log_failure(Failure::from_client("load completed tasks", &e, &self.now));
            }
        }
    }

    pub(crate) fn sort_projects(&mut self) {
        let selected_id = self
            .store
            .projects
            .get(self.selected_project)
            .map(|p| p.id.clone());
        let source = self.store.projects.to_vec();
        let mut ordered: Vec<Project> = Vec::with_capacity(source.len());

        let personal: Vec<Project> = source
            .iter()
            .filter(|p| p.workspace_id.is_none())
            .cloned()
            .collect();
        collect_project_subtree(None, &personal, &mut ordered);

        for ws in &self.store.workspaces {
            let ws_projects: Vec<Project> = source
                .iter()
                .filter(|p| p.workspace_id.as_deref() == Some(ws.id.as_str()))
                .cloned()
                .collect();
            if ws_projects.is_empty() {
                continue;
            }

            let no_folder: Vec<Project> = ws_projects
                .iter()
                .filter(|p| p.folder_id.is_none())
                .cloned()
                .collect();
            collect_project_subtree(None, &no_folder, &mut ordered);

            let mut ws_folders: Vec<&Folder> = self
                .store
                .folders
                .iter()
                .filter(|f| f.workspace_id == ws.id)
                .collect();
            ws_folders.sort_by_key(|f| f.child_order);

            for folder in ws_folders {
                let in_folder: Vec<Project> = ws_projects
                    .iter()
                    .filter(|p| p.folder_id.as_deref() == Some(folder.id.as_str()))
                    .cloned()
                    .collect();
                collect_project_subtree(None, &in_folder, &mut ordered);
            }
        }

        let ordered_ids: HashSet<String> = ordered.iter().map(|p| p.id.clone()).collect();
        for p in &source {
            if !ordered_ids.contains(&p.id) {
                ordered.push(p.clone());
            }
        }

        self.store.projects.replace_all(ordered);
        if let Some(id) = selected_id
            && let Some(pos) = self.store.projects.iter().position(|p| p.id == id)
        {
            self.selected_project = pos;
        }
    }
}

/// Moves the entry under `from` to `to`.
/// The task `command` writes to, if it names one.
fn command_task(command: &SyncCommand) -> Option<&str> {
    let args = &command.args;
    args.get("item_id")
        .or_else(|| args.get("id"))
        .and_then(serde_json::Value::as_str)
}

/// Sets the task `field` of `to` to its value in `from`.
fn copy_field(to: &mut Task, from: &Task, field: &str) {
    match field {
        "content" => to.content.clone_from(&from.content),
        "description" => to.description.clone_from(&from.description),
        "priority" => to.priority = from.priority,
        "labels" => to.labels.clone_from(&from.labels),
        "due" => to.due.clone_from(&from.due),
        "deadline" => to.deadline.clone_from(&from.deadline),
        "duration" => to.duration.clone_from(&from.duration),
        "checked" => to.checked = from.checked,
        "project_id" => to.project_id.clone_from(&from.project_id),
        "section_id" => to.section_id.clone_from(&from.section_id),
        "parent_id" => to.parent_id.clone_from(&from.parent_id),
        "child_order" => to.child_order = from.child_order,
        _ => {}
    }
}

fn collect_project_subtree(parent_id: Option<&str>, all: &[Project], out: &mut Vec<Project>) {
    let mut children: Vec<&Project> = all
        .iter()
        .filter(|p| p.parent_id.as_deref() == parent_id)
        .collect();
    children.sort_by(|a, b| {
        let a_pin = a.is_inbox() || a.is_favorite;
        let b_pin = b.is_inbox() || b.is_favorite;
        b_pin.cmp(&a_pin).then(a.child_order.cmp(&b.child_order))
    });
    for child in children {
        out.push(child.clone());
        collect_project_subtree(Some(&child.id), all, out);
    }
}

mod queue;

pub use queue::QueuedWrite;
pub(crate) use queue::Unanswered;

#[cfg(test)]
mod interleavings;

#[cfg(test)]
mod tests {
    use super::{command_request, full_sync_request, incremental_sync_request, new_uuid};
    use crate::todoist::sync::SyncCommand;

    #[test]
    fn a_flush_reads_what_changed_since_the_token_with_its_commands() {
        let command = SyncCommand {
            r#type: "item_close".to_owned(),
            temp_id: None,
            uuid: new_uuid(),
            args: serde_json::json!({ "id": "t-1" }),
        };

        let request = command_request("token-7", vec![command.clone()]);

        assert_eq!(request.sync_token, "token-7");
        assert_eq!(
            request.resource_types,
            incremental_sync_request("token-7").resource_types
        );
        assert_eq!(request.commands, [command]);
    }

    #[test]
    fn every_sync_reads_reminders() {
        let reads = |types: Vec<String>| types.iter().any(|t| t == "reminders");

        assert!(reads(full_sync_request().resource_types));
        assert!(reads(incremental_sync_request("token").resource_types));
    }

    #[test]
    fn only_the_full_and_startup_syncs_read_the_plan_limits() {
        let reads = |types: Vec<String>| types.iter().any(|t| t == "user_plan_limits");

        assert!(reads(full_sync_request().resource_types));
        assert!(reads(super::startup_sync_request("token").resource_types));
        assert!(!reads(incremental_sync_request("token").resource_types));
    }

    #[test]
    fn uuids_are_version_4_and_differ() {
        let a = new_uuid();
        let b = new_uuid();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
    }
}
