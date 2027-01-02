//! Whether a table tab's rows can be edited, and why not: the edit check
//! (the table's columns read once from the metadata lane, a view or a table
//! without a primary key can't be edited, nor can a read-only connection or
//! results that miss a key column) and the [`EditAvailability`] the Edit
//! toggle shows.
//!
//! Not here: edit mode itself (`edit_mode`, `edit_driver`), and drawing
//! the toggle (`render`).

use super::*;

/// What is known about the table a table tab edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TableMeta {
    Unknown,
    Loading,
    /// `bind_types`: the catalog's base type per column name, for the
    /// placeholders of bound edits (PostgreSQL; `None` elsewhere).
    /// `required`: NOT NULL with nothing for the server to fill it with, so a
    /// new row needs a value for it (a trigger may still fill it: the user
    /// can add the row anyway). `generated`: computed by the server, never
    /// typed into.
    Ready {
        is_view: bool,
        keys: Vec<String>,
        bind_types: Vec<(String, Option<String>)>,
        not_null: Vec<String>,
        required: Vec<String>,
        generated: Vec<String>,
    },
    Failed(String),
}

/// Whether, and why not, the Edit toggle can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditAvailability {
    /// Not a table tab: no toggle.
    Hidden,
    Disabled(SharedString),
    /// The grid shows your own results; the table query (⌘0) shows the
    /// table's (the table's name).
    FromQuery(SharedString),
    Enabled,
}

/// One latest-wins slot on the metadata lane shared by every table tab's
/// edit check: tabs passed on the way are replaced in the queue before
/// they read anything.
static EDIT_CHECK_SLOT: std::sync::LazyLock<MetaSlot> = std::sync::LazyLock::new(MetaSlot::new);

/// Why rows can't be edited on connection `id`: "nfs-prod is read-only, so
/// rows can’t be edited." `None` when the connection allows writes.
pub(crate) fn read_only_reason(id: Uuid, cx: &App) -> Option<String> {
    let profile = ConnectionRegistry::global(cx).read(cx).profile(id)?;
    profile.read_only.then(|| format!("{} is read-only, so rows can’t be edited.", profile.display_name()))
}

impl ResultsControls {
    /// Called as the Edit toggle draws, which only a tab in front does: asks
    /// the metadata lane at once, in the slot all table tabs share.
    pub(super) fn check_in_front(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.meta, TableMeta::Unknown) || !self.shown.as_ref().is_some_and(|s| s.from_table) {
            return;
        }
        self.ensure_meta(Some(*EDIT_CHECK_SLOT), cx);
    }

    /// An agent's call needs the answer, and a tab nothing has drawn has
    /// asked for none: starts the check if it isn't under way. `retry`: one
    /// that failed is asked again. Its read takes no shared slot, so no tab
    /// drawn meanwhile replaces it. Touches nothing the user typed or
    /// focused.
    pub fn agent_check_edit(&mut self, retry: bool, cx: &mut Context<Self>) {
        if retry && matches!(self.meta, TableMeta::Failed(_)) {
            self.meta = TableMeta::Unknown;
            self.meta_asked_again = false;
        }
        self.ensure_meta(None, cx);
    }

    /// Where the edit check stands (test support): "idle", "loading",
    /// "superseded" (another table tab's check replaced it), or "started"
    /// (answered).
    #[cfg(any(test, feature = "test-support"))]
    pub fn edit_check_state(&self) -> &'static str {
        match &self.meta {
            TableMeta::Unknown if self.meta_superseded => "superseded",
            TableMeta::Unknown => "idle",
            TableMeta::Loading => "loading",
            _ => "started",
        }
    }

    /// Reads whether the table can be edited: a view, or a table without a
    /// primary key, cannot. Through the metadata scheduler (`Now`, in
    /// `slot`); a superseded read is asked again when the tab is in front.
    fn ensure_meta(&mut self, slot: Option<MetaSlot>, cx: &mut Context<Self>) {
        if !matches!(self.meta, TableMeta::Unknown) {
            return;
        }
        let (Some(table), Some(id)) = (self.table.clone(), self.connection) else { return };
        let connections = ConnectionRegistry::global(cx);
        let Some(connection) = connections.read(cx).metadata(id) else { return };
        let snapshot_kind = jnana_connections::SchemaCatalog::global(cx)
            .read(cx)
            .snapshot(id)
            .and_then(|s| s.find(&table.target.schema, &table.target.name).map(|o| o.kind));
        self.meta = TableMeta::Loading;
        self.meta_superseded = false;
        let target = table.target.clone();
        let ticket = connection.list_columns(&target.schema, &target.name, MetaRequest::now(slot));
        self._meta_task = Some(cx.spawn(async move |this, cx| {
            let result = ticket.await;
            _ = this.update(cx, |this, cx| {
                this.meta = match result {
                    Ok(columns) => TableMeta::Ready {
                        is_view: matches!(snapshot_kind, Some(ObjectKind::View | ObjectKind::MaterializedView)),
                        keys: columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect(),
                        bind_types: columns.iter().map(|c| (c.name.clone(), c.bind_type.clone())).collect(),
                        not_null: columns.iter().filter(|c| !c.nullable).map(|c| c.name.clone()).collect(),
                        required: columns.iter().filter(|c| !c.nullable && c.default.is_none() && !c.generated).map(|c| c.name.clone()).collect(),
                        generated: columns.iter().filter(|c| c.generated).map(|c| c.name.clone()).collect(),
                    },
                    Err(MetaError::Superseded) => {
                        this.meta_superseded = true;
                        TableMeta::Unknown
                    }
                    // A read of ours, lost with a connection that may be
                    // back already: the next render asks once more.
                    Err(_) if !this.meta_asked_again => {
                        this.meta_asked_again = true;
                        TableMeta::Unknown
                    }
                    Err(e) => TableMeta::Failed(e.to_string()),
                };
                cx.notify();
            });
        }));
    }

    /// The key columns' data columns in the grid on show, when every key
    /// column is there.
    pub(super) fn key_columns(&self, cx: &App) -> Option<Vec<usize>> {
        let TableMeta::Ready { keys, .. } = &self.meta else { return None };
        let grid = self.grid()?;
        let grid = grid.read(cx).delegate();
        keys.iter().map(|k| grid.column_index(k)).collect()
    }

    /// Whether the Edit toggle shows, and whether it can be used.
    ///
    /// Disabled with its reason for a read-only connection, a view, a
    /// table without a primary key, or results that miss a key column.
    pub fn edit_availability(&self, cx: &App) -> EditAvailability {
        let Some(table) = &self.table else { return EditAvailability::Hidden };
        let name = table.target.display();
        if self.shown.as_ref().is_some_and(|s| !s.from_table) {
            return EditAvailability::FromQuery(name.into());
        }
        // A read-only connection refuses writes: say so before anything else.
        if let Some(reason) = self.connection.and_then(|id| read_only_reason(id, cx)) {
            return EditAvailability::Disabled(reason.into());
        }
        // Nothing on screen to edit: that comes before anything about the
        // table, whose columns a failed load may not even find.
        let empty = self.grid().is_none();
        if empty && self.load_failed {
            return EditAvailability::Disabled(format!("{name} couldn’t be loaded, so its rows can’t be edited.").into());
        }
        let not_loaded = || EditAvailability::Disabled(format!("{name} isn’t loaded, so its rows can’t be edited yet.").into());
        // Counts per value are not rows (Q22-4).
        if let Some(group) = &self.applied.group {
            return EditAvailability::Disabled(format!("Grouped by {group}: double-click a group to edit its rows.").into());
        }
        match &self.meta {
            TableMeta::Ready { is_view: true, .. } => {
                EditAvailability::Disabled(format!("{name} is a view and can’t be edited.").into())
            }
            TableMeta::Ready { keys, .. } if keys.is_empty() => {
                EditAvailability::Disabled(format!("{name} has no primary key, so rows can’t be edited safely.").into())
            }
            TableMeta::Ready { .. } if empty => not_loaded(),
            TableMeta::Ready { .. } if self.key_columns(cx).is_none() => EditAvailability::Disabled(
                format!("The results don’t include every primary key column of {name}.").into(),
            ),
            TableMeta::Ready { .. } => EditAvailability::Enabled,
            TableMeta::Failed(e) => EditAvailability::Disabled(format!("Couldn’t read the columns of {name}: {e}").into()),
            // Nothing came to check: said so, not "Checking…" for good.
            TableMeta::Unknown if empty && !self.edits.reading => not_loaded(),
            TableMeta::Unknown | TableMeta::Loading => {
                EditAvailability::Disabled(format!("Checking whether {name} can be edited…").into())
            }
        }
    }

    /// Whether `column` is NOT NULL, as the edit check read it (false until
    /// then).
    pub fn is_not_null(&self, column: &str) -> bool {
        match &self.meta {
            TableMeta::Ready { not_null, .. } => not_null.iter().any(|n| n.eq_ignore_ascii_case(column)),
            _ => false,
        }
    }
}
