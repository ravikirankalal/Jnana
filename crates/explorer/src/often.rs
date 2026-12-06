//! "Often used" (phase 11d, board `ConnImported`): the tables the active
//! connection's queries use most, from History (runs in the last 90 days,
//! an imported statement once), as the first folder of the schema tree, with
//! "runs, 90 days" on its header and each table's count on its row. Hidden
//! when History has none; read again when History grows.
//!
//! Under the folder a table is the same tree node as under its schema, with
//! its own id ([`model::often_id`]), like a favorite.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::tree::TreeItem;
use gpui_kit::{AppContext as _, Context, SharedString};
use jnana_db::DbObject;
use jnana_db::history::OftenUsed;
use uuid::Uuid;

use crate::model::{self, Query};
use crate::{Explorer, Node, Place, SchemaView, collapsed_child, object_item};

/// The window History is read over, in days.
pub(crate) const DAYS: u32 = 90;
/// Tables listed at most.
pub(crate) const LIMIT: usize = 5;
/// How long after a run History is read again: runs come in bursts, and
/// History writes them a moment later.
const SETTLE: Duration = Duration::from_millis(1500);

/// The folder header's meta.
pub(crate) const META: &str = "runs, 90 days";

/// Each often used table's object in `objects` and its count, most used
/// first. A table named without a schema is the one in `current` (the
/// session's schema), else the first of that name; names match without
/// case. Tables the loaded schema lacks are left out.
pub(crate) fn resolve(often: &[OftenUsed], objects: &[DbObject], current: Option<&str>) -> Vec<(usize, u64)> {
    let mut out: Vec<(usize, u64)> = Vec::new();
    for o in often {
        let same_name = |obj: &&DbObject| obj.name.eq_ignore_ascii_case(&o.table);
        let found = match &o.schema {
            Some(schema) => objects.iter().position(|obj| same_name(&obj) && obj.schema.eq_ignore_ascii_case(schema)),
            None => current
                .and_then(|c| objects.iter().position(|obj| same_name(&obj) && obj.schema.eq_ignore_ascii_case(c)))
                .or_else(|| objects.iter().position(|obj| same_name(&obj))),
        };
        if let Some(ix) = found
            && !out.iter().any(|(i, _)| *i == ix)
        {
            out.push((ix, o.uses));
        }
    }
    out
}

/// The Often used folder, and how many tables it shows; `None` when there
/// are none, or none matches the filter.
pub(crate) fn folder_item(
    entries: &[(usize, u64)],
    view: &SchemaView,
    objects: &[DbObject],
    query: &Query,
    nodes: &mut HashMap<SharedString, Node>,
) -> Option<(TreeItem, usize)> {
    let hits: Vec<(usize, u64)> = entries.iter().copied().filter(|(ix, _)| query.matches(&objects[*ix].name)).collect();
    if hits.is_empty() {
        return None;
    }
    let id = model::often_folder_id();
    let expanded = if query.is_empty() {
        view.expanded.contains(&id)
    } else {
        !view.collapsed_while_filtering.contains(&id)
    };
    nodes.insert(id.clone(), Node::Often { meta: META.into() });
    let children: Vec<TreeItem> = if expanded {
        hits.iter().map(|&(ix, uses)| object_item(view, &objects[ix], ix, Place::Often(uses), nodes)).collect()
    } else {
        vec![collapsed_child(&id)]
    };
    Some((TreeItem::new(id, "Often used").expanded(expanded).children(children), hits.len()))
}

impl Explorer {
    /// The often used tables of the active connection, resolved against its
    /// loaded schema.
    pub(crate) fn often_entries(&self, id: Uuid, view: &SchemaView, current: Option<&str>) -> Vec<(usize, u64)> {
        match (self.often.get(&id), &view.snapshot) {
            (Some(often), Some(snapshot)) => resolve(often, &snapshot.objects, current),
            _ => Vec::new(),
        }
    }

    /// Reads the active connection's often used tables from History, after
    /// `delay`; `again` reads them even when they were read before.
    pub(crate) fn load_often(&mut self, again: bool, delay: Duration, cx: &mut Context<Self>) {
        let Some(id) = self.active(cx) else { return };
        if !again && self.often.contains_key(&id) {
            return;
        }
        let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() else { return };
        self.often_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let read = cx
                .background_spawn(async move { read(&history, id) })
                .await;
            _ = this.update(cx, |this, cx| {
                let same = this.often.get(&id).is_some_and(|old| summary(old) == summary(&read));
                if !same {
                    this.often.insert(id, read);
                    this.rebuild(cx);
                }
            });
        }));
    }

    /// History grew: read the often used tables again once it settles.
    pub(crate) fn history_grew(&mut self, cx: &mut Context<Self>) {
        // The others are read again when they come to the front.
        let active = self.active(cx);
        self.often.retain(|id, _| Some(*id) == active);
        self.load_often(true, SETTLE, cx);
    }

    /// Opens the Often used folder the first time the active connection has
    /// one (again after it was empty), as Favorites does.
    pub(crate) fn open_new_often(&mut self, cx: &gpui_kit::App) {
        let Some(id) = self.active(cx) else { return };
        let has = self.often.get(&id).is_some_and(|o| !o.is_empty());
        let Some(view) = self.views.get_mut(&id).filter(|v| v.snapshot.is_some()) else { return };
        if has && !view.often_shown {
            view.expanded.insert(model::often_folder_id());
        }
        view.often_shown = has;
    }
}

/// What a list shows, to tell whether a new read changed it.
fn summary(list: &[OftenUsed]) -> Vec<(Option<&str>, &str, u64)> {
    list.iter().map(|o| (o.schema.as_deref(), o.table.as_str(), o.uses)).collect()
}

fn read(history: &Arc<jnana_db::History>, id: Uuid) -> Vec<OftenUsed> {
    // Unreadable History: no folder, as with no runs.
    history.often_used_tables(id, DAYS, LIMIT).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::ObjectKind;

    fn obj(schema: &str, name: &str) -> DbObject {
        DbObject { schema: schema.into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
    }

    fn used(schema: Option<&str>, table: &str, uses: u64) -> OftenUsed {
        OftenUsed { schema: schema.map(str::to_string), table: table.into(), uses }
    }

    #[test]
    fn often_used_tables_find_their_objects_most_used_first() {
        let objects = vec![obj("audit", "orders"), obj("public", "customers"), obj("public", "orders"), obj("public", "order_items")];
        let often = [used(None, "ORDERS", 812), used(Some("public"), "customers", 544), used(None, "gone", 400), used(None, "order_items", 301)];
        // Unqualified: the session's schema first.
        assert_eq!(resolve(&often, &objects, Some("public")), vec![(2, 812), (1, 544), (3, 301)]);
        // No session schema: the first of that name.
        assert_eq!(resolve(&often, &objects, None)[0], (0, 812));
        // The same table named twice is listed once.
        let twice = [used(None, "orders", 9), used(Some("public"), "orders", 3)];
        assert_eq!(resolve(&twice, &objects, Some("public")), vec![(2, 9)]);
        assert!(resolve(&[], &objects, None).is_empty());
    }

    #[test]
    fn the_folder_shows_counts_and_hides_when_nothing_matches() {
        let objects = vec![obj("public", "orders"), obj("public", "customers")];
        let entries = vec![(0, 812), (1, 544)];
        let mut view = SchemaView::default();
        let mut nodes = HashMap::new();
        let (folder, shown) = folder_item(&entries, &view, &objects, &Query::default(), &mut nodes).unwrap();
        assert_eq!((folder.label.to_string(), shown, folder.children.len()), ("Often used".to_string(), 2, 1), "collapsed");
        assert!(matches!(nodes.get(&model::often_folder_id()), Some(Node::Often { meta }) if meta == META));

        view.expanded.insert(model::often_folder_id());
        let mut nodes = HashMap::new();
        let (folder, _) = folder_item(&entries, &view, &objects, &Query::default(), &mut nodes).unwrap();
        let first = &folder.children[0];
        assert_eq!(first.id, model::often_id(&model::object_id(&["public"], "orders")));
        assert!(matches!(nodes.get(&first.id), Some(Node::Object { meta, .. }) if meta == "812"));

        let mut nodes = HashMap::new();
        let (_, shown) = folder_item(&entries, &view, &objects, &Query::new("cust"), &mut nodes).unwrap();
        assert_eq!(shown, 1);
        assert!(folder_item(&entries, &view, &objects, &Query::new("zzz"), &mut HashMap::new()).is_none());
        assert!(folder_item(&[], &view, &objects, &Query::default(), &mut HashMap::new()).is_none(), "hidden when empty");
    }
}
