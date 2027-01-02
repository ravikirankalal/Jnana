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
    input::{Input, InputEvent, InputState},
    notification::Notification,
    v_flex,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, ExternalPaths, Focusable as _, InteractiveElement as _,
    ParentElement as _, PathPromptOptions, StatefulInteractiveElement as _,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems, transparent_black,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::{NotWritten, QueryTab};
use jnana_ui::system::{ActionCard, Answers, DialogWords, Question as _, YesOrNo};
use uuid::Uuid;

use super::{SaveStatus, SidebarView, Workspace};
use crate::scripts::{self, SaveNewMode};

/// What the user chose in a prompt that can stop what was asked.
pub(super) type Then = Box<dyn FnOnce(&mut Workspace, bool, &mut Window, &mut Context<Workspace>)>;

/// Why the script name dialog asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScriptName {
    /// Rename (F2, the tab menu) on a script tab: renames its file.
    Rename,
    /// The first ⌘S of a script Jnana named itself (`Query 3.sql`): the
    /// user confirms or changes the name.
    FirstSave,
}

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
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        // A recent query or an agent may still name a scratch file: it is a
        // script now.
        let path = &crate::scratch_move::now(path);
        let existing = self.conns.get(connection).and_then(|c| {
            c.all().find(|q| scripts::tab_file(q, cx).as_deref() == Some(path)).cloned()
        });
        self.leave_start_page(cx);
        self.open_conn_tab(connection, window, cx);
        self.point_at(connection, cx);
        if let Some(tab) = existing {
            self.conns.show_query(&tab);
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
            return;
        }
        // A file that cannot be read opens a tab that says why.
        let tab = scripts::open_file_tab(path, connection, window, cx);
        self.add_tab(connection, tab, window, cx);
    }

    /// Opens a script at the statement starting on 1-based `line` (Phase
    /// 12: a query in the Scripts tree). A file still reading from disk is
    /// waited for, briefly.
    pub fn open_script_at(&mut self, connection: Uuid, path: &Path, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_script(connection, path, window, cx);
        let Some(tab) = self.front_query().filter(|q| scripts::tab_file(q, cx).as_deref() == Some(path)) else { return };
        cx.spawn_in(window, async move |_, cx| {
            for _ in 0..40 {
                let ready = tab.read_with(cx, |t, cx| t.sql(cx).lines().count() >= line);
                if ready {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            }
            _ = tab.update_in(cx, |t, window, cx| t.go_to_line(line, window, cx));
        })
        .detach();
    }

    /// A query with no tab of its own (a recent one with no file, `\e` in a
    /// terminal): a new query tab on its connection holding it, selected,
    /// and run when `run`.
    pub fn open_in_new_tab(&mut self, connection: Uuid, sql: &str, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        self.leave_start_page(cx);
        self.open_conn_tab(connection, window, cx);
        self.bring_forward(connection, cx);
        let tab = cx.new(|cx| QueryTab::new(Some(connection), sql.to_string(), false, window, cx));
        self.add_tab(connection, tab.clone(), window, cx);
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        self.persist_session(cx);
        tab.update(cx, |t, cx| {
            t.editor().clone().update(cx, |e, cx| e.set_selected_range(0..sql.len(), cx));
            if run {
                t.run_statement(window, cx);
            }
        });
        cx.notify();
    }

    /// Goes to a query where it lives (Phase 12, Activity's Open and Run
    /// it): the front tab, else another open tab on its connection, whose
    /// text holds it, brought forward with the statement selected; with no
    /// such tab, a new tab holding it under its `-- jnana:` name. With
    /// `run`, it runs there.
    pub fn open_query_where_it_lives(&mut self, connection: Option<Uuid>, sql: &str, name: Option<&str>, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = connection.or(self.conns.active_id()) else { return };
        let front = self.front_query();
        let found = {
            let mut tabs: Vec<Entity<QueryTab>> = front.iter().cloned().collect();
            if let Some(c) = self.conns.get(connection) {
                tabs.extend(c.all().filter(|q| Some(*q) != front.as_ref()).cloned());
            }
            tabs.into_iter()
                .filter(|q| q.read(cx).connection(cx) == Some(connection))
                .find_map(|q| statement_in(&q.read(cx).sql(cx), connection, sql, cx).map(|r| (q, r)))
        };
        match found {
            Some((tab, range)) => {
                self.leave_start_page(cx);
                self.open_conn_tab(connection, window, cx);
                self.conns.show_query(&tab);
                self.sync_open_tables(cx);
                tab.update(cx, |t, cx| {
                    let editor = t.editor().clone();
                    editor.update(cx, |e, cx| e.set_selected_range(range, cx));
                    t.focus_handle(cx).focus(window, cx);
                    if run {
                        t.run_statement(window, cx);
                    }
                });
                cx.notify();
            }
            // No tab holds it: a new query tab takes it (as the palette
            // does), under its `-- jnana:` name, with only the statement
            // selected; it runs only for Run it.
            None => {
                let sql = sql.trim();
                let text = match name.map(str::trim).filter(|n| !n.is_empty()) {
                    Some(name) => format!("{} {name}\n{sql}", jnana_db::names::PREFIX),
                    None => sql.to_string(),
                };
                self.open_in_new_tab(connection, &text, false, window, cx);
                let Some(tab) = self.front_query().filter(|t| t.read(cx).connection(cx) == Some(connection)) else { return };
                tab.update(cx, |t, cx| {
                    let editor = t.editor().clone();
                    let range = editor.read(cx).selected_range();
                    // The name line stays above, unselected.
                    if text.len() != sql.len() && range.len() == text.len() {
                        editor.update(cx, |e, cx| e.set_selected_range(range.end - sql.len()..range.end, cx));
                    }
                    if run {
                        t.run_statement(window, cx);
                    }
                });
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
            self.show_sidebar_view(SidebarView::Scripts, cx);
        }
    }

    // ----------------------------------------------------------------------
    // Saving
    // ----------------------------------------------------------------------

    /// ⌘S: writes the front tab's pending edits (a new tab gets its file in
    /// the Jnana folder), then, the first time, asks to confirm the name
    /// Jnana gave it (`Query 3.sql`); in Ask mode a never-saved tab asks
    /// where. ⌘⇧S (`as_new`) always asks where.
    pub(super) fn save_front(&mut self, as_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else { return };
        // A file changed on disk is never written over unasked: the tab comes
        // forward with its bar, and ⌘S asks. While the change is still being
        // checked there is no version to ask about yet.
        if !as_new && tab.read(cx).changed_on_disk() {
            self.conns.show_query(&tab);
            tab.update(cx, |t, cx| t.bring_file_bar_into_sight(cx));
            self.focus_front(window, cx);
            match tab.read(cx).disk_version().map(str::to_string) {
                Some(version) => self.ask_replace(tab, version, window, cx),
                None => {
                    let name = tab.read(cx).file_path().map(file_name).unwrap_or_default();
                    self.show_note(&super::changed_not_saved(&[name]), window, cx);
                }
            }
            return;
        }
        // A file deleted or moved away is written again at its place.
        if !as_new && (tab.read(cx).file_gone() || !scripts::needs_close_prompt(&tab, cx)) {
            if let Err(e) = scripts::save_now(&tab, cx) {
                // The save found the file changed, before any watcher said so.
                if let Some(version) = tab.read(cx).disk_version().map(str::to_string) {
                    tab.update(cx, |t, cx| t.bring_file_bar_into_sight(cx));
                    self.ask_replace(tab, version, window, cx);
                    return;
                }
                let error = named_error(&tab, &e.to_string(), cx);
                self.set_save_status(SaveStatus::failed(1, None, Some(tab.entity_id()), error), window, cx);
                return;
            }
            if tab.read(cx).needs_name() {
                self.ask_script_name(tab, ScriptName::FirstSave, window, cx);
            }
            return;
        }
        self.save_as_dialog(tab, window, cx, Box::new(|_, _, _, _| {}));
    }

    /// ⌘S on a file changed on disk: one question before the tab's text takes
    /// the place of `version`. Replace is the bar's Keep mine; where the file
    /// has changed again meanwhile, it asks about the new version.
    fn ask_replace(&mut self, tab: Entity<QueryTab>, version: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = tab.read(cx).file_path().map(file_name).unwrap_or_default();
        let title: SharedString = "Replace the version on disk?".into();
        let text: SharedString = format!("{name} was changed by another program. Saving puts your text in its place.").into();
        let this = cx.entity().downgrade();
        let asked = jnana_ui::ask_question(title.clone(), cx);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let _asked = asked.clone();
            let (this, tab, version) = (this.clone(), tab.clone(), version.clone());
            dialog
                .title(DialogWords::new("replace-title", title.clone()))
                .description(DialogWords::new("replace-text", text.clone()))
                .question(YesOrNo::new("Replace").dangerous().on_yes(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| {
                        if !tab.update(cx, |t, cx| t.replace_version(&version, cx))
                            && let Some(now) = tab.read(cx).disk_version().map(str::to_string)
                        {
                            this.ask_replace(tab.clone(), now, window, cx);
                        }
                    });
                }))
        });
    }

    /// Asks for the name of the tab's script file and renames the file to
    /// it, in its folder: Rename on a script tab, or the first ⌘S confirming
    /// the name Jnana gave it. Enter or the primary button applies; a name
    /// that is taken or invalid is explained in the dialog, which stays.
    /// Cancel keeps the current name (a first save stays saved under it, and
    /// the next ⌘S asks again).
    pub(super) fn ask_script_name(
        &mut self,
        tab: Entity<QueryTab>,
        purpose: ScriptName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = scripts::tab_file(&tab, cx) else { return };
        let name = file_name(&path);
        let stem = scripts::name_without_extension(&name);
        let folder = path.parent().map(scripts::display_path).unwrap_or_default();
        let (title, hint, ok, ok_id, cancel_id): (SharedString, SharedString, &'static str, &'static str, &'static str) =
            match purpose {
                ScriptName::Rename => (
                    "Rename script".into(),
                    format!("Renames {name} in {folder}.").into(),
                    "Rename",
                    "rename-ok",
                    "rename-cancel",
                ),
                ScriptName::FirstSave => {
                    ("Save script".into(), format!("Saves to {folder}.").into(), "Save", "save-name-ok", "save-name-cancel")
                }
            };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(stem));
        input.update(cx, |input, cx| input.select_all(window, cx));
        let error: Rc<RefCell<Option<SharedString>>> = Rc::default();
        // Applies the typed name; `true` when done (the dialog closes), else
        // the dialog stays open with the reason. The button and Enter (the
        // dialog's Confirm, which the single-line input passes on) both come
        // here, never from inside an update of the workspace.
        let apply = {
            let this = cx.entity().downgrade();
            let input = input.clone();
            let error = error.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| -> bool {
                let typed = input.read(cx).value().to_string();
                match tab.update(cx, |tab, cx| tab.rename_file(&typed, cx)) {
                    Ok(moved) => {
                        _ = this.update(cx, |this, cx| {
                            // Other tabs showing the same file follow it.
                            if let Some((from, to)) = moved {
                                let tabs = this.all_query_tabs();
                                // The user's rename, for the tab named and
                                // any other showing the file.
                                let mut renamed: Vec<_> = tabs.iter().filter(|t| t.read(cx).file_path() == Some(from.as_path())).map(|t| t.entity_id()).collect();
                                renamed.push(tab.entity_id());
                                for id in renamed {
                                    super::record_users(jnana_connections::acts::Did::Renamed, id, cx);
                                }
                                scripts::follow_rename(&tabs, &from, &to, cx);
                            }
                            this.sync_scripts(cx);
                            this.persist_session(cx);
                        });
                        true
                    }
                    Err(message) => {
                        *error.borrow_mut() = Some(message.into());
                        window.refresh();
                        false
                    }
                }
            })
        };
        let clear = error.clone();
        // A new name clears the last error.
        self.rename_subscription = Some(cx.subscribe_in(&input, window, move |_, _, event: &InputEvent, window, _| {
            if matches!(event, InputEvent::Change) && clear.borrow_mut().take().is_some() {
                window.refresh();
            }
        }));
        let first = std::cell::Cell::new(true);
        let width = rems(25.).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.read(cx).focus_handle(cx).focus(window, cx);
            }
            let (apply, on_ok) = (apply.clone(), apply.clone());
            let message = error.borrow().clone();
            let theme = cx.theme();
            dialog
                .w(width)
                .title(title.clone())
                .on_ok(move |_, window, cx| on_ok(window, cx))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&input))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(hint.clone()))
                        .when_some(message, |this, message| {
                            this.child(
                                div()
                                    .id("script-name-error")
                                    .test_support()
                                    .aria_label(message.clone())
                                    .text_xs()
                                    .text_color(theme.danger)
                                    .child(message),
                            )
                        }),
                )
                .footer(Answers::new(
                    DialogFooter::new()
                        .child(Button::new(cancel_id).label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new(ok_id).primary().label(ok).on_click(move |_, window, cx| {
                            if apply(window, cx) {
                                window.close_dialog(cx);
                            }
                        })),
                ))
        });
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
        let mut tabs = conn.strip();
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

    /// The sessions whose open transaction quitting asks about, but for the
    /// transactions of the `given_up` tabs. Reads only.
    pub(super) fn transactions_asked(&self, given_up: &[gpui_kit::EntityId], cx: &App) -> Vec<jnana_connections::SessionKey> {
        let ids = self.conns.tabs().iter().map(|t| t.id);
        let mut keys: Vec<jnana_connections::SessionKey> = ids.flat_map(|id| super::connection::uncommitted_sessions(id, cx)).collect();
        keys.retain(|key| super::connection::uncommitted_tab(*key, cx).is_none_or(|tab| !given_up.contains(&tab)));
        keys
    }

    /// Quit and window close: everything is saved without asking (untitled
    /// text as drafts). Then every open transaction holding writes, Confirm
    /// commits on or off, gets the close guard (Commit, Roll back or
    /// Cancel): Oracle commits on a clean disconnect, so leaving would save
    /// writes the user never chose to save. `then` runs unless one was
    /// cancelled. Not asked about: the transactions of the `given_up` tabs,
    /// whose ROLLBACK the server has not answered (quitting).
    pub(super) fn flush_before_leaving(&mut self, given_up: &[gpui_kit::EntityId], window: &mut Window, cx: &mut Context<Self>, then: Then) {
        self.save_for_leaving(cx);
        let keys = self.transactions_asked(given_up, cx);
        if keys.is_empty() {
            then(self, true, window, cx);
            return;
        }
        let me = cx.entity().downgrade();
        jnana_query::txn::guard_each(keys, jnana_query::txn::GuardReason::Leave, window, cx, move |window, cx| {
            _ = me.update(cx, |this, cx| then(this, true, window, cx));
        });
    }

    // ----------------------------------------------------------------------
    // Closing
    // ----------------------------------------------------------------------

    /// Closes a query tab; in Ask mode a never-saved tab asks first.
    pub(super) fn request_close_query_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        // A COMMIT under way on its session can't be taken back: that is
        // asked, with no Roll back.
        let key = tab.read(cx).session_key(cx);
        if let Some(key) = key
            && jnana_query::txn::commit_under_way(key, cx)
            && !jnana_query::txn::is_let_go(key, cx)
        {
            let this = cx.entity().downgrade();
            let closing = tab.clone();
            jnana_query::txn::guard(key, jnana_query::txn::GuardReason::CloseTab, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.request_close_query_tab(&closing, window, cx));
            });
            return;
        }
        // Grid edits not committed: the tab asks what to do with them first.
        if tab.read(cx).has_unapplied_edits(cx) && !key.is_some_and(|key| jnana_query::txn::is_let_go(key, cx)) {
            self.conns.show_query(tab);
            self.focus_front(window, cx);
            let this = cx.entity().downgrade();
            let closing = tab.clone();
            tab.update(cx, |t, cx| {
                t.ask_before_closing(
                    move |window, cx| _ = this.update(cx, |this, cx| this.request_close_query_tab(&closing, window, cx)),
                    window,
                    cx,
                )
            });
            return;
        }
        // A transaction would close with the tab: Commit, Roll back or Cancel first.
        if let Some(key) = closing_ends_transaction(tab, cx) {
            let this = cx.entity().downgrade();
            let tab = tab.clone();
            jnana_query::txn::guard(key, jnana_query::txn::GuardReason::CloseTab, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.request_close_query_tab(&tab, window, cx));
            });
            return;
        }
        if let Some(reason) = tab.update(cx, |t, cx| t.save_for_close(cx)) {
            let close = tab.clone();
            self.ask_over_failed_save(tab, &reason, window, cx, move |this, window, cx| this.close_query_tab(&close, window, cx));
            return;
        }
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

    /// Closing a tab whose save fails: the words quitting uses, Cancel first.
    /// `then` runs after Close.
    pub(super) fn ask_over_failed_save(
        &mut self,
        tab: &Entity<QueryTab>,
        reason: &NotWritten,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let name = tab.read(cx).title();
        let title: SharedString = format!("Close {name}?").into();
        let what = reason.words(&name);
        let then: Rc<RefCell<Option<Box<dyn FnOnce(&mut Self, &mut Window, &mut Context<Self>)>>>> =
            Rc::new(RefCell::new(Some(Box::new(then))));
        let this = cx.entity().downgrade();
        let width = rems(28.).to_pixels(window.rem_size());
        let asked = jnana_ui::ask_question(title.clone(), cx);
        window.open_dialog(cx, move |dialog, _, _| {
            let _asked = asked.clone();
            let (then, this) = (then.clone(), this.clone());
            let card = ActionCard::dialog("close-unsaved", title.clone())
                .ends(what.clone(), "Its latest edits are lost.")
                .quiet("Cancel")
                .on_quiet(|_, window, cx| window.close_dialog(cx))
                .primary("Close")
                .on_primary(move |_, window, cx| {
                    window.close_dialog(cx);
                    let Some(then) = then.borrow_mut().take() else { return };
                    _ = this.update(cx, |this, cx| then(this, window, cx));
                });
            // The card is its own frame.
            dialog.w(width).p_0().close_button(false).bg(transparent_black()).border_0().shadow_none().child(card)
        });
    }

    /// "Query 3 isn’t saved yet": Don’t save, Cancel, Save. `then` learns
    /// whether to go on (Don’t save, or saved) or stop (Cancel, or the save
    /// dialog cancelled).
    pub(super) fn unsaved_prompt(&mut self, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>, then: Then) {
        let title: SharedString = format!("{} isn’t saved yet", tab.read(cx).title()).into();
        let then = Rc::new(RefCell::new(Some(then)));
        let this = cx.entity().downgrade();
        // 420px as drawn (at Jnana's 15px rem).
        let width = rems(28.).to_pixels(window.rem_size());
        // Named to an agent that waits for it.
        let asked = jnana_ui::ask_question(title.clone(), cx);
        window.open_dialog(cx, move |dialog, _, cx| {
            let _asked = asked.clone();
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
                .centered()
                .close_button(false)
                .title(DialogWords::new("unsaved-title", title.clone()))
                .child(
                    v_flex().child(
                        div().text_sm().text_color(cx.theme().muted_foreground).child(DialogWords::new("unsaved-text", "Save it to keep this query.")),
                    ),
                )
                .question(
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
        if status.saved == 0 && status.failed == 0 && status.note.is_none() {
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

    /// A save's "changed on disk: not saved" says so only while it is true:
    /// Replace, Keep mine and Reload settle it.
    pub(super) fn settle_save_status(&mut self, cx: &mut Context<Self>) {
        let tabs = self.all_query_tabs();
        let Some(status) = self.save_status.as_mut().filter(|s| !s.changed.is_empty()) else { return };
        let before = status.changed.len();
        status.changed.retain(|name| tabs.iter().any(|t| t.read(cx).changed_on_disk() && t.read(cx).file_path().is_some_and(|p| file_name(p) == *name)));
        status.failed -= (before - status.changed.len()).min(status.failed);
        if status.failed == 0 {
            self.save_status = None;
        }
        cx.notify();
    }

    /// A short note of the shell's in the status bar, where a save's
    /// outcome shows, for a few seconds.
    pub fn show_note(&mut self, note: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A failed save showing (its link to the tab, its error) comes back
        // once the note has had its few seconds, with its full time again.
        let failure = self.save_status.take().filter(|s| s.failed > 0 && s.note.is_none());
        let Some(failure) = failure else {
            self.set_save_status(SaveStatus { note: Some(note.to_string()), ..SaveStatus::default() }, window, cx);
            return;
        };
        self.save_status = Some(SaveStatus { note: Some(note.to_string()), ..SaveStatus::default() });
        self.save_status_clear = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(SAVE_STATUS_SECS)).await;
            _ = this.update_in(cx, |this, window, cx| {
                this.save_status = None;
                this.set_save_status(failure, window, cx);
            });
        }));
        cx.notify();
    }

    /// Brings the tab a failed save names to the front.
    pub(super) fn show_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        // The pool popover links a terminal by its tab too.
        if self.show_terminal(id, window, cx) || self.show_schema(id, window, cx) || self.show_edit(id, window, cx) {
            return;
        }
        if let Some(tab) = self.find_query(id)
            && self.conns.show_query(&tab)
        {
            self.leave_start_page(cx);
            if let Some(conn) = self.conns.active_id() {
                self.point_at(conn, cx);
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
        // Never written over unasked: the message leads to the tab, where
        // Reload and Keep mine are.
        if tab.read(cx).changed_on_disk() {
            let name = tab.read(cx).file_path().map(file_name).unwrap_or_default();
            status.failed += 1;
            status.changed.push(name);
            status.failed_tab.get_or_insert(tab.entity_id());
            continue;
        }
        match scripts::save_now(tab, cx) {
            Ok(true) => status.saved += 1,
            Ok(false) => {}
            // Found changed by this save: said as the others are.
            Err(_) if tab.read(cx).changed_on_disk() => {
                status.failed += 1;
                status.changed.push(tab.read(cx).file_path().map(file_name).unwrap_or_default());
                status.failed_tab.get_or_insert(tab.entity_id());
            }
            Err(e) => {
                status.failed += 1;
                status.failed_tab.get_or_insert(tab.entity_id());
                if status.error.is_empty() {
                    status.error = named_error(tab, &e.to_string(), cx);
                }
            }
        }
    }
    // The tooltip names every file left alone.
    if !status.changed.is_empty() {
        let left = format!("{} changed on disk: not saved", status.changed.join(", "));
        status.error = if status.error.is_empty() { left } else { format!("{}; {left}", status.error) };
    }
    status
}

fn connection_name(connection: Uuid, cx: &gpui_kit::App) -> String {
    ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default()
}

/// Why `tab`'s file wasn't saved, with its name.
fn named_error(tab: &Entity<QueryTab>, error: &str, cx: &App) -> String {
    match tab.read(cx).file_path() {
        Some(path) => format!("{}: {error}", file_name(path)),
        None => error.to_string(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string())
}

/// The query connection whose open transaction closing `tab` would end:
/// the one the tab holds, pinned by that transaction (the pool closes it
/// when the tab lets it go); else one whose pending writes are the tab's
/// own, as the transaction book recorded them.
pub(super) fn closing_ends_transaction(tab: &Entity<QueryTab>, cx: &App) -> Option<jnana_connections::SessionKey> {
    leaving_ends_transaction(tab, cx).or_else(|| {
        let id = tab.read(cx).connection(cx)?;
        let connections = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        connections
            .sessions(id)
            .into_iter()
            .map(|v| v.key)
            .find(|key| {
                // Its writes, Confirm commits on or off (uncommitted()).
                !jnana_query::txn::is_let_go(*key, cx)
                    && !jnana_query::txn::has_ended(*key, cx)
                    && (jnana_query::txn::pending_tab(*key, cx) == Some(Some(tab.entity_id()))
                        || super::connection::uncommitted_tab(*key, cx) == Some(tab.entity_id()))
            })
    })
}

/// The query connection `tab` holds with a transaction open on it: closing
/// the tab, or moving it to another connection, ends that transaction.
pub(super) fn leaving_ends_transaction(tab: &Entity<QueryTab>, cx: &App) -> Option<jnana_connections::SessionKey> {
    let key = tab.read(cx).session_key(cx)?;
    let connections = jnana_connections::ConnectionRegistry::global(cx).read(cx);
    let open = (jnana_query::txn::is_open(key, cx) || connections.txn(key).is_some())
        && !jnana_query::txn::is_let_go(key, cx)
        && !jnana_query::txn::has_ended(key, cx);
    open.then_some(key)
}

/// Where the statement `sql` (the same query by History's identity:
/// whitespace and keyword case don't count) starts and ends in `text`.
fn statement_in(text: &str, connection: Uuid, sql: &str, cx: &App) -> Option<std::ops::Range<usize>> {
    use jnana_db::history::QueryKey;
    let engine = ConnectionRegistry::global(cx).read(cx).profile(connection)?.engine;
    let want = QueryKey::of(connection, engine, sql);
    jnana_db::sql::split_with_ranges(text, engine).into_iter().find(|r| text.get(r.clone()).is_some_and(|s| QueryKey::of(connection, engine, s) == want))
}
