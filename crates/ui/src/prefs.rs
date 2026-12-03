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
    let store = Store::open_default().ok();
    let (prefs, load_error) = match store.as_ref().map(|s| s.load_preferences()) {
        Some(Ok(p)) => (p, None),
        Some(Err(e)) => (Preferences::default(), Some(format!("{e:#}"))),
        None => (Preferences::default(), None),
    };
    hand_to_gate(&prefs);
    cx.set_global(AppPrefs { prefs, store, load_error });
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

    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Edits the persisted preferences, saves them and refreshes every window.
    pub fn update(cx: &mut App, edit: impl FnOnce(&mut Preferences)) {
        let this = cx.global_mut::<Self>();
        edit(&mut this.prefs);
        hand_to_gate(&this.prefs);
        if let Some(store) = &this.store
            && let Err(e) = store.save_preferences(&this.prefs)
        {
            this.load_error = Some(format!("Couldn’t save preferences: {e:#}"));
        }
        cx.refresh_windows();
    }
}
