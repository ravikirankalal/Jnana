use gpui_kit::{App, Global};
use jnana_db::{Preferences, Store};

/// Application preferences: the persisted [`Preferences`] from the database
/// crate's store, plus a few UI-only switches that are not persisted yet.
pub struct AppPrefs {
    prefs: Preferences,
    show_internal: bool,
    confirm_unsafe_dml: bool,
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
    cx.set_global(AppPrefs { prefs, show_internal: true, confirm_unsafe_dml: true, store, load_error });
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

    pub fn is_show_internal(&self) -> bool {
        self.show_internal
    }

    pub fn is_confirm_unsafe_dml(&self) -> bool {
        self.confirm_unsafe_dml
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
        if let Some(store) = &this.store
            && let Err(e) = store.save_preferences(&this.prefs)
        {
            this.load_error = Some(format!("Couldn’t save preferences: {e:#}"));
        }
        cx.refresh_windows();
    }

    pub fn set_show_internal(cx: &mut App, value: bool) {
        cx.global_mut::<Self>().show_internal = value;
        cx.refresh_windows();
    }

    pub fn set_confirm_unsafe_dml(cx: &mut App, value: bool) {
        cx.global_mut::<Self>().confirm_unsafe_dml = value;
        cx.refresh_windows();
    }
}
