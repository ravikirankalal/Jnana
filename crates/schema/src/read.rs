//! What a schema tab reads, on the metadata session alone: the table's
//! columns, its keys (from `ForeignKeys`), the columns of the related tables
//! (one read for each of their schemas) and how often each was opened; when it
//! reads them again, and what it holds meanwhile. Nothing is written to
//! History. A read still under way is dropped with its task, so no late
//! answer lands.
//!
//! Not here: who stands where (`arrange`), saying any of it (`view`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, SharedString, Task};
use jnana_connections::{ConnectionRegistry, ForeignKeys, Known, MetaSource, RegistryEvent, StatementLog};
use jnana_db::{ColumnInfo, ForeignKey, MetaError, MetaRequest};

use crate::arrange::{Table, arrange};
use crate::tab::SchemaTab;

/// The window of History counted, and how many names are asked for, as the
/// Database panel's Frequently opened does.
const DAYS: u32 = 30;
const ASKED: usize = 500;

/// The columns of a schema's tables, by table.
type SchemaColumns = HashMap<String, Vec<ColumnInfo>>;

/// One thing read: the last answer is kept while it is read again.
pub(crate) struct Read<T> {
    pub value: Option<Arc<T>>,
    /// Why the last read failed, in the server's words.
    pub error: Option<SharedString>,
    /// `value` answers the latest ask.
    current: bool,
    task: Option<Task<()>>,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Self { value: None, error: None, current: false, task: None }
    }
}

impl<T> Read<T> {
    /// What is held is out of date, and nothing asked before may answer.
    fn outdate(&mut self) {
        self.current = false;
        self.error = None;
        self.task = None;
    }

    fn answer(&mut self, result: Result<T, MetaError>) {
        self.task = None;
        match result {
            Ok(value) => {
                self.value = Some(Arc::new(value));
                self.current = true;
                self.error = None;
            }
            Err(MetaError::Superseded) => {}
            Err(MetaError::Failed(why)) => self.error = Some(why.into()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Facts {
    pub columns: Read<Vec<ColumnInfo>>,
    /// By schema.
    pub neighbours: HashMap<String, Read<SchemaColumns>>,
    /// The keys last known: out of the table, and into it. `into_all`: every
    /// schema's are among them.
    pub out: Option<Vec<Arc<ForeignKey>>>,
    pub into: Option<Vec<Arc<ForeignKey>>>,
    pub into_all: bool,
    pub keys_error: Option<SharedString>,
    /// How often each table was opened; `None` until History answered.
    opened: Option<HashMap<Table, u64>>,
    opened_task: Option<Task<()>>,
    /// Asked on a session that could answer.
    asked: bool,
}

/// The session to read on: none without a connection, or with a lost one.
fn session(connection: uuid::Uuid, cx: &App) -> Option<MetaSource> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    if registry.connection_lost(connection) {
        return None;
    }
    registry.metadata(connection)
}

impl SchemaTab {
    fn table(&self) -> Table {
        (self.schema().to_string(), self.name().to_string())
    }

    /// The first draw: everything is asked for.
    pub(crate) fn start(&mut self, cx: &mut Context<Self>) {
        self.read_opened(cx);
        self.read(false, cx);
    }

    /// Asks for the columns and the keys; `again`: what is held may be out of
    /// date, and only reads begun now answer.
    pub(crate) fn read(&mut self, again: bool, cx: &mut Context<Self>) {
        let connection = self.connection();
        if again {
            self.facts.columns.outdate();
            self.facts.neighbours.values_mut().for_each(Read::outdate);
            self.facts.keys_error = None;
        }
        let Some(meta) = session(connection, cx) else {
            self.facts.asked = false;
            cx.notify();
            return;
        };
        self.facts.asked = true;
        let request = MetaRequest::now(None);
        let request = if again { request.fresh() } else { request };
        let ticket = meta.list_columns(self.schema(), self.name(), request);
        self.facts.columns.task = Some(cx.spawn(async move |this, cx| {
            let result = ticket.await.map(|columns| (*columns).clone());
            _ = this.update(cx, |this, cx| {
                this.facts.columns.answer(result);
                this.arrange(cx);
            });
        }));
        let schema = self.schema().clone();
        ForeignKeys::global(cx).update(cx, |keys, cx| {
            // Its own schema's first: every schema's can take much longer.
            keys.want(connection, &schema, cx);
            keys.want_all(connection, cx);
        });
        self.take_keys(cx);
    }

    /// The keys held have changed: forgotten ones are read again, and the
    /// columns with them (the schema changed, or Refresh).
    pub(crate) fn keys_changed(&mut self, cx: &mut Context<Self>) {
        if !self.facts.asked {
            return;
        }
        if ForeignKeys::global(cx).read(cx).out_of(self.connection(), self.schema(), self.name()) == Known::NotAsked {
            self.read(true, cx);
        } else {
            self.take_keys(cx);
        }
    }

    fn take_keys(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection();
        let keys = ForeignKeys::global(cx);
        let held = keys.read(cx);
        let out = held.out_of(connection, self.schema(), self.name());
        let every = held.into(connection, self.schema(), self.name());
        let so_far = held.into_so_far(connection, self.schema(), self.name());
        let failed = [&out, &every].into_iter().find_map(|k| match k {
            Known::Failed(why) => Some(why.clone()),
            _ => None,
        });
        self.facts.keys_error = failed;
        if let Known::Known(out) = out {
            self.facts.out = Some(out);
        }
        match (every, so_far) {
            (Known::Known(into), _) => {
                self.facts.into = Some(into);
                self.facts.into_all = true;
            }
            // Part of the answer never replaces the whole of an earlier one.
            (_, Known::Known(into)) if !self.facts.into_all => self.facts.into = Some(into),
            _ => {}
        }
        self.arrange(cx);
    }

    /// Gives each related table its place, and asks for its columns.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let table = self.table();
        if let (Some(columns), Some(out), Some(opened)) = (&self.facts.columns.value, &self.facts.out, &self.facts.opened) {
            let into = self.facts.into.as_deref().unwrap_or_default();
            self.relations = Rc::new(arrange(&table, columns, out, into, self.facts.into_all, opened, &mut self.places));
            self.read_neighbours(cx);
        }
        cx.notify();
    }

    /// One read for each schema that has a related table.
    fn read_neighbours(&mut self, cx: &mut Context<Self>) {
        let Some(meta) = session(self.connection(), cx) else { return };
        let schemas: HashSet<String> = self.relations.out.iter().chain(&self.relations.into).map(|r| r.table.0.clone()).collect();
        for schema in schemas {
            let read = self.facts.neighbours.entry(schema.clone()).or_default();
            if read.current || read.task.is_some() || read.error.is_some() {
                continue;
            }
            let request = MetaRequest::soon();
            let request = if read.value.is_some() { request.fresh() } else { request };
            let ticket = meta.all_columns(Some(&schema), request);
            read.task = Some(cx.spawn(async move |this, cx| {
                let result = ticket.await.map(|all| {
                    let mut tables = SchemaColumns::new();
                    for (_, table, column) in all.iter() {
                        tables.entry(table.clone()).or_default().push(column.clone());
                    }
                    tables
                });
                _ = this.update(cx, |this, cx| {
                    if let Some(read) = this.facts.neighbours.get_mut(&schema) {
                        read.answer(result);
                        cx.notify();
                    }
                });
            }));
        }
    }

    /// How often tables were opened, to order those that point here.
    fn read_opened(&mut self, cx: &mut Context<Self>) {
        let Some(history) = StatementLog::try_global(cx).and_then(|log| log.read(cx).history()) else {
            self.facts.opened = Some(HashMap::new());
            return;
        };
        let connection = self.connection();
        let own = self.schema().to_string();
        self.facts.opened_task = Some(cx.spawn(async move |this, cx| {
            // Unreadable History: by name, as with nothing counted.
            let used = cx.background_spawn(async move { history.frequently_opened(connection, DAYS, ASKED).unwrap_or_default() }).await;
            _ = this.update(cx, |this, cx| {
                let mut opened = HashMap::new();
                for one in used {
                    // A run that named no schema is the tab's own.
                    let schema = one.schema.unwrap_or_else(|| own.clone());
                    *opened.entry((schema, one.table)).or_insert(0) += one.uses;
                }
                this.facts.opened = Some(opened);
                this.arrange(cx);
            });
        }));
    }

    pub(crate) fn connection_event(&mut self, event: &RegistryEvent, cx: &mut Context<Self>) {
        let RegistryEvent::StatusChanged(id) = event else { return };
        if *id != self.connection() || !self.drawn {
            return;
        }
        match (self.facts.asked, session(*id, cx).is_some()) {
            // Back, or connected for the first time.
            (false, true) => self.read(true, cx),
            (true, false) => {
                self.facts.asked = false;
                self.facts.columns.outdate();
                self.facts.neighbours.values_mut().for_each(Read::outdate);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Whether there is a session to read on.
    pub(crate) fn can_read(&self, cx: &App) -> bool {
        session(self.connection(), cx).is_some()
    }
}
