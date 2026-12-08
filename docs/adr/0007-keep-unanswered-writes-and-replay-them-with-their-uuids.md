# Keep unanswered writes and replay them with their uuids

A flush that never reaches Todoist (no answer: offline, DNS, a timeout) no longer rolls back: its writes stay applied and wait in a queue, in order, with their uuids, temp ids, rollback snapshots and actions, and every write made while the last sync or flush could not reach Todoist joins that queue without a request. The next sync that succeeds sends the queue again in flushes of at most 100 commands, never two commands for one task in a flush, so a task written twice goes in two flushes, in order. Each command keeps its uuid, and Todoist applies a uuid once, so a command that did land before its answer was lost is not applied twice. The cache keeps every command Todoist has not answered with the optimistic store, so quitting or a crash loses nothing: the next start paints the writes and replays them after the first sync succeeds. Conflicts resolve as last writer wins: a command carries only the fields I changed, so a change made elsewhere to other fields survives, and the replayed fields overwrite. Losing the network should never lose a write I made, and the Sync API's uuids make sending again safe.

## Considered options

- **Roll back on any failed flush**, as before: rejected. A train tunnel or a sleeping laptop threw away every write made meanwhile, with a failure notice for each.
- **A separate queue file**: rejected. It could fall out of step with the store it was applied to, which one atomic rename of `cache.json` cannot (ADR 0003).
- **Queue on every failed flush**, an HTTP 5xx included: rejected. An answer means Todoist read the request, and a server error can repeat; only a flush with no answer queues, and the rest roll back as before.
- **Queue quick add too**: rejected. `POST /tasks/quick` has no uuid, so sending it again could add the task twice; offline, the quick-add line stays open and says why.
- **A conflict prompt on replay**: rejected for now. It needs a UI for a case I rarely meet, and last writer wins only touches the fields I changed.

## Consequences

The cache may hold a write Todoist later rejects; its snapshot is cached with it, so the replay's rejection still rolls it back. A queued write is not on the undo stack across a restart, since the stack is never cached. `q` quits at once whatever is unanswered, while `R` still asks first, because a full re-sync drops the queue. The sync indicator counts the queue, as `offline, 3 queued`, or `live, 2 queued` while a replay is in flight. Polling runs while writes are queued even with the live connection up, so a queue never waits for a change made elsewhere. A write sent just before the network dropped can land after a replayed older write to the same task, and then the older one wins; I accept that rare inversion over holding every write behind the queue.
