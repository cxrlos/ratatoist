//! The real client against a local fake server, the fixtures it parses, and
//! the fake client the app and `--demo` use.

// clippy's allow-unwrap-in-tests does not cover helpers outside #[test] functions.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use jiff::civil::date;
use ratatoist::auth::ApiToken;
use ratatoist::todoist::fake::CommandMatch;
use ratatoist::todoist::model::{CompletedTasksResponse, Paginated, Task, UserInfo};
use ratatoist::todoist::sync::{SyncCommand, SyncCommandError, SyncRequest, SyncResponse};
use ratatoist::todoist::{
    ActivityObject, ActivityPage, ActivityQuery, ClientConfig, ClientError, CompletedQuery,
    CompletedWindow, FakeClient, HttpClient, LiveMessage, TodoistClient,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Not a Todoist token; nothing here reaches Todoist.
const TOKEN: &str = "fake-test-token-not-a-real-todoist-token";

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/todoist");

fn fixture(name: &str) -> Value {
    let text = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Port 1 is privileged, so no test can listen there and a connection to it
/// is refused at once.
const UNREACHABLE: &str = "http://127.0.0.1:1";

fn tiny_config(base_url: String) -> ClientConfig {
    ClientConfig {
        base_url,
        connect_timeout: Duration::from_millis(300),
        request_timeout: Duration::from_secs(2),
        retry_unit: Duration::from_millis(10),
    }
}

fn config_for(server: &MockServer) -> ClientConfig {
    tiny_config(server.uri())
}

fn client_with(config: ClientConfig) -> HttpClient {
    HttpClient::with_config(&ApiToken::new(TOKEN).unwrap(), config).unwrap()
}

fn client_for(server: &MockServer) -> HttpClient {
    client_with(config_for(server))
}

fn command(kind: &str, uuid: &str) -> SyncCommand {
    SyncCommand {
        r#type: kind.to_owned(),
        temp_id: None,
        uuid: uuid.to_owned(),
        args: json!({ "id": "6Jf8VQXxpwv56VT1" }),
    }
}

fn write_request(commands: Vec<SyncCommand>) -> SyncRequest {
    SyncRequest {
        sync_token: "hypothetical-sync-token-0002".to_owned(),
        resource_types: vec![],
        commands,
    }
}

#[tokio::test]
async fn sends_the_token_as_a_bearer_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_user.json")))
        .expect(1)
        .mount(&server)
        .await;

    let user = client_for(&server).user().await.unwrap();

    assert_eq!(user.id, "1000001");
    assert_eq!(
        user.websocket_url.as_deref(),
        Some("wss://ws.example.com/ws?token=hypothetical")
    );
}

#[tokio::test]
async fn sync_posts_the_commands_as_json_and_reads_each_status() {
    let server = MockServer::start().await;
    let mut add = command("item_add", "e5f6a7b8-0000-4000-8000-000000000002");
    add.temp_id = Some("a1b2c3d4-0000-4000-8000-000000000001".to_owned());
    add.args = json!({ "content": "Buy compost", "project_id": "6Jf8VQXxpwv56VQ8" });
    let close = command("item_close", "6f3a9c4e-1b2d-4e5f-8a9b-0c1d2e3f4a5b");
    Mock::given(method("POST"))
        .and(path("/sync"))
        .and(body_json(json!({
            "sync_token": "hypothetical-sync-token-0002",
            "resource_types": [],
            "commands": [
                {
                    "type": "item_add",
                    "temp_id": "a1b2c3d4-0000-4000-8000-000000000001",
                    "uuid": "e5f6a7b8-0000-4000-8000-000000000002",
                    "args": { "content": "Buy compost", "project_id": "6Jf8VQXxpwv56VQ8" }
                },
                {
                    "type": "item_close",
                    "uuid": "6f3a9c4e-1b2d-4e5f-8a9b-0c1d2e3f4a5b",
                    "args": { "id": "6Jf8VQXxpwv56VT1" }
                }
            ]
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_command_results.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let response = client_for(&server)
        .sync(write_request(vec![add, close]))
        .await
        .unwrap();

    assert_eq!(response.sync_status.len(), 2);
    assert!(!response.sync_status["e5f6a7b8-0000-4000-8000-000000000002"].is_err());
    assert_eq!(
        response.sync_status["6f3a9c4e-1b2d-4e5f-8a9b-0c1d2e3f4a5b"].error_message(),
        Some("Item not found")
    );
    // Todoist maps the command's temp_id, not its uuid, to the new id.
    assert_eq!(
        response.temp_id_mapping["a1b2c3d4-0000-4000-8000-000000000001"],
        "6Jf8VQXxpwv56VT9"
    );
}

#[tokio::test]
async fn quick_add_posts_the_text_and_asks_for_the_parse() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tasks/quick"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .and(body_json(json!({
            "text": "Buy milk tomorrow p2 @errands #Home",
            "meta": true,
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_quick_add.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let task = client_for(&server)
        .quick_add("Buy milk tomorrow p2 @errands #Home")
        .await
        .unwrap();

    assert_eq!(task.id, "6Jf8VQXxpwv56VTA");
    assert_eq!(task.content, "Buy milk");
    assert_eq!(task.labels, ["errands"]);
    assert_eq!(task.due.unwrap().string.as_deref(), Some("tomorrow"));
}

#[tokio::test]
async fn quick_add_maps_errors_like_the_other_routes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tasks/quick"))
        .respond_with(ResponseTemplate::new(400).set_body_string("Invalid argument value"))
        .mount(&server)
        .await;

    let error = client_for(&server).quick_add("x").await.unwrap_err();

    assert_eq!(
        error,
        ClientError::Http {
            status: 400,
            message: "Invalid argument value".to_owned()
        }
    );
}

#[tokio::test]
async fn quick_add_waits_out_a_429() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tasks/quick"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "1"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tasks/quick"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_quick_add.json")),
        )
        .mount(&server)
        .await;

    let task = client_for(&server).quick_add("Buy milk").await.unwrap();
    assert_eq!(task.content, "Buy milk");
}

#[tokio::test]
async fn the_fake_records_each_quick_add_and_can_fail_it() {
    let fake = FakeClient::new().with_quick_add(fixture("HYPOTHETICAL_quick_add.json"));

    let task = fake.quick_add("Buy milk tomorrow").await.unwrap();
    fake.fail_quick_add(ClientError::Network("offline".to_owned()));
    let error = fake.quick_add("Call mum").await.unwrap_err();

    assert_eq!(task.id, "6Jf8VQXxpwv56VTA");
    assert_eq!(error, ClientError::Network("offline".to_owned()));
    assert_eq!(fake.quick_adds(), ["Buy milk tomorrow", "Call mum"]);
}

#[tokio::test]
async fn comments_follow_the_cursor_to_the_last_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/comments"))
        .and(query_param("task_id", "6Jf8VQXxpwv56VT2"))
        .and(query_param_is_missing("cursor"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_comments_page_1.json")),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/comments"))
        .and(query_param("task_id", "6Jf8VQXxpwv56VT2"))
        .and(query_param("cursor", "hypothetical-cursor-2"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_comments_page_2.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let comments = client_for(&server)
        .comments("6Jf8VQXxpwv56VT2")
        .await
        .unwrap();

    let ids: Vec<&str> = comments.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["6Jf8VQXxpwv56VN1", "6Jf8VQXxpwv56VN2"]);
}

#[tokio::test]
async fn paging_stops_after_fifty_pages() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "id": "c1", "content": "again" }],
            "next_cursor": "always-more"
        })))
        .expect(50)
        .mount(&server)
        .await;

    let comments = client_for(&server).comments("t1").await.unwrap();

    assert_eq!(comments.len(), 50);
}

fn window() -> CompletedWindow {
    CompletedWindow::latest(date(2026, 11, 23))
}

fn query(project_id: Option<&str>) -> CompletedQuery {
    CompletedQuery {
        project_id: project_id.map(str::to_owned),
        window: window(),
    }
}

#[tokio::test]
async fn completed_tasks_load_one_window_by_completion_date() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/by_completion_date"))
        .and(query_param("since", "2026-09-02T00:00:00Z"))
        .and(query_param("until", "2026-11-25T00:00:00Z"))
        .and(query_param("project_id", "6Jf8VQXxpwv56VQ8"))
        .and(query_param_is_missing("annotate_items"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_completed_tasks.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let tasks = client_for(&server)
        .completed_tasks(query(Some("6Jf8VQXxpwv56VQ8")))
        .await
        .unwrap();

    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].priority, 4);
    assert_eq!(tasks[1].content, "Sharpen the shears");
    assert!(tasks.iter().all(|task| task.checked));
}

#[tokio::test]
async fn an_older_window_ends_where_the_newer_one_starts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/by_completion_date"))
        .and(query_param("since", "2026-06-10T00:00:00Z"))
        .and(query_param("until", "2026-09-02T00:00:00Z"))
        .and(query_param_is_missing("project_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "items": [] })))
        .expect(1)
        .mount(&server)
        .await;

    let older = CompletedQuery {
        project_id: None,
        window: window().before(),
    };
    let tasks = client_for(&server).completed_tasks(older).await.unwrap();

    assert!(tasks.is_empty());
}

#[tokio::test]
async fn completed_tasks_follow_the_cursor_with_the_same_window() {
    // Todoist's cursors are `[0-9a-zA-Z_-]`; these characters prove the
    // cursor is encoded, not pasted into the URL.
    let cursor = "a+b/c=d&e";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/by_completion_date"))
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{ "id": "t1", "content": "first page" }],
            "next_cursor": cursor,
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/by_completion_date"))
        .and(query_param("cursor", cursor))
        .and(query_param("since", "2026-09-02T00:00:00Z"))
        .and(query_param("until", "2026-11-25T00:00:00Z"))
        .and(query_param("project_id", "p 1&x=y"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{ "id": "t2", "content": "last page" }],
        })))
        .expect(1)
        .mount(&server)
        .await;

    let tasks = client_for(&server)
        .completed_tasks(query(Some("p 1&x=y")))
        .await
        .unwrap();

    let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["t1", "t2"]);
}

#[tokio::test]
async fn comments_encode_the_task_id_and_cursor() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/comments"))
        .and(query_param("task_id", "t+1/2=3"))
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "id": "c1" }],
            "next_cursor": "x+y/z=",
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/comments"))
        .and(query_param("task_id", "t+1/2=3"))
        .and(query_param("cursor", "x+y/z="))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "id": "c2" }],
            "next_cursor": null,
        })))
        .expect(1)
        .mount(&server)
        .await;

    let comments = client_for(&server).comments("t+1/2=3").await.unwrap();

    assert_eq!(comments.len(), 2);
}

#[tokio::test]
async fn a_slow_response_times_out_as_a_network_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture("HYPOTHETICAL_user.json"))
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&server)
        .await;
    let client = client_with(ClientConfig {
        request_timeout: Duration::from_millis(200),
        ..config_for(&server)
    });

    let started = Instant::now();
    let error = client.user().await.unwrap_err();

    assert!(matches!(error, ClientError::Network(_)), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn an_unreachable_server_is_a_network_error() {
    let client = client_with(tiny_config(UNREACHABLE.to_owned()));

    let error = client.user().await.unwrap_err();

    assert!(matches!(error, ClientError::Network(_)), "{error:?}");
}

#[tokio::test]
async fn a_429_waits_for_retry_after_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "5"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sync"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_command_results.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let started = Instant::now();
    let response = client_for(&server).sync(write_request(vec![])).await;

    assert!(response.is_ok(), "{response:?}");
    // Five units of 10 ms, plus at most two units of jitter.
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(50), "{waited:?}");
}

#[tokio::test]
async fn a_huge_retry_after_is_capped_at_sixty_units() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", u64::MAX.to_string()))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_user.json")))
        .expect(1)
        .mount(&server)
        .await;
    let client = client_for(&server);

    let started = Instant::now();
    let user = tokio::time::timeout(Duration::from_secs(3), client.user()).await;

    assert!(matches!(user, Ok(Ok(_))), "{user:?}");
    // Sixty units of 10 ms, jitter included.
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(600), "{waited:?}");
}

#[tokio::test]
async fn a_429_that_never_clears_is_rate_limited_with_the_body_wait() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "error": "Too many requests",
            "error_code": 35,
            "error_extra": { "retry_after": 3 }
        })))
        .expect(4)
        .mount(&server)
        .await;

    let error = client_for(&server)
        .sync(write_request(vec![]))
        .await
        .unwrap_err();

    assert_eq!(
        error,
        ClientError::RateLimited {
            retry_after: Some(Duration::from_secs(3))
        }
    );
}

/// Collects everything a `tracing` subscriber writes.
#[derive(Clone, Default)]
struct CapturedLogs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for CapturedLogs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl CapturedLogs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// The process-wide trace-level log of this test binary. A scoped subscriber
/// races tracing's global callsite cache against tests running in parallel,
/// so this one is global and also sees every other test's calls.
fn captured_logs() -> &'static CapturedLogs {
    static LOGS: std::sync::OnceLock<CapturedLogs> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = CapturedLogs::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
        logs
    })
}

#[tokio::test]
async fn no_client_call_logs_the_token_even_at_trace_level() {
    let logs = captured_logs();

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_user.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/comments"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_comments_page_2.json")),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/by_completion_date"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sync"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sync"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_command_results.json")),
        )
        .mount(&server)
        .await;
    let client = client_for(&server);

    client.user().await.unwrap();
    client.comments("6Jf8VQXxpwv56VT2").await.unwrap();
    let completed = client.completed_tasks(query(None)).await;
    let synced = client
        .sync(write_request(vec![command("item_close", "6f3a9c4e")]))
        .await;

    assert_eq!(completed.unwrap_err(), ClientError::Unauthorized);
    assert!(synced.is_ok(), "{synced:?}");
    let text = logs.text();
    assert!(text.contains("rate limited"), "nothing captured: {text}");
    assert!(text.contains("sync complete"), "nothing captured: {text}");
    assert!(!text.contains(TOKEN), "the token reached the log:\n{text}");
}

#[tokio::test]
async fn a_401_is_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string("Unauthorized"))
        .mount(&server)
        .await;

    let error = client_for(&server)
        .sync(write_request(vec![]))
        .await
        .unwrap_err();

    assert_eq!(error, ClientError::Unauthorized);
    assert!(!error.to_string().contains(TOKEN));
}

#[tokio::test]
async fn a_401_whose_body_is_cut_off_is_still_unauthorized() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).await;
        // Promises 100 bytes of body, sends 5, then hangs up.
        stream
            .write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 100\r\n\r\nshort")
            .await
            .unwrap();
    });
    let client = client_with(tiny_config(format!("http://{address}")));

    let error = client.user().await.unwrap_err();

    assert_eq!(error, ClientError::Unauthorized);
}

#[tokio::test]
async fn another_status_is_an_http_error_with_the_body() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503).set_body_string("Service Unavailable\n"))
        .mount(&server)
        .await;

    let error = client_for(&server).user().await.unwrap_err();

    assert_eq!(
        error,
        ClientError::Http {
            status: 503,
            message: "Service Unavailable".to_owned()
        }
    );
}

#[tokio::test]
async fn a_body_that_is_not_the_expected_json_is_a_decode_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>maintenance</html>"))
        .mount(&server)
        .await;

    let error = client_for(&server).user().await.unwrap_err();

    assert!(matches!(error, ClientError::Decode(_)), "{error:?}");
}

#[test]
fn every_fixture_parses_into_the_model() {
    let mut names: Vec<String> = std::fs::read_dir(FIXTURES)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".json") && name != "openapi-map.json")
        .collect();
    names.sort();

    for name in &names {
        let value = fixture(name);
        let parsed = match name.as_str() {
            "HYPOTHETICAL_full_sync.json"
            | "HYPOTHETICAL_drifted_sync.json"
            | "HYPOTHETICAL_incremental_sync.json"
            | "HYPOTHETICAL_command_results.json"
            | "HYPOTHETICAL_plan_limits.json"
            | "HYPOTHETICAL_reschedule_recurring.json" => {
                serde_json::from_value::<SyncResponse>(value).map(drop)
            }
            "HYPOTHETICAL_comments_page_1.json" | "HYPOTHETICAL_comments_page_2.json" => {
                serde_json::from_value::<Paginated<ratatoist::todoist::model::Comment>>(value)
                    .map(drop)
            }
            "HYPOTHETICAL_completed_tasks.json" => {
                serde_json::from_value::<CompletedTasksResponse>(value).map(drop)
            }
            "HYPOTHETICAL_activities.json" => {
                serde_json::from_value::<Paginated<ratatoist::todoist::model::Activity>>(value)
                    .map(drop)
            }
            "HYPOTHETICAL_user.json" => serde_json::from_value::<UserInfo>(value).map(drop),
            "HYPOTHETICAL_completed_stats.json" => {
                serde_json::from_value::<ratatoist::todoist::model::CompletedStats>(value).map(drop)
            }
            "HYPOTHETICAL_quick_add.json" => serde_json::from_value::<Task>(value).map(drop),
            "HYPOTHETICAL_rate_limited.json"
            | "HYPOTHETICAL_server_error.json"
            | "HYPOTHETICAL_filter_rejected.json" => {
                serde_json::from_value::<SyncCommandError>(value).map(drop)
            }
            "HYPOTHETICAL_filter_tasks.json" => {
                serde_json::from_value::<Paginated<Task>>(value).map(drop)
            }
            other => panic!("{other} has no model type in this test"),
        };
        assert!(parsed.is_ok(), "{name}: {parsed:?}");
    }
    assert_eq!(names.len(), 17, "{names:?}");
    let limited = fixture("HYPOTHETICAL_rate_limited.json");
    assert_eq!(limited["error_extra"]["retry_after"].as_u64(), Some(30));

    let full: SyncResponse =
        serde_json::from_value(fixture("HYPOTHETICAL_full_sync.json")).unwrap();
    assert!(full.full_sync);
    assert_eq!(full.items.unwrap().len(), 3);
    assert_eq!(full.folders.unwrap()[0].workspace_id, "9001");
}

#[tokio::test]
async fn the_fake_serves_its_fixtures() {
    let fake = FakeClient::new()
        .with_full_sync(fixture("HYPOTHETICAL_full_sync.json"))
        .with_incremental_sync(fixture("HYPOTHETICAL_incremental_sync.json"))
        .with_user(fixture("HYPOTHETICAL_user.json"))
        .with_comments(fixture("HYPOTHETICAL_comments_page_1.json"))
        .with_completed_tasks(fixture("HYPOTHETICAL_completed_tasks.json"));

    let full = fake
        .sync(SyncRequest {
            sync_token: "*".to_owned(),
            resource_types: vec!["all".to_owned()],
            commands: vec![],
        })
        .await
        .unwrap();
    let delta = fake.sync(write_request(vec![])).await.unwrap();

    assert!(full.full_sync);
    assert_eq!(full.projects.unwrap().len(), 3);
    assert!(!delta.full_sync);
    assert_eq!(fake.user().await.unwrap().id, "1000001");
    assert_eq!(fake.comments("6Jf8VQXxpwv56VT2").await.unwrap().len(), 1);
    let completed = fake.completed_tasks(query(None)).await.unwrap();
    assert_eq!(completed.len(), 2);
}

#[tokio::test]
async fn the_fake_fails_a_chosen_command_and_records_every_command() {
    let fake = FakeClient::new();
    fake.fail_command(
        CommandMatch::Uuid("u2".to_owned()),
        SyncCommandError {
            error_code: 15,
            error: "Invalid temporary id".to_owned(),
        },
    );
    fake.fail_command(
        CommandMatch::Type("project_delete".to_owned()),
        SyncCommandError {
            error_code: 403,
            error: "Access denied".to_owned(),
        },
    );
    let app_side = fake.clone();

    let response = app_side
        .sync(write_request(vec![
            command("item_close", "u1"),
            command("item_update", "u2"),
            command("project_delete", "u3"),
        ]))
        .await
        .unwrap();

    assert!(!response.sync_status["u1"].is_err());
    assert_eq!(
        response.sync_status["u2"].error_message(),
        Some("Invalid temporary id")
    );
    assert_eq!(
        response.sync_status["u3"].error_message(),
        Some("Access denied")
    );
    let uuids: Vec<String> = fake.commands().into_iter().map(|c| c.uuid).collect();
    assert_eq!(uuids, ["u1", "u2", "u3"]);
}

#[tokio::test]
async fn the_fake_records_commands_even_when_its_sync_body_is_malformed() {
    let fake = FakeClient::new().with_incremental_sync(json!({ "full_sync": "not a bool" }));

    let response = fake
        .sync(write_request(vec![command("item_close", "u1")]))
        .await;

    assert!(
        matches!(response, Err(ClientError::Decode(_))),
        "{response:?}"
    );
    let uuids: Vec<String> = fake.commands().into_iter().map(|c| c.uuid).collect();
    assert_eq!(uuids, ["u1"]);
}

#[tokio::test]
async fn the_fake_with_nothing_configured_is_an_empty_account() {
    let fake = FakeClient::default();

    let response = fake
        .sync(write_request(vec![command("item_close", "u1")]))
        .await;

    assert!(!response.unwrap().sync_status["u1"].is_err());
    assert!(fake.comments("t1").await.unwrap().is_empty());
}

// The handshake callback returns tungstenite's error type, not ours.
#[allow(clippy::result_large_err)]
#[tokio::test]
async fn live_events_report_the_connection_and_each_change_but_not_keep_alives() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut origin = None;
        let mut socket = tokio_tungstenite::accept_hdr_async(
            stream,
            |request: &tokio_tungstenite::tungstenite::handshake::server::Request, response| {
                origin = request
                    .headers()
                    .get("origin")
                    .map(|v| v.to_str().unwrap().to_owned());
                Ok(response)
            },
        )
        .await
        .unwrap();
        socket
            .send(tokio_tungstenite::tungstenite::Message::Ping(
                tokio_tungstenite::tungstenite::Bytes::new(),
            ))
            .await
            .unwrap();
        socket
            .send(tokio_tungstenite::tungstenite::Message::text(
                r#"{"type":"sync_needed"}"#,
            ))
            .await
            .unwrap();
        socket.close(None).await.unwrap();
        origin
    });
    let client = client_with(tiny_config(UNREACHABLE.to_owned()));

    let messages: Vec<LiveMessage> = tokio::time::timeout(
        Duration::from_secs(5),
        client
            .live_events(&format!("ws://{address}/ws"))
            .take(3)
            .collect(),
    )
    .await
    .unwrap();

    // The ping is a keep-alive and the close frame ends the connection.
    assert_eq!(
        messages,
        [
            LiveMessage::Connected,
            LiveMessage::Changed,
            LiveMessage::Disconnected
        ]
    );
    assert_eq!(
        server.await.unwrap().as_deref(),
        Some("https://app.todoist.com")
    );
}

/// A WebSocket server on loopback that hands each accepted socket to
/// `serve`, and its `ws://` URL.
async fn live_server<F, Fut>(serve: F) -> String
where
    F: Fn(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            tokio::spawn(serve(socket));
        }
    });
    format!("ws://{address}/ws")
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_sends_nothing_for_75_seconds_is_disconnected() {
    // The server holds the socket and never reads it, so no pong comes back.
    let url = live_server(|socket| async move {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        drop(socket);
    })
    .await;
    let client = client_with(tiny_config(UNREACHABLE.to_owned()));
    let mut events = Box::pin(client.live_events(&url));

    assert_eq!(events.next().await, Some(LiveMessage::Connected));
    let connected = tokio::time::Instant::now();
    let next = tokio::time::timeout(Duration::from_secs(300), events.next()).await;

    assert_eq!(next, Ok(Some(LiveMessage::Disconnected)));
    let waited = connected.elapsed();
    assert!(
        waited >= Duration::from_secs(75) && waited < Duration::from_secs(80),
        "{waited:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_answers_pings_stays_live() {
    let (pings_tx, mut pings) = tokio::sync::mpsc::unbounded_channel();
    let url = live_server(move |mut socket| {
        let pings_tx = pings_tx.clone();
        async move {
            // Reading the socket answers each ping with a pong.
            while let Some(Ok(message)) = socket.next().await {
                if message.is_ping() {
                    let _ = pings_tx.send(());
                }
            }
        }
    })
    .await;
    let client = client_with(tiny_config(UNREACHABLE.to_owned()));
    let mut events = Box::pin(client.live_events(&url));

    assert_eq!(events.next().await, Some(LiveMessage::Connected));
    let next = tokio::time::timeout(Duration::from_secs(300), events.next()).await;

    assert!(next.is_err(), "{next:?}");
    let mut count = 0;
    while pings.try_recv().is_ok() {
        count += 1;
    }
    assert!(count >= 9, "{count} pings in 300 s");
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_closes_at_once_backs_off_instead_of_reconnecting_each_second() {
    let url = live_server(|mut socket| async move {
        let _ = socket.close(None).await;
    })
    .await;
    let client = client_with(tiny_config(UNREACHABLE.to_owned()));
    let mut events = Box::pin(client.live_events(&url));
    // The first handshake is awaited with no timer running: on paused time
    // a pending timeout would let the clock jump past it while the loopback
    // handshake is still in flight.
    assert_eq!(events.next().await, Some(LiveMessage::Connected));
    let mut connects = 1;

    let _ = tokio::time::timeout(
        Duration::from_secs(60),
        events.for_each(|message| {
            if message == LiveMessage::Connected {
                connects += 1;
            }
            async {}
        }),
    )
    .await;

    // Backing off from 5 s, doubling, jittered down to half: at most five
    // connections fit in a minute.
    assert!(connects <= 5, "{connects} connections in 60 s");
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_stayed_up_30_seconds_reconnects_after_a_second() {
    // Only the first socket closes after 31 s. A later one is held with no
    // timer, so paused time cannot jump while its handshake is in flight.
    let served = Arc::new(AtomicUsize::new(0));
    let url = live_server(move |mut socket| {
        let first = served.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            if first {
                tokio::time::sleep(Duration::from_secs(31)).await;
                let _ = socket.close(None).await;
            } else {
                std::future::pending::<()>().await;
            }
        }
    })
    .await;
    let client = client_with(tiny_config(UNREACHABLE.to_owned()));
    let mut events = Box::pin(client.live_events(&url));

    assert_eq!(events.next().await, Some(LiveMessage::Connected));
    assert_eq!(events.next().await, Some(LiveMessage::Disconnected));
    let dropped = tokio::time::Instant::now();
    assert_eq!(events.next().await, Some(LiveMessage::Connected));

    let waited = dropped.elapsed();
    assert!(waited <= Duration::from_secs(2), "{waited:?}");
}

#[tokio::test]
async fn filter_tasks_send_one_query_and_follow_the_cursor() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/filter"))
        .and(query_param("query", "today | @phone & p1"))
        .and(query_param("limit", "200"))
        .and(query_param_is_missing("cursor"))
        .and(query_param_is_missing("lang"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "id": "t1", "content": "first page" }],
            "next_cursor": "a+b/c=d",
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tasks/filter"))
        .and(query_param("query", "today | @phone & p1"))
        .and(query_param("limit", "200"))
        .and(query_param("cursor", "a+b/c=d"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "id": "t2", "content": "last page" }],
            "next_cursor": null,
        })))
        .expect(1)
        .mount(&server)
        .await;

    let tasks = client_for(&server)
        .filter_tasks("today | @phone & p1", None)
        .await
        .unwrap();

    let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["t1", "t2"]);
}

#[tokio::test]
async fn filter_tasks_send_the_user_s_language_when_known() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/filter"))
        .and(query_param("query", "hoy"))
        .and(query_param("lang", "es"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{ "id": "t1", "content": "hoy" }],
            "next_cursor": null,
        })))
        .expect(1)
        .mount(&server)
        .await;

    let tasks = client_for(&server)
        .filter_tasks("hoy", Some("es"))
        .await
        .unwrap();

    assert_eq!(tasks[0].id, "t1");
}

#[tokio::test]
async fn completed_stats_read_karma_goals_and_streaks() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tasks/completed/stats"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "days_items": [{ "date": "2026-11-22", "items": [], "total_completed": 3 }],
            "week_items": [{
                "from": "2026-11-16", "to": "2026-11-22", "items": [], "total_completed": 12
            }],
            "project_colors": {},
            "completed_count": 1200,
            "karma": 5021.5,
            "karma_trend": "up",
            "karma_graph_data": [{ "date": "2026-11-22", "karma_avg": 5000 }],
            "karma_last_update": 12.0,
            "karma_update_reasons": [],
            "goals": {
                "user": "Mara", "user_id": "u-mara",
                "daily_goal": 5, "weekly_goal": 25, "ignore_days": [6, 7],
                "vacation_mode": 0, "karma_disabled": 0,
                "current_daily_streak": { "count": 2, "start": "2026-11-21", "end": "2026-11-22" },
                "current_weekly_streak": { "count": 0, "start": null, "end": null },
                "last_daily_streak": { "count": 4 },
                "last_weekly_streak": { "count": 1 },
                "max_daily_streak": { "count": 9, "start": "2026-10-01", "end": "2026-10-09" },
                "max_weekly_streak": { "count": 3 }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let stats = client_for(&server).completed_stats().await.unwrap();

    assert_eq!(stats.karma, 5021.5);
    assert_eq!(stats.days_items[0].total_completed, 3);
    assert_eq!(stats.week_items[0].from, "2026-11-16");
    assert_eq!(stats.goals.ignore_days, [6, 7]);
    assert_eq!(stats.goals.current_daily_streak.count, 2);
    assert_eq!(stats.goals.current_weekly_streak.start, None);
    assert_eq!(
        stats.goals.max_daily_streak.end.as_deref(),
        Some("2026-10-09")
    );
}

#[tokio::test]
async fn a_task_s_activities_ask_for_the_item_and_its_children() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/activities"))
        .and(query_param("limit", "50"))
        .and(query_param("object_type", "item"))
        .and(query_param("object_id", "t-1"))
        .and(query_param("include_child_objects", "true"))
        .and(query_param("cursor", "x+y/z="))
        .and(query_param_is_missing("parent_project_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{
                "id": 7,
                "object_type": "item",
                "object_id": "t-1",
                "event_type": "updated",
                "event_date": "2026-11-20T14:02:00Z",
                "parent_project_id": "p-home",
                "parent_item_id": null,
                "initiator_id": null,
                "extra_data": { "content": "b", "last_content": "a" }
            }],
            "next_cursor": "older",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let page = client_for(&server)
        .activities(ActivityQuery {
            object: ActivityObject::Task("t-1".to_owned()),
            cursor: Some("x+y/z=".to_owned()),
        })
        .await
        .unwrap();

    assert_eq!(page.next_cursor.as_deref(), Some("older"));
    assert_eq!(page.events[0].id, Some(7));
    assert_eq!(page.events[0].event_type, "updated");
    assert_eq!(
        page.events[0].extra_data.as_ref().unwrap()["last_content"],
        "a"
    );
}

#[tokio::test]
async fn a_project_s_activities_ask_for_the_project_and_its_parent_object() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/activities"))
        .and(query_param("limit", "50"))
        .and(query_param("parent_project_id", "p-home"))
        .and(query_param("include_parent_object", "true"))
        .and(query_param_is_missing("object_type"))
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [],
            "next_cursor": null,
        })))
        .expect(1)
        .mount(&server)
        .await;

    let page = client_for(&server)
        .activities(ActivityQuery {
            object: ActivityObject::Project("p-home".to_owned()),
            cursor: None,
        })
        .await
        .unwrap();

    assert_eq!(page, ActivityPage::default());
}

#[tokio::test]
async fn a_page_of_activities_parses_every_event_type_the_log_shows() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/activities"))
        .and(query_param("object_id", "6Xc2Jv4Tn8Qs2Gk7"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("HYPOTHETICAL_activities.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let page = client_for(&server)
        .activities(ActivityQuery {
            object: ActivityObject::Task("6Xc2Jv4Tn8Qs2Gk7".to_owned()),
            cursor: None,
        })
        .await
        .unwrap();

    let kinds: Vec<(&str, &str)> = page
        .events
        .iter()
        .map(|event| (event.object_type.as_str(), event.event_type.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("note", "added"),
            ("item", "updated"),
            ("item", "moved"),
            ("item", "uncompleted"),
            ("item", "completed"),
            ("item", "added"),
        ]
    );
    assert_eq!(page.events[0].initiator_id.as_deref(), Some("48213377"));
    assert_eq!(
        page.events[0].parent_item_id.as_deref(),
        Some("6Xc2Jv4Tn8Qs2Gk7")
    );
    assert_eq!(
        page.next_cursor.as_deref(),
        Some("14540000435w8hj8pXXwPQJJch.X9DBH8ya2Xenok55")
    );
}

#[tokio::test]
async fn the_fake_client_serves_and_records_the_new_reads() {
    let client = FakeClient::new()
        .with_filter_tasks(
            "p1",
            json!({ "results": [{ "id": "t1" }], "next_cursor": null }),
        )
        .with_completed_stats(json!({ "karma": 10.0 }))
        .with_activities(
            None,
            json!({ "results": [{ "id": 1 }], "next_cursor": "c" }),
        );
    client.fail_filter_tasks(
        "bad",
        ClientError::Http {
            status: 400,
            message: "Invalid query".to_owned(),
        },
    );
    let query = ActivityQuery {
        object: ActivityObject::Task("t1".to_owned()),
        cursor: None,
    };

    let tasks = client.filter_tasks("p1", Some("es")).await.unwrap();
    let rejected = client.filter_tasks("bad", None).await;
    let unknown = client.filter_tasks("today", None).await.unwrap();
    let stats = client.completed_stats().await.unwrap();
    let page = client.activities(query.clone()).await.unwrap();

    assert_eq!(tasks[0].id, "t1");
    assert!(matches!(
        rejected,
        Err(ClientError::Http { status: 400, .. })
    ));
    assert!(unknown.is_empty());
    assert_eq!(stats.karma, 10.0);
    assert_eq!(page.next_cursor.as_deref(), Some("c"));
    assert_eq!(client.filter_queries(), ["p1", "bad", "today"]);
    assert_eq!(client.filter_langs(), [Some("es".to_owned()), None, None]);
    assert_eq!(client.completed_stats_reads(), 1);
    assert_eq!(client.activity_queries(), [query]);
}
