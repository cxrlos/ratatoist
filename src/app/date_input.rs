//! Dates typed in a prompt, read against today. English forms only.

use jiff::civil::{Date, Weekday};

/// The day `text` names, ignoring case and surrounding spaces:
/// `2026-12-24`, `today`, `tomorrow`, a weekday (`fri`, `friday`: the next
/// one after today), `+3d` or `+2w`.
pub fn parse_date(text: &str, today: Date) -> Option<Date> {
    let text = text.trim().to_lowercase();
    match text.as_str() {
        "today" => return Some(today),
        "tomorrow" => return today.tomorrow().ok(),
        _ => {}
    }
    if let Some(weekday) = weekday(&text) {
        return today.nth_weekday(1, weekday).ok();
    }
    if let Some(offset) = text.strip_prefix('+') {
        let (count, unit) = offset.split_at(offset.len().saturating_sub(1));
        if !digits(count) {
            return None;
        }
        let count: i64 = count.parse().ok()?;
        let days = match unit {
            "d" => count,
            "w" => count.checked_mul(7)?,
            _ => return None,
        };
        return today
            .checked_add(jiff::Span::new().try_days(days).ok()?)
            .ok();
    }
    Date::strptime("%Y-%m-%d", &text).ok()
}

/// Whether `text` is one or more ASCII digits.
fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// The weekday `word` names, in full or short (`fri`, `tues`, `thurs`).
fn weekday(word: &str) -> Option<Weekday> {
    let weekday = match word {
        "mon" | "monday" => Weekday::Monday,
        "tue" | "tues" | "tuesday" => Weekday::Tuesday,
        "wed" | "wednesday" => Weekday::Wednesday,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thursday,
        "fri" | "friday" => Weekday::Friday,
        "sat" | "saturday" => Weekday::Saturday,
        "sun" | "sunday" => Weekday::Sunday,
        _ => return None,
    };
    Some(weekday)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::parse_date;

    /// Monday.
    const TODAY: jiff::civil::Date = date(2026, 11, 23);

    #[test]
    fn each_form_names_its_day() {
        for (typed, day) in [
            ("2026-12-24", date(2026, 12, 24)),
            ("2025-01-02", date(2025, 1, 2)),
            ("today", TODAY),
            ("Tomorrow", date(2026, 11, 24)),
            ("  fri ", date(2026, 11, 27)),
            ("friday", date(2026, 11, 27)),
            ("tue", date(2026, 11, 24)),
            ("thurs", date(2026, 11, 26)),
            ("+3d", date(2026, 11, 26)),
            ("+2w", date(2026, 12, 7)),
            ("+0d", TODAY),
        ] {
            assert_eq!(parse_date(typed, TODAY), Some(day), "{typed}");
        }
    }

    #[test]
    fn a_weekday_is_the_next_one_after_today() {
        assert_eq!(parse_date("mon", TODAY), Some(date(2026, 11, 30)));
        assert_eq!(parse_date("monday", TODAY), Some(date(2026, 11, 30)));
    }

    #[test]
    fn anything_else_names_no_day() {
        for typed in [
            "",
            "next week",
            "2026-13-01",
            "2026-02-30",
            "fr",
            "+d",
            "+3",
            "3d",
            "+-1d",
            "+3m",
            "Dec 24",
        ] {
            assert_eq!(parse_date(typed, TODAY), None, "{typed}");
        }
    }
}
