//! Filter lists: a saved filter or a query typed after `F`, run by Todoist
//! and listed as tasks.
//!
//! `GET /tasks/filter` takes one query without the comma operator, so a
//! query is split on its top-level commas ([`split_query`]) and each part is
//! one request, listed as one group in the order typed. The answers live in
//! [`State`] only: each run has a sequence number, and an answer for an
//! older run is dropped.

use std::collections::{HashMap, HashSet};

use super::failure::Failure;
use super::modal::Modal;
use super::prompt::{Prompt, PromptField};
use super::state::{Pane, Screen};
use super::text_field::TextField;
use super::{Effect, ListFilter, State};
use crate::todoist::ClientError;
use crate::todoist::model::Task;

/// The filter list on screen, a saved filter's or a typed query's.
#[derive(Debug, Clone, Default)]
pub struct FilterList {
    /// The saved filter it lists, `None` for a typed query.
    pub filter_id: Option<String>,
    /// The pane's title: the saved filter's name or the query typed.
    pub title: String,
    /// Each comma-free part of the query, in the order typed.
    pub parts: Vec<FilterPart>,
    /// The run whose answers it takes.
    pub(crate) seq: u64,
    /// How many answers it has taken, so the lists rebuild on each.
    pub(crate) answers: u64,
}

/// One part of a filter list's query and what Todoist answered for it.
#[derive(Debug, Clone, Default)]
pub struct FilterPart {
    pub query: String,
    /// The tasks it matched, in Todoist's order; `None` until it answers.
    pub tasks: Option<Vec<Task>>,
    /// Why it lists nothing: Todoist's message when it refused the query,
    /// or the failure's summary when its first run failed.
    pub rejected: Option<String>,
}

impl FilterList {
    /// Todoist's message for the first part it refused, if any.
    pub fn rejected(&self) -> Option<&str> {
        self.parts.iter().find_map(|part| part.rejected.as_deref())
    }

    /// Whether a part has not answered yet.
    pub fn is_loading(&self) -> bool {
        self.parts.iter().any(|part| part.tasks.is_none())
    }

    /// How many tasks it lists, each once: `None` until every part has
    /// answered.
    pub fn count(&self) -> Option<usize> {
        let mut ids = HashSet::new();
        for part in &self.parts {
            ids.extend(part.tasks.as_ref()?.iter().map(|task| task.id.as_str()));
        }
        Some(ids.len())
    }
}

/// What filter runs leave behind: the last run's number, each saved
/// filter's last count, and a typed query waiting for its answers while
/// the prompt stays open.
#[derive(Debug, Clone, Default)]
pub struct FilterRuns {
    last_seq: u64,
    /// The size of each saved filter's last list, by filter id.
    pub counts: HashMap<String, usize>,
    pending: Option<FilterList>,
}

/// `query` split on its top-level commas: those outside parentheses and
/// double quotes and not escaped as `\,`. Each part is trimmed, the escape
/// kept for Todoist, and empty parts are left out.
pub fn split_query(query: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut chars = query.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                continue;
            }
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            ',' if !quoted && depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Whether `F` can open the filter query prompt: while the tasks can load.
pub fn can_query_filter(state: &State) -> bool {
    state.load_error.is_none()
}

/// Opens the prompt for a filter query; whether anything changed.
pub(crate) fn query(state: &mut State, _effects: &mut Vec<Effect>) -> bool {
    if !can_query_filter(state) {
        return false;
    }
    state.input = TextField::default();
    state.modals.push(Modal::Prompt(Prompt {
        field: PromptField::FilterQuery,
        task_id: String::new(),
        subject: String::new(),
        error: None,
    }));
    true
}

/// Runs the filter query `text` typed in the prompt. The prompt stays open
/// until every part answers: then the list opens on Filters & labels, or a
/// part Todoist refused puts its message in the prompt.
pub(crate) fn submit(state: &mut State, text: &str, effects: &mut Vec<Effect>) {
    let list = new_list(state, None, text.to_owned(), text, effects);
    state.filter_runs.pending = Some(list);
}

/// Opens saved filter `id`'s list; whether the screen changed. A frozen
/// filter, over the plan's limit, does not open.
pub(crate) fn open_saved(state: &mut State, id: &str, effects: &mut Vec<Effect>) -> bool {
    let Some(filter) = state.store.filters.by_id(id) else {
        return false;
    };
    if filter.is_frozen {
        state.notice = Some(format!(
            "{} is over the plan's filter limit, so it does not open",
            filter.name
        ));
        return true;
    }
    let (name, query) = (filter.name.clone(), filter.query.clone());
    let list = new_list(state, Some(id.to_owned()), name, &query, effects);
    show(state, list);
    true
}

impl State {
    /// The filter list on screen, when the list on screen is one.
    pub fn shown_filter_list(&self) -> Option<&FilterList> {
        let on_list = self.screen == Screen::Labels && self.active_pane != Pane::Browse;
        self.filter_list.as_ref().filter(|_| on_list)
    }
}

/// Runs the filter list on screen again when the store's tasks changed
/// since their stamp was `tasks_before`, keeping what it shows until the
/// answers come.
pub(crate) fn store_changed(state: &mut State, tasks_before: u64, effects: &mut Vec<Effect>) {
    if state.store.tasks.stamp() == tasks_before || state.shown_filter_list().is_none() {
        return;
    }
    let seq = next_seq(state);
    let lang = state.store.user_lang.clone();
    if let Some(list) = state.filter_list.as_mut() {
        list.seq = seq;
        for (part, entry) in list.parts.iter().enumerate() {
            effects.push(Effect::FetchFilter {
                seq,
                part,
                query: entry.query.clone(),
                lang: lang.clone(),
            });
        }
    }
}

/// Takes the answer to part `part` of run `seq` of a filter list; whether
/// anything changed.
pub(crate) fn results_loaded(
    state: &mut State,
    seq: u64,
    part: usize,
    result: Result<Vec<Task>, ClientError>,
) -> bool {
    if state
        .filter_runs
        .pending
        .as_ref()
        .is_some_and(|l| l.seq == seq)
    {
        return pending_loaded(state, part, result);
    }
    let Some(list) = state.filter_list.as_ref().filter(|list| list.seq == seq) else {
        return false;
    };
    let reran = list.answers >= list.parts.len() as u64;
    let action = match &list.filter_id {
        Some(_) => format!("open filter \"{}\"", list.title),
        None => format!("run \"{}\"", list.title),
    };
    let (tasks, rejected) = match result {
        Ok(tasks) => (tasks, None),
        Err(error) => {
            let rejected = rejection(&error);
            let failure = Failure::from_client(action, &error, &state.now);
            let summary = failure.kind.summary();
            if rejected.is_some() || reran {
                state.log_failure(failure);
            } else {
                state.report(failure);
            }
            match rejected {
                Some(message) => (Vec::new(), Some(message)),
                // A rerun keeps the rows it has; a first run that failed
                // says why in place of them.
                None if reran => return false,
                None => (Vec::new(), Some(summary)),
            }
        }
    };
    state.keep_focus(|state| {
        if let Some(list) = state.filter_list.as_mut()
            && let Some(entry) = list.parts.get_mut(part)
        {
            entry.tasks = Some(tasks);
            entry.rejected = rejected;
            list.answers += 1;
        }
    });
    if let Some(list) = state.filter_list.as_ref()
        && list.rejected().is_none()
        && let (Some(id), Some(count)) = (list.filter_id.clone(), list.count())
    {
        state.filter_runs.counts.insert(id, count);
    }
    true
}

/// Takes an answer for the typed query waiting in the prompt.
fn pending_loaded(state: &mut State, part: usize, result: Result<Vec<Task>, ClientError>) -> bool {
    let prompt_open = matches!(
        state.top_modal(),
        Some(Modal::Prompt(prompt)) if prompt.field == PromptField::FilterQuery
    );
    if !prompt_open {
        state.filter_runs.pending = None;
        return false;
    }
    let tasks = match result {
        Ok(tasks) => tasks,
        Err(error) => {
            let Some(list) = state.filter_runs.pending.take() else {
                return false;
            };
            match rejection(&error) {
                Some(message) => {
                    if let Some(Modal::Prompt(prompt)) = state.modals.last_mut() {
                        prompt.error = Some(message.into());
                    }
                }
                None => state.report(Failure::from_client(
                    format!("run \"{}\"", list.title),
                    &error,
                    &state.now,
                )),
            }
            return true;
        }
    };
    let Some(list) = state.filter_runs.pending.as_mut() else {
        return false;
    };
    if let Some(entry) = list.parts.get_mut(part) {
        entry.tasks = Some(tasks);
        list.answers += 1;
    }
    if list.is_loading() {
        return false;
    }
    let Some(list) = state.filter_runs.pending.take() else {
        return false;
    };
    state
        .modals
        .retain(|modal| !matches!(modal, Modal::Prompt(_)));
    state.input = TextField::default();
    show(state, list);
    true
}

/// A new list for `query` under a new run number, with a request for each
/// of its parts.
fn new_list(
    state: &mut State,
    filter_id: Option<String>,
    title: String,
    query: &str,
    effects: &mut Vec<Effect>,
) -> FilterList {
    let seq = next_seq(state);
    let parts: Vec<FilterPart> = split_query(query)
        .into_iter()
        .map(|query| FilterPart {
            query,
            ..FilterPart::default()
        })
        .collect();
    for (part, entry) in parts.iter().enumerate() {
        effects.push(Effect::FetchFilter {
            seq,
            part,
            query: entry.query.clone(),
            lang: state.store.user_lang.clone(),
        });
    }
    FilterList {
        filter_id,
        title,
        parts,
        seq,
        answers: 0,
    }
}

/// Puts `list` on screen, on the Filters & labels tab.
fn show(state: &mut State, list: FilterList) {
    if let Some(id) = &list.filter_id {
        state.label_focus = Some(super::browse::LabelsItem::Filter(id.clone()));
    }
    state.filter_list = Some(list);
    state.opened_label = None;
    state.screen = Screen::Labels;
    state.active_pane = Pane::Tasks;
    state.list_filter = ListFilter::default();
    state.selected_task = 0;
    state.detail_scroll = 0;
}

fn next_seq(state: &mut State) -> u64 {
    state.filter_runs.last_seq += 1;
    state.filter_runs.last_seq
}

/// Todoist's message when it refused the query (a 400): the `error` of
/// its JSON body, or the body itself.
fn rejection(error: &ClientError) -> Option<String> {
    let ClientError::Http {
        status: 400,
        message,
    } = error
    else {
        return None;
    };
    let from_json = serde_json::from_str::<serde_json::Value>(message)
        .ok()
        .and_then(|body| body["error"].as_str().map(str::to_owned));
    Some(match from_json {
        Some(text) if !text.is_empty() => text,
        _ if message.is_empty() => "Todoist refused the query".to_owned(),
        _ => message.clone(),
    })
}
