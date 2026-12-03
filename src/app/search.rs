//! Searching the content and description of the loaded tasks, with no
//! request to Todoist.

use std::cmp::Reverse;
use std::collections::HashSet;

use super::palette::{self, Fuzzy, palette_highlight};
use super::view::is_open;
use super::{Modal, State};
use crate::todoist::model::Task;

/// An open search: what has been typed, the highlighted result and whether
/// the completed tasks already loaded are searched too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    pub query: String,
    /// The highlighted result, counted from the first one shown.
    pub selected: usize,
    pub completed: bool,
}

/// One project's results, best first.
#[derive(Debug, Clone)]
pub struct SearchGroup<'a> {
    pub project_id: &'a str,
    pub hits: Vec<SearchHit<'a>>,
}

/// A task the query matches.
#[derive(Debug, Clone, Copy)]
pub struct SearchHit<'a> {
    pub task: &'a Task,
    /// The description line that matched, when the content did not.
    pub excerpt: Option<Excerpt<'a>>,
}

/// The description line a query matched and where in it the matching word
/// starts, as a byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Excerpt<'a> {
    pub line: &'a str,
    pub word_start: usize,
}

/// The tasks `search` matches, grouped by project: each project's best
/// first, and the projects by their best. A task matches by its content or,
/// failing that, by a line of its description, which ranks below a content
/// match of the same score. The loaded open tasks are searched and, when
/// `search.completed`, the completed ones in `completed_cache`; ties keep
/// the store's order, then the completed tasks by project.
pub fn search_results<'a>(state: &'a State, search: &Search) -> Vec<SearchGroup<'a>> {
    let mut fuzzy = Fuzzy::new(&search.query);
    let open = state.store.tasks.iter().filter(|task| is_open(task));
    let mut seen: HashSet<&str> = HashSet::new();
    let completed = search
        .completed
        .then(|| {
            let mut projects: Vec<&String> = state.completed_cache.keys().collect();
            projects.sort();
            projects
                .into_iter()
                .filter_map(|project| state.completed_cache.get(project))
                .flatten()
                .filter(|task| state.store.tasks.by_id(&task.id).is_none())
        })
        .into_iter()
        .flatten();

    let mut found: Vec<(Reverse<u32>, bool, SearchHit)> = open
        .chain(completed)
        .filter(|task| seen.insert(task.id.as_str()))
        .filter_map(|task| {
            if let Some(score) = fuzzy.score(&task.content) {
                return Some((
                    Reverse(score),
                    false,
                    SearchHit {
                        task,
                        excerpt: None,
                    },
                ));
            }
            let (score, excerpt) = description_match(&mut fuzzy, &task.description)?;
            Some((
                Reverse(score),
                true,
                SearchHit {
                    task,
                    excerpt: Some(excerpt),
                },
            ))
        })
        .collect();
    found.sort_by_key(|(score, by_description, _)| (*score, *by_description));

    let mut groups: Vec<SearchGroup> = Vec::new();
    for (_, _, hit) in found {
        let project_id = hit.task.project_id.as_str();
        match groups
            .iter_mut()
            .find(|group| group.project_id == project_id)
        {
            Some(group) => group.hits.push(hit),
            None => groups.push(SearchGroup {
                project_id,
                hits: vec![hit],
            }),
        }
    }
    groups
}

/// The best-matching line of `description`, its score and the start of
/// the word its match begins in.
fn description_match<'a>(fuzzy: &mut Fuzzy, description: &'a str) -> Option<(u32, Excerpt<'a>)> {
    let (score, line) = description
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| Some((fuzzy.score(line)?, line)))
        .max_by_key(|(score, _)| *score)?;
    let first = fuzzy.first_match(line).unwrap_or(0);
    let at = line.char_indices().nth(first).map_or(0, |(at, _)| at);
    let word_start = line[..at]
        .rfind(char::is_whitespace)
        .map_or(0, |space| space + 1);
    Some((score, Excerpt { line, word_start }))
}

/// The results in the order they are shown and moved through.
fn hits<'a>(state: &'a State, search: &Search) -> Vec<SearchHit<'a>> {
    search_results(state, search)
        .into_iter()
        .flat_map(|group| group.hits)
        .collect()
}

/// Opens the search; whether the screen changed.
pub(crate) fn open(state: &mut State) -> bool {
    state.modals.push(Modal::Search(Search::default()));
    true
}

/// Whether the open search can take in the completed tasks, or leave them:
/// some are loaded, or it already has them.
pub fn can_toggle_completed(state: &State) -> bool {
    match state.top_modal() {
        Some(Modal::Search(search)) => search.completed || !state.completed_cache.is_empty(),
        _ => false,
    }
}

pub(crate) fn toggle_completed(state: &mut State) -> bool {
    if !can_toggle_completed(state) {
        return false;
    }
    let Some(Modal::Search(search)) = state.top_modal_mut() else {
        return false;
    };
    search.completed = !search.completed;
    search.selected = 0;
    true
}

/// Moves the highlight `step` results down, or up when negative, within
/// the results; whether it moved.
pub(super) fn step(state: &mut State, step: isize) -> bool {
    let Some(Modal::Search(search)) = state.top_modal() else {
        return false;
    };
    let count = hits(state, search).len();
    let Some(Modal::Search(search)) = state.top_modal_mut() else {
        return false;
    };
    let before = search.selected;
    let current = palette_highlight(search.selected, count);
    search.selected = palette_highlight(current.saturating_add_signed(step), count);
    search.selected != before
}

/// Closes the search and goes to the highlighted task in its project's
/// list. With nothing to go to the search stays open; whether the screen
/// changed.
pub(super) fn accept(state: &mut State) -> bool {
    let Some(Modal::Search(search)) = state.top_modal() else {
        return false;
    };
    let hits = hits(state, search);
    let Some(hit) = hits.get(palette_highlight(search.selected, hits.len())) else {
        return false;
    };
    let id = hit.task.id.clone();
    state.modals.pop();
    palette::jump_to(state, &id);
    true
}
