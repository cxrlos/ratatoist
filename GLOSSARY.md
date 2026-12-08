# ratatoist

A terminal client for Todoist. These are the words I use for the things ratatoist shows and acts on.

## People

**User**:
The person running ratatoist, identified by the API token in use; Todoist's `user` resource.
_Avoid_: viewer, me, account holder

**Collaborator**:
Another person who shares a project with the user.
_Avoid_: teammate, member (Todoist's word for someone in a workspace)

## Tasks

**Task**:
One thing to do, with content, an optional description and the fields below.
_Avoid_: item (the Sync API's name for it), todo, issue

**Quick add**:
One line in Todoist's own syntax (`Buy milk tomorrow p2 @errands #Home`) that Todoist reads into a task; ratatoist previews its tokens and leaves the dates to Todoist.
_Avoid_: add-task form, smart add, natural language input

**Subtask**:
A task with a parent task (`parent_id`); it can have subtasks of its own.
_Avoid_: child task, sub-item

**Priority**:
How urgent a task is, shown as p1 (most urgent) to p4 (the default). The API numbers it the other way round: `priority: 4` is p1 and `priority: 1` is p4.
_Avoid_: a bare number such as "priority 4" (ambiguous between the API and the screen), urgency

**Due date**:
When a task is planned for, a date with an optional time, possibly recurring.
_Avoid_: deadline (a separate field), schedule

**Deadline**:
The date a task must be finished by, separate from its due date; it has no time and never recurs.
_Avoid_: due date, cutoff

**Duration**:
How long a task takes, in minutes or days.
_Avoid_: estimate, length

**Reminder**:
A notification for a task: relative (minutes before its due time), absolute (at a date and time) or location (on entering or leaving a place). ratatoist adds and removes the first two and shows the third read-only in the reminders list, never in the detail.
_Avoid_: alert, alarm

**Recurring task**:
A task whose due date repeats (`is_recurring`). Completing it moves the due date to the next occurrence instead of closing the task.
_Avoid_: repeating task, routine

**Completed task**:
A task the user has checked off. ratatoist loads them from the completed-tasks route, not from the sync.
_Avoid_: done, closed, checked (the API's field, not a word for the UI), archived

**Comment**:
A note attached to a task, with optional attachment, written by the user or a collaborator.
_Avoid_: note (the Sync API's name for it), reply, annotation

**Activity log**:
What was done to a task or a project and by whom, newest first, as Todoist keeps it (`GET /activities`): a task's in the Activity section of its detail, a project's in the overlay `A` opens. Each line is one event.
_Avoid_: history (the messages log keeps that off), audit log, changelog

**Marked task**:
A task the user picked with `V` on the list on screen, so completing, the priority, the labels, the due date and moving change it together with every other marked task. Marks last until they are cleared, an edit is sent or another list shows.
_Avoid_: checked task (a completed one), Vim range

**Triage**:
Stepping through a task list one task at a time, on a card that fills the screen, with `T`: the list's open tasks are taken once, in row order, and completing, moving or rescheduling the card's task steps on to the next one. Its place on each list is kept for the session.
_Avoid_: review mode, inbox zero, process (`tod`'s word)

## Organizing

**Project**:
A named list of tasks, with sections, subprojects and optional sharing.
_Avoid_: list, board

**Inbox**:
The project every Todoist account has, where tasks without a project land (`inbox_project`).
_Avoid_: default project, unsorted

**Section**:
A named group of tasks inside one project.
_Avoid_: group, header, column

**Label**:
A tag a task can carry any number of, shared across projects.
_Avoid_: tag, context

**Filter**:
A saved Todoist query (for example `today | overdue`) that selects tasks across projects. Enter on it in Filters & labels opens its filter list. A frozen filter is one over the plan's limit: listed, but it does not open.
_Avoid_: view, smart list, search

**Filter query**:
A query in Todoist's filter syntax, a saved Filter's or one typed after `F`. Todoist runs it; ratatoist splits it on its top-level commas into parts, each one request.
_Avoid_: search, filter on its own

**Filter list**:
The task list a Filter query opens: a group per part, headed by that part, in the order typed, with the tasks Todoist answered; a part with no tasks left after the list filter shows no group. It lives for the session only and runs again when a sync changes the tasks.
_Avoid_: view, saved search, results page

**Filters & labels**:
Tab 5: the saved Filters, then the Labels, each opening its task list.
_Avoid_: Labels tab, views

**List filter**:
What `f` narrows the task list on screen to: open, completed or all tasks, a due bucket (overdue, today, this week) or a priority. It exists only in ratatoist; a saved Filter is Todoist's.
_Avoid_: filter on its own where a saved Filter could be meant, view, done (say completed)

**Search**:
What `/` opens: a query that finds the loaded tasks by content or description, with no request to Todoist. It exists only in ratatoist.
_Avoid_: filter, find, query (a saved Filter's)

**Workspace**:
A Todoist team space whose projects belong to the team rather than to one user. Projects outside any workspace are the user's personal projects.
_Avoid_: team, organization, org

**Folder**:
A named group of projects inside a workspace.
_Avoid_: directory, project group

**Favourite**:
A project, label or filter the user has marked to keep at the top (`is_favorite`).
_Avoid_: star, pin, bookmark

## Progress

**Karma**:
Todoist's score for the user's productivity, with daily and weekly goals and streaks.
_Avoid_: points, score

**Goal**:
How many tasks the user means to complete in a day (the daily goal) or a week (the weekly goal), set in Todoist. Days off (`ignore_days`) and vacation mode pause the daily goal.
_Avoid_: target, quota

**Streak**:
An unbroken stretch of days or weeks in which the user met the goal; Todoist keeps the current one and the longest, each with its first and last day.
_Avoid_: chain, run

**Completion history**:
What the Analytics tab shows of completed tasks over time: the last seven days and four weeks from Todoist's stats, and twelve weeks as a heatmap counted from the completed tasks, by day in the user's zone.
_Avoid_: activity (the activity log), productivity graph

## Sync

**Sync token**:
The opaque string Todoist returns with each sync; sending it back asks only for what changed since. `*` asks for everything (a full sync).
_Avoid_: cursor (the paging token of list endpoints), version, etag

**Full sync**:
A sync with the token `*`, which answers with everything the account holds and replaces what ratatoist had.
_Avoid_: refresh, reload

**Incremental sync**:
A sync with the last sync token, which answers only with what changed since.
_Avoid_: delta sync, partial sync, refresh

**Cache**:
The account as last synced, with its sync token and user, every optimistic write applied and every command Todoist has not answered, kept in `cache.json` so a start paints at once, runs an incremental sync and then replays those commands.
_Avoid_: database, offline data

**Live connection**:
The WebSocket through which Todoist says that something changed, with no data; each message schedules an incremental sync.
_Avoid_: push, stream, realtime

**Polling**:
An incremental sync every 60 seconds while the live connection is down or writes are queued.
_Avoid_: refresh, auto-sync

**Command**:
One write sent to the Sync API (for example `item_close`), with its own uuid and, for a new object, a temp id.
_Avoid_: mutation, request, action (an entry in the key registry)

**Optimistic write**:
A change ratatoist shows at once, before Todoist confirms it, remembering what it replaced.
_Avoid_: optimistic update, pending edit

**Queued write**:
An optimistic write whose command could not reach Todoist, or was made while it could not, kept applied and sent again in order, with the same uuid, after the next sync that succeeds.
_Avoid_: offline edit, pending edit, outbox

**Rollback**:
Restoring what an optimistic write replaced, after Todoist rejects the command or answers its flush with an error.
_Avoid_: revert, undo (the user's own action)

**Undo**:
Reversing, with `u`, the newest of the user's own writes this session that Todoist accepted, by sending the command that puts back what it changed.
_Avoid_: rollback (ratatoist's own, after a rejection), revert

## Failures

**Failure**:
Something ratatoist tried that did not work, with the action it was doing and the full message.
_Avoid_: exception, crash

**Notice**:
The one line that reports the latest failure or result; it never takes a keypress.
_Avoid_: toast, alert, popup

**Messages log**:
The failures of the session, newest first, opened with `!`.
_Avoid_: error log, history, console

## ratatoist itself

**Demo account**:
The fictional, deterministic Todoist account `--demo` runs against, with no network and no token. Snapshot tests use the same data.
_Avoid_: mock account, sample data, test account
