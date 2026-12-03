//! Setting and clearing a task's deadline.

use jiff::civil::Date;

use super::date_input::parse_date;
use super::{PromptField, State, open_prompt};

/// Why a deadline prompt refuses text that names no day.
const NOT_A_DAY: &str = "Not a day: try 2026-12-24, fri, +3d or clear";

/// Opens the deadline prompt of the focused task; whether it opened.
pub(crate) fn open(state: &mut State) -> bool {
    open_prompt(state, PromptField::Deadline)
}

/// The deadline `text` sets against `today`: a day, or `None` for `clear`
/// or an empty line, which remove it. A day before today is kept, since
/// Todoist takes past deadlines.
pub(crate) fn parse(text: &str, today: Date) -> Result<Option<Date>, &'static str> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("clear") {
        return Ok(None);
    }
    parse_date(text, today).map(Some).ok_or(NOT_A_DAY)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::{NOT_A_DAY, parse};

    const TODAY: jiff::civil::Date = date(2026, 11, 23);

    #[test]
    fn clear_or_nothing_removes_the_deadline() {
        assert_eq!(parse("", TODAY), Ok(None));
        assert_eq!(parse("  ", TODAY), Ok(None));
        assert_eq!(parse("Clear", TODAY), Ok(None));
    }

    #[test]
    fn a_day_sets_it_even_when_past() {
        assert_eq!(parse("fri", TODAY), Ok(Some(date(2026, 11, 27))));
        assert_eq!(parse("2026-11-01", TODAY), Ok(Some(date(2026, 11, 1))));
    }

    #[test]
    fn text_naming_no_day_is_refused_with_the_forms_it_takes() {
        assert_eq!(parse("next week", TODAY), Err(NOT_A_DAY));
    }
}
