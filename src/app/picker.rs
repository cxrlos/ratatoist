//! The one picker every choice uses: priority, sort, list filter, theme,
//! a task's labels, where to move it and a task's reminders. A filterable
//! list to choose one entry from, or in multi-select mode to mark any
//! number of entries in: typing narrows it, the selection moves through
//! what is left, and the first nine entries left can be picked (or toggled)
//! by number.

use std::collections::BTreeSet;

use super::modal::Modal;
use super::move_task::{self, Destination};
use super::state::{ListFilter, Sort, State};
use super::{Effect, selection, task_labels};
use crate::todoist::model::Priority;

/// What a picker chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    /// The priority of the task [`State::edit_task`] names.
    Priority,
    /// How the task list on screen is sorted.
    Sort,
    /// What the task list on screen shows.
    Filter,
    /// The theme, kept in `config.toml`.
    Theme,
    /// The labels of the task [`State::edit_task`] names, several at once.
    Labels,
    /// The project or section to move the task [`State::edit_task`] names to.
    Move,
    /// The reminders of the task [`State::edit_task`] names.
    Reminders,
}

/// What an entry stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Priority(Priority),
    Sort(Sort),
    Filter(ListFilter),
    /// A loaded theme, by its index in [`State::themes`].
    Theme(usize),
    /// A label, by name.
    Label(String),
    /// Where to move a task.
    Destination(Destination),
    /// Opens the prompt that adds a reminder.
    AddReminder,
    /// A time reminder, by id; choosing it removes it.
    Reminder(String),
    /// A row that shows something and does nothing when chosen, drawn
    /// muted: a location reminder, or why no reminder can be added.
    Inert,
}

/// One choice: what the list shows and filters on, and what it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    pub value: Choice,
}

/// An open picker: what it chooses, its title naming the subject, its
/// entries, the text typed to filter them, and which entry is selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    pub kind: PickerKind,
    /// Names what is being chosen, as `Priority of Renew passport photos`.
    pub title: String,
    entries: Vec<Entry>,
    query: String,
    /// An index into `entries`. When the query hides it, the first entry
    /// left is selected instead.
    selected: usize,
    /// The entry that holds the value in force now, marked in the list.
    current: Option<usize>,
    /// The indices of the marked entries in multi-select mode, `None` in
    /// single-select mode.
    marked: Option<BTreeSet<usize>>,
    /// The indices of the partly marked entries in multi-select mode: a
    /// label on some of the marked tasks.
    partial: BTreeSet<usize>,
    /// The entries that started partly marked, which toggling cycles back
    /// to partly marked.
    mixed: BTreeSet<usize>,
}

impl Picker {
    /// A picker over `entries` with nothing typed. The `current` entry is
    /// marked and selected first.
    pub fn new(
        kind: PickerKind,
        title: String,
        entries: Vec<Entry>,
        current: Option<usize>,
    ) -> Self {
        Self {
            kind,
            title,
            entries,
            query: String::new(),
            selected: current.unwrap_or(0),
            current,
            marked: None,
            partial: BTreeSet::new(),
            mixed: BTreeSet::new(),
        }
    }

    /// A multi-select picker over `entries` with the entries at `marked`
    /// marked and the first entry selected.
    pub fn multi(
        kind: PickerKind,
        title: String,
        entries: Vec<Entry>,
        marked: impl IntoIterator<Item = usize>,
    ) -> Self {
        let count = entries.len();
        Self {
            marked: Some(marked.into_iter().filter(|&index| index < count).collect()),
            ..Self::new(kind, title, entries, None)
        }
    }

    /// This multi-select picker with the entries at `partial` partly
    /// marked instead: a tri-state picker, whose toggle cycles a partly
    /// marked entry to marked, to unmarked and back.
    pub fn with_partial(mut self, partial: impl IntoIterator<Item = usize>) -> Self {
        let count = self.entries.len();
        if let Some(marked) = &mut self.marked {
            self.partial = partial.into_iter().filter(|&index| index < count).collect();
            for index in &self.partial {
                marked.remove(index);
            }
            self.mixed.clone_from(&self.partial);
        }
        self
    }

    /// Whether `index` among all entries is partly marked.
    pub fn is_partial(&self, index: usize) -> bool {
        self.partial.contains(&index)
    }

    /// The values of the partly marked entries, in entry order.
    pub fn partial(&self) -> Vec<&Choice> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(index, _)| self.is_partial(*index))
            .map(|(_, entry)| &entry.value)
            .collect()
    }

    /// Whether entries are marked and confirmed together rather than chosen
    /// one at a time.
    pub fn is_multi(&self) -> bool {
        self.marked.is_some()
    }

    /// Whether `index` among all entries is marked.
    pub fn is_marked(&self, index: usize) -> bool {
        self.marked.as_ref().is_some_and(|set| set.contains(&index))
    }

    /// The values of the marked entries, in entry order.
    pub fn marked(&self) -> Vec<&Choice> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(index, _)| self.is_marked(*index))
            .map(|(_, entry)| &entry.value)
            .collect()
    }

    /// Marks or unmarks the selected entry. Returns whether it did, which a
    /// single-select picker never does.
    pub fn toggle_selected(&mut self) -> bool {
        let Some(index) = self
            .selected_position()
            .and_then(|position| self.visible().get(position).map(|(index, _)| *index))
        else {
            return false;
        };
        self.toggle(index)
    }

    /// Marks or unmarks the `n`th visible entry, counting from 1, and
    /// selects it.
    pub fn toggle_nth(&mut self, n: usize) -> bool {
        let Some(index) = n
            .checked_sub(1)
            .and_then(|position| self.visible().get(position).map(|(index, _)| *index))
        else {
            return false;
        };
        let toggled = self.toggle(index);
        if toggled {
            self.selected = index;
        }
        toggled
    }

    fn toggle(&mut self, index: usize) -> bool {
        let Some(set) = &mut self.marked else {
            return false;
        };
        if self.partial.remove(&index) {
            set.insert(index);
        } else if !set.remove(&index) {
            if self.mixed.contains(&index) {
                self.partial.insert(index);
            } else {
                set.insert(index);
            }
        }
        true
    }

    /// What the user typed. The text-entry hook edits it in place.
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn query_mut(&mut self) -> &mut String {
        &mut self.query
    }

    /// The entries whose label contains every word typed, ignoring case, in
    /// their order, with their index among all entries.
    pub fn visible(&self) -> Vec<(usize, &Entry)> {
        let words: Vec<String> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let label = entry.label.to_lowercase();
                words.iter().all(|word| label.contains(word))
            })
            .collect()
    }

    /// Where the selection is among the visible entries, `None` when none
    /// are visible.
    pub fn selected_position(&self) -> Option<usize> {
        let visible = self.visible();
        if visible.is_empty() {
            return None;
        }
        Some(
            visible
                .iter()
                .position(|(index, _)| *index == self.selected)
                .unwrap_or(0),
        )
    }

    /// Puts `entries` in place of the list, keeping the query and the
    /// selection's place.
    pub(crate) fn relist(&mut self, entries: Vec<Entry>) {
        self.selected = self.selected.min(entries.len().saturating_sub(1));
        self.entries = entries;
    }

    /// Whether `index` among all entries holds the value in force now.
    pub fn is_current(&self, index: usize) -> bool {
        self.current == Some(index)
    }

    /// Moves the selection one visible entry down (`step` 1) or up (`step`
    /// -1), stopping at either end. Returns whether it moved.
    pub fn select_by(&mut self, step: isize) -> bool {
        let Some(position) = self.selected_position() else {
            return false;
        };
        let visible = self.visible();
        let target = position.saturating_add_signed(step);
        let (Some(&(before, _)), Some(&(after, _))) = (
            visible.get(position),
            visible.get(target).or(visible.last()),
        ) else {
            return false;
        };
        self.selected = after;
        self.selected != before
    }

    /// The selected entry's value.
    pub fn selected(&self) -> Option<&Choice> {
        let position = self.selected_position()?;
        self.visible().get(position).map(|(_, entry)| &entry.value)
    }

    /// What Enter does, where that is not just choosing the selected
    /// entry: `apply` the marks in multi-select mode, `add` or `remove` in
    /// the reminders picker.
    pub fn accept_word(&self) -> Option<&'static str> {
        if self.is_multi() {
            return Some("apply");
        }
        match self.selected()? {
            Choice::AddReminder => Some("add"),
            Choice::Reminder(_) => Some("remove"),
            _ => None,
        }
    }

    /// The value of the `n`th visible entry, counting from 1.
    pub fn nth(&self, n: usize) -> Option<&Choice> {
        let index = n.checked_sub(1)?;
        self.visible().get(index).map(|(_, entry)| &entry.value)
    }
}

/// Opens the picker that chooses `kind` over the screen. A priority picker
/// writes to the task [`State::edit_task`] names, so the caller sets that
/// first.
pub fn open_picker(state: &mut State, kind: PickerKind) {
    let (title, entries, current) = match kind {
        PickerKind::Priority => priority_entries(state),
        PickerKind::Sort => {
            let entries: Vec<Entry> = Sort::ALL
                .into_iter()
                .map(|sort| entry(sort.label(), Choice::Sort(sort)))
                .collect();
            let current = Sort::ALL.iter().position(|sort| *sort == state.sort);
            (format!("Sort {} by", state.list_title()), entries, current)
        }
        PickerKind::Filter => {
            let entries: Vec<Entry> = ListFilter::ALL
                .into_iter()
                .map(|filter| entry(filter.label(), Choice::Filter(filter)))
                .collect();
            let current = ListFilter::ALL
                .iter()
                .position(|filter| *filter == state.list_filter);
            (format!("Show in {}", state.list_title()), entries, current)
        }
        PickerKind::Theme => {
            let entries: Vec<Entry> = state
                .themes
                .iter()
                .enumerate()
                .map(|(index, theme)| entry(&theme.name, Choice::Theme(index)))
                .collect();
            let current = (state.theme_idx < entries.len()).then_some(state.theme_idx);
            ("Theme".to_owned(), entries, current)
        }
        PickerKind::Labels => {
            let (title, entries, marked, partial) = task_labels::entries(state);
            let picker = Picker::multi(kind, title, entries, marked).with_partial(partial);
            state.modals.push(Modal::Picker(picker));
            return;
        }
        PickerKind::Move => move_task::entries(state),
        PickerKind::Reminders => {
            let (title, entries) = super::reminders::entries(state);
            (title, entries, None)
        }
    };
    state
        .modals
        .push(Modal::Picker(Picker::new(kind, title, entries, current)));
}

/// Whether the picker on top marks several entries and has one highlighted.
pub fn can_toggle_entry(state: &State) -> bool {
    matches!(
        state.top_modal(),
        Some(Modal::Picker(picker)) if picker.is_multi() && picker.selected().is_some()
    )
}

/// Marks or unmarks the highlighted entry of the multi-select picker on
/// top; whether the screen changed.
pub(crate) fn toggle_entry(state: &mut State) -> bool {
    match state.modals.last_mut() {
        Some(Modal::Picker(picker)) => picker.toggle_selected(),
        _ => false,
    }
}

/// Closes the multi-select picker on top and applies what it marks.
pub(crate) fn accept_marked(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    let Some(Modal::Picker(picker)) = state.modals.pop() else {
        return false;
    };
    if picker.kind == PickerKind::Labels {
        let names = |choices: Vec<&Choice>| -> Vec<String> {
            choices
                .into_iter()
                .filter_map(|choice| match choice {
                    Choice::Label(name) => Some(name.clone()),
                    _ => None,
                })
                .collect()
        };
        if selection::edits_marked(state) {
            let (marked, partial) = (names(picker.marked()), names(picker.partial()));
            task_labels::apply_to_marked(state, &marked, &partial, effects);
        } else {
            task_labels::apply(state, names(picker.marked()), effects);
        }
    }
    true
}

pub(crate) fn entry(label: &str, value: Choice) -> Entry {
    Entry {
        label: label.to_owned(),
        value,
    }
}

/// The priority picker's title, entries and current entry, of the task
/// being edited, or of the marked tasks, with the priority they all share
/// current.
fn priority_entries(state: &State) -> (String, Vec<Entry>, Option<usize>) {
    let entries: Vec<Entry> = Priority::ALL
        .into_iter()
        .map(|priority| entry(priority.label(), Choice::Priority(priority)))
        .collect();
    if selection::edits_marked(state) {
        let current = selection::common(state, |task| Priority::from_api(task.priority))
            .and_then(|shared| Priority::ALL.iter().position(|p| *p == shared));
        let title = format!("Priority of {}", selection::subject(state));
        return (title, entries, current);
    }
    let task = state
        .edit_task
        .as_deref()
        .and_then(|id| state.store.tasks.iter().find(|task| task.id == id));
    let subject = task.map_or_else(String::new, |task| task.content.clone());
    let api = task.map_or(1, |task| task.priority);
    let current = Priority::ALL
        .iter()
        .position(|priority| *priority == Priority::from_api(api));
    (format!("Priority of {subject}"), entries, current)
}

#[cfg(test)]
mod tests {
    use super::{Choice, Entry, Picker, PickerKind};

    fn picker(labels: &[&str], current: Option<usize>) -> Picker {
        let entries = labels
            .iter()
            .enumerate()
            .map(|(value, label)| Entry {
                label: (*label).to_owned(),
                value: Choice::Theme(value),
            })
            .collect();
        Picker::new(PickerKind::Theme, String::new(), entries, current)
    }

    #[test]
    fn every_typed_word_must_appear_ignoring_case() {
        let mut list = picker(&["Due today", "Due this week", "Overdue"], None);

        list.query_mut().push_str("WEEK due");

        let labels: Vec<&str> = list
            .visible()
            .iter()
            .map(|(_, e)| e.label.as_str())
            .collect();
        assert_eq!(labels, ["Due this week"]);
    }

    #[test]
    fn numbers_count_the_entries_the_filter_leaves() {
        let mut list = picker(&["Open", "Completed", "All"], None);

        list.query_mut().push('l');

        assert_eq!(list.nth(1), Some(&Choice::Theme(1)));
        assert_eq!(list.nth(2), Some(&Choice::Theme(2)));
        assert_eq!(list.nth(3), None);
        assert_eq!(list.nth(0), None);
    }

    #[test]
    fn the_current_entry_starts_selected_and_a_hidden_selection_falls_to_the_first_left() {
        let mut list = picker(&["P1", "P2", "P3"], Some(2));
        assert_eq!(list.selected(), Some(&Choice::Theme(2)));

        list.query_mut().push('2');

        assert_eq!(list.selected(), Some(&Choice::Theme(1)));
        list.query_mut().push('x');
        assert_eq!(list.selected(), None);
        assert_eq!(list.selected_position(), None);
    }

    #[test]
    fn the_selection_stops_at_either_end() {
        let mut list = picker(&["a", "b"], None);

        assert!(!list.select_by(-1));
        assert!(list.select_by(1));
        assert!(!list.select_by(1));
        assert_eq!(list.selected(), Some(&Choice::Theme(1)));
    }

    fn multi(labels: &[&str], marked: &[usize]) -> Picker {
        let entries = labels
            .iter()
            .enumerate()
            .map(|(value, label)| Entry {
                label: (*label).to_owned(),
                value: Choice::Theme(value),
            })
            .collect();
        Picker::multi(
            PickerKind::Labels,
            String::new(),
            entries,
            marked.iter().copied(),
        )
    }

    #[test]
    fn a_multi_select_picker_starts_with_its_entries_marked_and_the_first_selected() {
        let list = multi(&["errand", "phone", "quick"], &[1, 7]);

        assert!(list.is_multi());
        assert!(!picker(&["a"], None).is_multi());
        assert!(list.is_marked(1));
        assert!(!list.is_marked(0));
        assert_eq!(list.marked(), [&Choice::Theme(1)]);
        assert_eq!(list.selected(), Some(&Choice::Theme(0)));
    }

    #[test]
    fn toggling_the_selected_entry_marks_and_unmarks_it() {
        let mut list = multi(&["errand", "phone"], &[]);

        assert!(list.toggle_selected());
        assert_eq!(list.marked(), [&Choice::Theme(0)]);
        assert!(list.toggle_selected());
        assert!(list.marked().is_empty());
        assert!(!picker(&["a"], None).toggle_selected());
    }

    #[test]
    fn a_number_toggles_among_the_entries_the_filter_leaves_and_selects_it() {
        let mut list = multi(&["errand", "phone", "deep-work"], &[]);
        list.query_mut().push('e');

        assert!(list.toggle_nth(2));
        assert_eq!(list.marked(), [&Choice::Theme(1)]);
        assert_eq!(list.selected(), Some(&Choice::Theme(1)));
        assert!(!list.toggle_nth(4));
        assert!(!list.toggle_nth(0));
    }

    #[test]
    fn a_partly_marked_entry_cycles_to_marked_unmarked_and_back_and_others_only_toggle() {
        let mut list = multi(&["errand", "phone"], &[]).with_partial([0]);
        let state = |list: &Picker, index| (list.is_marked(index), list.is_partial(index));

        let mut seen = vec![state(&list, 0)];
        for _ in 0..3 {
            list.toggle_nth(1);
            seen.push(state(&list, 0));
        }
        list.toggle_nth(2);
        list.toggle_nth(2);

        assert_eq!(
            seen,
            [(false, true), (true, false), (false, false), (false, true)]
        );
        assert_eq!(state(&list, 1), (false, false));
        assert_eq!(list.partial(), [&Choice::Theme(0)]);
    }
}
