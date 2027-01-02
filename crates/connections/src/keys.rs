//! `ForeignKeys`: each connection's foreign keys, read on the metadata
//! session when a table tab asks, shared by every tab on it, and forgotten
//! when they may have changed (docs/PHASE33.md).
//!
//! A schema's keys are read once, and every schema's only when incoming keys
//! are asked for ([`ForeignKeys::want_all`]). They are forgotten on DDL run
//! in Jnana, on a reconnect or disconnect, on Refresh
//! (`SchemaCatalog::reload`), and by [`ForeignKeys::forget`] (a follow that
//! failed). A read that failed is [`Known::Failed`], never an empty list.
//!
//! Not here: the dictionary queries (`jnana_db`), the objects of a schema
//! (`crate::catalog`), what a grid shows of a key (`jnana_query`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Task};
use jnana_db::{ForeignKey, MetaRequest};
use uuid::Uuid;

use crate::model::{ConnStatus, ConnectionRegistry, RegistryEvent};

/// What is known of a set of keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Known<T> {
    /// Nothing was asked for (or it was forgotten).
    NotAsked,
    /// Being read.
    Reading,
    Known(T),
    /// The read failed, with the server's words. Not "no keys".
    Failed(SharedString),
}

/// One read: a schema's keys, or (`None`) every schema's.
type Scope = (Uuid, Option<String>);

enum Read {
    Reading(#[allow(dead_code)] Task<()>),
    Done(Vec<Arc<ForeignKey>>),
    Failed(SharedString),
}

/// The foreign keys of every connection. One entity, stored as a global; it
/// notifies when a read starts, answers, or is forgotten.
pub struct ForeignKeys {
    reads: HashMap<Scope, Read>,
    /// Connections seen lost, so their return forgets.
    lost: HashSet<Uuid>,
    _subscription: gpui_kit::Subscription,
}

struct GlobalKeys(Entity<ForeignKeys>);
impl Global for GlobalKeys {}

pub(crate) fn install(cx: &mut App, registry: &Entity<ConnectionRegistry>) {
    let registry = registry.clone();
    let entity = cx.new(|cx: &mut Context<ForeignKeys>| ForeignKeys {
        reads: HashMap::new(),
        lost: HashSet::new(),
        _subscription: cx.subscribe(&registry, ForeignKeys::on_registry_event),
    });
    cx.set_global(GlobalKeys(entity));
}

impl ForeignKeys {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalKeys>().0.clone()
    }

    /// Reads `schema`'s keys, unless they (or every schema's) are held or
    /// being read. A failed read is tried again. Nothing without a metadata
    /// session.
    pub fn want(&mut self, connection: Uuid, schema: &str, cx: &mut Context<Self>) {
        if matches!(self.reads.get(&(connection, None)), Some(Read::Done(_))) {
            return;
        }
        self.read((connection, Some(schema.to_string())), cx);
    }

    /// Reads every schema's keys, unless they are held or being read.
    pub fn want_all(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.read((connection, None), cx);
    }

    /// The keys of `schema`.`table` itself: where its rows lead.
    pub fn out_of(&self, connection: Uuid, schema: &str, table: &str) -> Known<Vec<Arc<ForeignKey>>> {
        narrowed(self.held(connection, schema), |k| is(&k.from, schema, table))
    }

    /// Every key that points to the table, from any schema: known only once
    /// every schema was read ([`Self::want_all`]).
    pub fn into(&self, connection: Uuid, schema: &str, table: &str) -> Known<Vec<Arc<ForeignKey>>> {
        narrowed(state(self.reads.get(&(connection, None))), |k| is(&k.to, schema, table))
    }

    /// The keys that point to the table among those held: every schema's
    /// once read, else its own schema's only. Not the whole answer until
    /// [`Self::into`] is known.
    pub fn into_so_far(&self, connection: Uuid, schema: &str, table: &str) -> Known<Vec<Arc<ForeignKey>>> {
        narrowed(self.held(connection, schema), |k| is(&k.to, schema, table))
    }

    /// Drops what is held of `connection`, and any read under way.
    pub fn forget(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let before = self.reads.len();
        self.reads.retain(|(id, _), _| *id != connection);
        if self.reads.len() != before {
            cx.notify();
        }
    }

    /// The read that answers for `schema`: its own, else every schema's.
    fn held(&self, connection: Uuid, schema: &str) -> Known<&[Arc<ForeignKey>]> {
        let own = self.reads.get(&(connection, Some(schema.to_string())));
        let all = self.reads.get(&(connection, None));
        match (own, all) {
            (Some(Read::Done(_)), _) => state(own),
            (_, Some(Read::Done(_))) => state(all),
            _ => state(own.or(all)),
        }
    }

    fn read(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if matches!(self.reads.get(&scope), Some(Read::Reading(_) | Read::Done(_))) {
            return;
        }
        let Some(meta) = ConnectionRegistry::global(cx).read(cx).metadata(scope.0) else { return };
        // The lowest priority, and never a read that began before this: one
        // from before a DDL would answer with the old keys.
        let ticket = meta.foreign_keys(scope.1.as_deref(), MetaRequest::later().fresh());
        let key = scope.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = ticket.await;
            _ = this.update(cx, |this, cx| {
                let read = match result {
                    Ok(keys) => Read::Done(keys.iter().cloned().map(Arc::new).collect()),
                    Err(e) => Read::Failed(e.to_string().into()),
                };
                this.reads.insert(key, read);
                cx.notify();
            });
        });
        self.reads.insert(scope, Read::Reading(task));
        cx.notify();
    }

    fn on_registry_event(&mut self, registry: Entity<ConnectionRegistry>, event: &RegistryEvent, cx: &mut Context<Self>) {
        match event {
            RegistryEvent::DdlExecuted(id) => self.forget(*id, cx),
            RegistryEvent::StatusChanged(id) => {
                let r = registry.read(cx);
                match r.status(*id) {
                    ConnStatus::Connected if r.has_lost_session(*id) => {
                        self.lost.insert(*id);
                    }
                    // Back after a loss: the schema may have changed meanwhile.
                    ConnStatus::Connected => {
                        if self.lost.remove(id) {
                            self.forget(*id, cx);
                        }
                    }
                    ConnStatus::Connecting if self.lost.contains(id) => {}
                    // Disconnected, failed or connecting afresh.
                    _ => {
                        self.lost.remove(id);
                        self.forget(*id, cx);
                    }
                }
            }
            _ => {}
        }
    }
}

fn is(end: &(String, String), schema: &str, table: &str) -> bool {
    end.0 == schema && end.1 == table
}

fn state(read: Option<&Read>) -> Known<&[Arc<ForeignKey>]> {
    match read {
        None => Known::NotAsked,
        Some(Read::Reading(_)) => Known::Reading,
        Some(Read::Done(keys)) => Known::Known(keys),
        Some(Read::Failed(why)) => Known::Failed(why.clone()),
    }
}

fn narrowed(all: Known<&[Arc<ForeignKey>]>, keep: impl Fn(&ForeignKey) -> bool) -> Known<Vec<Arc<ForeignKey>>> {
    match all {
        Known::NotAsked => Known::NotAsked,
        Known::Reading => Known::Reading,
        Known::Known(keys) => Known::Known(keys.iter().filter(|k| keep(k)).cloned().collect()),
        Known::Failed(why) => Known::Failed(why),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::{Epoch, FakeMeta, Link, SessionEvent, SessionSnapshot};

    use super::*;
    use crate::SchemaCatalog;

    fn key(from: (&str, &str), column: &str, to: (&str, &str)) -> ForeignKey {
        ForeignKey {
            name: format!("{}_{column}_fk", from.1),
            from: (from.0.into(), from.1.into()),
            from_cols: vec![column.into()],
            to: (to.0.into(), to.1.into()),
            to_cols: vec!["id".into()],
            on_delete: None,
        }
    }

    fn shop() -> Vec<ForeignKey> {
        vec![
            key(("public", "orders"), "customer_id", ("public", "customers")),
            key(("audit", "logins"), "customer_id", ("public", "customers")),
        ]
    }

    /// The fake metadata answers on the jnana-db runtime's own thread.
    fn settle(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(std::time::Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    struct Shop {
        id: Uuid,
        fake: Arc<FakeMeta>,
        registry: Entity<ConnectionRegistry>,
        keys: Entity<ForeignKeys>,
    }

    fn shop_connection(cx: &mut TestAppContext) -> Shop {
        cx.executor().allow_parking();
        let registry = cx.update(|cx| crate::model::install(cx, None, false));
        let id = Uuid::new_v4();
        let fake = cx.update(|cx| {
            registry.update(cx, |r, cx| {
                r.simulate_session(id, cx);
                r.simulate_metadata(id)
            })
        });
        fake.set_foreign_keys(shop());
        fake.release();
        let keys = cx.update(|cx| ForeignKeys::global(cx));
        Shop { id, fake, registry, keys }
    }

    impl Shop {
        fn want(&self, cx: &mut TestAppContext) {
            cx.update(|cx| self.keys.update(cx, |k, cx| k.want(self.id, "public", cx)));
        }

        fn out(&self, cx: &mut TestAppContext) -> Known<Vec<Arc<ForeignKey>>> {
            cx.update(|cx| self.keys.read(cx).out_of(self.id, "public", "orders"))
        }

        fn read_it(&self, cx: &mut TestAppContext) {
            self.want(cx);
            settle(cx, "the keys", |cx| matches!(self.out(cx), Known::Known(k) if k.len() == 1));
        }

        fn started(&self) -> usize {
            self.fake.started().len()
        }
    }

    #[gpui_kit::test]
    fn a_schema_is_read_once_and_every_schema_only_when_asked(cx: &mut TestAppContext) {
        let shop = shop_connection(cx);
        assert_eq!(shop.out(cx), Known::NotAsked);
        shop.read_it(cx);
        shop.want(cx);
        shop.read_it(cx);
        assert_eq!(shop.fake.started(), ["foreign keys of public"]);
        // Incoming keys from other schemas are not known yet.
        cx.update(|cx| {
            let keys = shop.keys.read(cx);
            assert_eq!(keys.into(shop.id, "public", "customers"), Known::NotAsked);
            assert!(matches!(keys.into_so_far(shop.id, "public", "customers"), Known::Known(k) if k.len() == 1));
        });
        cx.update(|cx| shop.keys.update(cx, |k, cx| k.want_all(shop.id, cx)));
        settle(cx, "every schema", |cx| cx.update(|cx| matches!(shop.keys.read(cx).into(shop.id, "public", "customers"), Known::Known(k) if k.len() == 2)));
        assert_eq!(shop.fake.started(), ["foreign keys of public", "foreign keys of *"]);
    }

    #[gpui_kit::test]
    fn keys_are_forgotten_on_ddl_reconnect_refresh_and_when_told(cx: &mut TestAppContext) {
        let shop = shop_connection(cx);
        shop.read_it(cx);

        cx.update(|cx| shop.registry.update(cx, |r, cx| r.push_session_events(shop.id, vec![SessionEvent::DdlExecuted { statement: "ALTER TABLE orders ADD x int".into() }], cx)));
        cx.run_until_parked();
        assert_eq!(shop.out(cx), Known::NotAsked, "after DDL");
        shop.read_it(cx);

        let snap = |rev, link| SessionEvent::State(SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![], ended: None });
        for (rev, link) in [(1, Link::Lost), (2, Link::Connected)] {
            cx.update(|cx| shop.registry.update(cx, |r, cx| r.push_session_events(shop.id, vec![snap(rev, link)], cx)));
            cx.run_until_parked();
        }
        assert_eq!(shop.out(cx), Known::NotAsked, "after a reconnect");
        shop.read_it(cx);

        cx.update(|cx| SchemaCatalog::global(cx).update(cx, |c, cx| c.reload(shop.id, cx)));
        cx.run_until_parked();
        assert_eq!(shop.out(cx), Known::NotAsked, "after Refresh");
        shop.read_it(cx);

        cx.update(|cx| shop.keys.update(cx, |k, cx| k.forget(shop.id, cx)));
        assert_eq!(shop.out(cx), Known::NotAsked, "after a follow that failed");
        shop.read_it(cx);
        assert_eq!(shop.fake.started().iter().filter(|s| *s == "foreign keys of public").count(), 5);
    }

    #[gpui_kit::test]
    fn a_failed_read_is_said_and_tried_again(cx: &mut TestAppContext) {
        let shop = shop_connection(cx);
        shop.fake.fail_foreign_keys(Some("permission denied for pg_constraint"));
        shop.want(cx);
        settle(cx, "the failure", |cx| matches!(shop.out(cx), Known::Failed(_)));
        assert!(matches!(shop.out(cx), Known::Failed(why) if why.contains("permission denied")));
        shop.fake.fail_foreign_keys(None);
        shop.read_it(cx);
        assert_eq!(shop.started(), 2);
    }
}
