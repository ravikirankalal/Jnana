//! Keeping a tab's text safe while Jnana runs: a pause after it changes, an
//! untitled tab's text, or a file tab's that its file may not take, is
//! written as a draft, away from the window's thread, and the session names
//! it, so a crash brings it back. Nothing is asked and no
//! script is made (in "Ask where to save" mode, and in an agent's untitled
//! tab, nothing else saves it). A tab has one write on the way at a time, so
//! an older text never lands over a newer one.
//!
//! Not here: the drafts on closing a connection or quitting and their
//! restore (`restore_ui.rs`), their files (`restore.rs`), autosave to a
//! script (the query tab).

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, Entity};
use jnana_query::QueryTab;
use jnana_scripts::Autosaver;

use super::Workspace;
use crate::restore;

/// How long after a draft couldn't be written (a full disk) it is tried again.
const RETRY: Duration = Duration::from_secs(30);

impl Workspace {
    /// Follows `tab`'s editor, to keep its draft.
    pub(super) fn watch_draft(&mut self, tab: &Entity<QueryTab>, cx: &mut Context<Self>) {
        let editor = tab.read(cx).editor().clone();
        let tab = tab.downgrade();
        cx.observe(&editor, move |this, _, cx| {
            if let Some(tab) = tab.upgrade() {
                this.draft_soon(&tab, cx);
            }
        })
        .detach();
    }

    /// Writes `tab`'s draft after the autosave pause, unless that is already
    /// due or on its way.
    pub(super) fn draft_soon(&mut self, tab: &Entity<QueryTab>, cx: &mut Context<Self>) {
        self.draft_after(tab, Autosaver::DELAY, cx);
    }

    /// [`Self::draft_soon`], after `wait`.
    fn draft_after(&mut self, tab: &Entity<QueryTab>, wait: Duration, cx: &mut Context<Self>) {
        let t = tab.read(cx);
        if t.is_table_tab() || (t.file_path().is_some() && !t.holds_text(cx)) {
            return;
        }
        // One wait at a time for a tab: typing on never puts it off.
        let id = tab.entity_id();
        if !self.drafts_due.insert(id) {
            return;
        }
        let pause = cx.background_executor().timer(wait);
        let tab = tab.downgrade();
        cx.spawn(async move |this, cx| {
            pause.await;
            let _ = this.update(cx, |this, cx| match tab.upgrade() {
                Some(tab) => this.keep_draft(&tab, cx),
                None => _ = this.drafts_due.remove(&id),
            });
        })
        .detach();
    }

    /// Writes `tab`'s draft as its text is now.
    fn keep_draft(&mut self, tab: &Entity<QueryTab>, cx: &mut Context<Self>) {
        let key = tab.entity_id();
        // Quitting writes the drafts itself.
        let Some((connection, _)) = self.conns.locate(tab).filter(|_| !self.leaving) else {
            self.drafts_due.remove(&key);
            return;
        };
        let t = tab.read(cx);
        // A file tab's text is drafted, with its file, while the file may not
        // take it.
        let held = t.file_path().filter(|_| t.holds_text(cx)).map(Path::to_path_buf);
        let before = self.leave_drafts.get(&key).cloned();
        let text = t.sql(cx);
        if t.is_table_tab() || (held.is_none() && (t.file_path().is_some() || text.trim().is_empty())) {
            self.drafts_due.remove(&key);
            // A file tab's draft goes once its file has the text
            // (`drop_held_draft`).
            let file_s = |path: &PathBuf| t.file_path().is_some() && restore::drafts::file(path).is_some();
            if let Some(before) = before.filter(|path| !file_s(path)) {
                self.leave_drafts.remove(&key);
                if self.persist_session(cx) {
                    restore::drafts::remove(&before, cx);
                }
            }
            return;
        }
        let name = t.custom_title().map(|n| n.to_string());
        let number = t.number();
        let dir = restore::drafts::dir(connection, cx);
        let writing = cx.background_spawn({
            let (text, before) = (text.clone(), before.clone());
            async move {
                let kept = |path: &PathBuf| std::fs::read_to_string(path).is_ok_and(|on_disk| on_disk == text) && restore::drafts::name(path) == name && restore::drafts::file(path) == held;
                if before.as_ref().is_some_and(kept) {
                    return std::io::Result::Ok(None);
                }
                let path = restore::drafts::write_in(&dir, &text, name.as_deref(), Some(number))?;
                if let Some(file) = &held {
                    restore::drafts::set_file(&path, file).inspect_err(|_| _ = std::fs::remove_file(&path))?;
                }
                std::io::Result::Ok(Some(path))
            }
        });
        let tab = tab.downgrade();
        cx.spawn(async move |this, cx| {
            let written: std::io::Result<Option<PathBuf>> = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.drafts_due.remove(&key);
                let tab = tab.upgrade();
                match written {
                    Ok(Some(path)) => this.take_draft(tab.as_ref(), before, path, cx),
                    Ok(None) => {}
                    Err(e) => {
                        log::warn!("couldn’t keep an untitled tab’s text: {e}");
                        if let Some(tab) = tab {
                            this.draft_after(&tab, RETRY, cx);
                        }
                        return;
                    }
                }
                // Typed on while it was written.
                if let Some(tab) = tab
                    && tab.read(cx).sql(cx) != text
                {
                    this.draft_soon(&tab, cx);
                }
            });
        })
        .detach();
    }

    /// Makes the draft just written at `path` the tab's. The older one
    /// (`before`) goes only once the session names the new one. The new one
    /// goes instead when the tab went, got a file or was given another draft
    /// meanwhile.
    fn take_draft(&mut self, tab: Option<&Entity<QueryTab>>, before: Option<PathBuf>, path: PathBuf, cx: &mut Context<Self>) {
        let current = tab.filter(|tab| {
            !self.leaving
                && self.conns.locate(tab).is_some()
                && (tab.read(cx).file_path().is_none() || tab.read(cx).holds_text(cx))
                && self.leave_drafts.get(&tab.entity_id()) == before.as_ref()
        });
        let Some(tab) = current else {
            restore::drafts::remove(&path, cx);
            return;
        };
        self.leave_drafts.insert(tab.entity_id(), path);
        if self.persist_session(cx)
            && let Some(before) = before
        {
            restore::drafts::remove(&before, cx);
        }
    }
}
