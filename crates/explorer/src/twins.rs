//! Duplicate connections (phase 15f, canvas v10 boards 2a and 5): a saved
//! connection's twins, the same database and user saved twice
//! (`ProfileStore::twins_of`, kept-both pairs from `kept_both_with`).
//!
//! - The ⧉ marker shows on both rows of a pair that differs in safety and
//!   isn't kept both. Pairs that don't differ merge on their own (15b).
//! - The row menu, and ⌘K's row action, offer "Merge with {other}…" on any
//!   twin, kept-both pairs included: that is how the user changes their mind.
//! - "Undo merge" shows on the kept connection while the store still holds
//!   that merge's Undo (until quit).
//!
//! The Connections page and the palette both read this module, so the same
//! pair shows the same marker and items everywhere.

use gpui_kit::{App, SharedString};
use jnana_connections::ProfileStore;
use uuid::Uuid;

/// The glyph of the twin marker.
pub const TWIN_GLYPH: &str = "⧉";

/// One twin of a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Twin {
    pub id: Uuid,
    /// Its name as the list shows it.
    pub name: SharedString,
    /// The user chose Keep both for this pair.
    pub kept_both: bool,
    /// The pair differs in safety (Production on one side, read only,
    /// Confirm commits, agent access, TLS).
    pub safety_differs: bool,
}

/// What a connection shows about its twins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Twins {
    /// Twins first, then kept-both partners; each sorted as the store gives
    /// them.
    pub twins: Vec<Twin>,
    /// The store holds the Undo of a merge into this connection.
    pub can_undo: bool,
}

impl Twins {
    /// The twin the ⧉ marker names: the first that differs in safety and
    /// isn't kept both.
    pub fn marker(&self) -> Option<&Twin> {
        self.twins.iter().find(|t| !t.kept_both && t.safety_differs)
    }

    /// The twin the menu's note names first: the marker's twin, else the
    /// first twin or kept-both partner.
    pub fn menu_twin(&self) -> Option<&Twin> {
        self.menu_twins().into_iter().next()
    }

    /// Every twin and kept-both partner, in the menu's order: the marker's
    /// twin first, then the others as the store gives them. A connection
    /// saved three times has two, each with its own "Merge with…".
    pub fn menu_twins(&self) -> Vec<&Twin> {
        let first = self.marker().map(|t| t.id);
        first
            .and_then(|id| self.twins.iter().find(|t| t.id == id))
            .into_iter()
            .chain(self.twins.iter().filter(|t| Some(t.id) != first))
            .collect()
    }

    /// The menu's note after the glyph, naming the first twin and counting
    /// the rest; `None` with no twin.
    pub fn note(&self) -> Option<String> {
        let twins = self.menu_twins();
        let first = twins.first()?;
        Some(match twins.len() {
            1 => same_as(&first.name),
            n => format!("Same as {} and {} more: same database and user", first.name, n - 1),
        })
    }
}

/// The marker's hover, and the menu's first line after the glyph.
pub fn same_as(other: &str) -> String {
    format!("Same as {other}: same database and user")
}

/// The menu item and ⌘K row action that open the merge sheet.
pub fn merge_label(other: &str) -> String {
    format!("Merge with {other}…")
}

/// The item that undoes a merge after its toast is gone.
pub const UNDO_MERGE: &str = "Undo merge";

/// `id`'s twins and kept-both partners, as the store has them now.
pub fn twins_of(id: Uuid, cx: &App) -> Twins {
    let store = ProfileStore::global(cx).read(cx);
    let name = |other: Uuid| -> SharedString { store.profile(other).map(|p| p.display_name()).unwrap_or_default().into() };
    let mut twins: Vec<Twin> = store
        .twins_of(id)
        .into_iter()
        .map(|other| Twin { id: other, name: name(other), kept_both: false, safety_differs: store.safety_differs(id, other, cx) })
        .collect();
    for other in store.kept_both_with(id) {
        if !twins.iter().any(|t| t.id == other) {
            twins.push(Twin { id: other, name: name(other), kept_both: true, safety_differs: store.safety_differs(id, other, cx) });
        }
    }
    Twins { twins, can_undo: store.undo_for(id).is_some() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn twin(name: &str, kept_both: bool, safety_differs: bool) -> Twin {
        Twin { id: Uuid::new_v4(), name: name.to_string().into(), kept_both, safety_differs }
    }

    #[test]
    fn the_marker_shows_only_for_a_twin_with_a_safety_difference() {
        let none = Twins::default();
        assert_eq!(none.marker(), None);
        assert_eq!(none.menu_twin(), None, "no twin: no note, no Merge with…");

        let safe = Twins { twins: vec![twin("Ledger", false, false)], can_undo: false };
        assert_eq!(safe.marker(), None, "a safe pair merges on its own, no marker");
        assert_eq!(safe.menu_twin().map(|t| t.name.as_ref()), Some("Ledger"));

        let differs = Twins { twins: vec![twin("Ledger dev", false, true)], can_undo: false };
        assert_eq!(differs.marker().map(|t| t.name.as_ref()), Some("Ledger dev"));
    }

    #[test]
    fn a_kept_both_pair_has_the_menu_but_no_marker() {
        let kept = Twins { twins: vec![twin("Ledger admin", true, true)], can_undo: false };
        assert_eq!(kept.marker(), None, "Keep both: no marker");
        assert_eq!(kept.menu_twin().map(|t| t.name.as_ref()), Some("Ledger admin"), "Merge with… still offered");
    }

    #[test]
    fn the_menu_names_the_marked_twin_first() {
        let both = Twins { twins: vec![twin("A", true, true), twin("B", false, true)], can_undo: false };
        assert_eq!(both.marker().map(|t| t.name.as_ref()), Some("B"));
        assert_eq!(both.menu_twin().map(|t| t.name.as_ref()), Some("B"));
    }

    #[test]
    fn three_copies_list_both_other_twins() {
        let none = Twins::default();
        assert_eq!(none.note(), None);
        let one = Twins { twins: vec![twin("A", false, false)], can_undo: false };
        assert_eq!(one.note().as_deref(), Some("Same as A: same database and user"));
        // B differs in safety, so it is marked and named first.
        let three = Twins { twins: vec![twin("A", false, false), twin("B", false, true)], can_undo: false };
        let names: Vec<&str> = three.menu_twins().iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, vec!["B", "A"], "every twin, the marked one first");
        assert_eq!(three.note().as_deref(), Some("Same as B and 1 more: same database and user"));
        let four = Twins { twins: vec![twin("A", false, false), twin("B", false, false), twin("C", true, false)], can_undo: false };
        let names: Vec<&str> = four.menu_twins().iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, vec!["A", "B", "C"], "oldest first, kept-both partners after");
        assert_eq!(four.note().as_deref(), Some("Same as A and 2 more: same database and user"));
    }

    #[test]
    fn words_as_drawn() {
        assert_eq!(same_as("Ledger dev"), "Same as Ledger dev: same database and user");
        assert_eq!(merge_label("Ledger"), "Merge with Ledger…");
        assert_eq!(UNDO_MERGE, "Undo merge");
    }
}
