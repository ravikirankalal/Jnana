//! File-backed tabs: opening a script, creating it on the first edit,
//! autosaving, following changes made on disk, and the two bars over the
//! editor ("Couldn't save … Retry", "… changed on disk. Reload / Keep mine").

use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _,
    Styled as _, Window, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_scripts::{AutosaveEvent, Autosaver, DiskChange, SaveNewMode, SaveState, ScriptHeader, Scripts};
use uuid::Uuid;

use super::{PanelSize, QueryTab, QueryTabEvent, TableTab, TableTarget};
use crate::file::{NotWritten, Opened, SaveOutcome, ScriptFile, classify_open, describe_io_error, file_text, not_found_note};

impl QueryTab {
    /// Opens the script at `path` on `connection`. A header naming a table of
    /// this connection makes a table tab (the editor shows the text below
    /// the header); a header whose table is gone opens as a regular tab with
    /// the note "public.orders not found, opened as a query tab". A file that
    /// cannot be read opens an empty tab that says why, tied to no file.
    pub fn open_file(path: PathBuf, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let read = jnana_scripts::read_script(&path);
        Self::open_read(path, read, connection, window, cx)
    }

    /// [`Self::open_file`] with the file already read (away from the window's
    /// thread, for a folder that is slow).
    pub fn open_read(path: PathBuf, read: std::io::Result<String>, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = match read {
            Ok(text) => jnana_scripts::without_bom(&text).to_string(),
            Err(e) => {
                let mut this = Self::new(Some(connection), String::new(), false, window, cx);
                let name = crate::file::file_title(&path).unwrap_or_default();
                this.show_problem(&format!("Couldn’t open {name}"), Some(describe_io_error(&e)), cx);
                return this;
            }
        };
        let (name, snapshot) = {
            let connections = ConnectionRegistry::global(cx).read(cx);
            let snapshot = jnana_connections::SchemaCatalog::global(cx).read(cx).snapshot(connection);
            (connections.profile(connection).map(|p| p.display_name()).unwrap_or_default(), snapshot)
        };
        let find_table = |schema: &str, table: &str| match &snapshot {
            // Not loaded yet: trust the header.
            None => Some((schema.to_string(), table.to_string())),
            Some(snapshot) => snapshot
                .objects
                .iter()
                .find(|o| (schema.is_empty() || o.schema.eq_ignore_ascii_case(schema)) && o.name.eq_ignore_ascii_case(table))
                .map(|o| (o.schema.clone(), o.name.clone())),
        };
        match classify_open(text, &name, find_table) {
            // A table's script opens as a file tab (phase 22: a table tab has
            // no editor and never follows a script); saves keep its header.
            Opened::Table { header, body, .. } => {
                let mut this = Self::new(Some(connection), body, false, window, cx);
                this.attach_file(path, Some(header), cx);
                this
            }
            Opened::Query { text, missing } => {
                let mut this = Self::new(Some(connection), text, false, window, cx);
                let jnana_named = auto_query_number(&path).is_some()
                    && Scripts::try_global(cx).is_some_and(|s| path.parent() == Some(s.read(cx).jnana_folder(connection, cx).as_path()));
                this.attach_file(path, None, cx);
                // Still the name Jnana gave it (`Query 6.sql`), so the tab
                // is as it was: named after its query, and ⌘S asks.
                if jnana_named && let Some(file) = this.file.as_mut() {
                    file.auto_named = true;
                    this.update_title(cx);
                }
                if let Some(table) = missing {
                    let note = not_found_note(&table);
                    cx.defer_in(window, move |_, window, cx| window.push_notification(Notification::info(note), cx));
                }
                this
            }
        }
    }

    /// Ties the tab to `target`: its default table query, and the grid's
    /// table query bar on it. Every table tab is made here.
    pub(super) fn make_table_tab(&mut self, connection: Uuid, target: TableTarget, cx: &mut Context<Self>) {
        // No profile (gone, or not loaded yet): still a table tab, with the
        // standard SQL preview.
        let engine = ConnectionRegistry::global(cx).read(cx).profile(connection).map_or(jnana_db::Engine::DEFAULT, |p| p.engine);
        let sql = crate::logic::table_query_sql(engine, target.schema(), target.name(), jnana_db::sql::DEFAULT_TABLE_LIMIT);
        // The grid's table query bar and Edit toggle follow the same table,
        // whichever way the tab opened (Database, a script, Scripts view).
        let focus = self.focus_handle.clone();
        self.results_ui.update(cx, |controls, cx| {
            controls.set_table(engine, target.schema(), target.name(), cx);
            controls.set_tab_focus(focus);
        });
        self.trail = super::trail::TableTrail::start(target.clone());
        self.table = Some(TableTab { target, sql: sql.into() });
        self.update_title(cx);
    }

    /// Makes `path` the tab's file: autosave and the watcher follow it.
    pub(super) fn attach_file(&mut self, path: PathBuf, header: Option<ScriptHeader>, cx: &mut Context<Self>) {
        let saver = cx.new(|_| Autosaver::new(path.clone()));
        let subscriptions = vec![cx.observe(&saver, |this: &mut Self, saver, cx| {
            // A save landed: the file holds the newest text sent (not when
            // writes were held for a disk check: nothing was written).
            if *saver.read(cx).state() == SaveState::Saved
                && let Some(file) = this.file.as_mut()
                && file.saver == saver
                && !file.checking
                && file.disk_change.is_none()
            {
                file.note_saved();
                // A write landed: the file is there again. Only asked of one
                // that was gone: a share that drops must not hold the window.
                if file.gone {
                    file.gone = !file.path.exists();
                }
            }
            cx.emit(QueryTabEvent::SaveStateChanged);
            cx.notify();
        }), cx.subscribe(&saver, |this: &mut Self, _, event: &AutosaveEvent, cx| match event {
            AutosaveEvent::Changed(found) => this.on_write_refused(found.clone(), cx),
            // Typing may go on: what the file holds is known now. Another
            // tab of the file hears at the pause (Saved), not at each write:
            // each would be an Undo step there.
            AutosaveEvent::Wrote(text) => {
                if let Some(file) = &mut this.file {
                    file.note_landed(text);
                    cx.notify();
                }
                this.compare_with_file(text.clone(), cx);
            }
            AutosaveEvent::Saved | AutosaveEvent::Failed(_) => {}
        })];
        let watch = Self::watch_file(&path, cx);
        if let Some(old) = self.file.take() {
            // Its text is in the new file; nothing more goes to the old one.
            old.saver.update(cx, |saver, cx| saver.discard(cx));
        }
        self.file = Some(ScriptFile {
            real: jnana_scripts::canonical(&path),
            unread: false,
            bom: jnana_scripts::has_bom(&path),
            gone: false,
            path,
            saver,
            header,
            _watch: watch,
            disk_change: None,
            changed_again: false,
            reload_failed: None,
            unread_text: None,
            not_utf8: None,
            auto_named: false,
            _subscriptions: subscriptions,
            sent: Default::default(),
            on_disk: None,
            checking: false,
        });
        // What the file holds now (the text the tab opened with): a late
        // event that reads it while the tab's first write is on its way is
        // not a change made elsewhere.
        let loaded = self.sql(cx);
        if let Some(file) = self.file.as_mut() {
            file.not_utf8 = jnana_scripts::not_utf8(&file.path).then(|| loaded.clone());
            file.unread = file.not_utf8.is_some();
            let text = file.text_of(&loaded);
            file.note_sent(&text);
            file.note_saved();
        }
        self.file_detached = false;
        // Saved where asked: from now on a file like any other.
        self.agent_untitled = false;
        // A script is named after its file, as the Scripts tree shows it; a
        // name given before the first save became the file's name.
        if self.table.is_none() {
            self.custom_title = None;
        }
        self.update_title(cx);
        cx.emit(QueryTabEvent::FileChanged);
        cx.emit(QueryTabEvent::SaveStateChanged);
        cx.notify();
    }

    /// Starts following `path` on disk (not in unit tests: see
    /// [`ScriptFile`]'s watch).
    fn watch_file(path: &Path, cx: &mut Context<Self>) -> Option<jnana_scripts::FileWatch> {
        if cfg!(test) {
            return None;
        }
        Some(jnana_scripts::watch(path.to_path_buf(), cx, |this: &mut Self, change, cx| this.on_disk_change(change, cx)))
    }

    /// The tab's file was renamed or moved (the Scripts view, Rename): the
    /// tab follows it, keeping its save state; pending text goes to the new
    /// path. The new name is the user's own.
    pub fn set_file_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut() else { return };
        file.auto_named = false;
        if file.path == path {
            return;
        }
        // Its text is still Jnana's own: the new path's watcher must not
        // take it for a change made elsewhere.
        jnana_scripts::move_contents(&file.path, &path);
        file.saver.update(cx, |saver, cx| saver.set_path(path.clone(), cx));
        file._watch = Self::watch_file(&path, cx);
        if let Some(file) = self.file.as_mut() {
            file.real = jnana_scripts::canonical(&path);
            file.gone = false;
            file.path = path;
        }
        self.update_title(cx);
        cx.emit(QueryTabEvent::FileChanged);
        cx.notify();
    }

    /// Whether the tab's file still has the name Jnana gave it (`Query
    /// 3.sql`): the first ⌘S asks the user to confirm or change it.
    pub fn needs_name(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.auto_named)
    }

    /// Renames the tab's file in its folder to the name the user typed
    /// (Rename, or confirming the name on a first ⌘S) and follows it.
    /// Returns the old and new path, `None` when the name did not change
    /// (it counts as confirmed). `Err` is the message for the name dialog.
    /// The Scripts views are told; other tabs on the file are the caller's.
    pub fn rename_file(&mut self, typed: &str, cx: &mut Context<Self>) -> Result<Option<(PathBuf, PathBuf)>, String> {
        let Some(from) = self.file_path().map(Path::to_path_buf) else {
            return Err("This tab has no file to rename.".into());
        };
        if !from.exists() {
            // Its first write is still on the way: write it now, so there
            // is a file to rename.
            let body = self.sql(cx);
            if let SaveOutcome::Failed(reason) = self.write_file_now(&body, cx) {
                return Err(format!("Couldn’t save it: {reason}."));
            }
        }
        let to = jnana_scripts::rename_script(&from, typed)?;
        if let Some(file) = self.file.as_mut() {
            file.auto_named = false;
        }
        if to == from {
            return Ok(None);
        }
        self.set_file_path(to.clone(), cx);
        jnana_scripts::note_renamed(&from, &to, cx);
        Ok(Some((from, to)))
    }

    /// The tab's file went away (moved to the Trash): the tab keeps its
    /// text, tied to no file, and shows as unsaved (the dot) until ⌘S or
    /// Save all saves it anew. Autosave never writes it again, not even a
    /// table tab's script.
    pub fn detach_file(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file.take() else { return };
        file.saver.update(cx, |saver, cx| saver.discard(cx));
        jnana_scripts::forget_contents(&file.path);
        self.file_detached = true;
        self.update_title(cx);
        cx.emit(QueryTabEvent::FileChanged);
        cx.emit(QueryTabEvent::SaveStateChanged);
        cx.notify();
    }

    /// The file a first edit creates: a table tab's script (with its
    /// header), else a script in the connection's Jnana folder named after
    /// the name the user gave the tab, or `Query N.sql` (then `true`: Jnana
    /// chose the name, the first ⌘S asks to confirm it). `None` in "Ask
    /// where to save" mode (and without the Scripts model).
    fn new_file_target(&self, cx: &gpui_kit::App) -> Option<(PathBuf, Option<ScriptHeader>, bool)> {
        // A table tab has no editor, so nothing of it is saved (phase 22).
        if self.table.is_some() {
            return None;
        }
        // An agent's untitled tab (17l) is saved only where save_file says.
        if self.agent_untitled {
            return None;
        }
        let scripts = Scripts::try_global(cx)?;
        let scripts = scripts.read(cx);
        if scripts.save_new_mode() == SaveNewMode::Ask {
            return None;
        }
        let connection = self.connection(cx)?;
        Some(match &self.custom_title {
            Some(title) => (scripts.new_script_path(connection, title, cx), None, false),
            // "Query N.sql", or the next free number above N (a file from an
            // earlier session), never "Query 2 (2).sql".
            None => (scripts.new_auto_script_path(connection, self.number, cx), None, true),
        })
    }

    /// Makes the tab's first file (see [`Self::new_file_target`]).
    fn attach_new_file(&mut self, path: PathBuf, header: Option<ScriptHeader>, auto_named: bool, cx: &mut Context<Self>) {
        // The tab follows its file's number: a "Query 2" tab never sits on
        // "Query 4.sql".
        if auto_named && let Some(n) = auto_query_number(&path) {
            self.number = n;
        }
        self.attach_file(path, header, cx);
        if let Some(file) = self.file.as_mut() {
            file.auto_named = auto_named;
            // Nothing is on disk until its first write lands.
            file.on_disk = None;
        }
        // The title was made before it was known whose name the file has.
        self.update_title(cx);
    }

    /// After an edit: the file saves once typing pauses; the first edit
    /// creates it (see [`Self::new_file_target`]).
    pub(super) fn schedule_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.sql(cx);
        if self.file.is_some() {
            // A letter being composed isn't cut by the longest wait.
            let composing = self.composing(window, cx);
            if let Some(file) = &self.file {
                file.saver.update(cx, |saver, _| saver.set_composing(composing));
            }
        }
        if let Some(file) = &mut self.file {
            // Back at the text with the unread letters (Undo): it is that again.
            if file.unread_text.as_ref() == Some(&body) {
                file.unread = true;
            }
            // The file changed on disk meanwhile: nothing is written until
            // Reload or Keep mine (or the check finds the change was ours).
            if file.disk_change.is_some() || file.checking {
                return;
            }
            // Never written: the dot and the bar say so.
            if file.not_utf8.is_some() {
                cx.emit(QueryTabEvent::SaveStateChanged);
                return;
            }
            let text = file.text_of(&body);
            // Nothing to write where the file holds this text already (the
            // text Reload took): a write would only stand in the way of a
            // change made meanwhile.
            if file.holds(&text) && !file.saver.read(cx).is_dirty() {
                cx.emit(QueryTabEvent::SaveStateChanged);
                return;
            }
            if let Some(disk) = self.badly_read_over(&body) {
                self.ask_about(disk, cx);
                return;
            }
            if let Some(file) = &mut self.file {
                file.note_sent(&text);
                file.saver.update(cx, |saver, cx| saver.schedule(text, cx));
            }
            return;
        }
        // A trashed file is not recreated behind the user's back.
        if body.trim().is_empty() || self.file_detached {
            return;
        }
        let Some((path, header, auto_named)) = self.new_file_target(cx) else { return };
        let text = file_text(header.as_ref(), &body);
        self.attach_new_file(path, header, auto_named, cx);
        if let Some(file) = &mut self.file {
            file.note_sent(&text);
            file.saver.update(cx, |saver, cx| saver.save_now(text, cx));
        }
    }

    /// While the tab's text can't be kept in its file: the few words the
    /// status bar shows, and the whole sentence.
    pub fn not_saved(&self, cx: &gpui_kit::App) -> Option<(SharedString, SharedString)> {
        let Some(SaveState::Failed(reason)) = self.save_state(cx) else { return None };
        let whole = format!("Couldn’t save {}: {reason}.", self.file_display_name());
        Some((format!("Not saved: {reason}").into(), whole.into()))
    }

    /// Before the tab closes: writes what its file doesn't hold yet. `Some`
    /// with why it couldn't, so closing would lose it. A file changed on disk
    /// is never written over unasked.
    pub fn save_for_close(&mut self, cx: &mut Context<Self>) -> Option<NotWritten> {
        self.file.as_ref()?;
        if self.changed_on_disk() {
            return Some(if self.asks_about_disk() { NotWritten::ChangedOnDisk } else { NotWritten::BeingChecked });
        }
        // A file someone deleted isn't brought back by closing: the text is
        // asked about as a never-saved tab's is (`gone_with_text`).
        self.look_for_file(cx);
        if self.gone_with_text(cx) {
            return None;
        }
        if self.not_utf8_edited(cx) {
            return Some(NotWritten::NotUtf8);
        }
        if !self.is_unsaved(cx) {
            return None;
        }
        match self.save_now(cx) {
            SaveOutcome::Failed(_) if self.asks_about_disk() => Some(NotWritten::ChangedOnDisk),
            SaveOutcome::Failed(reason) => Some(NotWritten::Failed(reason)),
            _ => None,
        }
    }

    /// Whether the file changed on disk under unsaved edits, or is being
    /// checked for that.
    pub fn changed_on_disk(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.disk_change.is_some() || f.checking)
    }

    /// Whether the tab asks, Reload or Keep mine: the file did change.
    pub fn asks_about_disk(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.disk_change.is_some())
    }

    /// Restores a maximized output panel, which hides the editor and its
    /// bars.
    pub fn bring_file_bar_into_sight(&mut self, cx: &mut Context<Self>) {
        if self.panel == PanelSize::Maximized {
            self.panel = PanelSize::Normal;
            cx.notify();
        }
    }

    /// The text of a tab whose file doesn't hold it, for reopening it.
    pub fn unwritten_text(&self, cx: &gpui_kit::App) -> Option<String> {
        self.file.as_ref()?;
        self.is_unsaved(cx).then(|| self.sql(cx))
    }

    /// A reopened file tab takes back the text its file never got, and tries
    /// to save it again; where the file had changed on disk, it holds the text
    /// and asks (Reload or Keep mine) instead.
    pub fn restore_unwritten(&mut self, text: String, changed_on_disk: bool, window: &mut Window, cx: &mut Context<Self>) {
        let disk = self.sql(cx);
        // A draft kept by an earlier version may hold the byte order mark,
        // which a save writes by itself.
        let text = jnana_scripts::without_bom(&text).to_string();
        if let Some(file) = &mut self.file
            && changed_on_disk
            && disk != text
            && file.not_utf8.is_none()
        {
            // A kept text with the marks of a bad read, over a file that now
            // reads without them.
            file.unread = text.contains('\u{FFFD}') && !disk.contains('\u{FFFD}');
            file.disk_change = Some(disk);
        }
        self.editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        // Setting the text says no edit: the statements are this text's now.
        self.refresh_text_marks(cx);
        self.schedule_save(window, cx);
    }

    /// The file the tab shows, if it has one.
    pub fn file_path(&self) -> Option<&Path> {
        self.file.as_ref().map(|f| f.path.as_path())
    }

    /// The file's save state; `None` without a file.
    pub fn save_state(&self, cx: &gpui_kit::App) -> Option<SaveState> {
        self.file.as_ref().map(|f| f.saver.read(cx).state().clone())
    }

    /// Whether the tab shows the unsaved dot: a save is pending or failed,
    /// the file changed on disk under unsaved edits, the file was trashed,
    /// or the tab was never saved in "Ask where to save" mode.
    pub fn is_unsaved(&self, cx: &gpui_kit::App) -> bool {
        match &self.file {
            Some(f) => {
                let state = f.saver.read(cx).state();
                // A pending save of the text the file already holds (an
                // edit undone, the typo taken out again) leaves nothing
                // unsaved.
                // Not while a write is on its way: the file is about to hold
                // something else.
                let back_to_disk = *state == SaveState::Pending && !f.saver.read(cx).is_writing() && f.holds(&f.text_of(&self.sql(cx)));
                f.disk_change.is_some() || f.checking || self.not_utf8_edited(cx) || self.gone_with_text(cx) ||(crate::file::is_unsaved(state) && !back_to_disk)
            }
            // A trashed script, or an edited tab that waits for its first
            // ⌘S in "Ask where to save" mode.
            None => (self.file_detached && !self.sql(cx).trim().is_empty()) || self.needs_location(cx),
        }
    }

    /// Whether edits in this tab can't reach its file as things stand: it
    /// changed on disk under them (or is being checked), or saving failed.
    /// Closing the tab's connection says they are lost.
    pub fn edits_unsavable(&self, cx: &gpui_kit::App) -> bool {
        self.not_utf8_edited(cx)
            || self
                .file
                .as_ref()
                .is_some_and(|f| f.disk_change.is_some() || f.checking || matches!(f.saver.read(cx).state(), SaveState::Failed(_)))
    }

    /// Whether the tab's file isn't UTF-8 text: read and run, never written.
    pub fn not_utf8(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.not_utf8.is_some())
    }

    /// Whether `sql` may not be sent: it holds letters that couldn't be read
    /// from the tab's file. (In a UTF-8 file that sign is the user's own.)
    pub fn unreadable(&self, sql: &str) -> bool {
        self.has_unread_letters() && sql.contains('\u{FFFD}')
    }

    /// Whether the tab's text came from a read that lost letters: until
    /// Reload or Keep mine, also where the file reads well by now.
    pub(super) fn has_unread_letters(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.unread)
    }

    /// Whether another program deleted the tab's file or moved it away.
    pub fn file_gone(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.gone)
    }

    /// The file behind the tab, by the one spelling two tabs of it share.
    pub fn real_path(&self) -> Option<&Path> {
        self.file.as_ref().map(|f| f.real.as_path())
    }

    /// Jnana wrote a line of its own into `before` (a query's name): on a
    /// file that is never written it is not text the user typed.
    pub(super) fn jnana_wrote(&mut self, before: &str, cx: &gpui_kit::App) {
        let now = self.sql(cx);
        if let Some(file) = &mut self.file
            && file.not_utf8.as_deref() == Some(before)
        {
            file.not_utf8 = Some(now);
        }
    }

    fn not_utf8_edited(&self, cx: &gpui_kit::App) -> bool {
        self.file.as_ref().is_some_and(|f| f.not_utf8.as_ref().is_some_and(|read| *read != self.sql(cx)))
    }

    /// Whether the tab holds text its file may not take, kept as a draft:
    /// the file changed on disk under it, isn't UTF-8, or is gone.
    pub fn holds_text(&self, cx: &gpui_kit::App) -> bool {
        self.changed_on_disk() || self.not_utf8_edited(cx) || self.gone_with_text(cx)
    }

    /// Whether the tab has text and its file was deleted or moved away by
    /// another program: the text is then nowhere else.
    pub fn gone_with_text(&self, cx: &gpui_kit::App) -> bool {
        self.file_gone() && !self.sql(cx).trim().is_empty()
    }

    /// Whether another program deleted the file, looked for now: Jnana then
    /// writes nothing of its own into the text (a query's name), which would
    /// bring the file back.
    pub(super) fn deleted_under_it(&mut self, cx: &mut Context<Self>) -> bool {
        self.look_for_file(cx);
        self.file_gone()
    }

    /// Notices a file gone before the watcher has said so.
    fn look_for_file(&mut self, cx: &mut Context<Self>) {
        let Some(file) = &mut self.file else { return };
        // Not one whose first write is still to come.
        if !file.gone && file.on_disk.is_some() && !file.saver.read(cx).is_dirty() && !file.path.exists() {
            file.gone = true;
            cx.emit(QueryTabEvent::SaveStateChanged);
            cx.notify();
        }
    }

    /// A tab in "Ask where to save" mode with text that was never saved: ⌘S
    /// (and closing) asks where.
    pub fn needs_location(&self, cx: &gpui_kit::App) -> bool {
        self.file.is_none()
            && self.table.is_none()
            && (self.agent_untitled || Scripts::try_global(cx).is_some_and(|s| s.read(cx).save_new_mode() == SaveNewMode::Ask))
            && !self.sql(cx).trim().is_empty()
    }

    /// Writes the tab's text now, skipping the autosave's pause (⌘S, Save
    /// all, quitting). A tab without a file gets one as a first edit would;
    /// in Ask mode it needs a location first.
    pub fn save_now(&mut self, cx: &mut Context<Self>) -> SaveOutcome {
        let body = self.sql(cx);
        if self.file.is_none() {
            if self.needs_location(cx) {
                return SaveOutcome::NeedsLocation;
            }
            if body.trim().is_empty() {
                return SaveOutcome::NothingToSave;
            }
            let Some((path, header, auto_named)) = self.new_file_target(cx) else { return SaveOutcome::NothingToSave };
            self.attach_new_file(path, header, auto_named, cx);
        } else if {
            // ⌘S writes a deleted file again, noticed by the watcher or not.
            self.look_for_file(cx);
            !self.reread_encoding() && !self.is_unsaved(cx)
        } {
            self.clear_agent_tint(cx);
            return SaveOutcome::NothingToSave;
        }
        if self.not_utf8() {
            return SaveOutcome::Failed(jnana_scripts::NOT_UTF8.into());
        }
        // Never over a version someone else wrote, whether or not the watcher
        // has said so.
        if let Some(disk) = self.badly_read_over(&body).or_else(|| self.foreign_version(&body, cx)) {
            self.ask_about(disk, cx);
            return SaveOutcome::Failed("it changed on disk".into());
        }
        let outcome = self.write_file_now(&body, cx);
        if outcome == SaveOutcome::Saved {
            self.clear_agent_tint(cx);
        }
        outcome
    }

    /// Saves the tab to `path` (⌘⇧S, or ⌘S once a location was chosen) and
    /// makes it the tab's file.
    pub fn save_as(&mut self, path: PathBuf, cx: &mut Context<Self>) -> SaveOutcome {
        let body = self.sql(cx);
        let header = self.file.as_ref().and_then(|f| f.header.clone());
        // A copy keeps the file's byte order mark.
        let text = self.file.as_ref().map_or_else(|| body.clone(), |f| f.text_of(&body));
        match jnana_scripts::write_script(&path, &text) {
            Ok(()) => {
                // The Scripts tree lists it at once, even in a folder that
                // did not exist until now.
                jnana_scripts::note_written(&path, cx);
                self.attach_file(path, header, cx);
                self.clear_agent_tint(cx);
                SaveOutcome::Saved
            }
            Err(e) => SaveOutcome::Failed(describe_io_error(&e)),
        }
    }

    /// A file marked as not UTF-8 is read again (a save may have met another
    /// program in the middle of a letter). `true`: it reads now, and what
    /// was typed meanwhile has reached no file.
    fn reread_encoding(&mut self) -> bool {
        let Some(file) = self.file.as_mut() else { return false };
        if file.not_utf8.is_none() || jnana_scripts::not_utf8(&file.path) {
            return false;
        }
        file.not_utf8 = None;
        true
    }

    /// Writes the editor's text to the tab's file on the spot.
    fn write_file_now(&mut self, body: &str, cx: &mut Context<Self>) -> SaveOutcome {
        let Some(file) = self.file.as_mut() else { return SaveOutcome::NothingToSave };
        // Re-encoded since it was read: nothing is written, nor handed to the
        // saver.
        if jnana_scripts::not_utf8(&file.path) {
            file.not_utf8.get_or_insert_with(String::new);
            cx.notify();
            return SaveOutcome::Failed(jnana_scripts::NOT_UTF8.into());
        }
        let text = file.text_of(body);
        file.disk_change = None;
        file.changed_again = false;
        file.reload_failed = None;
        file.checking = false;
        file.note_sent(&text);
        // Through the saver, so that a write still under way can't land after.
        let outcome = match file.saver.update(cx, |saver, cx| saver.write_through(&text, cx)) {
            Ok(()) => {
                file.note_saved();
                file.gone = false;
                // The file holds this text as it stands.
                file.unread = false;
                file.unread_text = None;
                let path = file.path.clone();
                jnana_scripts::note_written(&path, cx);
                SaveOutcome::Saved
            }
            Err(e) => {
                // The autosaver tries once more and keeps the text for Retry;
                // its failure shows the "Couldn't save" bar.
                file.saver.update(cx, |saver, cx| saver.save_now(text, cx));
                SaveOutcome::Failed(describe_io_error(&e))
            }
        };
        cx.emit(QueryTabEvent::SaveStateChanged);
        cx.notify();
        outcome
    }

    /// A write of `text` landed: the file is looked at once more. While the
    /// write was on its way the text before it still counted as the tab's
    /// own, so a report of another program putting that text back was turned
    /// down. Read off the window's thread: a share that drops must not freeze
    /// it.
    fn compare_with_file(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(path) = self.file.as_ref().map(|f| f.path.clone()) else { return };
        cx.spawn(async move |this, cx| {
            let read_path = path.clone();
            let read = cx.background_executor().spawn(async move { std::fs::read(read_path) }).await;
            // A file gone since is the watcher's to say.
            let Ok(bytes) = read else { return };
            if bytes == text.as_bytes() {
                return;
            }
            _ = this.update(cx, |this, cx| {
                // Saved again, saving, or another file by now: the newer write
                // looks for itself.
                let newest = this.file.as_ref().is_some_and(|f| f.path == path && f.holds(&text) && !f.saver.read(cx).is_writing());
                if newest {
                    // What the file holds is read there, not taken from the report.
                    this.on_disk_change(DiskChange::Changed(String::new()), cx);
                }
            });
        })
        .detach();
    }

    /// The watcher saw the file change. What it holds now decides: nothing to
    /// do for the tab's own, a quiet reload over saved text, and the bar asks
    /// over text not yet saved.
    pub(super) fn on_disk_change(&mut self, change: DiskChange, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut() else { return };
        let gone = matches!(change, DiskChange::Removed);
        if file.gone != gone {
            file.gone = gone;
            cx.emit(QueryTabEvent::SaveStateChanged);
            cx.notify();
        }
        if gone {
            // Deleted or moved away: the next edit writes it again.
            return;
        }
        // Another report: what the last Reload met is past.
        if file.reload_failed.take().is_some() {
            cx.notify();
        }
        // What the file holds now decides, not what the event carried: the
        // event may be late, in any order, about a write of this tab's own.
        let Ok(bytes) = std::fs::read(&file.path) else { return };
        let body = body_of(&file.header, String::from_utf8_lossy(&bytes).into_owned());
        if body == self.editor.read(cx).value().to_string() {
            file.bom = jnana_scripts::has_bom(&file.path);
            if !jnana_scripts::not_utf8(&file.path) {
                file.not_utf8 = None;
                // The file holds this very text.
                file.unread = false;
            }
            // The tab holds this version: writing over it loses nothing.
            file.saver.update(cx, |saver, _| saver.holds(&bytes));
            // Nothing left to ask: the bar goes.
            if file.disk_change.take().is_some() {
                file.changed_again = false;
                let text = file.text_of(&body);
                file.note_sent(&text);
                file.note_saved();
                cx.emit(QueryTabEvent::SaveStateChanged);
                cx.notify();
            }
            return;
        }
        // What this tab last read or wrote: nothing happened to it. A bar
        // already up takes it as the version it asks about.
        if file.disk_change.is_none() && file.saver.read(cx).is_own(&bytes) {
            return;
        }
        // A check is under way: it reads the file itself when it ends.
        if file.checking {
            return;
        }
        // Text typed over a file that isn't written waits in no saver: it
        // must not be taken for none and reloaded over.
        let typed = file.not_utf8.as_ref().is_some_and(|read| *read != self.editor.read(cx).value().as_ref());
        // Every reported change is looked at again: it may read as UTF-8 now.
        file.not_utf8 = file.not_utf8.take().filter(|_| jnana_scripts::not_utf8(&file.path));
        if file.disk_change.is_none() && typed {
            self.ask_about(body, cx);
            return;
        }
        // The bar already asks: it offers the file's latest text.
        if file.disk_change.is_some() {
            file.disk_change = Some(body);
            cx.notify();
            return;
        }
        if file.saver.read(cx).is_dirty() {
            // Edits are waiting to be saved, or a write of ours is on its
            // way: the watcher may have read the file between our writes
            // (it remembers only the latest). Hold the writes, let the one
            // in flight land, then look at the file itself.
            if !file.checking {
                file.checking = true;
                file.saver.update(cx, |saver, cx| saver.discard(cx));
                self.check_disk_after_writes(cx);
            }
            return;
        }
        // The tab's text is saved: it takes the file's, whatever that was
        // before, and Undo gives the saved one back.
        self.reload_with(body, cx);
    }

    /// After a change reported under unsaved edits: once the tab's write in
    /// flight (if any) has landed, reads the file. What the tab last read or
    /// wrote, or its current text, means the change was its own: the held
    /// edits are saved as usual. Anything else, an earlier text of the tab's
    /// too, was written elsewhere: the bar asks, Reload or Keep mine.
    fn check_disk_after_writes(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // At most ~5 s for a write to land; then decide on what is there.
            for _ in 0..100 {
                let settled = this
                    .update(cx, |this, cx| this.file.as_ref().is_none_or(|f| !f.saver.read(cx).is_dirty()))
                    .unwrap_or(true);
                if settled {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            }
            let Ok(Some(path)) = this.update(cx, |this, _| this.file.as_ref().map(|f| f.path.clone())) else { return };
            let read = cx.background_executor().spawn(async move { std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()) }).await;
            _ = this.update(cx, |this, cx| this.finish_disk_check(read.ok(), cx));
        })
        .detach();
    }

    fn finish_disk_check(&mut self, disk: Option<String>, cx: &mut Context<Self>) {
        let current = self.sql(cx);
        let Some(file) = self.file.as_mut() else { return };
        if !file.checking {
            return;
        }
        file.checking = false;
        // Ours: what this tab last read or wrote, or its text as it is. An
        // earlier text of its own, put back, is not.
        let ours = |file: &ScriptFile, text: &str| {
            let body = body_of(&file.header, text.to_string());
            (file.saver.read(cx).is_own(text.as_bytes()) || body == current).then_some(()).ok_or(body)
        };
        match disk.as_deref().map(|text| ours(file, text)) {
            // Gone, or ours: the held edits are saved as usual.
            None | Some(Ok(())) => {
                if let Some(text) = &disk {
                    file.saver.update(cx, |saver, _| saver.holds(text.as_bytes()));
                }
                let text = file.text_of(&current);
                if disk.as_deref() != Some(text.as_str()) {
                    file.note_sent(&text);
                    file.saver.update(cx, |saver, cx| saver.schedule(text, cx));
                }
                cx.emit(QueryTabEvent::SaveStateChanged);
                cx.notify();
            }
            Some(Err(body)) => {
                log::warn!(
                    "scripts: {} changed on disk under unsaved edits ({} bytes there, {} in the tab)",
                    file.path.display(),
                    body.len(),
                    current.len(),
                );
                file.disk_change = Some(body);
                cx.emit(QueryTabEvent::SaveStateChanged);
                cx.notify();
            }
        }
    }

    /// Replaces the editor's text with the file's (Reload, or a quiet
    /// reload), keeping the cursor where it was as far as the text allows.
    fn reload_with(&mut self, body: String, cx: &mut Context<Self>) {
        self.take_file_text(body, false, cx);
    }

    /// One undoable step, asked for or quiet: Undo brings the text before it
    /// back, which is then the user's own edit. `asked`: the user chose
    /// Reload, which counts as theirs.
    fn take_file_text(&mut self, body: String, asked: bool, cx: &mut Context<Self>) {
        let window = self.window_handle;
        // The text a quiet reload was judged for: it runs only a little later.
        let judged = self.sql(cx);
        cx.spawn(async move |this, cx| {
            // A quiet reload waits for a composition (IME, a dead accent) to
            // end.
            while !asked {
                let composing = cx.update_window(window, |_, window, cx| this.update(cx, |this, cx| this.composing(window, cx)));
                if !matches!(composing, Ok(Ok(true))) {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            }
            _ = cx.update_window(window, |_, window, cx| {
                _ = this.update(cx, |this, cx| {
                    if !asked && this.typed_since_judged(&judged, &body, cx) {
                        return;
                    }
                    let before = this.sql(cx);
                    let body_text = body.clone();
                    let cursor = this.editor.read(cx).cursor().min(body.len());
                    let cursor = (0..=cursor).rev().find(|i| body.is_char_boundary(*i)).unwrap_or(0);
                    // A quiet reload's change is nobody's typing.
                    if !asked {
                        this.written_text = Some(body_text.clone());
                    }
                    this.editor.update(cx, |editor, cx| {
                        editor.replace_all(body, window, cx);
                        editor.set_selected_range(cursor..cursor, cx);
                    });
                    if let Some(file) = this.file.as_mut() {
                        file.disk_change = None;
                        file.changed_again = false;
                        file.reload_failed = None;
                        file.checking = false;
                        file.bom = jnana_scripts::has_bom(&file.path);
                        let text = file.text_of(&body_text);
                        file.note_sent(&text);
                        file.note_saved();
                        file.saver.update(cx, |saver, cx| saver.discard(cx));
                        file.not_utf8 = jnana_scripts::not_utf8(&file.path).then(|| body_text.clone());
                        // A good text has no unread letters. Undo to the one
                        // that had them marks it again (`schedule_save`).
                        if file.unread && file.not_utf8.is_none() {
                            file.unread_text = Some(before);
                        }
                        file.unread = file.not_utf8.is_some();
                        // The next write compares with what was taken.
                        if let Ok(bytes) = std::fs::read(&file.path)
                            && body_of(&file.header, String::from_utf8_lossy(&bytes).into_owned()) == body_text
                        {
                            file.saver.update(cx, |saver, _| saver.holds(&bytes));
                        }
                    }
                    this.ran_range.clear(cx);
                    this.file_marks = false;
                    this.update_title(cx);
                    this.refresh_text_marks(cx);
                    cx.emit(QueryTabEvent::SaveStateChanged);
                });
            });
        })
        .detach();
    }

    /// Whether the tab no longer stands as it did when `body` was to be taken
    /// quietly: something waits to be saved, or the text is neither the one
    /// judged nor a saved one. The bar then asks about `body`.
    fn typed_since_judged(&mut self, judged: &str, body: &str, cx: &mut Context<Self>) -> bool {
        let current = self.sql(cx);
        let Some(file) = &mut self.file else { return true };
        // A check under way reads the file itself; a bar up takes the newest.
        if file.checking {
            return true;
        }
        if file.disk_change.is_some() {
            file.disk_change = Some(body.to_string());
            cx.notify();
            return true;
        }
        let saved = current == judged || current == body || file.holds(&file.text_of(&current));
        if saved && !file.saver.read(cx).is_dirty() {
            return false;
        }
        self.ask_about(body.to_string(), cx);
        true
    }

    /// Reload: what the file holds as it is pressed replaces the tab's text;
    /// Undo brings that back. A file that can't be read then is said on the
    /// bar, and the tab keeps its text.
    fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut().filter(|f| f.disk_change.is_some()) else { return };
        match std::fs::read(&file.path) {
            Ok(bytes) => {
                let body = body_of(&file.header, String::from_utf8_lossy(&bytes).into_owned());
                self.take_file_text(body, true, cx);
            }
            Err(e) => {
                let name = file.file_name().unwrap_or_default();
                let said = if e.kind() == std::io::ErrorKind::NotFound {
                    format!("{name} was deleted or moved. Your text is kept.")
                } else {
                    format!("Couldn\u{2019}t read {name}: {}. Your text is kept.", describe_io_error(&e))
                };
                file.reload_failed = Some(said.into());
                cx.notify();
            }
        }
    }

    /// What the file held when the tab last asked about it: the version an
    /// answer is about. `None`: it asks nothing.
    pub fn disk_version(&self) -> Option<&str> {
        self.file.as_ref().filter(|f| f.not_utf8.is_none())?.disk_change.as_deref()
    }

    /// Keep mine: the tab's text goes to the file now, over the version the
    /// bar asks about.
    pub fn keep_mine(&mut self, cx: &mut Context<Self>) {
        if let Some(about) = self.disk_version().map(str::to_string) {
            self.replace_version(&about, cx);
        }
    }

    /// Writes the tab's text over `about`. The file is read first: where it
    /// holds something else that Jnana didn't write (the watcher hasn't said
    /// so yet, or never will), nothing is written, the tab asks about that
    /// version instead and this is `false`. A file gone is written again.
    pub fn replace_version(&mut self, about: &str, cx: &mut Context<Self>) -> bool {
        let body = self.sql(cx);
        if let Some(file) = self.file.as_mut()
            && jnana_scripts::not_utf8(&file.path)
        {
            // The bar says why nothing is written.
            file.not_utf8.get_or_insert_with(String::new);
            cx.notify();
            return true;
        }
        if let Some(disk) = self.foreign_version(&body, cx).filter(|disk| disk != about)
            && let Some(file) = self.file.as_mut()
        {
            file.disk_change = Some(disk);
            file.changed_again = true;
            cx.notify();
            return false;
        }
        self.write_file_now(&body, cx);
        // The bar goes whatever the write did (a failure shows its own).
        if let Some(file) = self.file.as_mut() {
            file.disk_change = None;
        }
        cx.emit(QueryTabEvent::SaveStateChanged);
        cx.notify();
        true
    }

    /// What the file holds where someone else wrote it: neither what Jnana
    /// last read or wrote nor the tab's text (`body`).
    fn foreign_version(&self, body: &str, cx: &gpui_kit::App) -> Option<String> {
        let file = self.file.as_ref()?;
        let bytes = std::fs::read(&file.path).ok()?;
        // This tab's own, not another tab's of the same file.
        if file.saver.read(cx).is_own(&bytes) {
            return None;
        }
        Some(body_of(&file.header, String::from_utf8_lossy(&bytes).into_owned())).filter(|disk| disk != body)
    }

    /// What the file holds where `body` has the marks of a bad read (Undo
    /// after Reload brought them back) and the file reads without them: those
    /// marks are written only where the user says so.
    fn badly_read_over(&self, body: &str) -> Option<String> {
        let file = self.file.as_ref().filter(|f| f.unread && body.contains('\u{FFFD}'))?;
        let text = std::fs::read_to_string(&file.path).ok()?;
        (!text.contains('\u{FFFD}')).then(|| body_of(&file.header, text))
    }

    /// Reads the file now, before leaving it: where someone else wrote it
    /// under unsaved edits and nothing has said so, the tab asks from here
    /// on, as if the watcher had.
    pub fn check_disk_now(&mut self, cx: &mut Context<Self>) {
        self.look_for_file(cx);
        if self.changed_on_disk() || self.not_utf8() || !self.is_unsaved(cx) {
            return;
        }
        let body = self.sql(cx);
        if let Some(disk) = self.foreign_version(&body, cx) {
            self.ask_about(disk, cx);
        }
    }

    /// Another tab wrote this tab's file (the same file under another
    /// connection): for this tab it is a change made elsewhere, though the
    /// watcher takes it for Jnana's own.
    pub fn written_by_another_tab(&mut self, cx: &mut Context<Self>) {
        let current = self.sql(cx);
        let Some(file) = self.file.as_mut() else { return };
        let Ok(bytes) = std::fs::read(&file.path) else { return };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        // Only what this tab holds or last wrote is its own: a text it had
        // once, written back by the other tab, is a change like any.
        if file.last_wrote(&text) {
            return;
        }
        let body = body_of(&file.header, text);
        if body == current {
            file.saver.update(cx, |saver, _| saver.holds(&bytes));
        } else if file.disk_change.is_some() {
            file.disk_change = Some(body);
            cx.notify();
        } else if file.checking || file.saver.read(cx).is_dirty() || file.not_utf8.as_ref().is_some_and(|read| *read != current) {
            file.checking = false;
            self.ask_about(body, cx);
        } else {
            self.reload_with(body, cx);
        }
    }

    /// The bar asks about `disk`; nothing more is written until answered.
    fn ask_about(&mut self, disk: String, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut() else { return };
        file.disk_change = Some(disk);
        file.reload_failed = None;
        file.saver.update(cx, |saver, cx| saver.discard(cx));
        cx.emit(QueryTabEvent::SaveStateChanged);
        cx.notify();
    }

    /// The saver read `found` where it expected Jnana's own text, and wrote
    /// nothing.
    fn on_write_refused(&mut self, found: String, cx: &mut Context<Self>) {
        let current = self.sql(cx);
        let Some(file) = self.file.as_mut() else { return };
        let disk = body_of(&file.header, found.clone());
        if jnana_scripts::not_utf8(&file.path) {
            file.not_utf8.get_or_insert_with(String::new);
            file.saver.update(cx, |saver, cx| saver.discard(cx));
            cx.notify();
            return;
        }
        if disk != current && !file.checking {
            self.ask_about(disk, cx);
            return;
        }
        // The tab's own text already (a check under way reads the file
        // itself).
        if disk == current {
            file.saver.update(cx, |saver, _| saver.holds(found.as_bytes()));
        }
        file.saver.update(cx, |saver, cx| saver.discard(cx));
    }

    fn retry_save(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = &self.file {
            file.saver.update(cx, |saver, cx| saver.retry(cx));
        }
    }

    /// The file as the bars name it.
    pub(super) fn file_display_name(&self) -> SharedString {
        self.file.as_ref().and_then(|file| file.file_name()).unwrap_or_default()
    }

    /// The bars over the editor: a failed save, then a change on disk.
    pub(super) fn render_file_bars(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(file) = &self.file else { return Vec::new() };
        let theme = cx.theme().clone();
        let name = self.file_display_name();
        let dark = theme.is_dark();
        let bar = |id: &'static str, tint: gpui_kit::Hsla| {
            h_flex()
                .id(id)
                .flex_none()
                .w_full()
                .h(rems(2.2667))
                .pl_3()
                .pr_1p5()
                .gap_2()
                .justify_between()
                .text_size(rems(0.8))
                .text_color(theme.foreground)
                .bg(tint)
                .border_b_1()
                .border_color(theme.border)
        };
        let mut bars = Vec::new();
        if let SaveState::Failed(reason) = file.saver.read(cx).state() {
            let message = SharedString::from(format!("Couldn’t save {name}: {reason}."));
            bars.push(
                bar("save-failed", theme.danger.opacity(if dark { 0.12 } else { 0.08 }))
                    .role(gpui_kit::Role::Alert)
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(Icon::new(IconName::CircleAlert).small().text_color(theme.danger))
                            // Title as an ErrorNote's is.
                            .child(div().truncate().text_xs().font_weight(gpui_kit::FontWeight::MEDIUM).text_color(theme.danger).child(message)),
                    )
                    .child(
                        Button::new("save-retry")
                            .outline()
                            .xsmall()
                            .label("Try again")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_save(cx))),
                    )
                    .into_any_element(),
            );
        }
        let not_utf8 = file.not_utf8.is_some();
        if not_utf8 {
            bars.push(
                bar("not-utf8", theme.warning.opacity(if dark { 0.12 } else { 0.09 }))
                    .role(gpui_kit::Role::Status)
                    .h_auto()
                    .min_h(rems(2.2667))
                    .py_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(Icon::new(IconName::TriangleAlert).small().text_color(theme.warning))
                            .child(div().min_w_0().child("This file isn\u{2019}t UTF-8 text. Jnana can\u{2019}t save it without damaging its letters. A copy from Save as\u{2026} can\u{2019}t bring back the ones shown as \u{FFFD}: keep this file.")),
                    )
                    .child(
                        Button::new("not-utf8-save-as")
                            .outline()
                            .small()
                            .label("Save as\u{2026}")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(jnana_ui::actions::SaveScriptAs), cx)),
                    )
                    .into_any_element(),
            );
        }
        if file.disk_change.is_some() {
            // Said again where a Keep mine found another version and wrote
            // nothing.
            let again = if file.changed_again { " again" } else { "" };
            let message = file.reload_failed.clone().unwrap_or_else(|| format!("{name} changed on disk{again}.").into());
            bars.push(
                bar("disk-changed", theme.warning.opacity(if dark { 0.12 } else { 0.09 }))
                    .role(gpui_kit::Role::Status)
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(Icon::new(IconName::TriangleAlert).small().text_color(theme.warning))
                            .child(div().truncate().child(message)),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1p5()
                            .child(
                                Button::new("disk-reload")
                                    .outline()
                                    .small()
                                    .label("Reload")
                                    .on_click(cx.listener(|this, _, _, cx| this.reload_from_disk(cx))),
                            )
                            // Nothing of the tab's can be written to it.
                            .children((!not_utf8).then(|| {
                                Button::new("disk-keep")
                                    .ghost()
                                    .small()
                                    .label("Keep mine")
                                    .on_click(cx.listener(|this, _, _, cx| this.keep_mine(cx)))
                            })),
                    )
                    .into_any_element(),
            );
        }
        bars
    }
}

/// A file's text as the editor holds it: without its byte order mark, and
/// without the header line of a tab that writes one.
fn body_of(header: &Option<ScriptHeader>, text: String) -> String {
    let unmarked = jnana_scripts::without_bom(&text);
    match (header, jnana_scripts::parse_header(unmarked)) {
        (Some(_), Some((_, body))) => body.to_string(),
        _ if unmarked.len() < text.len() => unmarked.to_string(),
        _ => text,
    }
}

/// N of a file Jnana named "Query N.sql".
fn auto_query_number(path: &Path) -> Option<usize> {
    path.file_stem()?.to_str()?.strip_prefix("Query ")?.parse().ok()
}

#[cfg(test)]
mod auto_name_tests {
    use super::*;

    #[test]
    fn the_tab_takes_its_file_s_number() {
        assert_eq!(auto_query_number(Path::new("/j/Query 4.sql")), Some(4));
        assert_eq!(auto_query_number(Path::new("/j/Query 2 (2).sql")), None);
        assert_eq!(auto_query_number(Path::new("/j/refunds.sql")), None);
    }
}
