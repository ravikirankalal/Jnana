//! The signal that a query was renamed (Phase 12): the editor's Rename
//! query…, ⌘K's Rename…, Keep the old name, or History's rename sets it once
//! the name is written, and whatever shows that query elsewhere observes it
//! (open terminals of the connection rename their blocks of it).
//!
//! ```ignore
//! jnana_ui::QueryRenamed::notify(connection, sql, name, NamedBy::User, cx);
//!
//! let _sub = QueryRenamed::observe(cx, |r, cx| { /* r.connection, r.sql, r.name, r.by */ });
//! ```

use gpui_kit::{App, Global};
use jnana_db::history::NamedBy;
use uuid::Uuid;

/// The last rename, counted from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryRenamed {
    pub generation: u64,
    pub connection: Uuid,
    /// The statement as written (no `-- jnana:` line).
    pub sql: String,
    pub name: String,
    pub by: NamedBy,
}

/// The global holding the last rename (none before any).
#[derive(Default)]
struct LastRename(Option<QueryRenamed>);

impl Global for LastRename {}

impl QueryRenamed {
    /// The last rename, if any.
    pub fn last(cx: &App) -> Option<QueryRenamed> {
        cx.try_global::<LastRename>().and_then(|l| l.0.clone())
    }

    /// Records a written rename and tells every [`QueryRenamed::observe`]r.
    pub fn notify(connection: Uuid, sql: impl Into<String>, name: impl Into<String>, by: NamedBy, cx: &mut App) {
        let generation = Self::last(cx).map_or(1, |l| l.generation + 1);
        cx.set_global(LastRename(Some(QueryRenamed { generation, connection, sql: sql.into(), name: name.into(), by })));
    }

    /// Calls `f` with every rename from now on.
    pub fn observe(cx: &mut App, mut f: impl FnMut(&QueryRenamed, &mut App) + 'static) -> gpui_kit::Subscription {
        cx.observe_global::<LastRename>(move |cx| {
            if let Some(r) = Self::last(cx) {
                f(&r, cx);
            }
        })
    }
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(LastRename::default());
}
