//! History tabs in the shell (phase 7, decision 7): a read-only tab per
//! (connection, query) in the connection's strip, after its terminals.
//! "Show history" (⌘Y, a query tab, a terminal block, the palette, Recent)
//! opens one or brings the open one to the front.

use gpui_kit::{Context, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::QueryKey;
use uuid::Uuid;

use super::Workspace;

impl Workspace {
    /// Opens the history tab of query `key` on `connection`, or brings the
    /// open one to the front (one tab per connection and query). `sql` is
    /// the statement as written, shown while History has no run of it. The
    /// connection's tab opens (or comes forward) first. The single entry
    /// point: query tabs, terminals, the palette and Recent all come here.
    pub fn show_history(
        &mut self,
        connection: Uuid,
        key: QueryKey,
        sql: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        if self.conns.position(connection).is_none() {
            self.open_connection(connection, window, cx);
        } else {
            self.conns.activate(connection);
            self.bring_forward(connection, cx);
        }
        // The tab itself comes with the jnana-history crate (#74).
        let _ = (key, sql);
        cx.notify();
    }

    /// Puts a history tab saved in session.txt back in `connection`'s strip,
    /// not in front.
    pub(super) fn restore_history(
        &mut self,
        connection: Uuid,
        key: QueryKey,
        sql: String,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        // The tab itself comes with the jnana-history crate (#74).
        let _ = (connection, key, sql);
    }

    /// `connection`'s history tabs as session.txt keeps them.
    pub(super) fn saved_histories_of(&self, connection: Uuid, _cx: &gpui_kit::App) -> Vec<crate::restore::SavedTab> {
        let _ = connection;
        Vec::new()
    }
}
