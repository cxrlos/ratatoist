//! The commands Todoist has not answered: those sent and waiting, and the
//! queued writes kept while Todoist cannot be reached, replayed in order
//! with their own uuids once a sync succeeds (ADR 0007).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{MAX_COMMANDS_PER_FLUSH, OptimisticOp, command_task};
use crate::app::Effect;
use crate::app::state::{State, SyncHealth};
use crate::todoist::model::Task;
use crate::todoist::sync::SyncCommand;

/// A command Todoist has not answered, and where it is.
#[derive(Debug, Clone)]
pub(crate) struct Unanswered {
    pub(crate) command: SyncCommand,
    pub(crate) stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Sent once and waiting for its answer.
    Sent,
    /// Kept until a sync succeeds: its flush could not reach Todoist, or
    /// it was written while Todoist could not be reached.
    Queued,
    /// Queued, then sent again and waiting for its answer.
    Replaying,
}

/// A command Todoist has not answered, as the cache keeps it: with its
/// rollback snapshot and what it does, so the next start shows it applied
/// and sends it again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedWrite {
    pub command: SyncCommand,
    pub op: Option<OptimisticOp>,
    /// What it does, as `complete "Buy oat milk"`.
    pub action: String,
}

impl State {
    /// Whether a new write joins the queue instead of going out: the last
    /// sync or flush could not reach Todoist, or older writes are queued
    /// and must go first.
    pub(crate) fn writes_queue(&self) -> bool {
        self.sync_health == SyncHealth::Offline || self.has_queued_writes()
    }

    /// Whether writes wait in the queue for a sync to succeed.
    pub fn has_queued_writes(&self) -> bool {
        self.unanswered.iter().any(|u| u.stage == Stage::Queued)
    }

    /// How many queued writes Todoist has not answered: those waiting and
    /// those replayed and in flight.
    pub fn queued_count(&self) -> usize {
        self.unanswered
            .iter()
            .filter(|u| u.stage != Stage::Sent)
            .count()
    }

    /// Records `command` as unanswered; whether it goes out now.
    pub(super) fn track(&mut self, command: &SyncCommand) -> bool {
        let stage = if self.writes_queue() {
            Stage::Queued
        } else {
            Stage::Sent
        };
        self.unanswered.push(Unanswered {
            command: command.clone(),
            stage,
        });
        stage == Stage::Sent
    }

    /// Todoist answered the command `uuid`.
    pub(super) fn answered(&mut self, uuid: &str) {
        self.unanswered.retain(|u| u.command.uuid != uuid);
    }

    /// The flush carrying `uuids` never reached Todoist: its writes stay
    /// applied and wait in the queue, where they were.
    pub(super) fn requeue(&mut self, uuids: &[String]) {
        for unanswered in &mut self.unanswered {
            if uuids.contains(&unanswered.command.uuid) {
                unanswered.stage = Stage::Queued;
            }
        }
        self.mark_cache_dirty();
    }

    /// Sends the queue again, oldest first, with the same uuids, in flushes
    /// of at most [`MAX_COMMANDS_PER_FLUSH`] commands that never name one
    /// task twice: a task written twice goes in two flushes, in order.
    /// First each queued write drops what a newer write to its task, queued
    /// or in flight, sets, and one left with nothing to send settles:
    /// Todoist applies a uuid once, so a newer write that landed before its
    /// answer was lost would not land again over the older one.
    pub(crate) fn replay(&mut self, effects: &mut Vec<Effect>) {
        for at in 0..self.unanswered.len() {
            let Some((write, later)) = self.unanswered.get(at..).and_then(<[_]>::split_first)
            else {
                break;
            };
            if write.stage != Stage::Queued {
                continue;
            }
            let newer: Vec<SyncCommand> = later.iter().map(|later| later.command.clone()).collect();
            for newer in &newer {
                self.supersede(at, newer);
            }
        }
        self.settle_superseded();
        let mut queued = Vec::new();
        for unanswered in &mut self.unanswered {
            if unanswered.stage == Stage::Queued {
                unanswered.stage = Stage::Replaying;
                queued.push(unanswered.command.clone());
            }
        }
        effects.extend(flushes(queued).into_iter().map(Effect::SendCommands));
    }

    /// Todoist accepted the command `uuid`: each queued write before it to
    /// the same task drops what it set, so a lost older write never lands
    /// after it.
    pub(super) fn supersede_older(&mut self, uuid: &str) {
        let Some((at, newer)) = self
            .unanswered
            .iter()
            .enumerate()
            .find(|(_, u)| u.command.uuid == uuid)
            .map(|(at, u)| (at, u.command.clone()))
        else {
            return;
        };
        for older in 0..at {
            if self
                .unanswered
                .get(older)
                .is_some_and(|u| u.stage == Stage::Queued)
            {
                self.supersede(older, &newer);
            }
        }
        self.settle_superseded();
    }

    /// Drops from the queued write at `at` what `newer`, a later command,
    /// sets when both name one task. The writes after it then roll back to
    /// its snapshot of those fields, as Todoist will not have them from it.
    fn supersede(&mut self, at: usize, newer: &SyncCommand) {
        let Some(older) = self.unanswered.get_mut(at).map(|u| &mut u.command) else {
            return;
        };
        if command_task(older).is_none() || command_task(older) != command_task(newer) {
            return;
        }
        let fields = drop_superseded(older, newer);
        if fields.is_empty() {
            return;
        }
        let uuid = older.uuid.clone();
        self.rebase_fields(&uuid, &fields);
        self.mark_cache_dirty();
    }

    /// Settles every queued write left with nothing to send.
    fn settle_superseded(&mut self) {
        let empty: Vec<String> = self
            .unanswered
            .iter()
            .filter(|u| u.stage == Stage::Queued && sends_nothing(&u.command))
            .map(|u| u.command.uuid.clone())
            .collect();
        for uuid in empty {
            self.superseded(&uuid);
        }
    }

    /// Every command Todoist has not answered, oldest first, as the cache
    /// keeps it.
    pub(crate) fn queued_writes(&self) -> Vec<QueuedWrite> {
        self.unanswered
            .iter()
            .map(|u| QueuedWrite {
                command: u.command.clone(),
                op: self.temp_id_pending.get(&u.command.uuid).cloned(),
                action: self
                    .pending_actions
                    .get(&u.command.uuid)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// Takes back the writes the cache kept, applied in the store it
    /// painted, and what syncs parked for their tasks; they wait in the
    /// queue for the first sync that succeeds. As when they were made, a
    /// completion is noted for the Analytics screen, and a typed due string
    /// or a recurring completion shows as pending until Todoist answers.
    pub fn restore_queue(&mut self, queue: Vec<QueuedWrite>, parked: Vec<Task>) {
        for write in queue {
            let uuid = write.command.uuid.clone();
            self.restore_pending(&write);
            self.pending_actions.insert(uuid.clone(), write.action);
            if let Some(op) = write.op {
                self.temp_id_pending.insert(uuid.clone(), op);
                self.pending_order.push(uuid);
            }
            self.unanswered.push(Unanswered {
                command: write.command,
                stage: Stage::Queued,
            });
        }
        for task in parked {
            self.parked.insert(task.id.clone(), task);
        }
    }

    /// What sending `write` noted beside its command: a completion for the
    /// Analytics screen, and the due a task shows until Todoist answers.
    fn restore_pending(&mut self, write: &QueuedWrite) {
        let command = &write.command;
        if matches!(command.r#type.as_str(), "item_close" | "item_complete") {
            crate::app::analytics::completion_sent(self, &command.uuid);
        }
        let Some(task_id) = command_task(command) else {
            return;
        };
        let due = match command.r#type.as_str() {
            "item_update" => command
                .args
                .get("due_string")
                .and_then(|due| due.as_str())
                .map(str::to_owned),
            "item_complete" => match &write.op {
                Some(OptimisticOp::TaskUpdated { before, .. }) => before
                    .due
                    .as_ref()
                    .filter(|due| due.is_recurring)
                    .map(|due| due.string.clone().unwrap_or_else(|| due.date.clone())),
                _ => None,
            },
            _ => None,
        };
        if let Some(due) = due {
            self.pending_due.insert(task_id.to_owned(), due);
        }
    }

    /// Forgets every command Todoist has not answered.
    pub(super) fn drop_unanswered(&mut self) {
        self.unanswered.clear();
        self.temp_id_pending.clear();
        self.pending_order.clear();
        self.pending_actions.clear();
        self.parked.clear();
    }
}

/// Completing, reopening: what a later one of these sets replaces. A
/// recurring task's `item_complete` advances its series instead, so it is
/// never left out.
const COMPLETION: [&str; 3] = ["item_close", "item_reopen", "item_uncomplete"];

/// The fields of a task a move sets, of it and its subtasks.
const PLACE: [&str; 4] = ["project_id", "section_id", "parent_id", "child_order"];

/// Drops from `older` what `newer`, a later command to the same task,
/// sets; the task fields dropped. A move or a completion state replaced
/// whole leaves `older` sending nothing.
fn drop_superseded(older: &mut SyncCommand, newer: &SyncCommand) -> Vec<String> {
    if sends_nothing(older) {
        return Vec::new();
    }
    match (older.r#type.as_str(), newer.r#type.as_str()) {
        ("item_update", "item_update") => {
            let set: HashSet<&str> = newer
                .args
                .as_object()
                .into_iter()
                .flat_map(|args| args.keys())
                .filter_map(|key| task_field(key))
                .collect();
            let mut dropped: Vec<String> = Vec::new();
            let Some(args) = older.args.as_object_mut() else {
                return Vec::new();
            };
            args.retain(|key, _| match task_field(key) {
                Some(field) if set.contains(field) => {
                    if !dropped.iter().any(|d| d == field) {
                        dropped.push(field.to_owned());
                    }
                    false
                }
                _ => true,
            });
            dropped
        }
        ("item_move", "item_move") => {
            older.args = serde_json::json!({ "id": command_task(older) });
            PLACE.map(String::from).to_vec()
        }
        (old, new) if COMPLETION.contains(&old) && COMPLETION.contains(&new) => {
            older.r#type = SUPERSEDED.to_owned();
            vec!["checked".to_owned()]
        }
        _ => Vec::new(),
    }
}

/// What a command replaced whole by a newer one becomes until it settles.
const SUPERSEDED: &str = "superseded";

/// Whether `command` has nothing left to send: every field it set went to
/// newer writes.
fn sends_nothing(command: &SyncCommand) -> bool {
    match command.r#type.as_str() {
        SUPERSEDED => true,
        "item_update" | "item_move" => command
            .args
            .as_object()
            .is_some_and(|args| args.keys().all(|key| key == "id")),
        _ => false,
    }
}

/// The task field an `item_update` argument sets, `None` for the id: every
/// `due` form sets the due, and the duration's unit its duration.
fn task_field(key: &str) -> Option<&str> {
    match key {
        "id" => None,
        "duration_unit" => Some("duration"),
        key if key.starts_with("due") => Some("due"),
        key => Some(key),
    }
}

/// `commands` cut, in order, into flushes of at most
/// [`MAX_COMMANDS_PER_FLUSH`] that never name one task twice.
pub(crate) fn flushes(commands: Vec<SyncCommand>) -> Vec<Vec<SyncCommand>> {
    let mut flushes: Vec<Vec<SyncCommand>> = Vec::new();
    let mut tasks: HashSet<String> = HashSet::new();
    for command in commands {
        let task = command_task(&command).map(str::to_owned);
        let full = flushes
            .last()
            .is_none_or(|flush| flush.len() >= MAX_COMMANDS_PER_FLUSH);
        let repeats = task.as_ref().is_some_and(|task| tasks.contains(task));
        if full || repeats {
            flushes.push(Vec::new());
            tasks.clear();
        }
        tasks.extend(task);
        if let Some(flush) = flushes.last_mut() {
            flush.push(command);
        }
    }
    flushes
}

#[cfg(test)]
mod tests {
    use super::{drop_superseded, flushes, sends_nothing};
    use crate::todoist::sync::SyncCommand;

    fn close(id: &str, n: usize) -> SyncCommand {
        SyncCommand {
            r#type: "item_close".to_owned(),
            temp_id: None,
            uuid: format!("u-{n}"),
            args: serde_json::json!({ "id": id }),
        }
    }

    fn uuids(flushes: &[Vec<SyncCommand>]) -> Vec<Vec<&str>> {
        flushes
            .iter()
            .map(|flush| flush.iter().map(|c| c.uuid.as_str()).collect())
            .collect()
    }

    #[test]
    fn a_task_written_twice_goes_in_two_flushes_in_order() {
        let commands = vec![close("a", 1), close("b", 2), close("a", 3), close("c", 4)];

        assert_eq!(
            uuids(&flushes(commands)),
            [vec!["u-1", "u-2"], vec!["u-3", "u-4"]]
        );
    }

    #[test]
    fn a_flush_carries_at_most_a_hundred_commands() {
        let commands = (0..150).map(|n| close(&format!("t-{n}"), n)).collect();

        let sizes: Vec<usize> = flushes(commands).iter().map(Vec::len).collect();

        assert_eq!(sizes, [100, 50]);
    }

    fn command(kind: &str, args: serde_json::Value) -> SyncCommand {
        SyncCommand {
            r#type: kind.to_owned(),
            temp_id: None,
            uuid: "u".to_owned(),
            args,
        }
    }

    #[test]
    fn a_newer_edit_drops_only_the_fields_it_sets() {
        let mut older = command(
            "item_update",
            serde_json::json!({ "id": "a", "content": "x", "priority": 3 }),
        );
        let newer = command(
            "item_update",
            serde_json::json!({ "id": "a", "content": "y" }),
        );

        assert_eq!(drop_superseded(&mut older, &newer), ["content"]);
        assert_eq!(older.args, serde_json::json!({ "id": "a", "priority": 3 }));
        assert!(!sends_nothing(&older));
    }

    #[test]
    fn every_due_form_sets_the_due() {
        let mut older = command(
            "item_update",
            serde_json::json!({ "id": "a", "due_string": "tomorrow" }),
        );
        let newer = command(
            "item_update",
            serde_json::json!({ "id": "a", "due": { "date": "2026-12-08" } }),
        );

        assert_eq!(drop_superseded(&mut older, &newer), ["due"]);
        assert!(sends_nothing(&older));
    }

    #[test]
    fn a_newer_move_or_completion_state_replaces_the_older_one() {
        let id = || serde_json::json!({ "id": "a" });
        let moved = || {
            command(
                "item_move",
                serde_json::json!({ "id": "a", "project_id": "p" }),
            )
        };
        let replaced = |mut older: SyncCommand, newer: SyncCommand| {
            drop_superseded(&mut older, &newer);
            sends_nothing(&older)
        };

        assert!(replaced(moved(), moved()));
        assert!(replaced(
            command("item_close", id()),
            command("item_reopen", id())
        ));
        assert!(replaced(
            command("item_reopen", id()),
            command("item_close", id())
        ));
        assert!(!replaced(command("item_close", id()), moved()));
        assert!(!replaced(
            command(
                "item_update",
                serde_json::json!({ "id": "a", "content": "x" })
            ),
            command("item_close", id())
        ));
    }

    #[test]
    fn a_recurring_completion_is_never_left_out() {
        let id = || serde_json::json!({ "id": "a" });
        let mut older = command("item_complete", id());

        assert!(drop_superseded(&mut older, &command("item_complete", id())).is_empty());
        assert!(
            drop_superseded(
                &mut command("item_close", id()),
                &command("item_complete", id())
            )
            .is_empty()
        );
        assert!(!sends_nothing(&older));
    }

    #[test]
    fn nothing_queued_sends_nothing() {
        assert!(flushes(Vec::new()).is_empty());
    }
}
