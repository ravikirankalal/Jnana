//! The one place the explorer touches the shared schema cache in
//! `Connections` (`schema(id)`, `set_schema`, `SchemaChanged`). The palette and
//! editor completions read the same snapshot. When `jnana_db::SchemaSnapshot`
//! replaces the local stand-in, only [`snapshot_from`] may need to change.

use std::sync::Arc;

use gpui_kit::{App, Entity};
use jnana_connections::{Connections, SchemaSnapshot};
use jnana_db::DbObject;
use uuid::Uuid;

pub(crate) type Snapshot = SchemaSnapshot;

pub(crate) fn snapshot_from(objects: Vec<DbObject>) -> Arc<Snapshot> {
    Arc::new(SchemaSnapshot::new(objects))
}

pub(crate) fn objects(snapshot: &Snapshot) -> &[DbObject] {
    &snapshot.objects
}

pub(crate) fn cached(connections: &Entity<Connections>, id: Uuid, cx: &App) -> Option<Arc<Snapshot>> {
    connections.read(cx).schema(id)
}

pub(crate) fn store(connections: &Entity<Connections>, id: Uuid, snapshot: Arc<Snapshot>, cx: &mut App) {
    connections.update(cx, |c, cx| c.set_schema(id, snapshot, cx));
}
