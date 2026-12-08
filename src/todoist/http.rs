//! The real client: Todoist's v1 API over HTTPS with reqwest.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures_util::Stream;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use tracing::{debug, info, warn};

use super::model::{
    Activity, Comment, CompletedStats, CompletedTasksResponse, Paginated, Task, UserInfo,
};
use super::sync::{SyncRequest, SyncResponse};
use super::{
    ActivityObject, ActivityPage, ActivityQuery, ClientError, CompletedQuery, LiveMessage,
    TodoistClient, live,
};
use crate::auth::ApiToken;

/// Todoist's v1 API.
pub const BASE_URL: &str = "https://api.todoist.com/api/v1";

/// How many times a rate-limited request is sent again before giving up.
const MAX_RETRIES: u32 = 3;
/// The longest one rate-limit wait lasts, in retry units, whatever
/// `Retry-After` asks for: the wait runs inside a request the app awaits.
const MAX_WAIT_UNITS: u64 = 60;
/// The most pages a cursor-paged list loads.
pub const MAX_PAGES: usize = 50;

/// Where [`HttpClient`] sends requests and how long it waits.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub base_url: String,
    /// Time allowed to open the connection.
    pub connect_timeout: Duration,
    /// Time allowed for a whole request, connection included.
    pub request_timeout: Duration,
    /// What one second of rate-limit waiting lasts: `Retry-After`, the
    /// backoff and its jitter all count in this unit. One second against
    /// Todoist; tests shrink it.
    pub retry_unit: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            base_url: BASE_URL.to_owned(),
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            retry_unit: Duration::from_secs(1),
        }
    }
}

/// The [`TodoistClient`] that talks to Todoist. Clones share one connection
/// pool.
#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    base_url: String,
    retry_unit: Duration,
}

impl HttpClient {
    pub fn new(token: &ApiToken) -> Result<Self> {
        Self::with_config(token, ClientConfig::default())
    }

    pub fn with_config(token: &ApiToken, config: ClientConfig) -> Result<Self> {
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
            .context("invalid API token characters")?;
        auth.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, auth);

        let client = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(config.request_timeout)
            .connect_timeout(config.connect_timeout)
            .build()
            .context("failed to build HTTP client")?;

        info!("todoist client initialized");
        Ok(Self {
            client,
            base_url: config.base_url.trim_end_matches('/').to_owned(),
            retry_unit: config.retry_unit,
        })
    }

    async fn post_sync(&self, body: &SyncRequest) -> Result<SyncResponse, ClientError> {
        let start = Instant::now();
        debug!(
            sync_token = %body.sync_token,
            resource_types = ?body.resource_types,
            command_count = body.commands.len(),
            "POST sync"
        );
        let url = format!("{}/sync", self.base_url);
        let sync_resp: SyncResponse = self.send(|| self.client.post(&url).json(body)).await?;
        info!(
            full_sync = sync_resp.full_sync,
            elapsed_ms = start.elapsed().as_millis() as u64,
            items = sync_resp.items.as_ref().map(Vec::len).unwrap_or(0),
            projects = sync_resp.projects.as_ref().map(Vec::len).unwrap_or(0),
            commands_processed = sync_resp.sync_status.len(),
            "sync complete"
        );
        Ok(sync_resp)
    }

    async fn fetch_comments(&self, task_id: &str) -> Result<Vec<Comment>, ClientError> {
        let start = Instant::now();
        debug!(task_id, "GET comments");
        let url = format!("{}/comments", self.base_url);
        let all = self
            .all_pages(&url, &[("task_id", task_id)], |page: Paginated<Comment>| {
                (page.results, page.next_cursor)
            })
            .await?;
        info!(
            count = all.len(),
            task_id,
            elapsed_ms = start.elapsed().as_millis() as u64,
            "fetched comments"
        );
        Ok(all)
    }

    async fn fetch_completed_tasks(
        &self,
        query: &CompletedQuery,
    ) -> Result<Vec<Task>, ClientError> {
        let start = Instant::now();
        let url = format!("{}/tasks/completed/by_completion_date", self.base_url);
        let (since, until) = query.window.bounds();
        let mut params = vec![("since", since.as_str()), ("until", until.as_str())];
        if let Some(pid) = &query.project_id {
            params.push(("project_id", pid));
        }
        let tasks = self
            .all_pages(&url, &params, |page: CompletedTasksResponse| {
                let next = page.next_cursor.clone();
                (page.into_tasks(), next)
            })
            .await?;
        info!(
            count = tasks.len(),
            since,
            until,
            elapsed_ms = start.elapsed().as_millis() as u64,
            "fetched completed tasks"
        );
        Ok(tasks)
    }

    async fn fetch_filter_tasks(
        &self,
        query: &str,
        lang: Option<&str>,
    ) -> Result<Vec<Task>, ClientError> {
        let start = Instant::now();
        let url = format!("{}/tasks/filter", self.base_url);
        let mut params = vec![("query", query), ("limit", "200")];
        if let Some(lang) = lang {
            params.push(("lang", lang));
        }
        let tasks = self
            .all_pages(&url, &params, |page: Paginated<Task>| {
                (page.results, page.next_cursor)
            })
            .await?;
        info!(
            count = tasks.len(),
            elapsed_ms = start.elapsed().as_millis() as u64,
            "fetched filter tasks"
        );
        Ok(tasks)
    }

    async fn fetch_activities(&self, query: &ActivityQuery) -> Result<ActivityPage, ClientError> {
        let start = Instant::now();
        let url = format!("{}/activities", self.base_url);
        let mut params = vec![("limit", "50")];
        match &query.object {
            ActivityObject::Task(id) => params.extend([
                ("object_type", "item"),
                ("object_id", id.as_str()),
                ("include_child_objects", "true"),
            ]),
            ActivityObject::Project(id) => params.extend([
                ("parent_project_id", id.as_str()),
                ("include_parent_object", "true"),
            ]),
        }
        if let Some(cursor) = &query.cursor {
            params.push(("cursor", cursor));
        }
        let page: Paginated<Activity> = self.send(|| self.client.get(&url).query(&params)).await?;
        info!(
            count = page.results.len(),
            elapsed_ms = start.elapsed().as_millis() as u64,
            "fetched activities"
        );
        Ok(ActivityPage {
            events: page.results,
            next_cursor: page.next_cursor,
        })
    }

    /// GETs `url` with `params`, then again with `cursor` for each cursor a
    /// page returns, up to [`MAX_PAGES`] pages.
    async fn all_pages<P, T>(
        &self,
        url: &str,
        params: &[(&str, &str)],
        split: impl Fn(P) -> (Vec<T>, Option<String>),
    ) -> Result<Vec<T>, ClientError>
    where
        P: DeserializeOwned,
    {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let page: P = self
                .send(|| {
                    let request = self.client.get(url).query(params);
                    match &cursor {
                        Some(c) => request.query(&[("cursor", c)]),
                        None => request,
                    }
                })
                .await?;
            let (items, next) = split(page);
            all.extend(items);
            cursor = next;
            if cursor.is_none() {
                break;
            }
        }
        if cursor.is_some() {
            warn!(max_pages = MAX_PAGES, "pagination truncated");
        }
        Ok(all)
    }

    /// Sends the request `build` makes, and again after each 429, waiting
    /// `Retry-After` (or `error_extra.retry_after`, or a doubling backoff)
    /// plus up to two units of jitter, capped at [`MAX_WAIT_UNITS`], up to
    /// [`MAX_RETRIES`] times.
    async fn send<T: DeserializeOwned>(
        &self,
        build: impl Fn() -> RequestBuilder,
    ) -> Result<T, ClientError> {
        let mut backoff_units = 1u64;
        let mut retries = 0;
        loop {
            match self.send_once(build()).await? {
                Attempt::Answered(value) => return Ok(value),
                Attempt::RateLimited { retry_after } if retries == MAX_RETRIES => {
                    return Err(ClientError::RateLimited {
                        retry_after: retry_after.map(Duration::from_secs),
                    });
                }
                Attempt::RateLimited { retry_after } => {
                    retries += 1;
                    let units = retry_after.unwrap_or(backoff_units);
                    let jitter = rand::random::<u64>() % 3;
                    warn!(retries, units, jitter, "rate limited, backing off");
                    let total = units.saturating_add(jitter).min(MAX_WAIT_UNITS);
                    let wait = self
                        .retry_unit
                        .saturating_mul(u32::try_from(total).unwrap_or(u32::MAX));
                    tokio::time::sleep(wait).await;
                    backoff_units = (backoff_units * 2).min(60);
                }
            }
        }
    }

    async fn send_once<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<Attempt<T>, ClientError> {
        let response = request.send().await.map_err(transport_error)?;
        let status = response.status();
        // The status alone settles a 401, so a body that fails to arrive
        // cannot turn it into a network error.
        if status == StatusCode::UNAUTHORIZED {
            return Err(ClientError::Unauthorized);
        }
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let body = response.bytes().await.map_err(transport_error)?;

        if status == StatusCode::TOO_MANY_REQUESTS {
            let from_body = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.pointer("/error_extra/retry_after")?.as_u64());
            return Ok(Attempt::RateLimited {
                retry_after: retry_after.or(from_body),
            });
        }
        if !status.is_success() {
            warn!(status = status.as_u16(), "todoist api error");
            return Err(ClientError::Http {
                status: status.as_u16(),
                message: String::from_utf8_lossy(&body).trim().to_owned(),
            });
        }
        serde_json::from_slice(&body)
            .map(Attempt::Answered)
            .map_err(|e| ClientError::Decode(e.to_string()))
    }
}

/// What came back from one send.
enum Attempt<T> {
    Answered(T),
    /// A 429, with the wait Todoist asked for in seconds.
    RateLimited {
        retry_after: Option<u64>,
    },
}

/// A request that never got an answer: no connection, a timeout, a dropped
/// body. The URL is left out of the message.
fn transport_error(error: reqwest::Error) -> ClientError {
    if error.is_timeout() {
        return ClientError::Network("the request timed out".to_owned());
    }
    let error = error.without_url();
    // reqwest's own message is generic ("error sending request"); the causes
    // say what went wrong.
    let mut message = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        message = format!("{message}: {cause}");
        source = cause.source();
    }
    ClientError::Network(message)
}

impl TodoistClient for HttpClient {
    async fn sync(&self, request: SyncRequest) -> Result<SyncResponse, ClientError> {
        self.post_sync(&request).await
    }

    async fn user(&self) -> Result<UserInfo, ClientError> {
        let url = format!("{}/user", self.base_url);
        self.send(|| self.client.get(&url)).await
    }

    async fn comments(&self, task_id: &str) -> Result<Vec<Comment>, ClientError> {
        self.fetch_comments(task_id).await
    }

    async fn completed_tasks(&self, query: CompletedQuery) -> Result<Vec<Task>, ClientError> {
        self.fetch_completed_tasks(&query).await
    }

    async fn quick_add(&self, text: &str) -> Result<Task, ClientError> {
        let url = format!("{}/tasks/quick", self.base_url);
        // `meta` asks for Todoist's parse alongside the task; the task's
        // own fields say all the app reads of it.
        let body = serde_json::json!({ "text": text, "meta": true });
        let task: Task = self.send(|| self.client.post(&url).json(&body)).await?;
        info!("quick add answered");
        Ok(task)
    }

    async fn filter_tasks(
        &self,
        query: &str,
        lang: Option<&str>,
    ) -> Result<Vec<Task>, ClientError> {
        self.fetch_filter_tasks(query, lang).await
    }

    async fn completed_stats(&self) -> Result<CompletedStats, ClientError> {
        let url = format!("{}/tasks/completed/stats", self.base_url);
        self.send(|| self.client.get(&url)).await
    }

    async fn activities(&self, query: ActivityQuery) -> Result<ActivityPage, ClientError> {
        self.fetch_activities(&query).await
    }

    fn live_events(&self, url: &str) -> impl Stream<Item = LiveMessage> + Send + 'static {
        live::events(url.to_owned())
    }
}
