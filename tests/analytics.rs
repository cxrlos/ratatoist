//! The Analytics screen: the calculator's numbers, the fetches the tab asks
//! for, and how it draws, driven through the app on the demo account.

#![cfg(test)]

use jiff::Timestamp;
use jiff::civil::{Date, Weekday, date};
use jiff::tz::TimeZone;
use ratatoist::analytics::{
    self, HEATMAP_WEEKS, HeatLevel, Karma, StreakSpan, Trend, bar_length, heatmap, summary,
};
use ratatoist::todoist::model::CompletedStats;
use serde_json::{Value, json};

/// The stats body shaped from the OpenAPI schema, as
/// `HYPOTHETICAL_completed_stats.json` holds it.
fn stats_body() -> Value {
    serde_json::from_str(include_str!(
        "fixtures/todoist/HYPOTHETICAL_completed_stats.json"
    ))
    .unwrap()
}

fn stats() -> CompletedStats {
    serde_json::from_value(stats_body()).unwrap()
}

fn stats_with(change: impl FnOnce(&mut Value)) -> CompletedStats {
    let mut body = stats_body();
    change(&mut body);
    serde_json::from_value(body).unwrap()
}

/// Monday 23 November 2026, the demo account's day.
const TODAY: Date = date(2026, 11, 23);

#[test]
fn goals_count_today_and_this_week_against_their_goals() {
    let goals = summary(&stats(), TODAY).goals;

    assert_eq!((goals.today, goals.daily_goal), (3, 5));
    assert_eq!((goals.this_week, goals.weekly_goal), (3, 25));
    assert!(!goals.vacation);
    assert_eq!(goals.ignored, [Weekday::Saturday, Weekday::Sunday]);
}

#[test]
fn a_day_or_week_the_stats_lack_counts_none() {
    let goals = summary(&stats(), date(2026, 12, 25)).goals;

    assert_eq!((goals.today, goals.this_week), (0, 0));
}

#[test]
fn sunday_reads_as_0_or_7_and_ignored_days_list_monday_first() {
    let goals = summary(
        &stats_with(|body| body["goals"]["ignore_days"] = json!([7, 3, 0, 1, 9])),
        TODAY,
    )
    .goals;

    assert_eq!(
        goals.ignored,
        [Weekday::Monday, Weekday::Wednesday, Weekday::Sunday]
    );
}

#[test]
fn vacation_mode_is_on_when_set() {
    let goals = summary(
        &stats_with(|body| body["goals"]["vacation_mode"] = json!(1)),
        TODAY,
    )
    .goals;

    assert!(goals.vacation);
}

#[test]
fn karma_carries_its_score_trend_and_last_change() {
    assert_eq!(
        summary(&stats(), TODAY).karma,
        Some(Karma {
            score: 8432,
            trend: Trend::Up,
            last_change: 7,
        })
    );
    let down = stats_with(|body| body["karma_trend"] = json!("down"));
    assert_eq!(summary(&down, TODAY).karma.unwrap().trend, Trend::Down);
    let flat = stats_with(|body| body["karma_trend"] = json!("-"));
    assert_eq!(summary(&flat, TODAY).karma.unwrap().trend, Trend::Flat);
}

#[test]
fn karma_is_none_while_it_is_off_in_todoist() {
    let off = stats_with(|body| body["goals"]["karma_disabled"] = json!(1));

    assert_eq!(summary(&off, TODAY).karma, None);
}

#[test]
fn streaks_carry_their_dates() {
    let streaks = summary(&stats(), TODAY).streaks;

    assert_eq!(
        streaks.daily,
        StreakSpan {
            count: 4,
            dates: Some((date(2026, 11, 20), date(2026, 11, 23))),
        }
    );
    assert_eq!(
        streaks.longest_daily,
        StreakSpan {
            count: 12,
            dates: Some((date(2026, 9, 1), date(2026, 9, 12))),
        }
    );
    assert_eq!(streaks.weekly.count, 2);
    assert_eq!(
        streaks.longest_weekly.dates,
        Some((date(2026, 6, 1), date(2026, 7, 26)))
    );
}

#[test]
fn a_streak_with_no_dates_has_none() {
    let streaks = summary(
        &stats_with(|body| {
            body["goals"]["current_daily_streak"] =
                json!({ "count": 0, "start": null, "end": null });
        }),
        TODAY,
    )
    .streaks;

    assert_eq!(streaks.daily, StreakSpan::default());
}

#[test]
fn the_last_seven_days_come_oldest_first() {
    let days = summary(&stats(), TODAY).days;

    assert_eq!(days.len(), 7);
    assert_eq!(days[0].day, date(2026, 11, 17));
    assert_eq!(days[6].day, TODAY);
    assert_eq!(
        days.iter().map(|day| day.completed).collect::<Vec<_>>(),
        [2, 0, 6, 4, 1, 5, 3]
    );
}

#[test]
fn the_seven_day_bars_scale_to_the_busiest_day() {
    assert_eq!(bar_length(6, 6, 20), 20);
    assert_eq!(bar_length(3, 6, 20), 10);
    assert_eq!(bar_length(1, 6, 20), 4);
    assert_eq!(bar_length(1, 100, 20), 1);
    assert_eq!(bar_length(0, 6, 20), 0);
    assert_eq!(bar_length(0, 0, 20), 0);
}

#[test]
fn the_sparkline_levels_scale_to_the_busiest_week() {
    let weeks = summary(&stats(), TODAY).weeks;

    assert_eq!(
        weeks
            .iter()
            .map(|week| (week.completed, week.level))
            .collect::<Vec<_>>(),
        [(8, 4), (0, 0), (21, 8), (3, 2)]
    );
    assert_eq!(weeks[3].from, date(2026, 11, 23));
}

fn at(stamp: &str) -> Timestamp {
    stamp.parse().unwrap()
}

/// The cell of `day` in `map`.
fn cell(map: &analytics::Heatmap, day: Date) -> Option<(u32, u8)> {
    map.weeks
        .iter()
        .flat_map(|week| week.days.iter().flatten())
        .find(|cell| cell.day == day)
        .map(|cell| (cell.completed, cell.level))
}

#[test]
fn the_heatmap_has_twelve_monday_weeks_ending_with_today_s() {
    let since = date(2026, 9, 2);
    let map = heatmap(&[], since, TODAY, &TimeZone::UTC);

    assert_eq!(map.weeks.len(), HEATMAP_WEEKS);
    assert_eq!(map.weeks[11].monday, TODAY);
    assert_eq!(map.weeks[0].monday, date(2026, 9, 7));
    assert!(
        map.weeks
            .iter()
            .all(|week| week.monday.weekday() == Weekday::Monday)
    );
    // Today shows, tomorrow does not.
    assert_eq!(map.weeks[11].days[0].map(|cell| cell.completed), Some(0));
    assert_eq!(map.weeks[11].days[1], None);
    assert_eq!(map.max, 0);
    assert_eq!(map.legend, []);
}

#[test]
fn the_heatmap_leaves_out_the_days_the_window_does_not_cover() {
    // A Sunday: the first column's Monday is before the window's first day.
    let today = date(2026, 11, 29);
    let since = date(2026, 9, 8);
    let map = heatmap(&[], since, today, &TimeZone::UTC);

    assert_eq!(map.weeks[0].monday, date(2026, 9, 7));
    assert_eq!(map.weeks[0].days[0], None);
    assert_eq!(map.weeks[0].days[1], None);
    assert!(map.weeks[0].days[2].is_some());
}

#[test]
fn the_heatmap_buckets_by_day_in_a_non_utc_zone() {
    let tokyo = TimeZone::fixed(jiff::tz::offset(9));
    // 20:00 UTC on the 21st is 05:00 on the 22nd in Tokyo.
    let completions = [
        at("2026-11-21T20:00:00Z"),
        at("2026-11-21T14:59:59Z"),
        at("2026-11-21T15:00:00.000000Z"),
    ];

    let map = heatmap(&completions, date(2026, 9, 1), TODAY, &tokyo);

    assert_eq!(cell(&map, date(2026, 11, 21)).map(|c| c.0), Some(1));
    assert_eq!(cell(&map, date(2026, 11, 22)).map(|c| c.0), Some(2));
}

#[test]
fn the_heatmap_buckets_by_local_day_across_a_dst_change() {
    // New York leaves daylight time at 02:00 on Sunday 1 November 2026.
    let new_york = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
    let completions = [
        // 23:30 EDT on Saturday 31 October.
        at("2026-11-01T03:30:00Z"),
        // 00:30 EDT on Sunday 1 November.
        at("2026-11-01T04:30:00Z"),
        // 23:30 EST on Sunday 1 November.
        at("2026-11-02T04:30:00Z"),
        // 00:30 EST on Monday 2 November.
        at("2026-11-02T05:30:00Z"),
    ];

    let map = heatmap(&completions, date(2026, 9, 1), TODAY, &new_york);

    assert_eq!(cell(&map, date(2026, 10, 31)).map(|c| c.0), Some(1));
    assert_eq!(cell(&map, date(2026, 11, 1)).map(|c| c.0), Some(2));
    assert_eq!(cell(&map, date(2026, 11, 2)).map(|c| c.0), Some(1));
}

#[test]
fn the_heatmap_has_five_levels_scaled_to_the_busiest_day() {
    let on = |day: &str, count: usize| vec![at(&format!("{day}T12:00:00Z")); count];
    let completions: Vec<Timestamp> = [
        on("2026-11-16", 8),
        on("2026-11-17", 1),
        on("2026-11-18", 2),
        on("2026-11-19", 4),
        on("2026-11-20", 5),
        on("2026-11-21", 6),
    ]
    .concat();

    let map = heatmap(&completions, date(2026, 9, 1), TODAY, &TimeZone::UTC);

    assert_eq!(map.max, 8);
    assert_eq!(cell(&map, date(2026, 11, 22)), Some((0, 0)));
    assert_eq!(cell(&map, date(2026, 11, 17)), Some((1, 1)));
    assert_eq!(cell(&map, date(2026, 11, 18)), Some((2, 1)));
    assert_eq!(cell(&map, date(2026, 11, 19)), Some((4, 2)));
    assert_eq!(cell(&map, date(2026, 11, 20)), Some((5, 3)));
    assert_eq!(cell(&map, date(2026, 11, 21)), Some((6, 3)));
    assert_eq!(cell(&map, date(2026, 11, 16)), Some((8, 4)));
    assert_eq!(
        map.legend,
        [
            HeatLevel {
                level: 1,
                low: 1,
                high: 2
            },
            HeatLevel {
                level: 2,
                low: 3,
                high: 4
            },
            HeatLevel {
                level: 3,
                low: 5,
                high: 6
            },
            HeatLevel {
                level: 4,
                low: 7,
                high: 8
            },
        ]
    );
}

#[test]
fn a_quiet_heatmap_leaves_out_the_levels_no_count_reaches() {
    let completions = [at("2026-11-20T12:00:00Z"), at("2026-11-20T13:00:00Z")];

    let map = heatmap(&completions, date(2026, 9, 1), TODAY, &TimeZone::UTC);

    assert_eq!(
        map.legend,
        [
            HeatLevel {
                level: 2,
                low: 1,
                high: 1
            },
            HeatLevel {
                level: 4,
                low: 2,
                high: 2
            },
        ]
    );
    assert_eq!(cell(&map, date(2026, 11, 20)), Some((2, 4)));
}

#[tokio::test]
async fn http_client_reads_the_stats_from_tasks_completed_stats() {
    use ratatoist::auth::ApiToken;
    use ratatoist::todoist::{ClientConfig, HttpClient, TodoistClient};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/stats"))
        .and(header(
            "authorization",
            "Bearer fake-test-token-not-a-real-todoist-token",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(stats_body()))
        .expect(1)
        .mount(&server)
        .await;
    let config = ClientConfig {
        base_url: server.uri(),
        connect_timeout: std::time::Duration::from_millis(300),
        request_timeout: std::time::Duration::from_secs(2),
        retry_unit: std::time::Duration::from_millis(10),
    };
    let token = ApiToken::new("fake-test-token-not-a-real-todoist-token").unwrap();
    let client = HttpClient::with_config(&token, config).unwrap();

    let read = client.completed_stats().await.unwrap();

    assert_eq!(read, stats());
    assert_eq!(read.karma, 8432.0);
    assert_eq!(read.days_items.len(), 7);
    assert_eq!(read.week_items.len(), 4);
    assert_eq!(read.goals.ignore_days, [6, 0]);
    assert_eq!(read.goals.max_weekly_streak.count, 8);
}

mod screen {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use insta::assert_snapshot;
    use jiff::Zoned;
    use jiff::tz::TimeZone;
    use ratatoist::app::{App, Effect, Event, State};
    use ratatoist::todoist::model::{CompletedTasksResponse, Task};
    use ratatoist::todoist::sync::{SyncCommand, SyncResponse};
    use ratatoist::todoist::{ClientError, CompletedQuery, CompletedWindow, TodoistClient, demo};
    use ratatui::backend::TestBackend;
    use serde_json::{Value, json};

    use super::{stats, stats_with};

    fn now() -> Zoned {
        demo::NOW.to_zoned(TimeZone::UTC).unwrap()
    }

    fn key(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
    }

    fn ctrl(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
    }

    fn send(app: &mut App<TestBackend>, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
        events
            .into_iter()
            .flat_map(|event| app.handle(event).unwrap())
            .collect()
    }

    /// The demo account at `columns` x `rows`, on the Inbox.
    fn app_at(columns: u16, rows: u16) -> App<TestBackend> {
        let mut app = App::new(TestBackend::new(columns, rows), State::new(now())).unwrap();
        let sync: SyncResponse = serde_json::from_value(demo::account(&now()).sync).unwrap();
        app.handle(Event::Synced(Ok(Box::new(sync)))).unwrap();
        app
    }

    /// What `effects` ask for: whether the stats, and the completed tasks'
    /// queries.
    fn asks(effects: &[Effect]) -> (bool, Vec<CompletedQuery>) {
        let stats = effects.iter().any(|e| matches!(e, Effect::FetchStats));
        let completed = effects
            .iter()
            .filter_map(|e| match e {
                Effect::FetchCompletedTasks(query) => Some(query.clone()),
                _ => None,
            })
            .collect();
        (stats, completed)
    }

    fn demo_completed() -> Vec<Task> {
        let body = demo::account(&now()).completed;
        serde_json::from_value::<CompletedTasksResponse>(body)
            .unwrap()
            .into_tasks()
    }

    fn history_answer(result: Result<Vec<Task>, ClientError>) -> Event {
        Event::CompletedTasks {
            query: CompletedQuery {
                project_id: None,
                window: CompletedWindow::latest(now().date()),
            },
            result,
        }
    }

    /// The app on the Analytics tab with the fixture's stats and the demo
    /// account's completed tasks loaded.
    fn loaded_at(columns: u16, rows: u16) -> App<TestBackend> {
        let mut app = app_at(columns, rows);
        send(&mut app, [key('6')]);
        send(
            &mut app,
            [
                Event::Stats(Ok(Box::new(stats()))),
                history_answer(Ok(demo_completed())),
            ],
        );
        app
    }

    fn offline() -> ClientError {
        ClientError::Network("connection refused".to_owned())
    }

    fn rows(app: &App<TestBackend>) -> Vec<String> {
        let buffer = app.backend().buffer();
        let width = usize::from(buffer.area.width);
        buffer
            .content()
            .chunks(width)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    fn shows(app: &App<TestBackend>, text: &str) -> bool {
        rows(app).iter().any(|row| row.contains(text))
    }

    #[test]
    fn showing_the_tab_asks_for_the_stats_and_the_newest_window_of_all_projects() {
        let mut app = app_at(120, 36);

        let effects = send(&mut app, [key('6')]);

        assert_eq!(
            asks(&effects),
            (
                true,
                vec![CompletedQuery {
                    project_id: None,
                    window: CompletedWindow::latest(now().date()),
                }]
            )
        );
    }

    #[test]
    fn the_tab_asks_once_while_nothing_changed() {
        let mut app = loaded_at(120, 36);

        let effects = send(&mut app, [key('1'), key('6')]);

        assert_eq!(asks(&effects), (false, vec![]));
    }

    #[test]
    fn the_tab_does_not_ask_again_while_an_ask_is_in_flight() {
        let mut app = app_at(120, 36);
        send(&mut app, [key('6')]);

        let effects = send(&mut app, [key('1'), key('6')]);

        assert_eq!(asks(&effects), (false, vec![]));
    }

    fn the_completion(effects: &[Effect]) -> SyncCommand {
        effects
            .iter()
            .find_map(|e| match e {
                Effect::SendCommands(commands) => commands.first().cloned(),
                _ => None,
            })
            .expect("a completion went out")
    }

    fn answer(app: &mut App<TestBackend>, command: &SyncCommand, status: Value) {
        let body = json!({
            "full_sync": false,
            "sync_token": "after-write",
            "sync_status": { command.uuid.clone(): status },
        });
        app.handle(Event::CommandsSent {
            uuids: vec![command.uuid.clone()],
            result: Ok(Box::new(serde_json::from_value(body).unwrap())),
        })
        .unwrap();
    }

    #[test]
    fn the_tab_asks_again_once_a_completion_settled() {
        let mut app = loaded_at(120, 36);
        let completion = the_completion(&send(&mut app, [key('1'), key('x')]));
        assert_eq!(completion.r#type, "item_close");

        let unanswered = send(&mut app, [key('6')]);
        answer(&mut app, &completion, json!("ok"));
        let settled = send(&mut app, [key('1'), key('6')]);
        send(
            &mut app,
            [
                Event::Stats(Ok(Box::new(stats()))),
                history_answer(Ok(vec![])),
            ],
        );
        let after = send(&mut app, [key('1'), key('6')]);

        assert_eq!(asks(&unanswered), (false, vec![]));
        assert!(asks(&settled).0);
        assert_eq!(asks(&settled).1.len(), 1);
        assert_eq!(asks(&after), (false, vec![]));
    }

    #[test]
    fn a_rejected_completion_asks_nothing_again() {
        let mut app = loaded_at(120, 36);
        let completion = the_completion(&send(&mut app, [key('1'), key('x')]));
        answer(
            &mut app,
            &completion,
            json!({ "error_code": 22, "error": "Item not found", "error_tag": "ITEM_NOT_FOUND" }),
        );

        let effects = send(&mut app, [key('6')]);

        assert_eq!(asks(&effects), (false, vec![]));
    }

    #[test]
    fn a_completion_settled_during_an_ask_asks_again_on_the_next_showing() {
        let mut app = loaded_at(120, 36);
        let completion = the_completion(&send(&mut app, [key('1'), key('x')]));
        answer(&mut app, &completion, json!("ok"));
        send(&mut app, [key('6')]);
        // A second completion settles while that ask is in flight.
        let second = the_completion(&send(&mut app, [key('1'), key('x')]));
        answer(&mut app, &second, json!("ok"));
        send(
            &mut app,
            [
                Event::Stats(Ok(Box::new(stats()))),
                history_answer(Ok(vec![])),
            ],
        );

        let effects = send(&mut app, [key('6')]);

        assert!(asks(&effects).0);
    }

    #[test]
    fn a_project_s_completed_tasks_stay_out_of_the_heatmap() {
        let mut app = app_at(120, 36);
        send(&mut app, [key('6')]);
        send(
            &mut app,
            [
                Event::Stats(Ok(Box::new(stats()))),
                Event::CompletedTasks {
                    query: CompletedQuery {
                        project_id: Some("p-home".to_owned()),
                        window: CompletedWindow::latest(now().date()),
                    },
                    result: Ok(demo_completed()),
                },
            ],
        );

        assert!(!shows(&app, "12 weeks"));
        assert!(shows(&app, "Loading analytics"));
    }

    #[test]
    fn a_failure_keeps_the_numbers_loaded_and_logs() {
        let mut app = loaded_at(120, 36);
        let completion = the_completion(&send(&mut app, [key('1'), key('x')]));
        answer(&mut app, &completion, json!("ok"));
        send(&mut app, [key('6')]);
        let logged = app.state().failures.len();

        send(&mut app, [Event::Stats(Err(offline()))]);

        assert!(shows(&app, "Could not load the completion stats"));
        assert!(shows(&app, "8432 ↑"));
        assert_eq!(app.state().failures.len(), logged + 1);
        assert_eq!(
            app.state().failures.newest().unwrap().action,
            "load the completion stats"
        );
    }

    #[test]
    fn a_failure_with_nothing_loaded_asks_again_on_the_next_showing() {
        let mut app = app_at(120, 36);
        send(&mut app, [key('6')]);
        send(
            &mut app,
            [Event::Stats(Err(offline())), history_answer(Err(offline()))],
        );

        let effects = send(&mut app, [key('1'), key('6')]);

        assert!(asks(&effects).0);
        assert_eq!(asks(&effects).1.len(), 1);
    }

    #[test]
    fn the_moves_scroll_the_screen_and_stop_at_its_last_row() {
        let mut app = loaded_at(80, 24);
        let top = rows(&app);

        send(&mut app, [key('j')]);
        let one_down = rows(&app);
        send(&mut app, [key('G')]);
        let bottom = rows(&app);
        send(&mut app, [key('j')]);
        let past = rows(&app);
        send(&mut app, [key('g'), key('g')]);
        let back = rows(&app);
        send(&mut app, [ctrl('d')]);
        let half = rows(&app);

        assert_ne!(one_down, top);
        assert!(bottom.iter().any(|row| row.contains("none")), "{bottom:#?}");
        assert_eq!(past, bottom);
        assert_eq!(back, top);
        assert_ne!(half, top);
        assert_ne!(half, one_down);
    }

    #[test]
    fn k_and_ctrl_u_scroll_back_up_and_stop_at_the_top() {
        let mut app = loaded_at(80, 24);
        let top = rows(&app);
        send(&mut app, [key('G')]);
        let bottom = rows(&app);

        send(&mut app, [key('k')]);
        let one_up = rows(&app);
        send(&mut app, [ctrl('u')]);
        let half_up = rows(&app);
        send(&mut app, (0..20).map(|_| ctrl('u')));
        let back = rows(&app);
        send(&mut app, [key('k')]);
        let past = rows(&app);

        assert_ne!(bottom, top);
        assert_ne!(one_up, bottom);
        assert_ne!(half_up, one_up);
        assert_eq!(back, top);
        assert_eq!(past, top);
    }

    #[test]
    fn karma_off_says_so_in_place_of_the_score() {
        let mut app = app_at(120, 36);
        send(&mut app, [key('6')]);
        let off = stats_with(|body| body["goals"]["karma_disabled"] = json!(1));
        send(&mut app, [Event::Stats(Ok(Box::new(off)))]);

        assert!(shows(&app, "Karma is off in Todoist"));
        assert!(!shows(&app, "8432"));
    }

    #[test]
    fn vacation_mode_says_so_under_the_goals() {
        let mut app = app_at(120, 36);
        send(&mut app, [key('6')]);
        let away = stats_with(|body| body["goals"]["vacation_mode"] = json!(1));
        send(&mut app, [Event::Stats(Ok(Box::new(away)))]);

        assert!(shows(&app, "Vacation mode is on"));
    }

    #[test]
    fn loaded_at_120x36() {
        assert_snapshot!(loaded_at(120, 36).backend());
    }

    #[test]
    fn loaded_at_80x24() {
        assert_snapshot!(loaded_at(80, 24).backend());
    }

    #[test]
    fn loaded_and_scrolled_to_the_bottom_at_80x24() {
        let mut app = loaded_at(80, 24);
        send(&mut app, [key('G')]);
        assert_snapshot!(app.backend());
    }

    fn loading_at(columns: u16, rows: u16) -> App<TestBackend> {
        let mut app = app_at(columns, rows);
        send(&mut app, [key('6')]);
        app
    }

    #[test]
    fn loading_at_120x36() {
        assert_snapshot!(loading_at(120, 36).backend());
    }

    #[test]
    fn loading_at_80x24() {
        assert_snapshot!(loading_at(80, 24).backend());
    }

    fn failed_at(columns: u16, rows: u16) -> App<TestBackend> {
        let mut app = app_at(columns, rows);
        send(&mut app, [key('6')]);
        send(
            &mut app,
            [Event::Stats(Err(offline())), history_answer(Err(offline()))],
        );
        app
    }

    #[test]
    fn failed_at_120x36() {
        assert_snapshot!(failed_at(120, 36).backend());
    }

    #[test]
    fn failed_at_80x24() {
        assert_snapshot!(failed_at(80, 24).backend());
    }

    fn karma_off_at(columns: u16, rows: u16) -> App<TestBackend> {
        let mut app = app_at(columns, rows);
        send(&mut app, [key('6')]);
        let off = stats_with(|body| {
            body["goals"]["karma_disabled"] = json!(1);
            body["goals"]["vacation_mode"] = json!(1);
        });
        send(
            &mut app,
            [
                Event::Stats(Ok(Box::new(off))),
                history_answer(Ok(demo_completed())),
            ],
        );
        app
    }

    #[test]
    fn karma_off_and_on_vacation_at_120x36() {
        assert_snapshot!(karma_off_at(120, 36).backend());
    }

    #[test]
    fn karma_off_and_on_vacation_at_80x24() {
        assert_snapshot!(karma_off_at(80, 24).backend());
    }

    #[tokio::test]
    async fn the_demo_account_s_stats_count_its_completed_tasks() {
        let client = demo::client(&now());

        let stats = client.completed_stats().await.unwrap();

        assert_eq!(client.completed_stats().await.unwrap(), stats);
        assert_eq!(stats.goals.karma_disabled, 0);
        assert_eq!(stats.completed_count, 8);
        assert_eq!(
            stats
                .days_items
                .iter()
                .map(|day| day.total_completed)
                .collect::<Vec<_>>(),
            [1, 1, 1, 1, 2, 1, 0]
        );
        assert_eq!(stats.week_items.len(), 4);
        assert_eq!(stats.week_items[2].total_completed, 8);
        assert_eq!(stats.goals.current_daily_streak.count, 7);
        assert_eq!(
            stats.goals.current_daily_streak.start.as_deref(),
            Some("2026-11-16")
        );
        assert_eq!(stats.goals.current_weekly_streak.count, 1);
    }
}
