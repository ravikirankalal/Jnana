//! Scripts in the workspace: opening files into tabs (the Scripts view, ⌘O,
//! drag and drop), saving (⌘S, ⌘⇧S, ⌘⌥S Save all), the close prompt of a
//! never-saved tab in Ask mode, and the flush on quit and window close.
//! File and folder operations themselves live in `crate::scripts`.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    notification::Notification,
    v_flex,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EntityId, ExternalPaths, ParentElement as _, PathPromptOptions, SharedString,
    Styled as _, Window, div, rems,
};
use jnana_connections::Connections;
use jnana_query::QueryTab;
use uuid::Uuid;

use super::{SaveStatus, SidebarView, Workspace};
use crate::scripts::{self, SaveNewMode};

/// What the user chose in a prompt that can stop what was asked.
type Then = Box<dyn FnOnce(&mut Workspace, bool, &mut Window, &mut Context<Workspace>)>;

/// How long the status bar shows "Saved 3 files in nfs-prod".
const SAVE_STATUS_SECS: u64 = 4;
/// A failure stays a little longer: it links to the tab that failed.
const SAVE_FAILED_SECS: u64 = 10;

impl Workspace {
    // ----------------------------------------------------------------------
    // Opening
    // ----------------------------------------------------------------------

    /// Brings forward the tab of `connection` already showing `path`, or
    /// opens the file in a new tab there.
    pub fn open_script(&mut self, connection: Uuid, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if Connections::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        let existing = self.conns.get(connection).and_then(|c| {
            c.queries.iter().find(|q| scripts::tab_file(q, cx).as_deref() == Some(path)).cloned()
        });
        self.conns.open(connection);
        Connections::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        if let Some(tab) = existing {
            self.conns.show_query(&tab);
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
            return;
        }
        match scripts::open_file_tab(path, connection, window, cx) {
            Ok(tab) => self.add_tab(connection, tab, window, cx),
            Err(e) => {
                let name = file_name(path);
                window.push_notification(Notification::error(format!("Couldn’t open {name}: {e:#}")), cx);
            }
        }
    }

    /// ⌘O: picks `.sql` files and opens each on the connection in front.
    pub(super) fn open_script_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = picked.await.ok().and_then(Result::ok).flatten() else { return };
            _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.open_script(connection, &path, window, cx);
                }
            });
        })
        .detach();
    }

    /// Files and folders dropped on the window: a file opens in a tab, a
    /// folder joins the connection's Scripts view, which comes forward.
    pub(super) fn on_drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let mut added_folder = false;
        for path in paths.paths() {
            if path.is_dir() {
                scripts::add_folder(connection, path.clone(), cx);
                added_folder = true;
            } else {
                self.open_script(connection, path, window, cx);
            }
        }
        if added_folder {
            self.scripts_view.update(cx, |view, cx| view.reload(cx));
            self.show_sidebar_view(SidebarView::Scripts, cx);
        }
    }

    /// The Scripts view's "+": picks a folder to add to the connection's scripts.
    pub(super) fn add_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = picked.await.ok().and_then(Result::ok).flatten() else { return };
            _ = this.update(cx, |this, cx| {
                for path in paths {
                    scripts::add_folder(connection, path, cx);
                }
                this.scripts_view.update(cx, |view, cx| view.reload(cx));
            });
        })
        .detach();
    }

    // ----------------------------------------------------------------------
    // Saving
    // ----------------------------------------------------------------------

    /// ⌘S: writes the front tab's pending edits; a tab without a file asks
    /// where to save it. ⌘⇧S (`as_new`) always asks.
    pub(super) fn save_front(&mut self, as_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else { return };
        if !as_new && scripts::tab_file(&tab, cx).is_some() {
            if let Err(e) = scripts::save_now(&tab, cx) {
                self.set_save_status(SaveStatus::failed(1, None, Some(tab.entity_id()), e.to_string()), window, cx);
            }
            return;
        }
        self.save_as_dialog(tab, window, cx, Box::new(|_, _, _, _| {}));
    }

    /// Asks where to save `tab` and saves it there; `then` learns whether it was saved.
    pub(super) fn save_as_dialog(
        &mut self,
        tab: Entity<QueryTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let Some((connection, _)) = self.conns.locate(&tab) else { return };
        let dir = scripts::tab_file(&tab, cx)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| scripts::jnana_folder(connection, cx));
        // The dialog opens in the Jnana folder, so it must exist.
        _ = std::fs::create_dir_all(&dir);
        let name = scripts::suggested_name(&tab, cx);
        let picked = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let path = picked.await.ok().and_then(Result::ok).flatten();
            _ = this.update_in(cx, |this, window, cx| {
                let saved = match path {
                    None => false,
                    Some(path) => match scripts::save_tab_as(&tab, &path, cx) {
                        Ok(()) => {
                            this.sync_scripts(cx);
                            this.scripts_view.update(cx, |view, cx| view.reload(cx));
                            true
                        }
                        Err(e) => {
                            let name = file_name(&path);
                            window.push_notification(Notification::error(format!("Couldn’t save {name}: {e:#}")), cx);
                            false
                        }
                    },
                };
                then(this, saved, window, cx);
            });
        })
        .detach();
    }

    /// ⌘⌥S: writes every pending edit of the front connection's tabs now;
    /// never-saved tabs in Ask mode then ask where, one by one, front tab
    /// first (Cancel skips that tab). Other connections are left alone.
    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.conns.active() else { return };
        let mut tabs = conn.queries.clone();
        // The front tab first.
        if conn.front < tabs.len() {
            let front = tabs.remove(conn.front);
            tabs.insert(0, front);
        }
        let connection = conn.id;
        let mut outcome = flush(&tabs, cx);
        outcome.connection = Some(connection_name(connection, cx));
        let ask: Vec<Entity<QueryTab>> = if scripts::save_new_mode(cx) == SaveNewMode::Ask {
            tabs.into_iter().filter(|t| scripts::needs_close_prompt(t, cx)).collect()
        } else {
            Vec::new()
        };
        self.ask_in_turn(ask, outcome, window, cx);
    }

    /// Asks where to save each of `tabs` in turn, then reports `outcome`.
    fn ask_in_turn(
        &mut self,
        mut tabs: Vec<Entity<QueryTab>>,
        outcome: SaveStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tabs.is_empty() {
            self.set_save_status(outcome, window, cx);
            return;
        }
        let tab = tabs.remove(0);
        if self.conns.show_query(&tab) {
            self.focus_front(window, cx);
            cx.notify();
        }
        self.save_as_dialog(
            tab,
            window,
            cx,
            Box::new(move |this, saved, window, cx| {
                let mut outcome = outcome;
                if saved {
                    outcome.saved += 1;
                }
                this.ask_in_turn(tabs, outcome, window, cx);
            }),
        );
    }

    /// Quit and window close: every tab of every connection writes its
    /// pending edits, without dialogs; never-saved tabs in Ask mode then get
    /// their close prompt, in turn. `then` runs unless one was cancelled.
    pub(super) fn flush_before_leaving(&mut self, window: &mut Window, cx: &mut Context<Self>, then: Then) {
        let tabs: Vec<Entity<QueryTab>> = self.conns.tabs().iter().flat_map(|c| c.queries.iter().cloned()).collect();
        let outcome = flush(&tabs, cx);
        if outcome.failed > 0 {
            log::warn!("couldn’t save {} file(s) before leaving: {}", outcome.failed, outcome.error);
        }
        let unsaved: Vec<Entity<QueryTab>> = tabs.into_iter().filter(|t| scripts::needs_close_prompt(t, cx)).collect();
        self.prompt_in_turn(unsaved, window, cx, then);
    }

    fn prompt_in_turn(
        &mut self,
        mut tabs: Vec<Entity<QueryTab>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if tabs.is_empty() {
            then(self, true, window, cx);
            return;
        }
        let tab = tabs.remove(0);
        if self.conns.show_query(&tab) {
            if let Some(id) = self.conns.active_id() {
                Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
            }
            self.focus_front(window, cx);
            cx.notify();
        }
        self.unsaved_prompt(
            tab,
            window,
            cx,
            Box::new(move |this, go_on, window, cx| {
                if go_on {
                    this.prompt_in_turn(tabs, window, cx, then);
                } else {
                    then(this, false, window, cx);
                }
            }),
        );
    }

    // ----------------------------------------------------------------------
    // Closing
    // ----------------------------------------------------------------------

    /// Closes a query tab; in Ask mode a never-saved tab asks first.
    pub(super) fn request_close_query_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !scripts::needs_close_prompt(tab, cx) {
            self.close_query_tab(tab, window, cx);
            return;
        }
        let close = tab.clone();
        self.unsaved_prompt(
            tab.clone(),
            window,
            cx,
            Box::new(move |this, go_on, window, cx| {
                if go_on {
                    this.close_query_tab(&close, window, cx);
                }
            }),
        );
    }

    /// "Query 3 isn’t saved yet": Don’t save, Cancel, Save. `then` learns
    /// whether to go on (Don’t save, or saved) or stop (Cancel, or the save
    /// dialog cancelled).
    fn unsaved_prompt(&mut self, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>, then: Then) {
        let title: SharedString = format!("{} isn’t saved yet", tab.read(cx).title()).into();
        let then = Rc::new(RefCell::new(Some(then)));
        let this = cx.entity().downgrade();
        let width = rems(26.25).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, cx| {
            let answer = |go_on: bool, save: bool| {
                let then = then.clone();
                let this = this.clone();
                let tab = tab.clone();
                move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut gpui_kit::App| {
                    window.close_dialog(cx);
                    let Some(then) = then.borrow_mut().take() else { return };
                    _ = this.update(cx, |this, cx| {
                        // The workspace's own window: the dialog belongs to it.
                        if save {
                            this.save_as_dialog(tab.clone(), window, cx, then);
                        } else {
                            then(this, go_on, window, cx);
                        }
                    });
                }
            };
            dialog
                .w(width)
                .close_button(false)
                .title(title.clone())
                .child(
                    v_flex().child(
                        div().text_sm().text_color(cx.theme().muted_foreground).child("Save it to keep this query."),
                    ),
                )
                .footer(
                    DialogFooter::new()
                        .w_full()
                        .child(Button::new("unsaved-dont-save").outline().label("Don’t save").on_click(answer(true, false)))
                        .child(div().flex_1())
                        .child(Button::new("unsaved-cancel").outline().label("Cancel").on_click(answer(false, false)))
                        .child(Button::new("unsaved-save").primary().label("Save").on_click(answer(true, true))),
                )
        });
    }

    // ----------------------------------------------------------------------
    // Status
    // ----------------------------------------------------------------------

    /// Shows the outcome of a save in the status bar for a few seconds
    /// (nothing when nothing was written or failed).
    pub(super) fn set_save_status(&mut self, status: SaveStatus, window: &mut Window, cx: &mut Context<Self>) {
        if status.saved == 0 && status.failed == 0 {
            return;
        }
        let secs = if status.failed > 0 { SAVE_FAILED_SECS } else { SAVE_STATUS_SECS };
        self.save_status = Some(status);
        self.save_status_clear = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(secs)).await;
            _ = this.update(cx, |this, cx| {
                this.save_status = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Brings the tab a failed save names to the front.
    pub(super) fn show_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.find_query(id)
            && self.conns.show_query(&tab)
        {
            if let Some(conn) = self.conns.active_id() {
                Connections::global(cx).update(cx, |c, cx| c.set_active(conn, cx));
            }
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
        }
    }
}

/// Writes every pending edit of `tabs` now and counts what happened.
fn flush(tabs: &[Entity<QueryTab>], cx: &mut Context<Workspace>) -> SaveStatus {
    let mut status = SaveStatus::default();
    for tab in tabs {
        match scripts::save_now(tab, cx) {
            Ok(true) => status.saved += 1,
            Ok(false) => {}
            Err(e) => {
                status.failed += 1;
                if status.failed_tab.is_none() {
                    status.failed_tab = Some(tab.entity_id());
                    status.error = e.to_string();
                }
            }
        }
    }
    status
}

fn connection_name(connection: Uuid, cx: &gpui_kit::App) -> String {
    Connections::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default()
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string())
}
