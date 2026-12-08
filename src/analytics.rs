//! The analytics calculator: turns Todoist's completion stats and the
//! completed tasks into the numbers the Analytics screen draws (goals,
//! streaks, the last seven days, four weeks and the twelve-week heatmap).
//! Pure: it reads no clock, and every date comes from its caller.

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;

use crate::todoist::model::{CompletedStats, Streak};

/// How many weeks the heatmap shows, the newest ending with this week.
pub const HEATMAP_WEEKS: usize = 12;
/// The sparkline's levels above nothing: `▁` to `█`.
pub const SPARK_LEVELS: u8 = 8;
/// The heatmap's levels above nothing.
pub const HEAT_LEVELS: u8 = 4;

/// The numbers the stats give: karma, goals, streaks, the last seven days
/// and the last four weeks.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// `None` while karma is off in Todoist.
    pub karma: Option<Karma>,
    pub goals: Goals,
    pub streaks: Streaks,
    /// Oldest first.
    pub days: Vec<DayCount>,
    /// Oldest first.
    pub weeks: Vec<WeekCount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Karma {
    pub score: i64,
    pub trend: Trend,
    /// The net change of the latest karma update.
    pub last_change: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    Up,
    Down,
    Flat,
}

/// Today's and this week's completions against their goals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goals {
    pub today: u32,
    pub daily_goal: u32,
    pub this_week: u32,
    pub weekly_goal: u32,
    pub vacation: bool,
    /// The days that do not count toward the daily goal, Monday first.
    pub ignored: Vec<Weekday>,
}

/// The current and longest streaks, daily and weekly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Streaks {
    pub daily: StreakSpan,
    pub longest_daily: StreakSpan,
    pub weekly: StreakSpan,
    pub longest_weekly: StreakSpan,
}

/// A streak's length and, when it has any, its first and last day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StreakSpan {
    pub count: u32,
    pub dates: Option<(Date, Date)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayCount {
    pub day: Date,
    pub completed: u32,
}

/// One week's completions and its sparkline level, 0 for none, else 1 to
/// [`SPARK_LEVELS`] scaled to the busiest of the weeks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeekCount {
    pub from: Date,
    pub to: Date,
    pub completed: u32,
    pub level: u8,
}

/// Completions per day for [`HEATMAP_WEEKS`] weeks, a column per week from
/// Monday to Sunday, the newest week last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heatmap {
    pub weeks: Vec<HeatWeek>,
    /// The most completed on one day.
    pub max: u32,
    /// Each level that some count reaches, with the counts it covers.
    pub legend: Vec<HeatLevel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeatWeek {
    pub monday: Date,
    /// Monday to Sunday; `None` for a day after today or before the
    /// loaded tasks begin.
    pub days: [Option<HeatCell>; 7],
}

/// One day's completions and its level, 0 for none, else 1 to
/// [`HEAT_LEVELS`] scaled to the busiest day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeatCell {
    pub day: Date,
    pub completed: u32,
    pub level: u8,
}

/// The counts from `low` to `high` that show as `level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeatLevel {
    pub level: u8,
    pub low: u32,
    pub high: u32,
}

/// The stats' numbers for a user whose day is `today`.
pub fn summary(stats: &CompletedStats, today: Date) -> Summary {
    let goals = &stats.goals;
    let mut days: Vec<DayCount> = stats
        .days_items
        .iter()
        .filter_map(|item| {
            Some(DayCount {
                day: item.date.parse().ok()?,
                completed: item.total_completed,
            })
        })
        .collect();
    days.sort_by_key(|day| day.day);
    let mut weeks: Vec<(Date, Date, u32)> = stats
        .week_items
        .iter()
        .filter_map(|item| {
            Some((
                item.from.parse().ok()?,
                item.to.parse().ok()?,
                item.total_completed,
            ))
        })
        .collect();
    weeks.sort_by_key(|week| week.0);
    let busiest_week = weeks.iter().map(|week| week.2).max().unwrap_or(0);
    let weeks: Vec<WeekCount> = weeks
        .into_iter()
        .map(|(from, to, completed)| WeekCount {
            from,
            to,
            completed,
            level: level(completed, busiest_week, SPARK_LEVELS),
        })
        .collect();
    let today_count = days
        .iter()
        .find(|day| day.day == today)
        .map_or(0, |day| day.completed);
    let week_count = weeks
        .iter()
        .find(|week| week.from <= today && today <= week.to)
        .map_or(0, |week| week.completed);
    let mut ignored: Vec<Weekday> = goals
        .ignore_days
        .iter()
        .filter_map(|&n| weekday(n))
        .collect();
    ignored.sort_by_key(|day| day.to_monday_one_offset());
    ignored.dedup();
    Summary {
        karma: (goals.karma_disabled == 0).then(|| Karma {
            score: stats.karma.round() as i64,
            trend: match stats.karma_trend.as_str() {
                "up" => Trend::Up,
                "down" => Trend::Down,
                _ => Trend::Flat,
            },
            last_change: stats.karma_last_update.round() as i64,
        }),
        goals: Goals {
            today: today_count,
            daily_goal: goals.daily_goal,
            this_week: week_count,
            weekly_goal: goals.weekly_goal,
            vacation: goals.vacation_mode != 0,
            ignored,
        },
        streaks: Streaks {
            daily: span(&goals.current_daily_streak),
            longest_daily: span(&goals.max_daily_streak),
            weekly: span(&goals.current_weekly_streak),
            longest_weekly: span(&goals.max_weekly_streak),
        },
        days,
        weeks,
    }
}

/// The weekday Todoist numbers `n`: 1 for Monday to 6 for Saturday, and
/// Sunday as 0 (the v1 API) or 7 (the Sync API).
fn weekday(n: u8) -> Option<Weekday> {
    match n {
        0 | 7 => Some(Weekday::Sunday),
        1..=6 => Weekday::from_monday_one_offset(n as i8).ok(),
        _ => None,
    }
}

fn span(streak: &Streak) -> StreakSpan {
    let parse = |day: &Option<String>| day.as_deref().and_then(|day| day.parse::<Date>().ok());
    StreakSpan {
        count: streak.count,
        dates: parse(&streak.start).zip(parse(&streak.end)),
    }
}

/// `count` as a level from 1 to `levels` scaled to `max`, 0 for none.
fn level(count: u32, max: u32, levels: u8) -> u8 {
    if count == 0 || max == 0 {
        return 0;
    }
    let scaled = (u64::from(count) * u64::from(levels)).div_ceil(u64::from(max));
    scaled.clamp(1, u64::from(levels)) as u8
}

/// How many cells of `room` a bar for `count` takes, scaled so `max` fills
/// it; at least one for any count above none.
pub fn bar_length(count: u32, max: u32, room: usize) -> usize {
    if count == 0 || max == 0 {
        return 0;
    }
    let cells = (count as usize).saturating_mul(room).div_ceil(max as usize);
    cells.clamp(1, room.max(1))
}

/// The day each completion falls on in `zone`, bucketed into the heatmap
/// of the [`HEATMAP_WEEKS`] weeks up to the one holding `today`. Days
/// after `today` and up to `since`, the first day of the loaded window
/// (only partly covered east of UTC), have no cell.
pub fn heatmap(completions: &[Timestamp], since: Date, today: Date, zone: &TimeZone) -> Heatmap {
    let this_monday = monday_of(today);
    let first_monday = this_monday
        .checked_sub(jiff::Span::new().weeks((HEATMAP_WEEKS - 1) as i64))
        .unwrap_or(this_monday);
    let mut counts = vec![[0u32; 7]; HEATMAP_WEEKS];
    for at in completions {
        let day = at.to_zoned(zone.clone()).date();
        if let Ok(offset) = usize::try_from((day - first_monday).get_days())
            && let Some(count) = counts
                .get_mut(offset / 7)
                .and_then(|week| week.get_mut(offset % 7))
        {
            *count += 1;
        }
    }
    let shown = |day: Date| day > since && day <= today;
    let max = counts
        .iter()
        .flatten()
        .enumerate()
        .filter(|&(i, _)| day_at(first_monday, i).is_some_and(shown))
        .map(|(_, &count)| count)
        .max()
        .unwrap_or(0);
    let weeks = counts
        .iter()
        .enumerate()
        .map(|(week, week_counts)| {
            let mut index = week * 7;
            let days = week_counts.map(|completed| {
                let day = day_at(first_monday, index);
                index += 1;
                day.filter(|&day| shown(day)).map(|day| HeatCell {
                    day,
                    completed,
                    level: level(completed, max, HEAT_LEVELS),
                })
            });
            HeatWeek {
                monday: day_at(first_monday, week * 7).unwrap_or(first_monday),
                days,
            }
        })
        .collect();
    Heatmap {
        weeks,
        max,
        legend: legend(max),
    }
}

fn day_at(first: Date, offset: usize) -> Option<Date> {
    first
        .checked_add(jiff::Span::new().days(offset as i64))
        .ok()
}

fn monday_of(day: Date) -> Date {
    let back = i64::from(day.weekday().to_monday_zero_offset());
    day.checked_sub(jiff::Span::new().days(back)).unwrap_or(day)
}

/// The counts each heatmap level covers when the busiest day had `max`:
/// level `k` is every count up to `k` quarters of `max`.
fn legend(max: u32) -> Vec<HeatLevel> {
    let bound = |k: u32| (u64::from(k) * u64::from(max) / u64::from(HEAT_LEVELS)) as u32;
    (1..=u32::from(HEAT_LEVELS))
        .filter_map(|k| {
            let low = bound(k - 1) + 1;
            let high = bound(k);
            (low <= high).then_some(HeatLevel {
                level: k as u8,
                low,
                high,
            })
        })
        .collect()
}

/// When each completed task was completed, leaving out any without a time
/// Todoist gave.
pub fn completion_times<'a>(
    completed_at: impl IntoIterator<Item = Option<&'a str>>,
) -> Vec<Timestamp> {
    completed_at
        .into_iter()
        .filter_map(|at| at?.parse().ok())
        .collect()
}
