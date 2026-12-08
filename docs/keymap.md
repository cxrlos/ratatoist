# Keymap

<!-- Generated from the action registry in src/keys/registry.rs. Do not edit by hand: run `UPDATE_KEYMAP=1 cargo test --test keymap_reference`. -->

These are ratatoist's default keys, in the `vim` preset and in the `standard` preset that `[keys] preset = "standard"` picks. Keys are written in the vim notation `config.toml` uses, and each table heading names the config table that rebinds its actions; see [Configuration](config.md#keys).

The projects pane takes the Projects keys, then the Projects and Filters & labels keys. Everywhere keys apply under all of them, and an overlay takes only the Overlays keys.

While the quick-add line or a prompt is open, a character typed without Ctrl or Alt goes into its text instead of running a key, and so do `<Backspace>`, `<Delete>`, `<Left>`, `<Right>`, `<Home>`, `<End>`, `<C-w>` (delete the word before the cursor), `<C-u>` (clear the line) and pasted text. The search, palette and picker filter queries take typed characters, `<Backspace>`, `<C-w>` and `<C-u>` the same way, typed at their end; in a picker, a digit that picks an entry picks it. Esc still closes the overlay without sending anything (over the quick-add line, the first Esc closes an open completion list), and Enter submits.

## Everywhere (`[keys.global]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `show-inbox` | `1` | `1` | Show the Inbox |
| `show-today` | `2` | `2` | Show Today |
| `show-upcoming` | `3` | `3` | Show Upcoming |
| `show-projects` | `4` | `4` | Show Projects |
| `show-labels` | `5` | `5` | Show Filters & labels |
| `show-analytics` | `6` | `6` | Show Analytics |
| `resync` | `R` | `R` | Sync everything again |
| `show-cheatsheet` | `?` | `?` | Show every key for this context |
| `show-palette` | `:`, `<C-k>` | `<C-k>` | Find an action, task or project |
| `search` | `/` | `/` | Search the loaded tasks |
| `query-filter` | `F` | `F` | Run a filter query and list its tasks |
| `undo` | `u` | `u` | Undo the last change |
| `show-messages` | `!` | `!` | Show the messages log |
| `quit` | `q`, `<C-c>` | `q`, `<C-c>` | Quit ratatoist |
| `choose-theme` |  |  | Choose a theme |
| `skip-release` |  |  | Skip this release |
| `release-notes` |  |  | What's new in the latest release |
| `show-settings` | `,` | `,` | Show the settings in force |

## Task list (`[keys.list]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `move-down` | `j`, `<Down>` | `<Down>` | Move down |
| `move-up` | `k`, `<Up>` | `<Up>` | Move up |
| `move-to-top` | `gg` | `<Home>` | Move to the top |
| `move-to-bottom` | `G` | `<End>` | Move to the bottom |
| `half-page-down` | `<C-d>` | `<PageDown>` | Move down half a page |
| `half-page-up` | `<C-u>` | `<PageUp>` | Move up half a page |
| `focus-left` | `h` | `<S-Tab>` | Focus the pane on the left |
| `focus-right` | `l` | `<Tab>` | Focus the pane on the right |
| `open` | `<Enter>` | `<Enter>` | Open the focused task |
| `close` | `<Esc>` | `<Esc>` | Close the top overlay or step back |
| `toggle-complete` | `x` | `<C-x>` | Complete the task, or reopen it |
| `add-task` | `a` | `<C-a>` | Add a task |
| `edit-priority` | `p` | `p` | Change the priority |
| `edit-due-date` | `d`, `td` | `d`, `td` | Set or clear the due date |
| `edit-content` | `e` | `e` | Edit the content |
| `edit-description` | `E` | `E` | Edit the description |
| `comment` | `c` | `c` | Comment on the task |
| `edit-labels` | `L` | `L` | Set the task's labels |
| `move-task` | `m` | `m` | Move the task to another project or section |
| `edit-deadline` | `D` | `D` | Set or clear the deadline |
| `edit-reminders` | `r` | `r` | List, add and remove the task's reminders |
| `due-today` | `tt` | `tt` | Move the due date to today |
| `due-tomorrow` | `tm` | `tm` | Move the due date to tomorrow |
| `due-next-week` | `tw` | `tw` | Move the due date to next Monday |
| `due-none` | `tn` | `tn` | Remove the due date |
| `postpone-overdue` | `to` | `to` | Move every overdue task to today |
| `toggle-fold` | `za`, `<Space>` | `<Space>` | Fold or unfold the focused row |
| `open-all-folds` | `zR` | `zR` | Unfold every row |
| `close-all-folds` | `zM` | `zM` | Fold every row |
| `filter` | `f` | `f` | Pick what the list shows |
| `sort` | `vs` | `vs` | Pick how the list is sorted |
| `start-selection` | `V` | `V` | Mark the focused task and start selecting |
| `start-triage` | `T` | `T` | Step through this list one task at a time |
| `load-older-completed` |  |  | Load older completed tasks |
| `open-in-browser` | `o` | `o` | Open the task or project in Todoist's web app |
| `copy-url` | `yu` | `yu` | Copy the link to the task or project |
| `copy-content` | `yt` | `yt` | Copy the task's content or the project's name |
| `copy-markdown-link` | `ym` | `ym` | Copy a Markdown link to the task or project |

## Task detail (`[keys.detail]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `move-down` | `j`, `<Down>` | `<Down>` | Move down |
| `move-up` | `k`, `<Up>` | `<Up>` | Move up |
| `move-to-top` | `gg` | `<Home>` | Move to the top |
| `move-to-bottom` | `G` | `<End>` | Move to the bottom |
| `half-page-down` | `<C-d>` | `<PageDown>` | Move down half a page |
| `half-page-up` | `<C-u>` | `<PageUp>` | Move up half a page |
| `line-down` | `<C-e>` | `<C-e>` | Scroll the detail or the triage card down one row |
| `line-up` | `<C-y>` | `<C-y>` | Scroll the detail or the triage card up one row |
| `focus-left` | `h` | `<S-Tab>` | Focus the pane on the left |
| `focus-right` | `l` | `<Tab>` | Focus the pane on the right |
| `close` | `<Esc>` | `<Esc>` | Close the top overlay or step back |
| `toggle-complete` | `x` | `<C-x>` | Complete the task, or reopen it |
| `add-task` | `a` | `<C-a>` | Add a task |
| `edit-priority` | `p` | `p` | Change the priority |
| `edit-due-date` | `d`, `td` | `d`, `td` | Set or clear the due date |
| `edit-content` | `e` | `e` | Edit the content |
| `edit-description` | `E` | `E` | Edit the description |
| `comment` | `c` | `c` | Comment on the task |
| `edit-labels` | `L` | `L` | Set the task's labels |
| `move-task` | `m` | `m` | Move the task to another project or section |
| `edit-deadline` | `D` | `D` | Set or clear the deadline |
| `edit-reminders` | `r` | `r` | List, add and remove the task's reminders |
| `due-today` | `tt` | `tt` | Move the due date to today |
| `due-tomorrow` | `tm` | `tm` | Move the due date to tomorrow |
| `due-next-week` | `tw` | `tw` | Move the due date to next Monday |
| `due-none` | `tn` | `tn` | Remove the due date |
| `postpone-overdue` | `to` | `to` | Move every overdue task to today |
| `start-triage` | `T` | `T` | Step through this list one task at a time |
| `load-older-activity` |  |  | Load older activity |
| `open-in-browser` | `o` | `o` | Open the task or project in Todoist's web app |
| `copy-url` | `yu` | `yu` | Copy the link to the task or project |
| `copy-content` | `yt` | `yt` | Copy the task's content or the project's name |
| `copy-markdown-link` | `ym` | `ym` | Copy a Markdown link to the task or project |

## Projects and Filters & labels (`[keys.browse]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `move-down` | `j`, `<Down>` | `<Down>` | Move down |
| `move-up` | `k`, `<Up>` | `<Up>` | Move up |
| `move-to-top` | `gg` | `<Home>` | Move to the top |
| `move-to-bottom` | `G` | `<End>` | Move to the bottom |
| `half-page-down` | `<C-d>` | `<PageDown>` | Move down half a page |
| `half-page-up` | `<C-u>` | `<PageUp>` | Move up half a page |
| `open-list` | `<Enter>` | `<Enter>` | Open the focused project's or label's tasks |
| `close` | `<Esc>` | `<Esc>` | Close the top overlay or step back |
| `toggle-fold` | `za`, `<Space>` | `<Space>` | Fold or unfold the focused row |

## Projects (`[keys.projects]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `toggle-favourite` | `s` | `s` | Mark or unmark the project as a favourite |
| `show-activity` | `A` | `A` | Show the focused project's activity |
| `open-in-browser` | `o` | `o` | Open the task or project in Todoist's web app |
| `copy-url` | `yu` | `yu` | Copy the link to the task or project |
| `copy-content` | `yt` | `yt` | Copy the task's content or the project's name |
| `copy-markdown-link` | `ym` | `ym` | Copy a Markdown link to the task or project |

## Upcoming (`[keys.upcoming]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `next-week` | `]` | `]` | Show the next week |
| `previous-week` | `[` | `[` | Show the previous week |

## Selected tasks (`[keys.selection]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `toggle-mark` | `V`, `<Space>` | `V`, `<Space>` | Mark or unmark the focused task |
| `clear-selection` | `<Esc>` | `<Esc>` | Unmark every task |

## Triage (`[keys.triage]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `half-page-down` | `<C-d>` | `<PageDown>` | Move down half a page |
| `half-page-up` | `<C-u>` | `<PageUp>` | Move up half a page |
| `line-down` | `<C-e>` | `<C-e>` | Scroll the detail or the triage card down one row |
| `line-up` | `<C-y>` | `<C-y>` | Scroll the detail or the triage card up one row |
| `next-task` | `j` | `<Down>` | Step to the next task |
| `previous-task` | `k` | `<Up>` | Step back to the previous task |
| `close` | `<Esc>` | `<Esc>` | Close the top overlay or step back |
| `toggle-complete` | `x` | `<C-x>` | Complete the task, or reopen it |
| `edit-priority` | `p` | `p` | Change the priority |
| `edit-due-date` | `d`, `td` | `d`, `td` | Set or clear the due date |
| `edit-content` | `e` | `e` | Edit the content |
| `edit-description` | `E` | `E` | Edit the description |
| `comment` | `c` | `c` | Comment on the task |
| `edit-labels` | `L` | `L` | Set the task's labels |
| `move-task` | `m` | `m` | Move the task to another project or section |
| `edit-deadline` | `D` | `D` | Set or clear the deadline |
| `edit-reminders` | `r` | `r` | List, add and remove the task's reminders |
| `due-today` | `tt` | `tt` | Move the due date to today |
| `due-tomorrow` | `tm` | `tm` | Move the due date to tomorrow |
| `due-next-week` | `tw` | `tw` | Move the due date to next Monday |
| `due-none` | `tn` | `tn` | Remove the due date |
| `load-older-activity` |  |  | Load older activity |
| `open-in-browser` | `o` | `o` | Open the task or project in Todoist's web app |
| `copy-url` | `yu` | `yu` | Copy the link to the task or project |
| `copy-content` | `yt` | `yt` | Copy the task's content or the project's name |
| `copy-markdown-link` | `ym` | `ym` | Copy a Markdown link to the task or project |

## Analytics (`[keys.analytics]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `move-down` | `j`, `<Down>` | `<Down>` | Move down |
| `move-up` | `k`, `<Up>` | `<Up>` | Move up |
| `move-to-top` | `gg` | `<Home>` | Move to the top |
| `move-to-bottom` | `G` | `<End>` | Move to the bottom |
| `half-page-down` | `<C-d>` | `<PageDown>` | Move down half a page |
| `half-page-up` | `<C-u>` | `<PageUp>` | Move up half a page |

## Overlays (`[keys.overlay]`)

| Action | Keys (vim) | Keys (standard) | Description |
| --- | --- | --- | --- |
| `scroll-down` | `j`, `<Down>`, `<C-n>` | `<Down>`, `<C-n>` | Scroll down or move the highlight down |
| `scroll-up` | `k`, `<Up>`, `<C-p>` | `<Up>`, `<C-p>` | Scroll up or move the highlight up |
| `accept` | `<Enter>` | `<Enter>` | Choose the highlighted entry or submit |
| `pick-1` | `1` | `1` | Pick entry 1 of the list |
| `pick-2` | `2` | `2` | Pick entry 2 of the list |
| `pick-3` | `3` | `3` | Pick entry 3 of the list |
| `pick-4` | `4` | `4` | Pick entry 4 of the list |
| `pick-5` | `5` | `5` | Pick entry 5 of the list |
| `pick-6` | `6` | `6` | Pick entry 6 of the list |
| `pick-7` | `7` | `7` | Pick entry 7 of the list |
| `pick-8` | `8` | `8` | Pick entry 8 of the list |
| `pick-9` | `9` | `9` | Pick entry 9 of the list |
| `confirm` | `y` | `y` | Confirm the question asked |
| `decline` | `n` | `n` | Cancel the question asked |
| `close` | `<Esc>` | `<Esc>` | Close the top overlay or step back |
| `load-older-activity` |  |  | Load older activity |
| `edit-config` | `e` | `e` | Open config.toml in $EDITOR |
| `toggle-entry` | `<Tab>` | `<Tab>` | Mark or unmark the highlighted entry |
| `toggle-search-completed` | `<C-t>` | `<C-t>` | Search the loaded completed tasks too, or stop |
| `accept-completion` | `<Tab>` | `<Tab>` | Insert the highlighted completion |
