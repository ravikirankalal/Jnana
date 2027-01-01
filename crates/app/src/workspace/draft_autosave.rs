//! Keeping an untitled tab's text safe while Jnana runs: a pause after it
//! changes, it is written as a draft and the session names it, so a crash
//! brings it back. Nothing is asked and no script is made (in "Ask where to
//! save" mode, and in an agent's untitled tab, nothing else saves it).
//!
//! Not here: the drafts on closing a connection or quitting and their
//! restore (`restore_ui.rs`), their files (`restore.rs`), autosave to a
//! script (the query tab).

use gpui_kit::{Context, Entity};
use jnana_query::QueryTab;
use jnana_scripts::Autosaver;

use super::Workspace;
use crate::restore;

impl Workspace {
    /// Follows `tab`'s editor, to keep its draft.
    pub(super) fn watch_draft(&mut self, tab: &Entity<QueryTab>, cx: &mut Context<Self>) {
        let editor = tab.read(cx).editor().clone();
        let tab = tab.downgrade();
        cx.observe(&editor, move |this, _, cx| {
            let Some(tab) = tab.upgrade() else { return };
            let t = tab.read(cx);
            if t.is_table_tab() || t.file_path().is_some() {
                return;
            }
            // One wait at a time for a tab: typing on never puts it off.
            let id = tab.entity_id();
            if !this.drafts_due.insert(id) {
                return;
            }
            let pause = cx.background_executor().timer(Autosaver::DELAY);
            let tab = tab.downgrade();
            cx.spawn(async move |this, cx| {
                pause.await;
                let _ = this.update(cx, |this, cx| {
                    this.drafts_due.remove(&id);
                    if let Some(tab) = tab.upgrade() {
                        this.keep_draft(&tab, cx);
                    }
                });
            })
            .detach();
        })
        .detach();
    }

    /// Writes `tab`'s draft as its text is now; the older one goes only once
    /// the session names the new one.
    fn keep_draft(&mut self, tab: &Entity<QueryTab>, cx: &mut Context<Self>) {
        // Quitting writes the drafts itself.
        if self.leaving {
            return;
        }
        let Some((connection, _)) = self.conns.locate(tab) else { return };
        let key = tab.entity_id();
        let t = tab.read(cx);
        let before = self.leave_drafts.get(&key).cloned();
        let text = t.sql(cx);
        if t.is_table_tab() || t.file_path().is_some() || text.trim().is_empty() {
            if let Some(before) = before {
                self.leave_drafts.remove(&key);
                if self.persist_session(cx) {
                    restore::drafts::remove(&before, cx);
                }
            }
            return;
        }
        let name = t.custom_title().map(|n| n.to_string());
        let number = t.number();
        let kept = |path: &std::path::PathBuf| std::fs::read_to_string(path).is_ok_and(|on_disk| on_disk == text) && restore::drafts::name(path) == name;
        if before.as_ref().is_some_and(kept) {
            return;
        }
        let written = restore::drafts::write(connection, &text, name.as_deref(), cx)
            .and_then(|path| restore::drafts::set_number(&path, number).map(|()| path));
        match written {
            Ok(path) => {
                self.leave_drafts.insert(key, path);
                if self.persist_session(cx)
                    && let Some(before) = before
                {
                    restore::drafts::remove(&before, cx);
                }
            }
            Err(e) => log::warn!("couldn’t keep an untitled tab’s text: {e}"),
        }
    }
}
