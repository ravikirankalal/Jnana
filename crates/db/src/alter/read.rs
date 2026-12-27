//! The connection's reads for the page, on the metadata session, listed in
//! Activity like Jnana's other reads.
//!
//! Not here: each engine's dictionary queries (`engine/<name>/`), the
//! scheduler (`crate::meta`).

use std::sync::Arc;

use super::check::{CheckAnswer, DraftCheck};
use super::table::TableSchema;
use crate::{Connection, MetaRequest, MetaTicket};

/// Columns a foreign key can point at: a table's primary key or a unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyTarget {
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
    /// The columns' types, as the server writes them.
    pub types: Vec<String>,
    pub primary: bool,
}

impl Connection {
    /// The full description of a table. Fails for a view or a table that is
    /// no longer there, in words to show.
    pub fn table_schema(&self, schema: &str, name: &str, r: MetaRequest) -> MetaTicket<Arc<TableSchema>> {
        let _ = (schema, name, r);
        todo!("step 2")
    }

    /// What a new table in `schema` starts from: version, the database's own
    /// types and the right to create. No name, columns or keys.
    pub fn new_table_schema(&self, schema: &str, r: MetaRequest) -> MetaTicket<Arc<TableSchema>> {
        let _ = (schema, r);
        todo!("step 2")
    }

    /// Every primary key and unique of `schema`, or of every user schema.
    pub fn key_targets(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<KeyTarget>>> {
        let _ = (schema, r);
        todo!("step 2")
    }

    /// Runs one check, for at most [`super::CHECK_LIMIT`].
    pub fn draft_check(&self, check: &DraftCheck, r: MetaRequest) -> MetaTicket<Arc<CheckAnswer>> {
        let _ = (check, r);
        todo!("step 2")
    }
}
