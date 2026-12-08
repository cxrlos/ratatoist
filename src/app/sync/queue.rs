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
    pub(crate) fn replay(&mut self, effects: &mut Vec<Effect>) {
        let mut queued = Vec::new();
        for unanswered in &mut self.unanswered {
            if unanswered.stage == Stage::Queued {
                unanswered.stage = Stage::Replaying;
                queued.push(unanswered.command.clone());
            }
        }
        effects.extend(flushes(queued).into_iter().map(Effect::SendCommands));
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
    /// queue for the first sync that succeeds.
    pub fn restore_queue(&mut self, queue: Vec<QueuedWrite>, parked: Vec<Task>) {
        for write in queue {
            let uuid = write.command.uuid.clone();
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

    /// Forgets every command Todoist has not answered.
    pub(super) fn drop_unanswered(&mut self) {
        self.unanswered.clear();
        self.temp_id_pending.clear();
        self.pending_order.clear();
        self.pending_actions.clear();
        self.parked.clear();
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
    use super::flushes;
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

    #[test]
    fn nothing_queued_sends_nothing() {
        assert!(flushes(Vec::new()).is_empty());
    }
}
