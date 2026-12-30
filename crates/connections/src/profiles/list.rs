//! The saved list, and which of its profiles reach the same database as the
//! same user: worked out once after a change of the list, however often it is
//! asked. Rows ask on every frame, and comparing each profile with each other
//! there costs a frame's time at a hundred or two.
//!
//! Not here: what makes two targets the same (`jnana_db::found::key`), or
//! what is said and done about twins (`merging.rs`).

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};

use jnana_db::ConnectionProfile;
use uuid::Uuid;

/// A `Vec` of profiles. Taking it mutably forgets what was worked out from it,
/// so no change of the list can leave that behind.
#[derive(Default)]
pub(super) struct List {
    items: Vec<ConnectionProfile>,
    targets: OnceCell<Targets>,
}

#[derive(Default)]
struct Targets {
    key_of: HashMap<Uuid, String>,
    /// By key, in list order.
    ids: HashMap<String, Vec<Uuid>>,
}

impl List {
    fn targets(&self) -> &Targets {
        self.targets.get_or_init(|| {
            let mut t = Targets::default();
            for p in &self.items {
                let key = jnana_db::found::key(p);
                t.ids.entry(key.clone()).or_default().push(p.id);
                t.key_of.insert(p.id, key);
            }
            t
        })
    }

    /// Adds `p` at the end, keeping what was worked out: a scan adds
    /// hundreds, and looks each one up by its target.
    pub fn push(&mut self, p: ConnectionProfile) {
        if let Some(t) = self.targets.get_mut() {
            let key = jnana_db::found::key(&p);
            t.ids.entry(key.clone()).or_default().push(p.id);
            t.key_of.insert(p.id, key);
        }
        self.items.push(p);
    }

    /// The profiles with the target `key`, in list order.
    pub fn with_target(&self, key: &str) -> &[Uuid] {
        self.targets().ids.get(key).map_or(&[], Vec::as_slice)
    }

    /// The profiles with the target of `id`, itself among them.
    pub fn sharing_target(&self, id: Uuid) -> &[Uuid] {
        self.targets().key_of.get(&id).map_or(&[], |key| self.with_target(key))
    }
}

impl From<Vec<ConnectionProfile>> for List {
    fn from(items: Vec<ConnectionProfile>) -> Self {
        List { items, targets: OnceCell::new() }
    }
}

impl Deref for List {
    type Target = Vec<ConnectionProfile>;

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl DerefMut for List {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.targets.take();
        &mut self.items
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::Engine;
    use jnana_db::found::keys_built;

    use super::*;

    /// Asking who is the same database, however often, compares nothing
    /// again until the list changes; then once, and the answer follows.
    #[gpui_kit::test]
    fn targets_are_worked_out_once_after_a_change(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let made = |database: &str| {
            let mut p = ConnectionProfile::new(Engine::Postgres);
            p.host = "db.example.com".into();
            p.database = database.into();
            p
        };
        let (first, twin) = (made("shop"), made("shop"));
        let ids = (first.id, twin.id);
        for p in [first, made("other"), twin] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        }
        cx.run_until_parked();

        cx.update(|cx| assert_eq!(store.read(cx).twins_of(ids.0), vec![ids.1]));
        let built = keys_built();
        cx.update(|cx| {
            let s = store.read(cx);
            for _ in 0..10 {
                for p in s.profiles() {
                    s.twins_of(p.id);
                    s.kept_both_with(p.id);
                }
                s.asking_pairs();
                assert_eq!(s.twin_pairs(), vec![ids]);
            }
        });
        assert_eq!(keys_built(), built, "nothing compared again");

        let mut moved = cx.update(|cx| store.read(cx).profile(ids.1).cloned()).expect("saved");
        moved.database = "elsewhere".into();
        cx.update(|cx| store.update(cx, |s, cx| s.save(moved, cx)));
        cx.run_until_parked();
        cx.update(|cx| assert!(store.read(cx).twins_of(ids.0).is_empty(), "the change is seen"));
    }
}
