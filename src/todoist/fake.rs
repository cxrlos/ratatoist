//! A [`TodoistClient`] that never touches the network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::model::{
    Activity, Comment, CompletedStats, CompletedTasksResponse, Paginated, Task, UserInfo,
};
use super::sync::{SyncCommand, SyncCommandError, SyncCommandResult, SyncRequest, SyncResponse};
use super::{ActivityPage, ActivityQuery, ClientError, CompletedQuery, LiveMessage, TodoistClient};

/// Answers from the JSON it was given (response bodies in Todoist's v1
/// shapes) and with an empty account for anything it was not. It records
/// every command and quick add it receives and answers each with `ok`, unless
/// told to fail it. Clones share the fixtures, the failures and the record.
#[derive(Debug, Clone, Default)]
pub struct FakeClient {
    shared: Arc<Mutex<Shared>>,
}

/// Which commands [`FakeClient::fail_command`] fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandMatch {
    Uuid(String),
    /// Every command of this type, such as `item_close`.
    Type(String),
}

#[derive(Debug, Default)]
struct Shared {
    full_sync: Option<Value>,
    incremental_sync: Option<Value>,
    user: Option<Value>,
    comments: Option<Value>,
    completed_tasks: Option<Value>,
    quick_add: Option<Value>,
    quick_add_failure: Option<ClientError>,
    quick_adds: Vec<String>,
    failures: Vec<(CommandMatch, SyncCommandError)>,
    commands: Vec<SyncCommand>,
    reads: usize,
    syncs_held: bool,
    live: Vec<(Duration, LiveMessage)>,
    filter_results: HashMap<String, Value>,
    filter_failures: HashMap<String, ClientError>,
    filter_queries: Vec<(String, Option<String>)>,
    completed_stats: Option<Value>,
    completed_stats_failure: Option<ClientError>,
    completed_stats_reads: usize,
    activity_pages: HashMap<Option<String>, Value>,
    activities_failure: Option<ClientError>,
    activity_queries: Vec<ActivityQuery>,
}

impl FakeClient {
    pub fn new() -> Self {
        Self::default()
    }

    /// The body a full sync (`sync_token` `*`) answers with.
    pub fn with_full_sync(self, body: Value) -> Self {
        self.shared().full_sync = Some(body);
        self
    }

    /// The body every incremental sync answers with.
    pub fn with_incremental_sync(self, body: Value) -> Self {
        self.shared().incremental_sync = Some(body);
        self
    }

    /// The `GET /user` body.
    pub fn with_user(self, body: Value) -> Self {
        self.shared().user = Some(body);
        self
    }

    /// One `GET /comments` page, served for every task.
    pub fn with_comments(self, body: Value) -> Self {
        self.shared().comments = Some(body);
        self
    }

    /// One `GET /tasks/completed/by_completion_date` page, served for every
    /// query.
    pub fn with_completed_tasks(self, body: Value) -> Self {
        self.shared().completed_tasks = Some(body);
        self
    }

    /// The `POST /tasks/quick` body every quick add answers with. Without
    /// one, a quick add answers with a task whose content is the text sent.
    pub fn with_quick_add(self, body: Value) -> Self {
        self.shared().quick_add = Some(body);
        self
    }

    /// From now on, every quick add fails with `error`.
    pub fn fail_quick_add(&self, error: ClientError) {
        self.shared().quick_add_failure = Some(error);
    }

    /// The text of every quick add received so far, oldest first.
    pub fn quick_adds(&self) -> Vec<String> {
        self.shared().quick_adds.clone()
    }

    /// Syncs never answer, as when Todoist is slow to.
    pub fn hold_syncs(self) -> Self {
        self.shared().syncs_held = true;
        self
    }

    /// The live connection sends each message after its wait, counted from
    /// the one before, then stays silent.
    pub fn with_live(self, script: Vec<(Duration, LiveMessage)>) -> Self {
        self.shared().live = script;
        self
    }

    /// From now on, commands that `which` matches get `error` in
    /// `sync_status` instead of `ok`. The first matching failure wins.
    pub fn fail_command(&self, which: CommandMatch, error: SyncCommandError) {
        self.shared().failures.push((which, error));
    }

    /// Every command received so far, oldest first.
    pub fn commands(&self) -> Vec<SyncCommand> {
        self.shared().commands.clone()
    }

    /// How many syncs carried no commands: reads, not writes.
    pub fn reads(&self) -> usize {
        self.shared().reads
    }

    /// The tasks `GET /tasks/filter` answers for `query`, as one page body
    /// (`results` and `next_cursor`). A query with no body answers no tasks.
    pub fn with_filter_tasks(self, query: &str, body: Value) -> Self {
        self.shared().filter_results.insert(query.to_owned(), body);
        self
    }

    /// From now on, the filter query `query` fails with `error`.
    pub fn fail_filter_tasks(&self, query: &str, error: ClientError) {
        self.shared()
            .filter_failures
            .insert(query.to_owned(), error);
    }

    /// Every filter query asked for so far, oldest first.
    pub fn filter_queries(&self) -> Vec<String> {
        let shared = self.shared();
        shared
            .filter_queries
            .iter()
            .map(|(query, _)| query.clone())
            .collect()
    }

    /// The language each filter query so far was asked with, oldest first.
    pub fn filter_langs(&self) -> Vec<Option<String>> {
        let shared = self.shared();
        shared
            .filter_queries
            .iter()
            .map(|(_, lang)| lang.clone())
            .collect()
    }

    /// The `GET /tasks/completed/stats` body. Without one, the stats are
    /// all zero.
    pub fn with_completed_stats(self, body: Value) -> Self {
        self.shared().completed_stats = Some(body);
        self
    }

    /// From now on, every stats read fails with `error`.
    pub fn fail_completed_stats(&self, error: ClientError) {
        self.shared().completed_stats_failure = Some(error);
    }

    /// How many times the stats were asked for.
    pub fn completed_stats_reads(&self) -> usize {
        self.shared().completed_stats_reads
    }

    /// The `GET /activities` page served for the cursor `cursor` (`None`
    /// for the first page), whatever the object. A cursor with no page
    /// answers an empty last page.
    pub fn with_activities(self, cursor: Option<&str>, body: Value) -> Self {
        self.shared()
            .activity_pages
            .insert(cursor.map(str::to_owned), body);
        self
    }

    /// From now on, every activity read fails with `error`.
    pub fn fail_activities(&self, error: ClientError) {
        self.shared().activities_failure = Some(error);
    }

    /// Every activity query asked for so far, oldest first.
    pub fn activity_queries(&self) -> Vec<ActivityQuery> {
        self.shared().activity_queries.clone()
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        // Plain data with no invariant across fields, so a panic while it
        // was held cannot leave it in a state that matters.
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Shared {
    fn status(&self, command: &SyncCommand) -> SyncCommandResult {
        let failure = self.failures.iter().find(|(which, _)| match which {
            CommandMatch::Uuid(uuid) => *uuid == command.uuid,
            CommandMatch::Type(kind) => *kind == command.r#type,
        });
        match failure {
            Some((_, error)) => SyncCommandResult::Err(error.clone()),
            None => SyncCommandResult::Ok("ok".to_owned()),
        }
    }
}

fn decode<T: DeserializeOwned>(body: Value) -> Result<T, ClientError> {
    serde_json::from_value(body).map_err(|e| ClientError::Decode(e.to_string()))
}

impl TodoistClient for FakeClient {
    async fn sync(&self, request: SyncRequest) -> Result<SyncResponse, ClientError> {
        let held = self.shared().syncs_held;
        if held {
            std::future::pending::<()>().await;
        }
        let mut shared = self.shared();
        // Recorded before the body is decoded, so a malformed fixture still
        // leaves the record of what was sent.
        let statuses: Vec<_> = request
            .commands
            .iter()
            .map(|command| (command.uuid.clone(), shared.status(command)))
            .collect();
        if request.commands.is_empty() {
            shared.reads += 1;
        }
        shared.commands.extend(request.commands);
        let full = request.sync_token == "*";
        let body = if full {
            shared.full_sync.clone()
        } else {
            shared.incremental_sync.clone()
        };
        drop(shared);
        let mut response = match body {
            Some(body) => decode(body)?,
            None => SyncResponse::empty(full),
        };
        response.sync_status.extend(statuses);
        Ok(response)
    }

    async fn user(&self) -> Result<UserInfo, ClientError> {
        match self.shared().user.clone() {
            Some(body) => decode(body),
            None => Ok(UserInfo::default()),
        }
    }

    async fn comments(&self, _task_id: &str) -> Result<Vec<Comment>, ClientError> {
        match self.shared().comments.clone() {
            Some(body) => Ok(decode::<Paginated<Comment>>(body)?.results),
            None => Ok(Vec::new()),
        }
    }

    async fn completed_tasks(&self, _query: CompletedQuery) -> Result<Vec<Task>, ClientError> {
        match self.shared().completed_tasks.clone() {
            Some(body) => Ok(decode::<CompletedTasksResponse>(body)?.into_tasks()),
            None => Ok(Vec::new()),
        }
    }

    async fn quick_add(&self, text: &str) -> Result<Task, ClientError> {
        let mut shared = self.shared();
        shared.quick_adds.push(text.to_owned());
        if let Some(error) = shared.quick_add_failure.clone() {
            return Err(error);
        }
        match shared.quick_add.clone() {
            Some(body) => decode(body),
            None => Ok(Task {
                id: format!("quick-{}", shared.quick_adds.len()),
                content: text.to_owned(),
                ..Task::default()
            }),
        }
    }

    async fn filter_tasks(
        &self,
        query: &str,
        lang: Option<&str>,
    ) -> Result<Vec<Task>, ClientError> {
        let mut shared = self.shared();
        shared
            .filter_queries
            .push((query.to_owned(), lang.map(str::to_owned)));
        if let Some(error) = shared.filter_failures.get(query).cloned() {
            return Err(error);
        }
        match shared.filter_results.get(query).cloned() {
            Some(body) => Ok(decode::<Paginated<Task>>(body)?.results),
            None => Ok(Vec::new()),
        }
    }

    async fn completed_stats(&self) -> Result<CompletedStats, ClientError> {
        let mut shared = self.shared();
        shared.completed_stats_reads += 1;
        if let Some(error) = shared.completed_stats_failure.clone() {
            return Err(error);
        }
        match shared.completed_stats.clone() {
            Some(body) => decode(body),
            None => Ok(CompletedStats::default()),
        }
    }

    async fn activities(&self, query: ActivityQuery) -> Result<ActivityPage, ClientError> {
        let mut shared = self.shared();
        shared.activity_queries.push(query.clone());
        if let Some(error) = shared.activities_failure.clone() {
            return Err(error);
        }
        match shared.activity_pages.get(&query.cursor).cloned() {
            Some(body) => {
                let page: Paginated<Activity> = decode(body)?;
                Ok(ActivityPage {
                    events: page.results,
                    next_cursor: page.next_cursor,
                })
            }
            None => Ok(ActivityPage::default()),
        }
    }

    fn live_events(&self, _url: &str) -> impl Stream<Item = LiveMessage> + Send + 'static {
        let script = self.shared().live.clone();
        futures_util::stream::iter(script)
            .then(|(wait, message)| async move {
                tokio::time::sleep(wait).await;
                message
            })
            .chain(futures_util::stream::pending())
    }
}
