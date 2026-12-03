//! One-key reschedules of the focused task, and moving every overdue task
//! to today in one flush.

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};

use super::sync::{OptimisticOp, new_uuid};
use super::view::is_open;
use super::{Effect, RescheduleTo, State, is_being_added, selection};
use crate::todoist::model::{Due, Task};
use crate::todoist::sync::SyncCommand;
use crate::ui::dates::DueBucket;

/// Whether the focused task can be rescheduled now: it is open, and not
/// still waiting for its id from a quick add. While tasks are marked,
/// whether any of them is open.
pub fn can_reschedule(state: &State) -> bool {
    if !state.selection.is_empty() {
        return selection::any_open(state);
    }
    state
        .selected_task()
        .is_some_and(|task| is_open(task) && !is_being_added(state, &task.id))
}

/// Moves the due date of each open task of `tasks` not already due on the
/// day `to` names, at once, with the writes that tell Todoist.
pub(crate) fn writes(
    state: &mut State,
    tasks: Vec<Task>,
    to: RescheduleTo,
) -> Vec<(SyncCommand, Option<OptimisticOp>)> {
    let day = target_day(to, state.today);
    let moving: Vec<Task> = tasks
        .into_iter()
        .filter(is_open)
        .filter(|task| day.is_some() != task.due.is_some() || day != state.due_day(task))
        .collect();
    moving
        .into_iter()
        .map(|task| {
            let (command, op) = move_due(state, task, day);
            (command, Some(op))
        })
        .collect()
}

/// Moves the focused task's due date to `to`, keeping the focus on it
/// wherever its row goes; whether the screen changed. Nothing happens when
/// it is already due that day.
pub(crate) fn reschedule(state: &mut State, to: RescheduleTo, effects: &mut Vec<Effect>) -> bool {
    let Some(task) = state.selected_task().filter(|task| is_open(task)).cloned() else {
        return false;
    };
    let day = target_day(to, state.today);
    if day.is_some() == task.due.is_some() && day == state.due_day(&task) {
        return false;
    }
    let id = task.id.clone();
    let (command, op) = move_due(state, task, day);
    state.send_command(command, Some(op), effects);
    refocus(state, Some(&id));
    true
}

/// Whether any open task of the user's is overdue.
pub fn can_postpone_overdue(state: &State) -> bool {
    state.store.tasks.iter().any(|task| is_overdue(state, task))
}

/// Moves every overdue open task to today, subtasks included and tasks
/// assigned to others left out, in flushes of at most
/// [`MAX_COMMANDS_PER_FLUSH`](super::sync::MAX_COMMANDS_PER_FLUSH) commands,
/// one `u` undoing them all; whether the screen changed. The notice says
/// how many moved.
pub(crate) fn postpone_overdue(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let overdue: Vec<Task> = state
        .store
        .tasks
        .iter()
        .filter(|task| is_overdue(state, task))
        .cloned()
        .collect();
    if overdue.is_empty() {
        return false;
    }
    let focused = state.selected_task().map(|task| task.id.clone());
    let moved = overdue.len();
    let today = state.today;
    let writes = overdue
        .into_iter()
        .map(|task| {
            let (command, op) = move_due(state, task, Some(today));
            (command, Some(op))
        })
        .collect();
    state.send_batch(writes, effects);
    state.notice = Some(match moved {
        1 => "Moved 1 overdue task to today".to_owned(),
        n => format!("Moved {n} overdue tasks to today"),
    });
    refocus(state, focused.as_deref());
    true
}

fn is_overdue(state: &State, task: &Task) -> bool {
    state.is_open_and_mine(task) && state.due_bucket(task) == DueBucket::Overdue
}

/// The day `to` names on `today`, `None` for no date. Next week is the
/// Monday after today.
pub fn target_day(to: RescheduleTo, today: Date) -> Option<Date> {
    match to {
        RescheduleTo::Today => Some(today),
        RescheduleTo::Tomorrow => today.tomorrow().ok(),
        RescheduleTo::NextWeek => today.nth_weekday(1, Weekday::Monday).ok(),
        RescheduleTo::NoDate => None,
    }
}

/// Moves `task` to `day` (no date for `None`) at once, with the
/// `item_update` that tells Todoist and the snapshot that rolls it back.
fn move_due(state: &mut State, task: Task, day: Option<Date>) -> (SyncCommand, OptimisticOp) {
    let (arg, due) = match day {
        Some(day) => {
            let (arg, due) = moved_due(task.due.as_ref(), day, state.now.time_zone());
            (arg, Some(due))
        }
        None => (Value::Null, None),
    };
    state.pending_due.remove(&task.id);
    if let Some(current) = state.store.tasks.by_id_mut(&task.id) {
        current.due = due;
    }
    let command = SyncCommand {
        r#type: "item_update".to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args: json!({ "id": task.id, "due": arg }),
    };
    let op = OptimisticOp::TaskUpdated {
        task_id: task.id.clone(),
        before: Box::new(task),
    };
    (command, op)
}

/// What an `item_update` sends as `due` to move `due` to `day`, and the due
/// the task shows until Todoist answers. A time is kept: a floating one as
/// written, a fixed-zone instant at the same time of day in `zone`. A
/// recurring due sends its due string and language with the date, so the
/// rule stays and the date becomes its current occurrence.
pub fn moved_due(due: Option<&Due>, day: Date, zone: &TimeZone) -> (Value, Due) {
    let date = due.map_or_else(|| day.to_string(), |due| moved_date(due, day, zone));
    let mut arg = Map::new();
    arg.insert("date".to_owned(), json!(date));
    let recurring = due.filter(|due| due.is_recurring);
    if let Some(due) = recurring {
        if let Some(string) = &due.string {
            arg.insert("string".to_owned(), json!(string));
        }
        if let Some(lang) = &due.lang {
            arg.insert("lang".to_owned(), json!(lang));
        }
    }
    let shown = Due {
        date,
        is_recurring: recurring.is_some(),
        timezone: due.and_then(|due| due.timezone.clone()),
        string: recurring.and_then(|due| due.string.clone()),
        datetime: None,
        lang: due.and_then(|due| due.lang.clone()),
    };
    (Value::Object(arg), shown)
}

/// `due`'s date moved to `day`, keeping its time.
fn moved_date(due: &Due, day: Date, zone: &TimeZone) -> String {
    let stamp = due.datetime.as_deref().unwrap_or(&due.date);
    if let Ok(instant) = stamp.parse::<Timestamp>() {
        let time = zone.to_datetime(instant).time();
        return zone
            .to_ambiguous_zoned(day.to_datetime(time))
            .compatible()
            .map_or_else(
                |_| day.to_string(),
                |moved| {
                    TimeZone::UTC
                        .to_datetime(moved.timestamp())
                        .strftime("%Y-%m-%dT%H:%M:%SZ")
                        .to_string()
                },
            );
    }
    match stamp.split_once('T') {
        Some((_, time)) => format!("{day}T{time}"),
        None => day.to_string(),
    }
}

/// Focuses task `id` where it now is, else the nearest row.
fn refocus(state: &mut State, id: Option<&str>) {
    match id.and_then(|id| state.task_row(id)) {
        Some(row) => state.selected_task = row,
        None => state.clamp_selected_task(),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::tz::{self, TimeZone};
    use serde_json::json;

    use super::{RescheduleTo, moved_due, target_day};
    use crate::todoist::model::Due;

    fn due(date: &str) -> Due {
        Due {
            date: date.to_owned(),
            lang: Some("en".to_owned()),
            ..Due::default()
        }
    }

    #[test]
    fn next_week_is_the_monday_after_today() {
        let monday = date(2026, 11, 23);
        let sunday = date(2026, 11, 29);
        assert_eq!(
            target_day(RescheduleTo::NextWeek, monday),
            Some(date(2026, 11, 30))
        );
        assert_eq!(
            target_day(RescheduleTo::NextWeek, sunday),
            Some(date(2026, 11, 30))
        );
        assert_eq!(
            target_day(RescheduleTo::Tomorrow, sunday),
            Some(date(2026, 11, 30))
        );
        assert_eq!(target_day(RescheduleTo::NoDate, sunday), None);
    }

    #[test]
    fn an_all_day_due_and_no_due_move_to_the_day() {
        let day = date(2026, 11, 24);
        let (arg, shown) = moved_due(Some(&due("2026-11-20")), day, &TimeZone::UTC);
        assert_eq!(arg, json!({ "date": "2026-11-24" }));
        assert_eq!(shown.date, "2026-11-24");
        let (arg, _) = moved_due(None, day, &TimeZone::UTC);
        assert_eq!(arg, json!({ "date": "2026-11-24" }));
    }

    #[test]
    fn a_floating_time_stays() {
        let (arg, _) = moved_due(
            Some(&due("2026-11-20T07:30:00")),
            date(2026, 11, 24),
            &TimeZone::UTC,
        );
        assert_eq!(arg, json!({ "date": "2026-11-24T07:30:00" }));
    }

    #[test]
    fn a_fixed_instant_moves_by_whole_days_in_the_zone() {
        let west = TimeZone::fixed(tz::offset(-6));
        // 23:30 on the 20th in UTC-6 is 05:30 on the 21st in UTC.
        let (arg, shown) = moved_due(
            Some(&due("2026-11-21T05:30:00Z")),
            date(2026, 11, 24),
            &west,
        );
        assert_eq!(arg, json!({ "date": "2026-11-25T05:30:00Z" }));
        assert_eq!(shown.date, "2026-11-25T05:30:00Z");
    }

    #[test]
    fn a_recurring_due_keeps_its_string() {
        let every = Due {
            is_recurring: true,
            string: Some("every monday".to_owned()),
            ..due("2026-11-16")
        };
        let (arg, shown) = moved_due(Some(&every), date(2026, 11, 23), &TimeZone::UTC);
        assert_eq!(
            arg,
            json!({ "date": "2026-11-23", "string": "every monday", "lang": "en" })
        );
        assert!(shown.is_recurring);
        assert_eq!(shown.string.as_deref(), Some("every monday"));
    }
}
