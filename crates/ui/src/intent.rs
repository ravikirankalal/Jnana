//! Typed navigation intents (phase 4 step 7.3): features say where the user
//! wants to go, the shell goes there in one place
//! (`Workspace::handle_intent`).

use std::path::PathBuf;

use gpui_kit::{EntityId, SharedString};
use uuid::Uuid;

/// Where the user asked to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// Open (or bring forward) the table tab of a table.
    OpenTable { connection: Uuid, schema: SharedString, name: SharedString },
    /// Open (or bring forward) the schema tab of a table or view.
    OpenSchema { connection: Uuid, schema: SharedString, name: SharedString },
    /// Open (or bring forward) a table's Edit schema tab; `column`: the line
    /// to select.
    EditSchema { connection: Uuid, schema: SharedString, name: SharedString, column: Option<SharedString> },
    /// The Edit schema page for a table to be created, in `schema` or the
    /// connection's own.
    NewTable { connection: Uuid, schema: Option<SharedString> },
    /// A new query tab on `connection` holding `sql`; `run` runs it at once.
    OpenSql { connection: Uuid, sql: String, run: bool },
    /// Open a script file, on `connection` when given.
    OpenFile { path: PathBuf, connection: Option<Uuid> },
    /// Open a script file at the statement starting on 1-based `line`
    /// (Phase 12: a query in the Scripts tree).
    OpenFileAt { path: PathBuf, connection: Option<Uuid>, line: usize },
    /// Bring the connection's tab forward, opening it when needed.
    OpenConnection(Uuid),
    /// Show a table's details in the inspector.
    ShowDetails { connection: Uuid, schema: SharedString, name: SharedString },
    /// Close the inspector.
    HideDetails,
    /// A table was chosen in Table details itself: it stays shown whatever
    /// tab comes to the front.
    ChooseDetails { connection: Uuid, schema: SharedString, name: SharedString },
    /// Table details follows the tabs of `connection` again.
    FollowTabs { connection: Uuid },
    /// Frequently used in Table details was folded or opened: remembered.
    FoldFrequentlyUsed(bool),
    /// Likewise its "All columns".
    FoldAllColumns(bool),
    /// Bring a query tab forward.
    GoToTab(TabTarget),
    /// Insert text at the cursor of the query tab in front.
    InsertText(String),
    /// Phase 15: open the "Same database saved twice" sheet for two saved
    /// copies of one connection (the Start view notice's Compare…).
    CompareConnections { a: Uuid, b: Uuid },
}

/// Which tab [`Intent::GoToTab`] brings forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabTarget {
    /// The table tab used last.
    LastTableTab,
    Tab(EntityId),
}
