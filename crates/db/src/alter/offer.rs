//! What each engine has, so the page shows a choice or doesn't show it
//! ([`Offer`]): what it can't do isn't there, not even disabled.
//!
//! Not here: how a choice is written in SQL (`plan`), types of the database
//! itself (`TableSchema::own_types`).

use super::table::{Identity, OnDelete};
use crate::Engine;

/// A type offered in the type list, with the forms usually typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeChoice {
    pub name: &'static str,
    /// `["numeric(10,2)", "numeric(12,4)"]`; empty when the name is enough.
    pub usual: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// The engine's own types, the common ones first.
    pub types: &'static [TypeChoice],
    /// What the default cell offers on a whole-number key, and its word
    /// (`identity`, `auto_increment`).
    pub identity: (Identity, &'static str),
    pub on_delete: &'static [OnDelete],
    /// Checks are enforced, so they are shown.
    pub checks: bool,
    /// Columns of a table that exists can be reordered.
    pub reorder: bool,
    /// Columns of a new table can be reordered (every engine).
    pub reorder_new: bool,
    /// The whole plan is one transaction: a failure leaves the table as it was.
    pub all_or_nothing: bool,
}

impl Offer {
    /// For a server of `engine` and version text `version`.
    pub fn of(engine: Engine, version: &str) -> Offer {
        let _ = (engine, version);
        todo!("step 2")
    }
}
