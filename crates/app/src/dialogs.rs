//! The shell's doors into the connection dialog (`jnana-connections`):
//! New connection, Edit connection on a given section ("Edit SSH…" from a
//! tunnel error opens on SSH), and Duplicate.
//!
//! The dialog owns the flow; these are the only calls the shell makes, so
//! the dialog's entry point changes in one place.

use gpui_kit::{App, Window};
use jnana_connections::{Mode, Section, open_connection_dialog};
use uuid::Uuid;

/// The part of the Edit connection form the dialog opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditSection {
    /// The connection itself: host, database, user, password.
    #[default]
    Connection,
    /// The connection page with the password field focused ("Enter password…").
    Password,
    Ssh,
    Tls,
    Safety,
    /// Its query connections (the pool's limit).
    Connections,
}

impl EditSection {
    /// The command that opens the dialog here: "Edit SSH…", "Edit connection…".
    pub fn command_label(self) -> &'static str {
        match self {
            EditSection::Ssh => "Edit SSH…",
            EditSection::Tls => "Edit TLS…",
            EditSection::Safety | EditSection::Connections | EditSection::Connection | EditSection::Password => "Edit connection…",
        }
    }
}

/// Where a failed connect is fixed: a tunnel failure on SSH, a TLS one on
/// TLS, anything else on the connection itself. Reads the error's words
/// until the connect error carries its stage.
pub fn fix_section(error: &str) -> EditSection {
    let lower = error.to_lowercase();
    if lower.contains("ssh") || lower.contains("tunnel") || lower.contains("bastion") {
        EditSection::Ssh
    } else if lower.contains("tls") || lower.contains("ssl") || lower.contains("certificate") {
        EditSection::Tls
    } else {
        EditSection::Connection
    }
}

/// The New connection dialog: the palette's "+ New connection…" row and
/// ⌘N inside the palette's Connections scope (⌘N elsewhere opens the
/// palette at Connections: `Workspace::open_connections_palette`).
pub fn new_connection(window: &mut Window, cx: &mut App) {
    open_connection_dialog(Mode::New, window, cx);
}

/// Edit connection…, opened on `section`.
pub fn edit_connection(id: Uuid, section: EditSection, window: &mut Window, cx: &mut App) {
    let section = match section {
        EditSection::Connection => None,
        EditSection::Password => Some(Section::Password),
        EditSection::Ssh => Some(Section::Ssh),
        EditSection::Tls => Some(Section::Tls),
        EditSection::Safety => Some(Section::Safety),
        EditSection::Connections => Some(Section::Connections),
    };
    open_connection_dialog(Mode::Edit(id, section), window, cx);
}

/// Duplicate connection: the same form as a copy, without its password.
pub fn duplicate_connection(id: Uuid, window: &mut Window, cx: &mut App) {
    open_connection_dialog(Mode::Duplicate(id), window, cx);
}

/// Import from DBeaver…: the fallback when the scan could not read DBeaver
/// (the start view's Find DBeaver…, the Where Jnana looks DBeaver row, the
/// palette action shown while `Discovery::dbeaver_unread`).
pub fn import_dbeaver(window: &mut Window, cx: &mut App) {
    crate::import_dbeaver::open(window, cx);
}

/// Where Jnana looks…: every place the scan reads, what each gave, and
/// Scan again (board ConnFindSources; this round the places list only).
pub fn where_jnana_looks(window: &mut Window, cx: &mut App) {
    jnana_connections::open_where_jnana_looks(window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_opens_the_section_that_fixes_it() {
        assert_eq!(fix_section("SSH tunnel to bastion.internal failed: auth"), EditSection::Ssh);
        assert_eq!(fix_section("server requires SSL"), EditSection::Tls);
        assert_eq!(fix_section("password authentication failed"), EditSection::Connection);
        assert_eq!(EditSection::Ssh.command_label(), "Edit SSH…");
        assert_eq!(EditSection::Connection.command_label(), "Edit connection…");
    }
}
