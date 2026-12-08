//! The demo account: a fictional Todoist account that `--demo` runs against
//! and snapshot tests render, with no token and no network. Every date in it
//! is an offset from the day it is built for, so it reads the same on any
//! day; [`NOW`] fixes that day in tests.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::Stream;
use jiff::civil::{self, Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{Span, Zoned};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::model::{Comment, CompletedStats, CompletedTasksResponse, Task, UserInfo};
use super::sync::{SyncCommand, SyncRequest, SyncResponse};
use super::{
    ActivityObject, ActivityPage, ActivityQuery, ClientError, CompletedQuery, FakeClient,
    LiveMessage, TodoistClient,
};

/// The moment tests build and render the demo account at: Monday
/// 2026-11-23, 09:00 local time.
pub const NOW: civil::DateTime = civil::datetime(2026, 11, 23, 9, 0, 0, 0);

const USER: &str = "u-mara";
const TEO: &str = "u-teo";
const INES: &str = "u-ines";
const INBOX: &str = "p-inbox";
/// How many events `GET /activities` answers per page.
const ACTIVITY_PAGE: usize = 50;

/// The account as Todoist's v1 response bodies.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    /// The full sync (`sync_token` `*`) body.
    pub sync: Value,
    /// The `GET /tasks/completed/by_completion_date` body, for all time.
    pub completed: Value,
}

/// The demo account built at `now`: its day is the current day, and its
/// zone the one its local times are in.
pub fn account(now: &Zoned) -> Account {
    let at = Dates {
        today: now.date(),
        zone: now.time_zone().clone(),
    };
    let items = items(&at);
    let notes = notes(&at);
    let items = items
        .into_iter()
        .enumerate()
        .map(|(order, Item(mut item))| {
            let id = item.field("id").clone();
            item.set("child_order", json!(order));
            item.set(
                "note_count",
                json!(notes.iter().filter(|n| n["item_id"] == id).count()),
            );
            item
        })
        .collect::<Vec<_>>();
    Account {
        sync: json!({
            "full_sync": true,
            "sync_token": "demo",
            "user": {
                "id": USER,
                "full_name": "Mara Quill",
                "email": "mara@example.com",
            },
            "collaborators": [
                { "id": TEO, "full_name": "Teo Varga", "email": "teo@example.org" },
                { "id": INES, "full_name": "Inés Halloran", "email": "ines@example.net" },
            ],
            "workspaces": [{ "id": "w-lantern", "name": "Lantern Studio", "is_deleted": false }],
            "folders": [{
                "id": "f-clients",
                "name": "Client work",
                "workspace_id": "w-lantern",
                "child_order": 0,
                "is_deleted": false,
            }],
            "projects": projects(),
            "sections": sections(),
            "labels": labels(),
            "filters": filters(),
            "items": items,
            "notes": notes,
            "reminders": reminders(&at),
            "user_plan_limits": {
                "current": { "plan_name": "pro", "reminders": true, "reminders_at_due": true },
            },
        }),
        completed: json!({ "items": completed(&at) }),
    }
}

/// A client serving the demo account built at `now`. Writes succeed and
/// change the account for the session: a later full sync, comment load or
/// completed-tasks load shows them. It never opens a connection.
pub fn client(now: &Zoned) -> DemoClient {
    let account = account(now);
    let fake = FakeClient::new()
        .with_full_sync(account.sync.clone())
        .with_user(account.sync.field("user").clone());
    DemoClient {
        fake,
        store: Arc::new(Mutex::new(Store {
            account,
            today: now.date(),
            zone: now.time_zone().clone(),
            next_id: 0,
        })),
    }
}

/// [`FakeClient`] answering from the demo account, which it keeps up to
/// date with each command it receives. Clones share the account.
#[derive(Debug, Clone)]
pub struct DemoClient {
    fake: FakeClient,
    store: Arc<Mutex<Store>>,
}

#[derive(Debug)]
struct Store {
    account: Account,
    today: Date,
    zone: TimeZone,
    next_id: u64,
}

impl DemoClient {
    /// Every command received so far, oldest first.
    pub fn commands(&self) -> Vec<SyncCommand> {
        self.fake.commands()
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        // Each command changes the account in one step, so a panic while
        // the lock was held cannot leave it half written.
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TodoistClient for DemoClient {
    async fn sync(&self, request: SyncRequest) -> Result<SyncResponse, ClientError> {
        let (mapping, body, touched) = {
            let mut store = self.store();
            let mapping: Vec<(String, String)> = request
                .commands
                .iter()
                .filter_map(|command| store.apply(command))
                .collect();
            let named: Vec<&str> = request
                .commands
                .iter()
                .filter_map(|command| {
                    let args = &command.args;
                    args["id"].as_str().or_else(|| args["item_id"].as_str())
                })
                .chain(mapping.iter().map(|(_, real)| real.as_str()))
                .collect();
            // A move takes the subtasks along, so they changed too.
            let ids: Vec<String> = named.iter().flat_map(|id| store.family(id)).collect();
            let touched: Vec<Value> = store
                .list("items")
                .iter()
                .filter(|item| ids.iter().any(|id| item["id"] == *id))
                .cloned()
                .collect();
            (mapping, store.account.sync.clone(), touched)
        };
        let incremental = request.sync_token != "*";
        let mut response = self.fake.clone().with_full_sync(body).sync(request).await?;
        response.temp_id_mapping.extend(mapping);
        // A flush answers with the tasks it changed, as Todoist's delta
        // since the flush's token would.
        if incremental && !touched.is_empty() {
            response.items = Some(decode(Value::Array(touched))?);
        }
        Ok(response)
    }

    async fn user(&self) -> Result<UserInfo, ClientError> {
        self.fake.user().await
    }

    async fn comments(&self, task_id: &str) -> Result<Vec<Comment>, ClientError> {
        let notes = self.store().account.sync.field("notes").clone();
        let notes: Vec<Comment> = decode(notes)?;
        Ok(notes
            .into_iter()
            .filter(|note| note.item_id.as_deref() == Some(task_id))
            .collect())
    }

    async fn completed_tasks(&self, query: CompletedQuery) -> Result<Vec<Task>, ClientError> {
        let body = self.store().account.completed.clone();
        let response: CompletedTasksResponse = decode(body)?;
        Ok(response
            .into_tasks()
            .into_iter()
            .filter(|task| {
                query
                    .project_id
                    .as_ref()
                    .is_none_or(|id| *id == task.project_id)
            })
            .filter(|task| {
                task.completed_at
                    .as_deref()
                    .and_then(|at| at.get(..10))
                    .and_then(|day| day.parse().ok())
                    .is_some_and(|day| query.window.contains(day))
            })
            .collect())
    }

    async fn quick_add(&self, text: &str) -> Result<Task, ClientError> {
        let item = self.store().quick_add(text);
        decode(item)
    }

    async fn filter_tasks(
        &self,
        query: &str,
        _lang: Option<&str>,
    ) -> Result<Vec<Task>, ClientError> {
        let items = self
            .store()
            .filter(query)
            .map_err(|error| ClientError::Http {
                status: 400,
                message: json!({ "error": error, "http_code": 400 }).to_string(),
            })?;
        decode(Value::Array(items))
    }

    async fn completed_stats(&self) -> Result<CompletedStats, ClientError> {
        let body = self.store().stats();
        decode(body)
    }

    async fn activities(&self, query: ActivityQuery) -> Result<ActivityPage, ClientError> {
        let events = self.store().activities(&query.object);
        let start = query
            .cursor
            .as_deref()
            .and_then(|cursor| cursor.strip_prefix("demo."))
            .and_then(|offset| offset.parse().ok())
            .unwrap_or(0);
        let page: Vec<Value> = events
            .iter()
            .skip(start)
            .take(ACTIVITY_PAGE)
            .cloned()
            .collect();
        let next = start + page.len();
        Ok(ActivityPage {
            events: decode(Value::Array(page))?,
            next_cursor: (next < events.len()).then(|| format!("demo.{next}")),
        })
    }

    fn live_events(&self, url: &str) -> impl Stream<Item = LiveMessage> + Send + 'static {
        self.fake.live_events(url)
    }
}

fn decode<T: DeserializeOwned>(body: Value) -> Result<T, ClientError> {
    serde_json::from_value(body).map_err(|e| ClientError::Decode(e.to_string()))
}

impl Store {
    /// `object`'s activity log, newest first, as `GET /activities` bodies:
    /// each task added, each comment, each completed task added and
    /// completed, and two scripted changes (a due date moved, a task moved
    /// to the Inbox). A task's log has its own events, its subtasks' and
    /// its comments'; a project's, those of everything in it.
    fn activities(&self, object: &ActivityObject) -> Vec<Value> {
        let at = Dates {
            today: self.today,
            zone: self.zone.clone(),
        };
        let sync = &self.account.sync;
        let entries = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let items = entries(&sync["items"]);
        let completed = entries(self.account.completed.field("items"));
        let event = |item: &Value, object_type: &str, event_type: &str, date: &Value| {
            json!({
                "object_type": object_type,
                "object_id": item["id"],
                "event_type": event_type,
                "event_date": date,
                "parent_project_id": item["project_id"],
                "parent_item_id": null,
                "initiator_id": null,
                "extra_data": { "content": item["content"] },
                "parent_id": item["parent_id"],
            })
        };
        let mut events = Vec::new();
        for item in &items {
            events.push(event(item, "item", "added", &item["added_at"]));
        }
        for item in &completed {
            events.push(event(item, "item", "added", &item["added_at"]));
            events.push(event(item, "item", "completed", &item["completed_at"]));
        }
        for note in entries(&sync["notes"]) {
            let task = items
                .iter()
                .find(|item| item.field("id") == note.field("item_id"));
            events.push(json!({
                "object_type": "note",
                "object_id": note.field("id"),
                "event_type": "added",
                "event_date": note.field("posted_at"),
                "parent_project_id": task.map_or(Value::Null, |task| task["project_id"].clone()),
                "parent_item_id": note.field("item_id"),
                "initiator_id": note.field("posted_uid"),
                "extra_data": { "content": note.field("content") },
            }));
        }
        let scripted = [
            (
                "t-plumber",
                "updated",
                at.timestamp(-1, "18:20"),
                json!({ "last_due_date": at.day(-1), "due_date": at.day(0) }),
            ),
            (
                "t-library",
                "moved",
                at.timestamp(-3, "12:00"),
                json!({ "source_project_id": "p-home", "destination_project_id": INBOX }),
            ),
        ];
        for (id, event_type, date, extra) in scripted {
            if let Some(item) = items.iter().find(|item| item["id"] == id) {
                let mut scripted = event(item, "item", event_type, &json!(date));
                if let (Some(into), Some(from)) = (
                    scripted.field_mut("extra_data").as_object_mut(),
                    extra.as_object(),
                ) {
                    into.extend(from.clone());
                }
                events.push(scripted);
            }
        }
        events.retain(|event| match object {
            ActivityObject::Task(id) => {
                event["object_id"] == id.as_str()
                    || event["parent_item_id"] == id.as_str()
                    || event["parent_id"] == id.as_str()
            }
            ActivityObject::Project(id) => event["parent_project_id"] == id.as_str(),
        });
        events.sort_by(|a, b| {
            let date = |event: &Value| event["event_date"].as_str().unwrap_or_default().to_owned();
            date(b).cmp(&date(a))
        });
        for (id, event) in events.iter_mut().enumerate() {
            event["id"] = json!(id + 1);
        }
        events
    }

    /// Applies `command` to the account, returning the temp id mapping it
    /// creates, if any. Commands the demo does not model change nothing.
    fn apply(&mut self, command: &SyncCommand) -> Option<(String, String)> {
        let args = &command.args;
        let id = args["id"].as_str().unwrap_or_default().to_owned();
        match command.r#type.as_str() {
            "item_complete" => {
                if !self.advance(&id) {
                    self.close(&id);
                }
                None
            }
            "item_close" => {
                self.close(&id);
                None
            }
            "item_reopen" | "item_uncomplete" => {
                self.reopen(&id);
                None
            }
            "item_update" => {
                let today = self.today;
                let due = match args.get("due") {
                    Some(set) => Some(set_due(set, &id, self)),
                    None => args["due_string"].as_str().and_then(|s| due(s, today)),
                };
                merge(self.list("items"), &id, args, &["id", "due_string", "due"]);
                if let Some(due) = due
                    && let Some(item) = self.list("items").iter_mut().find(|i| i["id"] == id)
                {
                    item["due"] = due;
                }
                None
            }
            "item_update_date_complete" => {
                let due = set_due(&args["due"], &id, self);
                if let Some(item) = self.list("items").iter_mut().find(|i| i["id"] == id) {
                    item["due"] = due;
                }
                None
            }
            "item_move" => {
                self.move_item(&id, args);
                None
            }
            "project_update" => {
                merge(self.list("projects"), &id, args, &["id"]);
                None
            }
            "note_add" => {
                let real_id = self.new_id();
                let task_id = args["item_id"].as_str().unwrap_or_default().to_owned();
                let note = json!({
                    "id": real_id,
                    "item_id": task_id,
                    "content": args["content"],
                    "posted_uid": USER,
                    "posted_at": self.timestamp(),
                    "is_deleted": false,
                });
                self.list("notes").push(note);
                if let Some(item) = self
                    .list("items")
                    .iter_mut()
                    .find(|item| item["id"] == task_id.as_str())
                {
                    let count = item["note_count"].as_i64().unwrap_or(0);
                    item["note_count"] = json!(count + 1);
                }
                command.temp_id.clone().map(|temp| (temp, real_id))
            }
            "reminder_add" => {
                let real_id = self.new_id();
                let mut reminder = json!({
                    "id": real_id,
                    "item_id": args["item_id"],
                    "type": args["type"],
                    "notify_uid": USER,
                    "is_deleted": false,
                    "is_urgent": false,
                });
                for field in ["minute_offset", "due"] {
                    if !args[field].is_null() {
                        reminder.set(field, args[field].clone());
                    }
                }
                self.list("reminders").push(reminder);
                command.temp_id.clone().map(|temp| (temp, real_id))
            }
            "reminder_delete" => {
                self.list("reminders").retain(|r| r["id"] != id.as_str());
                None
            }
            _ => None,
        }
    }

    /// Moves the recurring task `id` to its next date after today, as
    /// item_complete does in Todoist. False when `id` is not recurring.
    fn advance(&mut self, id: &str) -> bool {
        let today = self.today;
        let Some(item) = self.list("items").iter_mut().find(|i| i["id"] == id) else {
            return false;
        };
        let due = &mut item["due"];
        if due["is_recurring"] != true {
            return false;
        }
        let (Some(date), Some(rule)) = (due["date"].as_str(), due["string"].as_str()) else {
            return false;
        };
        let Some(next) = next_occurrence(date, rule, today) else {
            return false;
        };
        due["date"] = json!(next);
        true
    }

    /// The open task `id` and every open subtask under it, `id` first.
    fn family(&mut self, id: &str) -> Vec<String> {
        let mut family = vec![id.to_owned()];
        let mut next = 0;
        while let Some(parent) = family.get(next).cloned() {
            family.extend(
                self.list("items")
                    .iter()
                    .filter(|item| item["parent_id"] == parent.as_str())
                    .filter_map(|item| item["id"].as_str().map(str::to_owned)),
            );
            next += 1;
        }
        family
    }

    /// Moves the task `id` under the parent task, or to the project or
    /// section, `args` names, with its subtasks, as `item_move` does: last
    /// among the parent's subtasks or the top-level tasks there.
    fn move_item(&mut self, id: &str, args: &Value) {
        if let Some(parent_id) = args["parent_id"].as_str() {
            let parent = self
                .list("items")
                .iter()
                .find(|item| item["id"] == parent_id)
                .map(|item| (item["project_id"].clone(), item["section_id"].clone()));
            let Some((project_id, section_id)) = parent else {
                return;
            };
            self.place(id, project_id, section_id, json!(parent_id));
            return;
        }
        let (project_id, section_id) = match args["section_id"].as_str() {
            Some(section_id) => {
                let project = self
                    .list("sections")
                    .iter()
                    .find(|section| section["id"] == section_id)
                    .map(|section| section["project_id"].clone());
                let Some(project) = project else {
                    return;
                };
                (project, json!(section_id))
            }
            None => match args["project_id"].as_str() {
                Some(project_id) => (json!(project_id), Value::Null),
                None => return,
            },
        };
        self.place(id, project_id, section_id, Value::Null);
    }

    /// Puts the task `id` and its subtasks in `project_id` and
    /// `section_id`, `id` under `parent_id` and last by order.
    fn place(&mut self, id: &str, project_id: Value, section_id: Value, parent_id: Value) {
        let family = self.family(id);
        let items = self.list("items");
        let last = items.iter().filter_map(|i| i["child_order"].as_i64()).max();
        for item in items.iter_mut() {
            let Some(item_id) = item["id"].as_str() else {
                continue;
            };
            if !family.iter().any(|member| member == item_id) {
                continue;
            }
            if item_id == id {
                item["parent_id"] = parent_id.clone();
                item["child_order"] = json!(last.map_or(0, |order| order + 1));
            }
            item["project_id"] = project_id.clone();
            item["section_id"] = section_id.clone();
        }
    }

    /// Completes the task `id` and, as Todoist does, every open subtask
    /// under it.
    fn close(&mut self, id: &str) {
        let family = self.family(id);
        let completed_at = self.timestamp();
        for id in family {
            let items = self.list("items");
            let Some(position) = items.iter().position(|item| item["id"] == id.as_str()) else {
                continue;
            };
            let mut item = items.remove(position);
            item.set("checked", json!(true));
            item.set("completed_at", json!(completed_at));
            self.completed().push(item);
        }
    }

    /// Reopens the completed task `id` and, as Todoist does, every
    /// completed task above it, so it never comes back under a parent that
    /// is not there.
    fn reopen(&mut self, id: &str) {
        let mut next = Some(id.to_owned());
        while let Some(id) = next.take() {
            let completed = self.completed();
            let Some(position) = completed.iter().position(|item| item["id"] == id.as_str()) else {
                return;
            };
            let mut item = completed.remove(position);
            item.set("checked", json!(false));
            item.set("completed_at", Value::Null);
            next = item.field("parent_id").as_str().map(str::to_owned);
            self.list("items").push(item);
        }
    }

    /// Adds the task a Quick Add line describes, read with the app's own
    /// preview parser, and returns it. Of dates it reads a due form `due`
    /// knows as the content's last word, and a deadline in braces in one of
    /// those forms; a label it does not have yet is created.
    fn quick_add(&mut self, text: &str) -> Value {
        let parsed = crate::app::parse_quick_add(text);
        let id_named = |list: &[Value], name: &str, project: Option<&str>| {
            list.iter()
                .filter(|e| project.is_none_or(|p| e["project_id"] == p))
                .find(|e| {
                    e["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                })
                .and_then(|e| e["id"].as_str())
                .map(str::to_owned)
        };
        let project_id = parsed
            .project
            .as_deref()
            .and_then(|name| id_named(self.list("projects"), name, None))
            .unwrap_or_else(|| INBOX.to_owned());
        let section_id = parsed
            .section
            .as_deref()
            .and_then(|name| id_named(self.list("sections"), name, Some(&project_id)));
        let today = self.today;
        let (content, due_on) = match parsed.content.rsplit_once(' ') {
            Some((rest, last)) => match due(last, today).filter(|due| !due.is_null()) {
                Some(due) => (rest.to_owned(), due),
                None => (parsed.content.clone(), Value::Null),
            },
            None => (parsed.content.clone(), Value::Null),
        };
        for label in &parsed.labels {
            if id_named(self.list("labels"), label, None).is_none() {
                let order = self.list("labels").len();
                self.list("labels").push(json!({
                    "id": format!("l-{label}"),
                    "name": label,
                    "color": "grey",
                    "item_order": order,
                    "is_favorite": false,
                    "is_deleted": false,
                }));
            }
        }
        let real_id = self.new_id();
        let mut item = Item::new(&real_id, &project_id, &content).0;
        item.set("section_id", json!(section_id));
        item.set("labels", json!(parsed.labels));
        item.set("priority", json!(parsed.priority.map_or(1, |p| p.api())));
        item.set("description", json!(parsed.description.unwrap_or_default()));
        item.set("due", due_on);
        if let Some(date) = parsed
            .deadline
            .as_deref()
            .and_then(|deadline| due(deadline, today))
            .filter(|due| !due.is_null())
        {
            item.set(
                "deadline",
                json!({ "date": date.field("date"), "lang": "en" }),
            );
        }
        let last = self
            .list("items")
            .iter()
            .filter_map(|i| i["child_order"].as_i64())
            .max();
        item.set("child_order", json!(last.map_or(0, |order| order + 1)));
        self.list("items").push(item.clone());
        item
    }

    /// The open tasks the filter `query` matches, in the account's order,
    /// or why it cannot be read. It reads a small part of Todoist's
    /// grammar: `today`, `overdue`, `no date`, `p1` to `p4`, `#Project`,
    /// `@label`, `&`, `|`, `!` and parentheses.
    fn filter(&mut self, query: &str) -> Result<Vec<Value>, String> {
        let query = Query::parse(query)?;
        let today = self.today.to_string();
        let projects = self.list("projects").clone();
        let project_named = |name: &str| {
            projects
                .iter()
                .find(|p| {
                    p["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                })
                .and_then(|p| p["id"].as_str())
                .map(str::to_owned)
        };
        let mut terms = Vec::new();
        query.terms(&mut terms);
        for term in terms {
            if let Some(name) = term.strip_prefix('#')
                && project_named(name).is_none()
            {
                return Err(format!("Project not found: {name}"));
            }
        }
        let matches = |item: &Value, term: &str| {
            let day = item
                .field("due")
                .field("date")
                .as_str()
                .and_then(|date| date.get(..10));
            let lower = term.to_lowercase();
            match lower.as_str() {
                "today" => day == Some(today.as_str()),
                "overdue" => day.is_some_and(|day| day < today.as_str()),
                "no date" => day.is_none(),
                "p1" | "p2" | "p3" | "p4" => {
                    let screen = lower.get(1..).and_then(|n| n.parse::<i64>().ok());
                    item["priority"].as_i64() == screen.map(|screen| 5 - screen)
                }
                _ => match (term.strip_prefix('#'), term.strip_prefix('@')) {
                    (Some(name), _) => {
                        project_named(name).is_some_and(|id| item["project_id"] == id)
                    }
                    (_, Some(label)) => item["labels"]
                        .as_array()
                        .is_some_and(|labels| labels.iter().any(|l| l == label)),
                    _ => false,
                },
            }
        };
        Ok(self
            .list("items")
            .iter()
            .filter(|item| item["checked"] != true && item["is_deleted"] != true)
            .filter(|item| query.holds(&|term| matches(item, term)))
            .cloned()
            .collect())
    }

    fn new_id(&mut self) -> String {
        self.next_id += 1;
        format!("demo-{}", self.next_id)
    }

    /// When a write happened, as far as the demo account knows: its day at
    /// the time of [`NOW`]. The clock is read only by the runtime.
    fn timestamp(&self) -> String {
        utc_stamp(self.today, NOW.time(), &self.zone)
    }

    fn list(&mut self, key: &str) -> &mut Vec<Value> {
        list(self.account.sync.field_mut(key))
    }

    fn completed(&mut self) -> &mut Vec<Value> {
        list(self.account.completed.field_mut("items"))
    }
}

/// The demo's goals: one task a day, five a week, weekends off.
const DAILY_GOAL: u32 = 1;
const WEEKLY_GOAL: u32 = 5;
const DAYS_OFF: [Weekday; 2] = [Weekday::Saturday, Weekday::Sunday];

impl Store {
    /// The completion stats as Todoist's `GET /tasks/completed/stats`
    /// body, counted from the account's completed tasks: the days and
    /// weeks up to today, the streaks over every completion, and karma
    /// growing by five a task.
    fn stats(&self) -> Value {
        let days: Vec<Date> = self
            .account
            .completed
            .field("items")
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|item| {
                item["completed_at"]
                    .as_str()?
                    .parse::<jiff::Timestamp>()
                    .ok()
            })
            .map(|at| at.to_zoned(self.zone.clone()).date())
            .collect();
        let on = |day: Date| days.iter().filter(|&&d| d == day).count() as u32;
        let offset = |day: Date, n: i64| day.checked_add(Span::new().days(n)).unwrap_or(day);
        let monday_of = |day: Date| offset(day, -i64::from(day.weekday().to_monday_zero_offset()));
        let monday = monday_of(self.today);
        let in_week = |from: Date| (0..7).map(|n| on(offset(from, n))).sum::<u32>();
        let days_items: Vec<Value> = (-6..=0)
            .map(|n| {
                let day = offset(self.today, n);
                json!({ "date": day.to_string(), "items": [], "total_completed": on(day) })
            })
            .collect();
        let week_items: Vec<Value> = (-3..=0)
            .map(|n| {
                let from = offset(monday, 7 * n);
                json!({
                    "from": from.to_string(),
                    "to": offset(from, 6).to_string(),
                    "items": [],
                    "total_completed": in_week(from),
                })
            })
            .collect();
        let first = days.iter().min().copied().unwrap_or(self.today);
        let daily = streaks(first, self.today, 1, |day| {
            let met = on(day) >= DAILY_GOAL;
            if !met && DAYS_OFF.contains(&day.weekday()) {
                None
            } else {
                Some(met)
            }
        });
        let weekly = streaks(monday_of(first), monday, 7, |from| {
            Some(in_week(from) >= WEEKLY_GOAL)
        });
        let total = days.len();
        json!({
            "days_items": days_items,
            "week_items": week_items,
            "project_colors": {},
            "completed_count": total,
            "karma": 1000 + 5 * total,
            "karma_trend": "up",
            "karma_graph_data": [],
            "karma_last_update": 5.0,
            "karma_update_reasons": [],
            "goals": {
                "user": USER,
                "user_id": USER,
                "daily_goal": DAILY_GOAL,
                "weekly_goal": WEEKLY_GOAL,
                "ignore_days": [6, 0],
                "vacation_mode": 0,
                "karma_disabled": 0,
                "current_daily_streak": daily.current,
                "current_weekly_streak": weekly.current,
                "last_daily_streak": daily.last,
                "last_weekly_streak": weekly.last,
                "max_daily_streak": daily.longest,
                "max_weekly_streak": weekly.longest,
            },
        })
    }
}

/// The current, previous and longest streaks as Todoist's `StreakInfo`
/// bodies.
struct StreakBodies {
    current: Value,
    last: Value,
    longest: Value,
}

/// The runs of periods `step` days apart, from `first` to `newest`, that
/// `met` says met the goal (`None` for one that neither counts nor breaks
/// a run). The newest period, still under way, breaks no run.
fn streaks(
    first: Date,
    newest: Date,
    step: i64,
    met: impl Fn(Date) -> Option<bool>,
) -> StreakBodies {
    let mut runs: Vec<(u32, Date, Date)> = Vec::new();
    let mut run: Option<(u32, Date, Date)> = None;
    let mut period = first;
    while period <= newest {
        match met(period) {
            Some(true) => {
                let end = period
                    .checked_add(Span::new().days(step - 1))
                    .unwrap_or(period);
                run = Some(match run {
                    Some((count, start, _)) => (count + 1, start, end),
                    None => (1, period, end),
                });
            }
            Some(false) if period < newest => runs.extend(run.take()),
            _ => {}
        }
        let Ok(next) = period.checked_add(Span::new().days(step)) else {
            break;
        };
        period = next;
    }
    let body = |run: Option<(u32, Date, Date)>| match run {
        Some((count, start, end)) => {
            json!({ "count": count, "start": start.to_string(), "end": end.to_string() })
        }
        None => json!({ "count": 0, "start": null, "end": null }),
    };
    let longest = runs.iter().chain(&run).max_by_key(|run| run.0).copied();
    StreakBodies {
        current: body(run),
        last: body(runs.last().copied()),
        longest: body(longest),
    }
}

/// The fields of the account's JSON entities by name, as indexing reads
/// and writes them, without its panic on a value that is not an object.
trait Fields {
    /// The field `key`, null when missing or when this is not an object.
    fn field(&self, key: &str) -> &Value;
    /// The field `key`, added as null when missing; anything but an object
    /// becomes an empty one first.
    fn field_mut(&mut self, key: &str) -> &mut Value;
    fn set(&mut self, key: &str, value: Value) {
        *self.field_mut(key) = value;
    }
}

static NULL: Value = Value::Null;

impl Fields for Value {
    fn field(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&NULL)
    }

    fn field_mut(&mut self, key: &str) -> &mut Value {
        match self {
            Value::Object(map) => map.entry(key).or_insert(Value::Null),
            other => {
                *other = Value::Object(serde_json::Map::new());
                other.field_mut(key)
            }
        }
    }
}

/// The array at `value`, made one if it was anything else.
fn list(value: &mut Value) -> &mut Vec<Value> {
    match value {
        Value::Array(entries) => entries,
        other => {
            *other = Value::Array(Vec::new());
            list(other)
        }
    }
}

/// Copies the fields of `args`, except `skip`, onto the entry of `list`
/// with `id`.
fn merge(list: &mut [Value], id: &str, args: &Value, skip: &[&str]) {
    let (Some(entry), Some(args)) = (list.iter_mut().find(|e| e["id"] == id), args.as_object())
    else {
        return;
    };
    for (field, value) in args {
        if !skip.contains(&field.as_str()) {
            entry[field] = value.clone();
        }
    }
}

/// The due a due string sets, `Null` for none, from the few forms the demo
/// reads: `today`, `tomorrow`, a weekday name (its next one after today),
/// `YYYY-MM-DD`, and `no date` or nothing to clear it. `None` for any other
/// string, which leaves the due as it was.
fn due(string: &str, today: Date) -> Option<Value> {
    let string = string.trim().to_lowercase();
    let date = match string.as_str() {
        "" | "no date" => return Some(Value::Null),
        "today" => today,
        "tomorrow" => today.tomorrow().ok()?,
        other => match weekday(other) {
            Some(weekday) => Step::Weekdays(vec![weekday]).after(today)?,
            None => Date::strptime("%Y-%m-%d", other).ok()?,
        },
    };
    Some(json!({
        "date": date.to_string(),
        "is_recurring": false,
        "string": string,
        "lang": "en",
    }))
}

/// The due an `item_update` `due` object sets on task `id`: none for
/// `null`; otherwise `date`, still recurring when it comes with the due
/// string of a recurring due, as Todoist keeps the rule and makes the date
/// its current occurrence.
fn set_due(set: &Value, id: &str, store: &mut Store) -> Value {
    let Some(date) = set["date"].as_str() else {
        return Value::Null;
    };
    let old = store
        .list("items")
        .iter()
        .find(|item| item["id"] == id)
        .map(|item| item["due"].clone())
        .unwrap_or(Value::Null);
    let recurring = old.field("is_recurring") == true && set["string"].is_string();
    let string = if recurring {
        set["string"].clone()
    } else {
        json!(date)
    };
    json!({
        "date": date,
        "is_recurring": recurring,
        "string": string,
        "lang": set["lang"].as_str().unwrap_or("en"),
        "timezone": old.field("timezone"),
    })
}

/// How far apart a recurring task's dates are.
enum Step {
    Days(i64),
    Months(i64),
    Weekdays(Vec<Weekday>),
}

/// A filter query as the demo reads it: terms joined by `&` (binding
/// tighter), `|` and `!`, grouped by parentheses.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Query {
    Term(String),
    Not(Box<Query>),
    And(Box<Query>, Box<Query>),
    Or(Box<Query>, Box<Query>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    And,
    Or,
    Not,
    Term(String),
}

impl Query {
    fn parse(query: &str) -> Result<Self, String> {
        let tokens = tokens(query)?;
        let mut at = 0;
        let parsed = Self::or(&tokens, &mut at)?;
        match tokens.get(at) {
            None => Ok(parsed),
            Some(_) => Err(format!("Invalid filter query: {query}")),
        }
    }

    fn or(tokens: &[Token], at: &mut usize) -> Result<Self, String> {
        let mut left = Self::and(tokens, at)?;
        while tokens.get(*at) == Some(&Token::Or) {
            *at += 1;
            left = Self::Or(Box::new(left), Box::new(Self::and(tokens, at)?));
        }
        Ok(left)
    }

    fn and(tokens: &[Token], at: &mut usize) -> Result<Self, String> {
        let mut left = Self::unary(tokens, at)?;
        while tokens.get(*at) == Some(&Token::And) {
            *at += 1;
            left = Self::And(Box::new(left), Box::new(Self::unary(tokens, at)?));
        }
        Ok(left)
    }

    fn unary(tokens: &[Token], at: &mut usize) -> Result<Self, String> {
        let token = tokens.get(*at).cloned();
        *at += 1;
        match token {
            Some(Token::Not) => Ok(Self::Not(Box::new(Self::unary(tokens, at)?))),
            Some(Token::Open) => {
                let inner = Self::or(tokens, at)?;
                if tokens.get(*at) != Some(&Token::Close) {
                    return Err("Invalid filter query: unbalanced parentheses".to_owned());
                }
                *at += 1;
                Ok(inner)
            }
            Some(Token::Term(term)) => Ok(Self::Term(term)),
            _ => Err("Invalid filter query: a term is missing".to_owned()),
        }
    }

    /// Every term of the query, in order.
    fn terms<'q>(&'q self, into: &mut Vec<&'q str>) {
        match self {
            Self::Term(term) => into.push(term),
            Self::Not(inner) => inner.terms(into),
            Self::And(left, right) | Self::Or(left, right) => {
                left.terms(into);
                right.terms(into);
            }
        }
    }

    /// Whether the query holds when each term holds as `term` says.
    fn holds(&self, term: &dyn Fn(&str) -> bool) -> bool {
        match self {
            Self::Term(name) => term(name),
            Self::Not(inner) => !inner.holds(term),
            Self::And(left, right) => left.holds(term) && right.holds(term),
            Self::Or(left, right) => left.holds(term) || right.holds(term),
        }
    }
}

/// The tokens of `query`; a term the demo does not read is an error.
fn tokens(query: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut term = String::new();
    let mut chars = query.chars();
    let end_term = |term: &mut String, tokens: &mut Vec<Token>| -> Result<(), String> {
        let word = term.trim().to_owned();
        term.clear();
        if word.is_empty() {
            return Ok(());
        }
        let lower = word.to_lowercase();
        let known = matches!(
            lower.as_str(),
            "today" | "overdue" | "no date" | "p1" | "p2" | "p3" | "p4"
        ) || word.len() > 1 && (word.starts_with('#') || word.starts_with('@'));
        if !known {
            return Err(format!("Invalid filter query: {word}"));
        }
        tokens.push(Token::Term(word));
        Ok(())
    };
    while let Some(c) = chars.next() {
        let token = match c {
            '(' => Token::Open,
            ')' => Token::Close,
            '&' => Token::And,
            '|' => Token::Or,
            '!' => Token::Not,
            '\\' => {
                term.extend(chars.next());
                continue;
            }
            _ => {
                term.push(c);
                continue;
            }
        };
        end_term(&mut term, &mut tokens)?;
        tokens.push(token);
    }
    end_term(&mut term, &mut tokens)?;
    Ok(tokens)
}

/// The weekday `word` names, as `mon` or `monday`, in any case.
fn weekday(word: &str) -> Option<Weekday> {
    let word = word.to_lowercase();
    [
        ("monday", Weekday::Monday),
        ("tuesday", Weekday::Tuesday),
        ("wednesday", Weekday::Wednesday),
        ("thursday", Weekday::Thursday),
        ("friday", Weekday::Friday),
        ("saturday", Weekday::Saturday),
        ("sunday", Weekday::Sunday),
    ]
    .into_iter()
    .find(|(name, _)| word == *name || name.get(..3) == Some(word.as_str()))
    .map(|(_, day)| day)
}

impl Step {
    /// The step in a due string such as `every day`, `every 3 days`,
    /// `every month at 17:00` or `every mon, wed, fri at 7:30`; one day
    /// for anything else, since the demo has no full date parser.
    fn parse(rule: &str) -> Self {
        let rule = rule.to_lowercase();
        let rule = rule.strip_prefix("every ").unwrap_or(&rule);
        let rule = rule.split(" at ").next().unwrap_or_default();
        let words: Vec<&str> = rule
            .split([',', ' '])
            .filter(|word| !word.is_empty())
            .collect();
        let weekdays: Vec<Weekday> = words.iter().filter_map(|w| weekday(w)).collect();
        if !weekdays.is_empty() && weekdays.len() == words.len() {
            return Self::Weekdays(weekdays);
        }
        let (count, unit) = match words.as_slice() {
            [count, unit] => (count.parse::<u32>().map_or(1, i64::from), *unit),
            [unit] => (1, *unit),
            _ => (1, "day"),
        };
        match unit.trim_end_matches('s') {
            "week" => Self::Days(7 * count),
            "month" => Self::Months(count),
            "year" => Self::Months(12 * count),
            "day" => Self::Days(count),
            _ => Self::Days(1),
        }
    }

    fn after(&self, date: Date) -> Option<Date> {
        let span = match self {
            Self::Days(days) => Span::new().try_days(*days),
            Self::Months(months) => Span::new().try_months(*months),
            Self::Weekdays(weekdays) => {
                return (1..=7)
                    .filter_map(|n| date.checked_add(Span::new().days(n)).ok())
                    .find(|next| weekdays.contains(&next.weekday()));
            }
        };
        date.checked_add(span.ok()?).ok()
    }
}

/// The first date of the series `rule` after both `date` (a due date, with
/// or without a time, which the next one keeps) and `today`.
fn next_occurrence(date: &str, rule: &str, today: Date) -> Option<String> {
    let (day, time) = match date.split_once('T') {
        Some((day, time)) => (day, Some(time)),
        None => (date, None),
    };
    let step = Step::parse(rule);
    let mut next = step.after(Date::strptime("%Y-%m-%d", day).ok()?)?;
    // Bounded so a step that cannot move forward cannot spin.
    for _ in 0..1000 {
        if next > today {
            break;
        }
        next = step.after(next)?;
    }
    Some(match time {
        Some(time) => format!("{next}T{time}"),
        None => next.to_string(),
    })
}

/// Dates as offsets in days from the day the account is built for, with
/// local times in its zone.
struct Dates {
    today: Date,
    zone: TimeZone,
}

impl Dates {
    fn date(&self, offset: i64) -> Date {
        Span::new()
            .try_days(offset)
            .ok()
            .and_then(|days| self.today.checked_add(days).ok())
            .unwrap_or(self.today)
    }

    fn day(&self, offset: i64) -> String {
        self.date(offset).to_string()
    }

    /// The weekday `offset` days away, as a due string names it: `mon`.
    fn weekday(&self, offset: i64) -> String {
        self.date(offset).strftime("%a").to_string().to_lowercase()
    }

    /// An all-day due date.
    fn on(&self, offset: i64) -> Value {
        json!({ "date": self.day(offset), "is_recurring": false, "lang": "en" })
    }

    /// A due date with a time, `hh:mm` local time.
    fn at(&self, offset: i64, time: &str) -> Value {
        json!({
            "date": format!("{}T{time}:00", self.day(offset)),
            "is_recurring": false,
            "lang": "en",
        })
    }

    /// A recurring due date, next on `due`, repeating as `string` says.
    fn every(&self, due: Value, string: &str) -> Value {
        let mut due = due;
        due.set("is_recurring", json!(true));
        due.set("string", json!(string));
        due
    }

    fn timestamp(&self, offset: i64, time: &str) -> String {
        let time = Time::strptime("%H:%M", time).unwrap_or(Time::midnight());
        utc_stamp(self.date(offset), time, &self.zone)
    }
}

/// `day` at `time` in `zone`, written as Todoist writes a moment: in UTC,
/// ending in `Z`. The demo account's days are local days, and its "now" is
/// a local time, so a comment's age reads the same in every timezone
/// (labelling the local time as UTC made it shift by the offset, and put
/// comments in the future east of UTC).
fn utc_stamp(day: Date, time: Time, zone: &TimeZone) -> String {
    let local = day.to_datetime(time);
    let utc = zone
        .to_ambiguous_zoned(local)
        .earlier()
        .map_or(local, |moment| {
            TimeZone::UTC.to_datetime(moment.timestamp())
        });
    utc.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn projects() -> Vec<Value> {
    [
        project(INBOX, "Inbox", "charcoal", 0).inbox(),
        project("p-home", "Home", "lime_green", 1).favourite(),
        project("p-kitchen", "Kitchen renovation", "orange", 0).parent("p-home"),
        project("p-reading", "Reading", "lavender", 2),
        project("p-fitness", "Fitness", "red", 3),
        project("p-garden", "Garden", "green", 4),
        project("p-atlas", "Atlas redesign", "blue", 0)
            .shared()
            .folder(),
        project("p-harbor", "Harbor app", "teal", 1).folder(),
    ]
    .into_iter()
    .map(|Project(p)| p)
    .collect()
}

fn sections() -> Vec<Value> {
    vec![
        section("s-chores", "p-home", 1, "Chores"),
        section("s-repairs", "p-home", 2, "Repairs"),
        section("s-running", "p-fitness", 1, "Running"),
        section("s-research", "p-atlas", 1, "Research"),
        section("s-design", "p-atlas", 2, "Design"),
        section("s-build", "p-atlas", 3, "Build"),
    ]
}

fn labels() -> Vec<Value> {
    [
        "errand",
        "phone",
        "deep-work",
        "quick",
        "waiting",
        "computer",
        "reading",
        "review",
        "health",
        "outdoors",
        "15min",
        "someday",
    ]
    .iter()
    .enumerate()
    .map(|(order, name)| {
        json!({
            "id": format!("l-{name}"),
            "name": name,
            "color": "grey",
            "item_order": order,
            "is_favorite": *name == "deep-work",
            "is_deleted": false,
        })
    })
    .collect()
}

/// Three saved filters: a favourite, one whose query has a comma, and one
/// frozen over the plan's limit.
fn filters() -> Vec<Value> {
    [
        ("f-focus", "Focus", "today | overdue", 1, true, false),
        (
            "f-out",
            "Calls and errands",
            "@phone, @errand & !no date",
            0,
            false,
            false,
        ),
        (
            "f-home",
            "Home priorities",
            "#Home & (p1 | p2)",
            2,
            false,
            true,
        ),
    ]
    .into_iter()
    .map(|(id, name, query, order, favourite, frozen)| {
        json!({
            "id": id,
            "name": name,
            "query": query,
            "color": "charcoal",
            "item_order": order,
            "is_favorite": favourite,
            "is_frozen": frozen,
            "is_deleted": false,
        })
    })
    .collect()
}

struct Project(Value);

fn project(id: &str, name: &str, color: &str, order: i32) -> Project {
    Project(json!({
        "id": id,
        "name": name,
        "color": color,
        "parent_id": null,
        "child_order": order,
        "is_shared": false,
        "is_favorite": false,
        "inbox_project": false,
        "is_archived": false,
        "is_deleted": false,
        "view_style": "list",
        "workspace_id": null,
        "folder_id": null,
    }))
}

impl Project {
    fn inbox(mut self) -> Self {
        self.0.set("inbox_project", json!(true));
        self
    }

    fn favourite(mut self) -> Self {
        self.0.set("is_favorite", json!(true));
        self
    }

    fn shared(mut self) -> Self {
        self.0.set("is_shared", json!(true));
        self
    }

    fn parent(mut self, id: &str) -> Self {
        self.0.set("parent_id", json!(id));
        self
    }

    /// In the Lantern Studio workspace's one folder.
    fn folder(mut self) -> Self {
        self.0.set("workspace_id", json!("w-lantern"));
        self.0.set("folder_id", json!("f-clients"));
        self
    }
}

fn section(id: &str, project_id: &str, order: i32, name: &str) -> Value {
    json!({
        "id": id,
        "project_id": project_id,
        "section_order": order,
        "name": name,
        "is_archived": false,
        "is_deleted": false,
    })
}

struct Item(Value);

impl Item {
    fn new(id: &str, project_id: &str, content: &str) -> Self {
        Self(json!({
            "id": id,
            "content": content,
            "description": "",
            "checked": false,
            "child_order": 0,
            "priority": 1,
            "project_id": project_id,
            "section_id": null,
            "parent_id": null,
            "labels": [],
            "due": null,
            "added_by_uid": USER,
            "note_count": 0,
            "is_deleted": false,
            "is_collapsed": false,
        }))
    }

    /// Priority as the screen shows it: 1 is p1, the most urgent.
    fn p(mut self, screen: u8) -> Self {
        self.0.set("priority", json!(5 - screen.clamp(1, 4)));
        self
    }

    fn due(mut self, due: Value) -> Self {
        self.0.set("due", due);
        self
    }

    fn section(mut self, id: &str) -> Self {
        self.0.set("section_id", json!(id));
        self
    }

    fn parent(mut self, id: &str) -> Self {
        self.0.set("parent_id", json!(id));
        self
    }

    fn labels(mut self, labels: &[&str]) -> Self {
        self.0.set("labels", json!(labels));
        self
    }

    fn describe(mut self, description: &str) -> Self {
        self.0.set("description", json!(description));
        self
    }

    fn deadline(mut self, date: String) -> Self {
        self.0
            .set("deadline", json!({ "date": date, "lang": "en" }));
        self
    }

    fn minutes(mut self, amount: u32) -> Self {
        self.0
            .set("duration", json!({ "amount": amount, "unit": "minute" }));
        self
    }

    fn added(mut self, at: String) -> Self {
        self.0.set("added_at", json!(at));
        self
    }
}

/// Time reminders on the plumber call and the cake, and a location one,
/// which ratatoist reads but does not show.
fn reminders(at: &Dates) -> Vec<Value> {
    vec![
        json!({
            "id": "r-plumber",
            "notify_uid": USER,
            "item_id": "t-plumber",
            "type": "absolute",
            "due": { "date": at.timestamp(0, "14:00"), "is_recurring": false, "lang": "en" },
            "is_deleted": false,
            "is_urgent": false,
        }),
        json!({
            "id": "r-cake",
            "notify_uid": USER,
            "item_id": "t-cake",
            "type": "relative",
            "minute_offset": 60,
            "is_deleted": false,
            "is_urgent": false,
        }),
        json!({
            "id": "r-library",
            "notify_uid": USER,
            "item_id": "t-library",
            "type": "location",
            "name": "Library",
            "loc_lat": "0.0",
            "loc_long": "0.0",
            "loc_trigger": "on_enter",
            "radius": 100,
            "is_deleted": false,
        }),
    ]
}

fn task(at: &Dates, id: &str, project_id: &str, content: &str) -> Item {
    Item::new(id, project_id, content).added(at.timestamp(-30, "08:00"))
}

fn items(at: &Dates) -> Vec<Item> {
    vec![
        // Inbox
        task(
            at,
            "t-plumber",
            INBOX,
            "Call the plumber about the leaking tap",
        )
        .p(2)
        .due(at.on(0))
        .minutes(15)
        .labels(&["phone"])
        .describe("The kitchen tap drips all night.\nAsk whether Thursday morning works."),
        task(at, "t-library", INBOX, "Return the library books")
            .p(3)
            .due(at.on(-2))
            .labels(&["errand"]),
        task(at, "t-insurance", INBOX, "Renew the bike insurance")
            .due(at.on(5))
            .labels(&["computer"]),
        task(at, "t-shopping", INBOX, "買い物リストを作る")
            .due(at.on(0))
            .deadline(at.day(1))
            .labels(&["quick"]),
        task(
            at,
            "t-creperie",
            INBOX,
            "Réserver la crêperie pour l'anniversaire de Zoé",
        )
        .p(2)
        .due(at.on(3))
        .labels(&["phone"]),
        task(
            at,
            "t-ideas",
            INBOX,
            "Write down every idea from Sunday's walk before they fade: the shelf for the hallway, \
             the herb planter, the neighbourhood swap table and the photo album for Grandma",
        )
        .labels(&["someday"]),
        task(at, "t-cake", INBOX, "🎂 Order a cake for Saturday")
            .p(1)
            .due(at.at(4, "12:00"))
            .minutes(45)
            .labels(&["errand"]),
        task(at, "t-weekend", INBOX, "Reply to Teo about the weekend")
            .p(3)
            .due(at.on(-1))
            .labels(&["waiting"]),
        // Home
        task(at, "t-recycling", "p-home", "Take out the recycling")
            .section("s-chores")
            .due(at.every(at.on(0), "every week"))
            .labels(&["15min"]),
        task(at, "t-vacuum", "p-home", "Vacuum the living room")
            .section("s-chores")
            .due(at.every(at.on(1), "every 3 days")),
        task(at, "t-sheets", "p-home", "Change the bedsheets")
            .section("s-chores")
            .due(at.every(at.on(2), "every week")),
        task(at, "t-chair", "p-home", "Fix the wobbly chair leg")
            .p(3)
            .section("s-repairs")
            .due(at.on(-5)),
        task(at, "t-bulb", "p-home", "Replace the hallway bulb")
            .section("s-repairs")
            .labels(&["quick", "errand"]),
        task(
            at,
            "t-radiators",
            "p-home",
            "Bleed the radiators before winter",
        )
        .p(2)
        .section("s-repairs")
        .due(at.on(7)),
        task(at, "t-electricity", "p-home", "Pay the electricity bill")
            .p(1)
            .due(at.every(at.at(0, "17:00"), "every month at 17:00"))
            .labels(&["computer"]),
        task(
            at,
            "t-cables",
            "p-home",
            "Sort the drawer of mystery cables",
        )
        .labels(&["someday"]),
        // Kitchen renovation, under Home
        task(at, "t-tiles", "p-kitchen", "Pick the tiles")
            .p(2)
            .due(at.on(10))
            .labels(&["deep-work"]),
        task(at, "t-samples", "p-kitchen", "Order tile samples")
            .parent("t-tiles")
            .due(at.on(2))
            .labels(&["computer"]),
        task(
            at,
            "t-grout",
            "p-kitchen",
            "Compare grout colours with the samples",
        )
        .parent("t-samples")
        .labels(&["errand"]),
        task(at, "t-worktop", "p-kitchen", "Measure the worktop")
            .parent("t-tiles")
            .labels(&["quick"]),
        task(
            at,
            "t-quotes",
            "p-kitchen",
            "Get three quotes for the plumbing",
        )
        .p(1)
        .due(at.on(-3))
        .deadline(at.day(-2))
        .labels(&["phone", "waiting"]),
        task(at, "t-handles", "p-kitchen", "Choose the cabinet handles")
            .p(3)
            .due(at.on(21)),
        // Reading
        task(
            at,
            "t-lighthouse",
            "p-reading",
            "Finish «La casa del faro», chapter 7",
        )
        .p(3)
        .due(at.on(0))
        .labels(&["reading"]),
        task(at, "t-shelf", "p-reading", "整理书架上的旧书").labels(&["someday"]),
        task(at, "t-pages", "p-reading", "Read 20 pages")
            .due(at.every(at.on(0), "every day"))
            .labels(&["reading", "15min"]),
        task(
            at,
            "t-wind",
            "p-reading",
            "Write notes on «Mapas del viento»",
        )
        .due(at.on(6))
        .labels(&["review"]),
        task(at, "t-lend", "p-reading", "Lend the travel book to Inés").labels(&["errand"]),
        // Fitness
        task(at, "t-run", "p-fitness", "🏃 Run 5 km along the river")
            .p(2)
            .section("s-running")
            .due(at.every(
                at.at(0, "07:30"),
                &format!(
                    "every {}, {}, {} at 7:30",
                    at.weekday(0),
                    at.weekday(2),
                    at.weekday(4)
                ),
            ))
            .labels(&["health", "outdoors"]),
        task(at, "t-long-run", "p-fitness", "Long run: 12 km")
            .section("s-running")
            .due(at.every(at.on(5), &format!("every {}", at.weekday(5))))
            .labels(&["outdoors"]),
        task(at, "t-socks", "p-fitness", "Buy new running socks").labels(&["errand"]),
        task(at, "t-physio", "p-fitness", "Book the physio appointment")
            .p(2)
            .due(at.on(-1))
            .labels(&["phone", "health"]),
        task(at, "t-stretch", "p-fitness", "Stretch for ten minutes")
            .due(at.every(at.at(0, "21:00"), "every day at 21:00"))
            .labels(&["health", "15min"]),
        // Garden
        task(at, "t-monstera", "p-garden", "🌱 Repot the monstera")
            .p(3)
            .due(at.on(1))
            .labels(&["outdoors"]),
        task(at, "t-tulips", "p-garden", "Plant the tulip bulbs")
            .p(2)
            .due(at.on(-2))
            .labels(&["outdoors"]),
        task(at, "t-seedlings", "p-garden", "Water the seedlings")
            .due(at.every(at.on(0), "every 2 days"))
            .labels(&["quick"]),
        task(at, "t-compost", "p-garden", "Compost: turn the pile")
            .due(at.every(at.on(9), "every 2 weeks")),
        task(at, "t-fig", "p-garden", "Ask Teo for cuttings of the fig").labels(&["waiting"]),
        // Atlas redesign, in the Lantern Studio workspace
        task(
            at,
            "t-interviews",
            "p-atlas",
            "Interview five café owners about online ordering",
        )
        .p(2)
        .section("s-research")
        .due(at.on(3))
        .labels(&["review"]),
        task(at, "t-summary", "p-atlas", "Summarise the interview notes")
            .p(3)
            .section("s-research")
            .due(at.on(8))
            .labels(&["deep-work"]),
        task(at, "t-navigation", "p-atlas", "Draft the new navigation")
            .p(1)
            .section("s-design")
            .due(at.at(0, "14:00"))
            .labels(&["deep-work", "computer"]),
        task(at, "t-mobile", "p-atlas", "Mobile layout")
            .p(2)
            .section("s-design")
            .parent("t-navigation"),
        task(
            at,
            "t-contrast",
            "p-atlas",
            "Check the contrast of the accent colour",
        )
        .section("s-design")
        .parent("t-mobile")
        .labels(&["quick", "review"]),
        task(
            at,
            "t-logos",
            "p-atlas",
            "Review the logo options from Inés",
        )
        .p(2)
        .section("s-design")
        .due(at.on(-1))
        .labels(&["review", "waiting"]),
        task(at, "t-staging", "p-atlas", "Set up the staging site")
            .p(3)
            .section("s-build")
            .due(at.on(12))
            .labels(&["computer"]),
        task(at, "t-menu", "p-atlas", "Migrate the menu data")
            .section("s-build")
            .due(at.on(30))
            .labels(&["computer"]),
        task(
            at,
            "t-retro",
            "p-atlas",
            "Write the long-form retrospective for the redesign, covering the research, every \
             design iteration, the accessibility audit and what I would change next time",
        )
        .section("s-build")
        .due(at.on(40))
        .labels(&["deep-work"]),
        // Harbor app, in the Lantern Studio workspace
        task(
            at,
            "t-crash",
            "p-harbor",
            "Fix the crash when the ferry timetable is empty",
        )
        .p(1)
        .due(at.on(0))
        .labels(&["computer", "deep-work"]),
        task(
            at,
            "t-translate",
            "p-harbor",
            "Translate the onboarding: «Bem-vindo a bordo»",
        )
        .p(3)
        .due(at.on(4))
        .labels(&["review"]),
        task(at, "t-notes", "p-harbor", "Release notes for 2.4")
            .p(3)
            .due(at.on(2))
            .describe(RELEASE_NOTES),
        task(
            at,
            "t-certificate",
            "p-harbor",
            "Ask Teo for the push-notification certificate",
        )
        .p(2)
        .due(at.on(-4))
        .labels(&["waiting"]),
        task(
            at,
            "t-weekly",
            "p-harbor",
            "Weekly sync with the Harbor team",
        )
        .due(at.every(
            at.at(3, "11:00"),
            &format!("every {} at 11:00", at.weekday(3)),
        )),
        task(at, "t-backlog", "p-harbor", "Tidy the backlog").labels(&["someday"]),
    ]
}

/// The description of "Release notes for 2.4": every Markdown construct a
/// description can hold.
const RELEASE_NOTES: &str = "## Harbor 2.4
Ferries show **live departures** and *delay reasons*.
~~Offline maps~~ move to 2.5. Run `harbor sync` first.
> Ship only after QA signs off.

- **出港時刻** in Japanese
- Tidal warnings

1. Draft the notes
2. Send them for [review](https://example.com/harbor/2.4)

```
harbor release 2.4
```";

fn notes(at: &Dates) -> Vec<Value> {
    let note = |id: &str, task_id: &str, author: &str, posted: String, content: &str| {
        json!({
            "id": id,
            "item_id": task_id,
            "content": content,
            "posted_uid": author,
            "posted_at": posted,
            "is_deleted": false,
        })
    };
    vec![
        note(
            "n-1",
            "t-plumber",
            USER,
            at.timestamp(-1, "18:10"),
            "They open at 8:30.",
        ),
        note(
            "n-2",
            "t-navigation",
            INES,
            at.timestamp(-2, "10:05"),
            "First sketch is in the shared folder 📎",
        ),
        note(
            "n-3",
            "t-navigation",
            TEO,
            at.timestamp(-2, "11:40"),
            "Can we keep search in the top bar?",
        ),
        note(
            "n-4",
            "t-navigation",
            USER,
            at.timestamp(-1, "09:15"),
            "Yes, moving it back today.",
        ),
        note(
            "n-5",
            "t-quotes",
            USER,
            at.timestamp(-4, "16:00"),
            "Two quotes in, waiting on the third.",
        ),
        note(
            "n-6",
            "t-quotes",
            TEO,
            at.timestamp(-3, "08:20"),
            "Our old plumber is quick, I'll send you the number.",
        ),
        note(
            "n-7",
            "t-crash",
            TEO,
            at.timestamp(-1, "17:45"),
            "Reproduced it with an empty timetable.",
        ),
        note(
            "n-8",
            "t-crash",
            USER,
            at.timestamp(-1, "18:02"),
            "Thanks! Taking it first thing.",
        ),
        note(
            "n-10",
            "t-notes",
            INES,
            at.timestamp(-1, "15:20"),
            "The empty timetable fix needs this guard:\n\n```\nif timetable.is_empty() {\n    return Vec::new();\n}\n```\n\nDetails in [the crash report](https://example.com/harbor/crash).",
        ),
        note(
            "n-9",
            "t-chair",
            INES,
            at.timestamp(-6, "20:30"),
            "Wood glue is in the second drawer.",
        ),
    ]
}

fn completed(at: &Dates) -> Vec<Value> {
    let done = |id: &str, project_id: &str, section_id: Option<&str>, content: &str, ago: i64| {
        let completed_at = at.timestamp(-ago, "19:00");
        let mut item = task(at, id, project_id, content).0;
        item.set("section_id", json!(section_id));
        item.set("checked", json!(true));
        item.set("completed_at", json!(completed_at));
        item.set("completed_by_uid", json!(USER));
        item
    };
    vec![
        done("t-dentist", INBOX, None, "Book the dentist check-up", 1),
        done("t-oven", "p-home", Some("s-chores"), "Clean the oven", 2),
        done("t-curtains", "p-home", None, "Hang the new curtains", 4),
        done(
            "t-cupboards",
            "p-kitchen",
            None,
            "Empty the old cupboards",
            3,
        ),
        done(
            "t-hourglass",
            "p-reading",
            None,
            "Finish «El reloj de arena»",
            6,
        ),
        done(
            "t-run-friday",
            "p-fitness",
            Some("s-running"),
            "Run 5 km along the river",
            2,
        ),
        done(
            "t-kickoff",
            "p-atlas",
            Some("s-research"),
            "Kick-off call with the café owners",
            7,
        ),
        done("t-ship", "p-harbor", None, "Ship 2.3 to the stores", 5),
    ]
}
