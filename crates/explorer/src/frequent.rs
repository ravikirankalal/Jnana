//! "Frequently opened" (board `connections-rows`): the tables and views the
//! user opened or ran queries on most in the last 30 days, as a folder of the
//! schema tree after Favorites, with "last 30 days" on its header and each
//! one's count (its opens plus the runs that name it) on its row. Opens are
//! recorded in `history.db` ([`jnana_db::History::record_table_open`]), runs
//! are the history's own. Hidden until there is something to count, and while
//! History can't be read; read again when History grows.
//!
//! Under the folder a table is the same tree node as under its schema, with
//! its own id ([`model::frequent_id`]), like a favorite.
//!
//! Not here: recording an open (the shell does, where it handles the open),
//! counting (`History::frequently_opened`) and the other folders' rows
//! (`lib.rs`).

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

/// The window History is read over, in days (a rolling 30 days).
pub(crate) const DAYS: u32 = 30;
/// Tables listed at most.
pub(crate) const LIMIT: usize = 5;
/// How many names History is asked for, before they are matched to the
/// loaded schema (names the schema lacks are dropped, so ask for more).
const ASKED: usize = 500;
/// How long after a run or an open History is read again: writes come in
/// bursts, and History writes them a moment later.
const SETTLE: Duration = Duration::from_millis(1500);

/// The folder header's meta.
pub(crate) const META: &str = "last 30 days";

/// Each frequently opened table's object in `objects` and its count, most
/// first. A table named without a schema is the one in `current` (the
/// session's schema), else the first of that name; names match without
/// case. Counts that land on one object (a run naming it without a schema,
/// its opens with one) are added. Tables the loaded schema lacks are left out.
pub(crate) fn resolve(used: &[OftenUsed], objects: &[DbObject], current: Option<&str>) -> Vec<(usize, u64)> {
    let mut out: Vec<(usize, u64)> = Vec::new();
    for o in used {
        let same_name = |obj: &&DbObject| obj.name.eq_ignore_ascii_case(&o.table);
        let found = match &o.schema {
            Some(schema) => objects.iter().position(|obj| same_name(&obj) && obj.schema.eq_ignore_ascii_case(schema)),
            None => current
                .and_then(|c| objects.iter().position(|obj| same_name(&obj) && obj.schema.eq_ignore_ascii_case(c)))
                .or_else(|| objects.iter().position(|obj| same_name(&obj))),
        };
        if let Some(ix) = found {
            match out.iter_mut().find(|(i, _)| *i == ix) {
                Some((_, uses)) => *uses += o.uses,
                None => out.push((ix, o.uses)),
            }
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| objects[a.0].name.to_lowercase().cmp(&objects[b.0].name.to_lowercase())));
    out.truncate(LIMIT);
    out
}

/// The Frequently opened folder, and how many tables it shows; `None` when
/// there are none, or none matches the filter.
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
    let id = model::frequent_folder_id();
    let expanded = if query.is_empty() {
        view.expanded.contains(&id)
    } else {
        !view.collapsed_while_filtering.contains(&id)
    };
    nodes.insert(id.clone(), Node::Frequent { meta: META.into() });
    let children: Vec<TreeItem> = if expanded {
        hits.iter().map(|&(ix, uses)| object_item(&objects[ix], ix, Place::Frequent(uses), nodes)).collect()
    } else {
        vec![collapsed_child(&id)]
    };
    Some((TreeItem::new(id, "Frequently opened").expanded(expanded).children(children), hits.len()))
}

impl Explorer {
    /// The frequently opened tables of the active connection, resolved
    /// against its loaded schema.
    pub(crate) fn frequent_entries(&self, id: Uuid, view: &SchemaView, current: Option<&str>) -> Vec<(usize, u64)> {
        match (self.frequent.get(&id), &view.snapshot) {
            (Some(used), Some(snapshot)) => resolve(used, &snapshot.objects, current),
            _ => Vec::new(),
        }
    }

    /// Reads the active connection's frequently opened tables from History,
    /// after `delay`; `again` reads them even when they were read before.
    pub(crate) fn load_frequent(&mut self, again: bool, delay: Duration, cx: &mut Context<Self>) {
        let Some(id) = self.active(cx) else { return };
        if !again && self.frequent.contains_key(&id) {
            return;
        }
        let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() else { return };
        self.frequent_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let read = cx.background_spawn(async move { read(&history, id) }).await;
            _ = this.update(cx, |this, cx| {
                let same = this.frequent.get(&id).is_some_and(|old| summary(old) == summary(&read));
                if !same {
                    this.frequent.insert(id, read);
                    this.rebuild(cx);
                }
            });
        }));
    }

    /// History grew (a run, an import) or a table was opened: read the
    /// frequently opened tables again once it settles.
    pub(crate) fn history_grew(&mut self, cx: &mut Context<Self>) {
        // The others are read again when they come to the front.
        let active = self.active(cx);
        self.frequent.retain(|id, _| Some(*id) == active);
        self.load_frequent(true, SETTLE, cx);
    }

    /// A table or view was opened (the shell recorded it): the folder follows.
    pub fn table_opened(&mut self, cx: &mut Context<Self>) {
        self.history_grew(cx);
    }

    /// Opens the Frequently opened folder the first time the active
    /// connection has one (again after it was empty), as Favorites does.
    pub(crate) fn open_new_frequent(&mut self, cx: &gpui_kit::App) {
        let Some(id) = self.active(cx) else { return };
        let has = self.frequent.get(&id).is_some_and(|o| !o.is_empty());
        let Some(view) = self.views.get_mut(&id).filter(|v| v.snapshot.is_some()) else { return };
        if has && !view.frequent_shown {
            view.expanded.insert(model::frequent_folder_id());
        }
        view.frequent_shown = has;
    }
}

/// What a list shows, to tell whether a new read changed it.
fn summary(list: &[OftenUsed]) -> Vec<(Option<&str>, &str, u64)> {
    list.iter().map(|o| (o.schema.as_deref(), o.table.as_str(), o.uses)).collect()
}

fn read(history: &Arc<jnana_db::History>, id: Uuid) -> Vec<OftenUsed> {
    // Unreadable History: no folder, as with nothing counted.
    history.frequently_opened(id, DAYS, ASKED).unwrap_or_default()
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
    fn frequently_opened_tables_find_their_objects_most_first_and_add_up() {
        let objects = vec![obj("audit", "orders"), obj("public", "customers"), obj("public", "orders"), obj("public", "order_items")];
        let counted = [used(None, "ORDERS", 8), used(Some("public"), "customers", 5), used(None, "gone", 4), used(Some("public"), "orders", 4), used(None, "order_items", 3)];
        // Unqualified: the session's schema first; its opens (with a schema) are added.
        assert_eq!(resolve(&counted, &objects, Some("public")), vec![(2, 12), (1, 5), (3, 3)]);
        // No session schema: the first of that name.
        assert_eq!(resolve(&counted, &objects, None)[0], (0, 8));
        assert!(resolve(&[], &objects, None).is_empty());
    }

    #[test]
    fn the_folder_shows_counts_and_hides_when_nothing_matches() {
        let objects = vec![obj("public", "orders"), obj("public", "customers")];
        let entries = vec![(0, 812), (1, 544)];
        let mut view = SchemaView::default();
        let mut nodes = HashMap::new();
        let (folder, shown) = folder_item(&entries, &view, &objects, &Query::default(), &mut nodes).unwrap();
        assert_eq!((folder.label.to_string(), shown, folder.children.len()), ("Frequently opened".to_string(), 2, 1), "collapsed");
        assert!(matches!(nodes.get(&model::frequent_folder_id()), Some(Node::Frequent { meta }) if meta == META));

        view.expanded.insert(model::frequent_folder_id());
        let mut nodes = HashMap::new();
        let (folder, _) = folder_item(&entries, &view, &objects, &Query::default(), &mut nodes).unwrap();
        let first = &folder.children[0];
        assert_eq!(first.id, model::frequent_id(&model::object_id(&["public"], "orders")));
        assert!(matches!(nodes.get(&first.id), Some(Node::Object { meta, .. }) if meta == "812"));

        let mut nodes = HashMap::new();
        let (_, shown) = folder_item(&entries, &view, &objects, &Query::new("cust"), &mut nodes).unwrap();
        assert_eq!(shown, 1);
        assert!(folder_item(&entries, &view, &objects, &Query::new("zzz"), &mut HashMap::new()).is_none());
        assert!(folder_item(&[], &view, &objects, &Query::default(), &mut HashMap::new()).is_none(), "hidden when empty");
    }
}
