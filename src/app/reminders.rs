//! The focused task's reminders: listed, added and removed. The list is
//! the one picker: `Add a reminder` first, then each time reminder, which
//! Enter removes, and each location reminder, muted and read-only, as is a
//! time reminder still being added. Adding goes through the prompt.

use jiff::civil::{Date, DateTime};

use super::date_input::{digits, parse_date_time};
use super::picker::{Choice, Entry, PickerKind, open_picker};
use super::prompt::open_prompt_on;
use super::sync::{OptimisticOp, new_uuid};
use super::{Effect, Modal, PromptField, State, TextField, is_being_added};
use crate::todoist::model::{Due, Reminder, ReminderKind, Task};
use crate::todoist::sync::SyncCommand;
use crate::ui::dates;

/// Why the prompt refuses text that names no reminder.
const NOT_A_REMINDER: &str = "Try 30m, 1h, 0 or fri 9:00";
/// Why the prompt refuses a reminder before the due time of a task with
/// no due time.
const NEEDS_DUE_TIME: &str = "Before the due time needs a due date with a time";
/// Why the prompt refuses anything but `0` on a plan with reminders at the
/// due time only.
const AT_DUE_ONLY: &str = "Your plan allows only 0, at the due time";

/// What the user's plan lets them add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Allowance {
    Any,
    /// A relative reminder with no offset only.
    AtDueOnly,
    Nothing,
}

/// What the plan allows, any reminder until a full sync has said.
fn allowance(state: &State) -> Allowance {
    match state.store.plan_limits {
        Some(limits) if !limits.reminders && limits.reminders_at_due => Allowance::AtDueOnly,
        Some(limits) if !limits.reminders => Allowance::Nothing,
        _ => Allowance::Any,
    }
}

/// Whether the focused task's reminders can be opened: there is one, not
/// still waiting for its id from a quick add, and the plan allows
/// reminders. Without them the overlay still opens, muted, to say why.
pub fn can_edit_reminders(state: &State) -> bool {
    state
        .selected_task()
        .is_some_and(|task| !is_being_added(state, &task.id))
        && allowance(state) != Allowance::Nothing
}

/// Opens the reminders of the focused task; whether the screen changed.
pub(crate) fn open(state: &mut State) -> bool {
    let Some(task) = state.selected_task() else {
        return false;
    };
    state.edit_task = Some(task.id.clone());
    open_picker(state, PickerKind::Reminders);
    true
}

/// The reminders picker of the task [`State::edit_task`] names: its title
/// and entries.
pub(super) fn entries(state: &State) -> (String, Vec<Entry>) {
    let task = state
        .edit_task
        .as_deref()
        .and_then(|id| state.store.tasks.by_id(id));
    let Some(task) = task else {
        return ("Reminders".to_owned(), Vec::new());
    };
    let add = match allowance(state) {
        Allowance::Any => entry("Add a reminder", Choice::AddReminder),
        Allowance::AtDueOnly => entry("Add a reminder at the due time", Choice::AddReminder),
        Allowance::Nothing => entry("Your Todoist plan has no reminders", Choice::Inert),
    };
    let mut entries = vec![add];
    for reminder in state.store.reminders_of(&task.id) {
        let shown = match reminder.kind {
            ReminderKind::Location => Some(entry(&location(reminder), Choice::Inert)),
            ReminderKind::Relative | ReminderKind::Absolute => {
                let choice = if being_added(state, &reminder.id) {
                    Choice::Inert
                } else {
                    Choice::Reminder(reminder.id.clone())
                };
                dates::format_reminder(reminder, state.today, state.now.time_zone())
                    .map(|label| entry(&label, choice))
            }
            ReminderKind::Other => None,
        };
        entries.extend(shown);
    }
    (format!("Reminders of {}", task.content), entries)
}

/// Whether the reminder `id` is still under its temp id, its `reminder_add`
/// unanswered: Todoist knows no id to remove it by yet.
fn being_added(state: &State, id: &str) -> bool {
    state
        .temp_id_pending
        .values()
        .any(|op| matches!(op, OptimisticOp::ReminderAdded { temp_id } if temp_id == id))
}

/// Lists the reminders again in a reminders picker on top, after an answer
/// that may have given a reminder its id or taken one back.
pub(crate) fn relist(state: &mut State) {
    let open = matches!(
        state.top_modal(),
        Some(Modal::Picker(picker)) if picker.kind == PickerKind::Reminders
    );
    if !open {
        return;
    }
    let (_, entries) = entries(state);
    if let Some(Modal::Picker(picker)) = state.modals.last_mut() {
        picker.relist(entries);
    }
}

/// A location reminder as `at Library (on enter)`.
fn location(reminder: &Reminder) -> String {
    let place = reminder.name.as_deref().unwrap_or("a place");
    match reminder.loc_trigger.as_deref() {
        Some(trigger) => format!("at {place} ({})", trigger.replace('_', " ")),
        None => format!("at {place}"),
    }
}

fn entry(label: &str, value: Choice) -> Entry {
    Entry {
        label: label.to_owned(),
        value,
    }
}

/// Opens the prompt that adds a reminder to the task [`State::edit_task`]
/// names, holding `0` already when the plan allows nothing else.
pub(crate) fn open_add(state: &mut State) -> bool {
    let Some(task_id) = state.edit_task.clone() else {
        return false;
    };
    let opened = open_prompt_on(state, PromptField::Reminder, &task_id);
    if opened && allowance(state) == Allowance::AtDueOnly {
        state.input = TextField::new("0".to_owned());
    }
    opened
}

/// A reminder as typed in the prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewReminder {
    /// This many minutes before the due time.
    Before(i64),
    /// At this local time, in the zone of [`State::now`].
    At(DateTime),
}

/// The reminder `text` names against `today`: minutes before the due time
/// (`30m`, `1h`, `2h30m`, `0`), or a day and a 24-hour time
/// (`2026-12-03 14:00`, `tomorrow 9:00`).
pub(crate) fn parse(text: &str, today: Date) -> Option<NewReminder> {
    let text = text.trim().to_lowercase();
    if text == "0" {
        return Some(NewReminder::Before(0));
    }
    if let Some(minutes) = offset(&text) {
        return Some(NewReminder::Before(minutes));
    }
    parse_date_time(&text, today).map(NewReminder::At)
}

/// `1h`, `30m` or `2h30m` in minutes.
fn offset(text: &str) -> Option<i64> {
    let (hours, rest) = match text.split_once('h') {
        Some((hours, rest)) if digits(hours) => (hours.parse::<i64>().ok()?, rest),
        Some(_) => return None,
        None => (0, text),
    };
    let minutes = match rest.strip_suffix('m') {
        Some(minutes) if digits(minutes) => minutes.parse::<i64>().ok()?,
        Some(_) => return None,
        None if rest.is_empty() && hours > 0 => 0,
        None => return None,
    };
    hours.checked_mul(60)?.checked_add(minutes)
}

/// Adds the reminder `text` names to the task `task_id`, at once under a
/// temp id, and sends `reminder_add`; why not when it cannot.
pub(crate) fn add(
    state: &mut State,
    task_id: &str,
    text: &str,
    effects: &mut Vec<Effect>,
) -> Result<(), &'static str> {
    let reminder = parse(text, state.today).ok_or(NOT_A_REMINDER)?;
    if allowance(state) == Allowance::AtDueOnly && reminder != NewReminder::Before(0) {
        return Err(AT_DUE_ONLY);
    }
    let Some(task) = state.store.tasks.by_id(task_id) else {
        return Ok(());
    };
    let temp_id = new_uuid();
    let (local, args) = match reminder {
        NewReminder::Before(minutes) => {
            if !has_due_time(task) {
                return Err(NEEDS_DUE_TIME);
            }
            let local = Reminder {
                kind: ReminderKind::Relative,
                minute_offset: Some(minutes),
                ..Reminder::default()
            };
            let args = serde_json::json!({
                "item_id": task_id,
                "type": "relative",
                "minute_offset": minutes,
            });
            (local, args)
        }
        NewReminder::At(at) => {
            let zone = state.now.time_zone();
            let instant = at.to_zoned(zone.clone()).map_err(|_| NOT_A_REMINDER)?;
            let due = Due {
                date: instant
                    .timestamp()
                    .strftime("%Y-%m-%dT%H:%M:%SZ")
                    .to_string(),
                timezone: zone.iana_name().map(str::to_owned),
                ..Due::default()
            };
            let mut sent = serde_json::Map::new();
            sent.insert(
                "date".to_owned(),
                serde_json::Value::from(due.date.as_str()),
            );
            if let Some(timezone) = &due.timezone {
                sent.insert(
                    "timezone".to_owned(),
                    serde_json::Value::from(timezone.as_str()),
                );
            }
            let args = serde_json::json!({
                "item_id": task_id,
                "type": "absolute",
                "due": sent,
            });
            let local = Reminder {
                kind: ReminderKind::Absolute,
                due: Some(due),
                ..Reminder::default()
            };
            (local, args)
        }
    };
    state.store.reminders.upsert(Reminder {
        id: temp_id.clone(),
        item_id: task_id.to_owned(),
        notify_uid: state.store.current_user_id.clone(),
        ..local
    });
    let command = SyncCommand {
        r#type: "reminder_add".to_owned(),
        temp_id: Some(temp_id.clone()),
        uuid: new_uuid(),
        args,
    };
    state.send_command(
        command,
        Some(OptimisticOp::ReminderAdded { temp_id }),
        effects,
    );
    Ok(())
}

/// Whether `task` is due at a time of day, which a reminder before its due
/// time counts back from.
fn has_due_time(task: &Task) -> bool {
    task.due
        .as_ref()
        .is_some_and(|due| due.datetime.is_some() || due.date.contains('T'))
}

/// Removes the reminder `reminder_id` at once and sends `reminder_delete`,
/// then lists the task's reminders again; whether it was there and known
/// to Todoist.
pub(crate) fn remove(state: &mut State, reminder_id: &str, effects: &mut Vec<Effect>) -> bool {
    if being_added(state, reminder_id) {
        return false;
    }
    let Some(before) = state.store.reminders.remove(reminder_id) else {
        return false;
    };
    let command = SyncCommand {
        r#type: "reminder_delete".to_owned(),
        temp_id: None,
        uuid: new_uuid(),
        args: serde_json::json!({ "id": reminder_id }),
    };
    let op = OptimisticOp::ReminderDeleted {
        before: Box::new(before),
    };
    state.send_command(command, Some(op), effects);
    open_picker(state, PickerKind::Reminders);
    true
}

#[cfg(test)]
mod tests {
    use jiff::civil::{date, datetime};

    use super::{NewReminder, parse};

    const TODAY: jiff::civil::Date = date(2026, 11, 23);

    #[test]
    fn minutes_and_hours_before_the_due_time() {
        for (typed, minutes) in [
            ("0", 0),
            ("30m", 30),
            ("1h", 60),
            ("2h30m", 150),
            (" 1H ", 60),
            ("0h15m", 15),
        ] {
            assert_eq!(
                parse(typed, TODAY),
                Some(NewReminder::Before(minutes)),
                "{typed}"
            );
        }
    }

    #[test]
    fn a_day_and_a_time_is_an_absolute_reminder() {
        assert_eq!(
            parse("tomorrow 9:00", TODAY),
            Some(NewReminder::At(datetime(2026, 11, 24, 9, 0, 0, 0)))
        );
        assert_eq!(
            parse("2026-12-03 14:00", TODAY),
            Some(NewReminder::At(datetime(2026, 12, 3, 14, 0, 0, 0)))
        );
    }

    #[test]
    fn anything_else_is_no_reminder() {
        for typed in [
            "", "30", "m", "h", "0h", "1h30", "30min", "-30m", "tomorrow", "9:00",
        ] {
            assert_eq!(parse(typed, TODAY), None, "{typed}");
        }
    }
}
