//! The user's preferences: the settings types saved in `preferences.json`
//! (theme, editor, sidebar, names, suggestions, History limits, agent and
//! terminal defaults) and the suggestion-key counts kept beside them, with
//! the [`Store`] methods that load and save both.
//!
//! Not here: the store itself, its files and passwords (`store.rs`), the
//! other saved lists ([`super::pins_favorites`]), the connection profiles
//! ([`super::profiles`]).

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Maximum rows fetched per result set.
    pub row_limit: usize,
    pub theme: ThemeMode,
    /// The size of SQL everywhere, in pixels: the editors, the Terminal's
    /// statements, Activity and a table tab's query.
    pub editor_font_size: f32,
    /// Whether a saved size has been seen against today's default: a file
    /// written while 13 was the default holds 13 without anyone choosing it.
    /// Missing from such a file, it reads false, once.
    #[serde(default)]
    pub editor_size_moved: bool,
    /// Show statements Jnana issues itself (schema browsing, cancel, ...) in
    /// the activity view.
    pub show_internal_activity: bool,
    /// Ask before running UPDATE / DELETE without a WHERE clause.
    pub confirm_unbounded_writes: bool,
    /// Show each result column's server type under its name. Off by default:
    /// the header's tooltip has it.
    pub show_column_types: bool,
    /// How the sidebar groups and sorts the schema tree.
    pub sidebar: SidebarPrefs,
    /// What History keeps (phase 7); apply a change with
    /// [`crate::History::set_limits`].
    pub history: crate::history::HistoryLimits,
    /// What a new terminal tab starts with, per engine
    /// ([`crate::console::Console::new_with`]).
    pub terminal: crate::console::TerminalDefaults,
    /// What AI agents may do over MCP (docs/AGENTS.md); off by default.
    pub agents: crate::agents::AgentPrefs,
    /// Query names (phase 12, Preferences › Editor › Query names).
    pub names: NamePrefs,
    /// Autocomplete (phase 13, Preferences › Editor › Suggestions).
    pub suggestions: SuggestPrefs,
    /// Reopen a connection's tabs when it connects again (phase 14l,
    /// Preferences › General). On by default; an older file loads with it on.
    pub reopen_tabs: bool,
}

/// What the editors suggest while you type (phase 13). All on by default; a
/// preferences file from before phase 13 loads with these defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuggestPrefs {
    /// Grey text after the caret: the one best next step.
    pub grey: bool,
    /// The list's Words group: keywords, tables, columns.
    pub words: bool,
    /// Suggestions from this connection's History (continuations and
    /// whole recent queries).
    pub history: bool,
    /// "Show keys next to suggestions": keycaps and their hairline marks.
    pub key_hints: bool,
    /// Suggest at the terminal prompt too.
    pub terminal: bool,
}

impl Default for SuggestPrefs {
    fn default() -> Self {
        Self { grey: true, words: true, history: true, key_hints: true, terminal: true }
    }
}

/// How often each suggestion key was used (phase 13): after ten uses a key's
/// keycap shortens to a hairline mark. Kept in its own file, not in
/// Preferences, so a Preferences save from a window holding an older copy
/// never sets the counts back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HintUses {
    /// Tab took a grey word.
    pub tab: u32,
    /// → at a line's end, or ⌘→ / Ctrl+→, took all the grey text.
    pub take_all: u32,
}

/// Which suggestion key was used, for [`Store::bump_hint_use`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HintKey {
    Tab,
    TakeAll,
}

impl HintUses {
    /// Uses after which a key's keycap becomes a hairline mark.
    pub const SHORTEN_AFTER: u32 = 10;

    pub fn get(&self, key: HintKey) -> u32 {
        match key {
            HintKey::Tab => self.tab,
            HintKey::TakeAll => self.take_all,
        }
    }

    /// Whether `key`'s hint is drawn as a mark rather than a keycap.
    pub fn shortened(&self, key: HintKey) -> bool {
        self.get(key) >= Self::SHORTEN_AFTER
    }
}

/// When Jnana names queries (phase 12). All on by default; a preferences
/// file from before phase 12 loads with these defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamePrefs {
    /// Name a query without a name when it runs.
    pub on_run: bool,
    /// Rewrite a Jnana name when the query changed since it was named.
    pub rename_on_change: bool,
    /// Name queries in .sql files too, not only query and scratch tabs.
    pub in_files: bool,
    /// Name terminal runs (kept in History).
    pub in_terminal: bool,
}

impl Default for NamePrefs {
    fn default() -> Self {
        Self { on_run: true, rename_on_change: true, in_files: true, in_terminal: true }
    }
}

/// The sidebar's Group and sort menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarPrefs {
    pub group_by: SidebarGroup,
    pub sort_by: SidebarSort,
}

impl Default for SidebarPrefs {
    fn default() -> Self {
        Self { group_by: SidebarGroup::Schema, sort_by: SidebarSort::Name }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarGroup {
    #[default]
    Schema,
    ObjectType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSort {
    #[default]
    Name,
    /// Largest first.
    Size,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            row_limit: 10_000,
            theme: ThemeMode::System,
            editor_font_size: EDITOR_FONT_SIZE,
            editor_size_moved: true,
            show_internal_activity: true,
            confirm_unbounded_writes: true,
            show_column_types: false,
            sidebar: SidebarPrefs::default(),
            history: crate::history::HistoryLimits::default(),
            terminal: crate::console::TerminalDefaults::default(),
            agents: crate::agents::AgentPrefs::default(),
            names: NamePrefs::default(),
            suggestions: SuggestPrefs::default(),
            reopen_tabs: true,
        }
    }
}

/// SQL's size unless the user chooses another.
pub const EDITOR_FONT_SIZE: f32 = 12.5;
/// The default before it.
const OLD_EDITOR_FONT_SIZE: f32 = 13.0;

impl Store {
    /// Saved preferences, or defaults when none are saved. Unknown or missing
    /// fields fall back to their defaults. A 13 saved while 13 was the default
    /// reads as today's default, once: a save keeps that it was seen, so a 13
    /// chosen afterwards stays.
    pub fn load_preferences(&self) -> Result<Preferences> {
        let mut prefs: Preferences = read_by_entry(&self.preferences_path())?.unwrap_or_default();
        if !prefs.editor_size_moved {
            if prefs.editor_font_size == OLD_EDITOR_FONT_SIZE {
                prefs.editor_font_size = EDITOR_FONT_SIZE;
            }
            prefs.editor_size_moved = true;
        }
        Ok(prefs)
    }

    pub fn save_preferences(&self, prefs: &Preferences) -> Result<()> {
        save_json(&self.dir, PREFERENCES_FILE, prefs)
    }

    pub fn hint_uses_path(&self) -> PathBuf {
        self.dir.join(HINT_USES_FILE)
    }

    /// How often each suggestion key was used; zeros when nothing is saved
    /// or the file can't be read (the counts only shorten hints).
    pub fn hint_uses(&self) -> HintUses {
        read_by_entry(&self.hint_uses_path()).ok().flatten().unwrap_or_default()
    }

    /// Counts one use of `key` and returns the new counts. Counting stops
    /// once the hint is shortened, so the file is not rewritten on every
    /// keystroke after that.
    pub fn bump_hint_use(&self, key: HintKey) -> Result<HintUses> {
        // Read-modify-write under one lock: two windows may bump at once.
        static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _guard = LOCK.lock();
        let mut uses = self.hint_uses();
        if uses.shortened(key) {
            return Ok(uses);
        }
        match key {
            HintKey::Tab => uses.tab += 1,
            HintKey::TakeAll => uses.take_all += 1,
        }
        save_json(&self.dir, HINT_USES_FILE, &uses)?;
        Ok(uses)
    }
}
