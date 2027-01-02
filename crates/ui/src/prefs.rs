//! [`AppPrefs`]: the app's preferences as a global, loaded at start, and saved
//! and handed to the session's gate on every change.
//!
//! Not here: the preference types and their file (`jnana_db`, its [`Store`]),
//! the Preferences window (the app's `preferences`).

use gpui_kit::{App, Global};
use jnana_db::{Preferences, Store};

/// Application preferences, persisted through the database crate's [`Store`].
pub struct AppPrefs {
    prefs: Preferences,
    store: Option<Store>,
    load_error: Option<String>,
}

impl Global for AppPrefs {}

pub(crate) fn init(cx: &mut App) {
    let this = AppPrefs::load(Store::open_default().ok());
    hand_to_gate(&this.prefs);
    cx.set_global(this);
}

/// For the crate's own headless tests: default preferences with no store,
/// so a test never reads (or writes) the developer's own settings.
#[cfg(test)]
pub(crate) fn init_isolated(cx: &mut App) {
    let this = AppPrefs::load(None);
    hand_to_gate(&this.prefs);
    cx.set_global(this);
}

/// The session's gate reads the preferences that decide what needs a yes
/// (an UPDATE or DELETE without WHERE); it gets them at start and on every
/// change.
fn hand_to_gate(prefs: &Preferences) {
    jnana_db::gate::set_prefs(jnana_db::gate::GatePrefs { confirm_unbounded_writes: prefs.confirm_unbounded_writes });
}

impl AppPrefs {
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn prefs(&self) -> &Preferences {
        &self.prefs
    }

    pub fn row_limit(&self) -> usize {
        self.prefs.row_limit.max(1)
    }

    /// Show statements Jnana runs for itself in Activity.
    pub fn is_show_internal(&self) -> bool {
        self.prefs.show_internal_activity
    }

    /// Ask before running UPDATE or DELETE without WHERE.
    pub fn is_confirm_unsafe_dml(&self) -> bool {
        self.prefs.confirm_unbounded_writes
    }

    /// Show the server's type name under each result column's name.
    pub fn is_show_column_types(&self) -> bool {
        self.prefs.show_column_types
    }

    /// Name queries when you run them (Preferences › Editor › Query names).
    pub fn names_on_run(&self) -> bool {
        self.prefs.names.on_run
    }

    /// Rename a query (its Jnana name) when it changed since it was named.
    pub fn rename_on_change(&self) -> bool {
        self.prefs.names.rename_on_change
    }

    /// Name queries in .sql files too; off: query tabs only.
    pub fn names_in_files(&self) -> bool {
        self.prefs.names.in_files
    }

    /// Name terminal runs in History.
    pub fn names_in_terminal(&self) -> bool {
        self.prefs.names.in_terminal
    }

    /// Phase 13: what the editors suggest while you type (Preferences ›
    /// Editor › Suggestions). The query tab and the terminal read these.
    pub fn suggestions(&self) -> jnana_db::SuggestPrefs {
        self.prefs.suggestions
    }

    /// "Show the top suggestion in grey".
    pub fn suggest_grey(&self) -> bool {
        self.prefs.suggestions.grey
    }

    /// "List tables, columns and keywords".
    pub fn suggest_words(&self) -> bool {
        self.prefs.suggestions.words
    }

    /// "List lines and queries from your history".
    pub fn suggest_history(&self) -> bool {
        self.prefs.suggestions.history
    }

    /// "Show keys next to suggestions".
    pub fn suggest_key_hints(&self) -> bool {
        self.prefs.suggestions.key_hints
    }

    /// "Suggest at the terminal prompt".
    pub fn suggest_terminal(&self) -> bool {
        self.prefs.suggestions.terminal
    }

    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Edits the persisted preferences, saves them and refreshes every window.
    pub fn update(cx: &mut App, edit: impl FnOnce(&mut Preferences)) {
        let this = cx.global_mut::<Self>();
        this.edit(edit);
        hand_to_gate(&this.prefs);
        cx.refresh_windows();
    }

    /// The preferences in `store`: the defaults when there is none or it
    /// has none yet, and when its file can't be read (with the reason).
    fn load(store: Option<Store>) -> Self {
        let (prefs, load_error) = match store.as_ref().map(|s| s.load_preferences()) {
            Some(Ok(p)) => (p, None),
            Some(Err(e)) => (Preferences::default(), Some(format!("{e:#}"))),
            None => (Preferences::default(), None),
        };
        Self { prefs, store, load_error }
    }

    /// Applies `edit` and saves the result; a failed save is kept as the
    /// error Preferences shows.
    fn edit(&mut self, edit: impl FnOnce(&mut Preferences)) {
        edit(&mut self.prefs);
        if let Some(store) = &self.store
            && let Err(e) = store.save_preferences(&self.prefs)
        {
            self.load_error = Some(format!("Couldn’t save preferences: {}", crate::error_words(&e)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store in a new temporary folder (no keychain).
    fn temp_store() -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("jnana-prefs-tests-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create a temp folder");
        let store = Store::at(&dir).with_password_storage(jnana_db::PasswordStorage::File);
        (dir, store)
    }

    #[test]
    fn defaults_without_a_store_or_a_file() {
        let none = AppPrefs::load(None);
        assert_eq!(none.prefs(), &Preferences::default());
        assert!(none.load_error().is_none() && none.store().is_none());
        let (_dir, store) = temp_store();
        let fresh = AppPrefs::load(Some(store));
        assert_eq!(fresh.prefs(), &Preferences::default(), "a new folder has the defaults");
        assert!(fresh.load_error().is_none());
        // The getters read the defaults; a row limit is never 0.
        assert_eq!(fresh.is_confirm_unsafe_dml(), Preferences::default().confirm_unbounded_writes);
        assert_eq!(fresh.is_show_column_types(), Preferences::default().show_column_types);
        assert!(fresh.row_limit() >= 1);
        // Phase 12: every query-name preference is on by default.
        assert!(fresh.names_on_run() && fresh.rename_on_change() && fresh.names_in_files() && fresh.names_in_terminal());
        // Phase 13: every suggestion switch is on by default.
        assert!(
            fresh.suggest_grey()
                && fresh.suggest_words()
                && fresh.suggest_history()
                && fresh.suggest_key_hints()
                && fresh.suggest_terminal()
        );
    }

    #[test]
    fn suggestion_preferences_are_saved_and_read_back() {
        let (dir, store) = temp_store();
        let mut prefs = AppPrefs::load(Some(store));
        prefs.edit(|p| {
            p.suggestions.key_hints = false;
            p.suggestions.terminal = false;
        });
        let again = AppPrefs::load(Some(Store::at(&dir).with_password_storage(jnana_db::PasswordStorage::File)));
        assert!(!again.suggest_key_hints() && !again.suggest_terminal());
        assert!(again.suggest_grey() && again.suggest_words() && again.suggest_history());
    }

    #[test]
    fn name_preferences_are_saved_and_read_back() {
        let (dir, store) = temp_store();
        let mut prefs = AppPrefs::load(Some(store));
        prefs.edit(|p| {
            p.names.on_run = false;
            p.names.in_terminal = false;
        });
        let again = AppPrefs::load(Some(Store::at(&dir).with_password_storage(jnana_db::PasswordStorage::File)));
        assert!(!again.names_on_run() && !again.names_in_terminal());
        assert!(again.rename_on_change() && again.names_in_files());
    }

    #[test]
    fn an_edit_is_saved_and_reads_back() {
        let (dir, store) = temp_store();
        let mut prefs = AppPrefs::load(Some(store));
        let before = prefs.prefs().clone();
        prefs.edit(|p| {
            p.row_limit = 0;
            p.confirm_unbounded_writes = !before.confirm_unbounded_writes;
            p.show_column_types = !before.show_column_types;
            p.theme = jnana_db::ThemeMode::Dark;
        });
        assert!(prefs.load_error().is_none());
        assert_eq!(prefs.row_limit(), 1, "0 reads as 1");
        let again = AppPrefs::load(Some(Store::at(&dir).with_password_storage(jnana_db::PasswordStorage::File)));
        assert_eq!(again.prefs(), prefs.prefs(), "what was saved comes back");
        assert_eq!(again.prefs().theme, jnana_db::ThemeMode::Dark);
        assert_ne!(again.is_confirm_unsafe_dml(), before.confirm_unbounded_writes);
    }

    #[test]
    fn unknown_keys_are_ignored_and_a_broken_file_says_why() {
        let (dir, store) = temp_store();
        // A file from a newer version: keys this one doesn't know, one it
        // does, and a missing section (the default fills it).
        std::fs::write(
            dir.join("preferences.json"),
            r#"{ "row_limit": 250, "from_the_future": true, "sidebar": { "group_by_colour": 1 } }"#,
        )
        .unwrap();
        let prefs = AppPrefs::load(Some(store));
        assert!(prefs.load_error().is_none(), "{:?}", prefs.load_error());
        assert_eq!(prefs.row_limit(), 250, "the known key is read");
        assert_eq!(prefs.prefs().sidebar, Preferences::default().sidebar);
        assert_eq!(prefs.prefs().history, Preferences::default().history, "a missing section is the default");

        // Not JSON at all: the defaults, and the reason for Preferences.
        std::fs::write(dir.join("preferences.json"), "{ row_limit: ").unwrap();
        let broken = AppPrefs::load(Some(Store::at(&dir).with_password_storage(jnana_db::PasswordStorage::File)));
        assert_eq!(broken.prefs(), &Preferences::default());
        assert!(broken.load_error().is_some(), "the error is kept to show");
    }
}
