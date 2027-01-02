//! File-backed query tabs: the script file behind a tab, and the rules for
//! opening one. The tab side (autosave, the watcher, the bars) is in
//! `tab/file_tab.rs`; writing, watching and the header line come from
//! [`jnana_scripts`].

use std::path::{Path, PathBuf};

use gpui_kit::{Entity, SharedString, Subscription};
use jnana_scripts::{Autosaver, FileWatch, SaveState, ScriptHeader};

/// What ⌘S (and Save all) did for a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The file now holds the tab's text.
    Saved,
    /// The file already held it, or the tab is empty and has no file.
    NothingToSave,
    /// A tab in "Ask where to save" mode that was never saved: the caller
    /// asks for a path, then calls [`crate::QueryTab::save_as`].
    NeedsLocation,
    /// The write failed (the tab shows "Couldn't save … Retry").
    Failed(String),
}

/// Why a statement of a file that couldn't be read exactly isn't sent.
pub const UNREADABLE_STATEMENT: &str = "This statement has letters Jnana couldn\u{2019}t read, because the file isn\u{2019}t UTF-8 text. Nothing was sent.";

/// Why closing a file tab would lose its edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotWritten {
    /// The file changed on disk under them: never written over unasked.
    ChangedOnDisk,
    /// Whether it changed is not known yet: the file is being read.
    BeingChecked,
    /// The write failed, and why.
    Failed(String),
    /// The file isn't UTF-8 text: never written over.
    NotUtf8,
    /// The file was deleted or moved away: brought back only when asked.
    Gone,
}

impl NotWritten {
    /// The sentence a question says about the tab named `name`, without its
    /// full stop.
    pub fn words(&self, name: &str) -> String {
        match self {
            Self::ChangedOnDisk => format!("{name} changed on disk; your edits aren\u{2019}t saved"),
            Self::BeingChecked => format!("{name} is being checked for changes on disk; your edits aren\u{2019}t saved yet"),
            Self::Failed(reason) => format!("{name} couldn\u{2019}t be saved: {reason}"),
            Self::NotUtf8 => format!("{name} isn\u{2019}t UTF-8 text; your edits aren\u{2019}t saved"),
            Self::Gone => format!("{name} was deleted or moved; your text isn\u{2019}t saved"),
        }
    }
}

/// The script file behind a tab.
pub(crate) struct ScriptFile {
    pub(crate) path: PathBuf,
    pub(crate) saver: Entity<Autosaver>,
    /// A table tab's header line, written above the editor's text.
    pub(crate) header: Option<ScriptHeader>,
    /// Follows the file on disk; `None` in unit tests, whose scheduler must
    /// not see the watcher's own thread (they call `on_disk_change`).
    pub(crate) _watch: Option<FileWatch>,
    /// The file changed on disk while an edit was waiting to be saved: its
    /// new text, until Reload or Keep mine.
    pub(crate) disk_change: Option<String>,
    /// A Keep mine or Replace found yet another version and wrote nothing.
    pub(crate) changed_again: bool,
    /// The file isn't UTF-8 text, so it is never written: the text it was
    /// read as (empty where that isn't known), to tell what was typed since.
    pub(crate) not_utf8: Option<String>,
    /// The tab's text came from a read that lost letters.
    pub(crate) unread: bool,
    /// The file starts with a byte order mark, kept out of the text.
    pub(crate) bom: bool,
    /// Another program deleted the file or moved it away, and nothing has
    /// written it since.
    pub(crate) gone: bool,
    /// `path` with links followed: how two tabs know they have one file.
    pub(crate) real: PathBuf,
    /// Jnana named the file itself (`Query 3.sql`, on a first edit or ⌘S in
    /// "Save to the Jnana folder" mode): the first ⌘S asks the user to
    /// confirm or change the name.
    pub(crate) auto_named: bool,
    pub(crate) _subscriptions: Vec<Subscription>,
    /// The texts this tab last handed to the file (autosave, ⌘S, Keep
    /// mine), newest last. The watcher remembers only Jnana's latest write,
    /// so a change event for an earlier write of ours (the file still held
    /// it when the event was read, the next write not landed yet) must not
    /// count as a change made elsewhere: a name written just after an
    /// autosave would otherwise show "changed on disk".
    pub(crate) sent: std::collections::VecDeque<u64>,
    /// What the file holds, as far as the tab knows (its hash): the text
    /// it opened with, then each text its saves wrote. An edit that puts
    /// the text back to it leaves nothing unsaved, even before the
    /// pending (identical) write lands.
    pub(crate) on_disk: Option<u64>,
    /// A change was reported while edits were waiting to be saved: the tab
    /// holds its writes and checks the file again once its own writes have
    /// landed, and only then asks (see `QueryTab::on_disk_change`).
    pub(crate) checking: bool,
}

/// How many of a tab's own recent texts [`ScriptFile::sent`] keeps: every
/// keystroke schedules one, so a statement typed before a run must not push
/// out the text the file still holds (the one the tab opened with).
const SENT_KEPT: usize = 512;

impl ScriptFile {
    /// Records `text` as written (or about to be) by this tab.
    pub(crate) fn note_sent(&mut self, text: &str) {
        let hash = text_hash(text);
        self.sent.retain(|h| *h != hash);
        self.sent.push_back(hash);
        while self.sent.len() > SENT_KEPT {
            self.sent.pop_front();
        }
    }

    /// The newest text this tab handed to the file has landed (its saver
    /// reports Saved with nothing pending): the file holds it.
    pub(crate) fn note_saved(&mut self) {
        if let Some(newest) = self.sent.back() {
            self.on_disk = Some(*newest);
        }
    }

    /// Whether the file holds `text` already, as far as the tab knows.
    pub(crate) fn holds(&self, text: &str) -> bool {
        self.on_disk == Some(text_hash(text))
    }

    /// Whether `text` is what the file holds as far as the tab knows, or the
    /// newest text it handed to it.
    pub(crate) fn last_wrote(&self, text: &str) -> bool {
        self.holds(text) || self.sent.back() == Some(&text_hash(text))
    }

    /// The file's whole text with `body` in it: the byte order mark it had,
    /// the header line, the body.
    pub(crate) fn text_of(&self, body: &str) -> String {
        let text = file_text(self.header.as_ref(), body);
        if self.bom { format!("{}{text}", jnana_scripts::BOM) } else { text }
    }

    /// Whether `text` is one this tab wrote recently.
    pub(crate) fn was_sent(&self, text: &str) -> bool {
        self.sent.contains(&text_hash(text))
    }

    /// The tab's title: the file's name.
    pub(crate) fn file_name(&self) -> Option<SharedString> {
        file_title(&self.path)
    }
}

fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// A file's name as a tab title: `chargebacks_daily.sql`.
pub(crate) fn file_title(path: &Path) -> Option<SharedString> {
    path.file_name().map(|n| SharedString::from(n.to_string_lossy().into_owned()))
}

/// What the file holds for a tab: the header line (table tabs) and the
/// editor's text.
pub(crate) fn file_text(header: Option<&ScriptHeader>, body: &str) -> String {
    match header {
        Some(header) => jnana_scripts::write_header(header, body),
        None => body.to_string(),
    }
}

/// Whether the tab's file lags behind its text: the unsaved dot.
pub(crate) fn is_unsaved(state: &SaveState) -> bool {
    !matches!(state, SaveState::Saved)
}

/// How an opened file becomes a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Opened {
    /// The header names a table of this connection that exists. Since phase
    /// 22 it opens as a file tab holding the text below the header (a table
    /// tab has no editor); the table is kept for tests and later use.
    Table {
        header: ScriptHeader,
        #[cfg_attr(not(test), allow(dead_code))]
        schema: String,
        #[cfg_attr(not(test), allow(dead_code))]
        table: String,
        body: String,
    },
    /// A regular tab with the whole text. `missing` names the table of a
    /// header for this connection that does not exist.
    Query { text: String, missing: Option<String> },
}

/// Reads an opened file's text: a header for `connection` (its name as the
/// title bar shows it) turns it into a table tab when `find_table` knows the
/// table (returning its schema and name as the server spells them). A
/// header for another connection leaves the file a regular script.
pub(crate) fn classify_open(
    text: String,
    connection: &str,
    find_table: impl Fn(&str, &str) -> Option<(String, String)>,
) -> Opened {
    let Some((header, body)) = jnana_scripts::parse_header(&text) else {
        return Opened::Query { text, missing: None };
    };
    if header.connection != connection {
        return Opened::Query { text, missing: None };
    }
    let (schema, table) = header.schema_and_table();
    match find_table(schema, table) {
        Some((schema, table)) => {
            let body = body.to_string();
            Opened::Table { header, schema, table, body }
        }
        None => {
            let missing = Some(header.table.clone());
            Opened::Query { text, missing }
        }
    }
}

/// "public.orders not found, opened as a query tab".
pub(crate) fn not_found_note(table: &str) -> String {
    format!("{table} not found, opened as a query tab")
}

/// A short reason for the "Couldn't save" bar and [`SaveOutcome::Failed`].
pub(crate) fn describe_io_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        PermissionDenied => "permission denied".into(),
        NotFound => "its folder no longer exists".into(),
        StorageFull => "the disk is full".into(),
        ReadOnlyFilesystem => "the disk is read-only".into(),
        _ => jnana_ui::io_words(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> ScriptHeader {
        ScriptHeader::new("nfs-prod", "shop", "public.orders")
    }

    #[test]
    fn table_scripts_keep_their_header_out_of_the_editor() {
        let text = file_text(Some(&header()), "SELECT 1;\n");
        assert!(text.starts_with("-- jnana: table-tab connection=nfs-prod database=shop table=public.orders\n"));
        assert_eq!(file_text(None, "SELECT 1;"), "SELECT 1;");
        let opened = classify_open(text, "nfs-prod", |s, t| Some((s.to_string(), t.to_string())));
        match opened {
            Opened::Table { schema, table, body, .. } => {
                assert_eq!((schema.as_str(), table.as_str(), body.as_str()), ("public", "orders", "SELECT 1;\n"));
            }
            other => panic!("expected a table tab, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_table_opens_as_a_query_tab_with_a_note() {
        let text = file_text(Some(&header()), "SELECT 1;");
        let opened = classify_open(text.clone(), "nfs-prod", |_, _| None);
        assert_eq!(opened, Opened::Query { text: text.clone(), missing: Some("public.orders".into()) });
        assert_eq!(not_found_note("public.orders"), "public.orders not found, opened as a query tab");
        // Another connection's script is just a script.
        assert_eq!(classify_open(text.clone(), "other", |_, _| None), Opened::Query { text, missing: None });
        assert_eq!(
            classify_open("SELECT 2;".into(), "nfs-prod", |_, _| None),
            Opened::Query { text: "SELECT 2;".into(), missing: None }
        );
    }

    #[test]
    fn titles_and_reasons() {
        assert_eq!(file_title(Path::new("/a/chargebacks_daily.sql")).as_deref(), Some("chargebacks_daily.sql"));
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(describe_io_error(&denied), "permission denied");
        assert!(is_unsaved(&SaveState::Pending));
        assert!(is_unsaved(&SaveState::Failed("x".into())));
        assert!(!is_unsaved(&SaveState::Saved));
    }
}
