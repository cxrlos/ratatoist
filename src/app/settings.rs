//! The settings in force, where each came from, and `config.toml` opened
//! in `$EDITOR` to change them, reloaded live when the editor exits.

use std::path::PathBuf;

use super::failure::{ErrorKind, Failure};
use super::state::{DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_UPCOMING_DAYS, DEFAULT_WIDE_LAYOUT_COLUMNS};
use super::{Effect, Modal, State};
use crate::config::{Config, FILE};
use crate::keys::Keymap;
use crate::ui;
use crate::ui::theme::{Theme, slug};

/// What the settings overlay reads and the live reload builds on.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// `config.toml` as last read, with any section a reload found broken
    /// kept from the read before; the defaults when nothing was read.
    pub config: Config,
    /// What the old `ui_settings.json` set.
    pub old: OldSettings,
    /// The config folder `config.toml` is edited in; `None` in `--demo`,
    /// which reads none.
    pub dir: Option<PathBuf>,
}

/// The values versions before 0.7.0 kept in `ui_settings.json`, which
/// apply where `config.toml` sets none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OldSettings {
    pub theme: Option<String>,
    pub idle_timeout_secs: Option<u64>,
}

/// Where a setting in force came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    ConfigToml,
    OldSettings,
    Default,
    /// `NO_COLOR`, which overrides the theme.
    NoColor,
    /// Picked in the app this session and not kept in `config.toml`.
    Picked,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::ConfigToml => FILE,
            Source::OldSettings => "ui_settings.json",
            Source::Default => "default",
            Source::NoColor => "NO_COLOR",
            Source::Picked => "picked this session",
        }
    }
}

/// One row of the overlay: a key of a section, its value in force and
/// where that came from.
pub struct SettingRow {
    pub section: &'static str,
    pub key: &'static str,
    pub value: fn(&State) -> String,
    pub source: fn(&State) -> Source,
}

/// The sections, in the order the overlay and `docs/config.md` list them.
pub const SECTIONS: [&str; 5] = ["ui", "theme", "keys", "sync", "updates"];

/// Every key `docs/config.md` documents, one row each, in section order.
pub const SETTINGS: &[SettingRow] = &[
    SettingRow {
        section: "ui",
        key: "icons",
        value: |state| state.icon_set.name().to_owned(),
        source: |state| set_in_file(state, "ui.icons"),
    },
    SettingRow {
        section: "ui",
        key: "wide-layout-columns",
        value: |state| state.wide_layout_columns.to_string(),
        source: |state| from_file(state.settings.config.wide_layout_columns.is_some()),
    },
    SettingRow {
        section: "ui",
        key: "upcoming-days",
        value: |state| state.upcoming_days.to_string(),
        source: |state| from_file(state.settings.config.upcoming_days.is_some()),
    },
    SettingRow {
        section: "theme",
        key: "name",
        value: |state| match state.no_color {
            true => "no colour".to_owned(),
            false => slug(&state.theme().name),
        },
        source: theme_source,
    },
    SettingRow {
        section: "keys",
        key: "preset",
        value: |state| state.keymap.preset().name().to_owned(),
        source: |state| set_in_file(state, "keys.preset"),
    },
    SettingRow {
        section: "keys",
        key: "overrides",
        value: |state| match state.settings.config.keys.overrides.len() {
            1 => "1 change".to_owned(),
            count => format!("{count} changes"),
        },
        source: |state| from_file(!state.settings.config.keys.overrides.is_empty()),
    },
    SettingRow {
        section: "sync",
        key: "idle-timeout",
        value: |state| match state.idle_timeout_secs {
            0 => "0 (off)".to_owned(),
            secs => format!("{secs} s"),
        },
        source: |state| {
            if state.settings.config.idle_timeout.is_some() {
                Source::ConfigToml
            } else if state.settings.old.idle_timeout_secs.is_some() {
                Source::OldSettings
            } else {
                Source::Default
            }
        },
    },
    SettingRow {
        section: "updates",
        key: "check",
        value: |state| state.settings.config.updates.check.to_string(),
        source: |state| set_in_file(state, "updates.check"),
    },
];

fn from_file(set: bool) -> Source {
    if set {
        Source::ConfigToml
    } else {
        Source::Default
    }
}

fn set_in_file(state: &State, key: &str) -> Source {
    from_file(state.settings.config.set.iter().any(|set| set == key))
}

fn theme_source(state: &State) -> Source {
    let current = slug(&state.theme().name);
    let names = |name: &Option<String>| name.as_deref().is_some_and(|name| slug(name) == current);
    if state.no_color {
        Source::NoColor
    } else if names(&state.settings.config.theme) {
        Source::ConfigToml
    } else if names(&state.settings.old.theme) {
        Source::OldSettings
    } else if state.theme_idx == 0 {
        Source::Default
    } else {
        Source::Picked
    }
}

/// The section a config warning is about, by the line it names or the
/// theme file it names; `None` for one about the whole file or a table
/// ratatoist does not read.
pub fn section_of(warning: &str, tables: &[(usize, String)]) -> Option<&'static str> {
    if warning.starts_with("themes/") {
        return Some("theme");
    }
    let line: usize = warning
        .strip_prefix(FILE)?
        .strip_prefix(':')?
        .split(':')
        .next()?
        .parse()
        .ok()?;
    let table = tables.iter().rev().find(|(start, _)| *start <= line)?;
    SECTIONS
        .into_iter()
        .find(|section| *section == table.1.as_str())
}

/// Opens the settings overlay; whether the screen changed.
pub(crate) fn open(state: &mut State) -> bool {
    state.modals.push(Modal::Settings { scroll: 0 });
    true
}

/// Whether `config.toml` can be opened in the editor now: not in `--demo`.
pub fn can_edit_config(state: &State) -> bool {
    state.settings.dir.is_some()
}

/// Why `config.toml` cannot be edited, when it cannot.
pub fn why_not_editable(state: &State) -> Option<&'static str> {
    (!can_edit_config(state))
        .then_some("The demo account reads no config.toml: these are the defaults")
}

/// Asks the runtime to open `config.toml` in the editor, or says why not.
pub(crate) fn edit_config(state: &mut State, effects: &mut Vec<Effect>) -> bool {
    match &state.settings.dir {
        Some(dir) => {
            effects.push(Effect::EditConfig { dir: dir.clone() });
            false
        }
        None => {
            state.notice = why_not_editable(state).map(str::to_owned);
            true
        }
    }
}

/// Scrolls the settings overlay on top one row, never past its last row;
/// whether it moved.
pub(crate) fn scroll(state: &mut State, step: isize) -> bool {
    let max = ui::settings_max_scroll(state, state.screen_size());
    let Some(Modal::Settings { scroll }) = state.modals.last_mut() else {
        return false;
    };
    let before = *scroll;
    let current = before.min(max);
    *scroll = if step > 0 {
        current.saturating_add(1).min(max)
    } else {
        current.saturating_sub(1)
    };
    *scroll != before
}

/// Puts the settings of `state.settings` in force: the keys, icons, wide
/// layout, Upcoming's days, idle timeout and theme, each from
/// `config.toml`, else from `ui_settings.json`, else its default. Under `NO_COLOR` the theme stays
/// the colourless one.
pub(crate) fn apply(state: &mut State) {
    let config = &state.settings.config;
    let old = &state.settings.old;
    state.keymap = Keymap::new(config.keys.preset, &config.keys.overrides);
    state.icon_set = config.icons;
    state.wide_layout_columns = config
        .wide_layout_columns
        .unwrap_or(DEFAULT_WIDE_LAYOUT_COLUMNS);
    state.upcoming_days = config.upcoming_days.unwrap_or(DEFAULT_UPCOMING_DAYS);
    state.idle_timeout_secs = config
        .idle_timeout
        .map(|timeout| timeout.as_secs())
        .or(old.idle_timeout_secs)
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS);
    if state.no_color {
        return;
    }
    let theme = config.theme.clone().or_else(|| old.theme.clone());
    let mut themes = Theme::built_ins();
    themes.extend(config.user_themes.iter().cloned());
    state.themes = themes;
    state.theme_idx = 0;
    if let Some(name) = theme {
        state.select_theme_named(&name);
    }
}

/// Takes in `config.toml` as the editor left it: `None` when the file did
/// not change, or why it could not be opened or read. Whether the screen
/// changed.
pub(crate) fn config_edited(
    state: &mut State,
    result: Result<Option<Box<Config>>, String>,
) -> bool {
    let mut config = match result {
        Ok(Some(config)) => *config,
        Ok(None) => {
            state.notice = Some(format!("{FILE} did not change"));
            return true;
        }
        Err(error) => {
            let failure = Failure::new(ErrorKind::Other, format!("edit {FILE}"), error, &state.now);
            state.report(failure);
            return true;
        }
    };
    keep_broken_sections(&mut config, &state.settings.config);
    let restart = needs_restart(&state.settings.config, &config);
    let problems = config.warnings.len();
    state.settings.config = config;
    apply(state);
    let mut notice = format!("Applied {FILE}");
    if !restart.is_empty() {
        notice.push_str(&format!(
            "; {} takes effect at the next start",
            restart.join(", ")
        ));
    }
    match problems {
        0 => {}
        1 => notice.push_str("; 1 problem, shown in the settings"),
        n => notice.push_str(&format!("; {n} problems, shown in the settings")),
    }
    state.notice = Some(notice);
    true
}

/// Keeps in `new` what `old` had for each section a problem reset to its
/// defaults, so a mistake made while editing leaves the session as it was.
fn keep_broken_sections(new: &mut Config, old: &Config) {
    for section in new.defaulted.clone() {
        match section.as_str() {
            "ui" => {
                new.icons = old.icons;
                new.wide_layout_columns = old.wide_layout_columns;
                new.upcoming_days = old.upcoming_days;
            }
            "theme" => new.theme.clone_from(&old.theme),
            "keys" => new.keys.clone_from(&old.keys),
            "sync" => new.idle_timeout = old.idle_timeout,
            "updates" => new.updates = old.updates,
            _ => continue,
        }
        let prefix = format!("{section}.");
        new.set.retain(|key| !key.starts_with(&prefix));
        new.set.extend(
            old.set
                .iter()
                .filter(|key| key.starts_with(&prefix))
                .cloned(),
        );
    }
}

/// The settings that changed from `old` to `new` and apply only at the
/// next start, as `[updates] check`.
fn needs_restart(old: &Config, new: &Config) -> Vec<&'static str> {
    let mut restart = Vec::new();
    if old.updates != new.updates {
        restart.push("[updates] check");
    }
    restart
}
