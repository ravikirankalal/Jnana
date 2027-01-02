//! The shell's part of updating in place (board "app-update"): the status
//! bar's "Update ready" item and its popover, the confirmation that lists
//! what restarting would end, and the restart itself: the same leaving path
//! as Quit, then the install, then quit and open again.
//!
//! Not here: the update state (`update.rs`), its words (`update/words.rs`)
//! or Preferences (`preferences/updates.rs`).

use gpui_kit::component::popover::Popover;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, rems, transparent_black,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{ActionCard, IconButton, Tone};

use super::Workspace;
use crate::update::{LATER, Phase, UnderWay, release_page, updater};
use jnana_update::Staged;

/// Something restarting would end, and what happens to it.
type Ends = (String, &'static str);

impl Workspace {
    /// The status bar's update item with its popover (boards "app-update"
    /// and "update-progress"): a ready update, else the download or its
    /// check under way, else a download that didn't arrive; else nothing.
    pub(super) fn render_update_item(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = updater(cx).read(cx);
        if *state.phase() == Phase::Installing || state.installed().is_some() {
            return None;
        }
        let Some(ready) = state.ready() else {
            if let Some(now) = state.under_way() {
                return Some(self.render_update_under_way(now, cx));
            }
            return state.download_failed().map(|(title, why)| self.render_update_failed(title, why, cx));
        };
        let version = ready.staged.version.clone();
        let url: SharedString = release_page(&ready.page, &version).into();
        let open = self.update_popover;
        let title: SharedString = format!("Jnana {version} is ready").into();
        let item = IconButton::labelled("status-update", AppIcon::Refresh, "Update ready")
            .tone(Tone::Success)
            .pressed(open)
            .expanded(open)
            .tooltip(title.clone())
            .named(format!("Update ready: Jnana {version}"));
        let me = cx.entity().downgrade();
        Some(self.update_item_popover(item, cx, move || {
            let (later, restart) = (me.clone(), me.clone());
            ActionCard::popover("update-ready", title.clone())
                .app_mark()
                .link("What’s new", url.clone())
                .quiet("Later")
                .on_quiet(move |_, _, cx| {
                    _ = later.update(cx, |this, cx| {
                        this.update_popover = false;
                        cx.notify();
                    });
                })
                .primary("Restart to update")
                .on_primary(move |_, window, cx| {
                    _ = restart.update(cx, |this, cx| this.restart_to_update(window, cx));
                })
        }))
    }

    /// A status bar update item and the popover it opens.
    fn update_item_popover(&self, item: IconButton, cx: &mut Context<Self>, card: impl Fn() -> ActionCard + 'static) -> AnyElement {
        let toggled = cx.entity().downgrade();
        Popover::new("update-popover")
            .anchor(Anchor::BottomRight)
            .appearance(false)
            .open(self.update_popover)
            .on_open_change(move |open, _, cx| {
                let open = *open;
                _ = toggled.update(cx, |this, cx| {
                    this.update_popover = open;
                    cx.notify();
                });
            })
            .trigger(item)
            .content(move |_, _, _| card())
            .into_any_element()
    }

    fn render_update_under_way(&self, now: UnderWay, cx: &mut Context<Self>) -> AnyElement {
        let open = self.update_popover;
        let item = IconButton::labelled("status-update", AppIcon::Refresh, now.item.clone()).under_way(now.share).pressed(open).expanded(open);
        self.update_item_popover(item, cx, move || {
            let mut card = ActionCard::popover("update-progress", now.title.clone()).app_mark().progress(now.share);
            card = match &now.amount {
                Some(amount) => card.line(amount.clone()).line(LATER),
                None => card.line("Its signature and contents, before it can be installed."),
            };
            match &now.notes {
                Some(url) => card.link("What’s new", url.clone()),
                None => card,
            }
        })
    }

    fn render_update_failed(&self, title: String, why: String, cx: &mut Context<Self>) -> AnyElement {
        let open = self.update_popover;
        let item = IconButton::labelled("status-update", AppIcon::Refresh, "Update failed").tone(Tone::Warning).pressed(open).expanded(open);
        let me = cx.entity().downgrade();
        self.update_item_popover(item, cx, move || {
            let me = me.clone();
            ActionCard::popover("update-failed", title.clone()).app_mark().line(why.clone()).primary("Try again").on_primary(move |_, _, cx| {
                _ = me.update(cx, |this, cx| {
                    this.update_popover = false;
                    cx.notify();
                });
                updater(cx).update(cx, |u, cx| u.check_now(cx));
            })
        })
    }

    /// Whether the status bar has an update item for its popover to hang on.
    pub(super) fn has_update_item(cx: &App) -> bool {
        let state = updater(cx).read(cx);
        *state.phase() != Phase::Installing
            && state.installed().is_none()
            && (state.ready().is_some() || state.under_way().is_some() || state.download_failed().is_some())
    }

    /// Restart to update: asks first only when something is open or running.
    pub(super) fn restart_to_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_popover = false;
        cx.notify();
        let state = updater(cx).read(cx);
        if *state.phase() == Phase::Installing {
            return;
        }
        // What the user confirms is what gets installed, even if a newer
        // download lands meanwhile.
        let Some(staged) = state.ready().map(|r| r.staged.clone()) else { return };
        let version = staged.version.clone();
        let mut ends = self.applying_ends(cx);
        ends.extend(self.restart_would_end(cx));
        // Text that can't be written is asked about as when quitting.
        let unsaved = self.save_for_leaving(cx);
        let kept = unsaved.is_empty();
        ends.extend(unsaved);
        if ends.is_empty() {
            self.leave_and_install(staged, window, cx);
            return;
        }
        let me = cx.entity().downgrade();
        let title: SharedString = format!("Restart to update to {version}?").into();
        let width = rems(28.).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, _| {
            let (me, staged) = (me.clone(), staged.clone());
            let mut card = ActionCard::dialog("update-restart", title.clone()).app_mark();
            if kept {
                card = card.line("Your tabs and unsaved text are kept.");
            }
            for (what, happens) in &ends {
                card = card.ends(what.clone(), *happens);
            }
            let card = card
                .quiet("Cancel")
                .on_quiet(|_, window, cx| window.close_dialog(cx))
                .primary("Restart to update")
                .on_primary(move |_, window, cx| {
                    window.close_dialog(cx);
                    let staged = staged.clone();
                    _ = me.update(cx, |this, cx| {
                        // Said here: not asked about again.
                        this.let_go_of_commits(None, cx);
                        let applying = this.applying_edits(None, cx);
                        this.stop_applying_then(applying, window, cx, move |this, window, cx| this.leave_and_install(staged, window, cx));
                    });
                });
            // The card is its own frame.
            dialog.w(width).p_0().close_button(false).bg(transparent_black()).border_0().shadow_none().child(card)
        });
    }

    /// What is open or running right now that leaving would end.
    fn restart_would_end(&self, cx: &mut Context<Self>) -> Vec<Ends> {
        let mut ends: Vec<Ends> = Vec::new();
        let connections = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        let name = |id: uuid::Uuid| connections.profile(id).map(|p| p.display_name()).unwrap_or_else(|| "a connection".into());
        let tabs: Vec<(uuid::Uuid, String)> = self.conns.tabs().iter().map(|t| (t.id, name(t.id))).collect();
        let title_of = |tab: gpui_kit::EntityId| {
            self.query_tabs()
                .iter()
                .find(|q| q.entity_id() == tab)
                .map(|q| q.read(cx).title())
                .or_else(|| self.terminal_tabs().iter().find(|t| t.entity_id() == tab).map(|t| t.read(cx).title()))
        };
        // Transactions: those holding writes are asked about on the way out.
        if let Some(book) = jnana_query::txn::Transactions::try_global(cx) {
            let book = book.read(cx);
            for (id, connection) in &tabs {
                for key in book.open_sessions(*id) {
                    let tab = book.open(key).and_then(|p| p.tab()).and_then(title_of);
                    // Its COMMIT can't be taken back: there is nothing to ask.
                    if jnana_query::txn::commit_under_way(key, cx) {
                        let place = tab.map(|t| t.to_string()).unwrap_or_else(|| connection.clone());
                        ends.push(jnana_query::txn::commit_words(key, &place, cx));
                        continue;
                    }
                    let what = match tab {
                        Some(tab) => format!("Open transaction on {connection}, in {tab}"),
                        None => format!("Open transaction on {connection}"),
                    };
                    ends.push(match book.uncommitted(key) {
                        Some(_) => (what, "You’ll be asked to commit or roll back."),
                        // A 0 that is no proof of none is not said as none.
                        None if connections.profile(key.connection).is_some_and(|p| crate::agents::zero_is_unknown(p.engine)) => {
                            (what, "No write was counted (a function’s, inside a SELECT, isn’t); it ends.")
                        }
                        None => (what, "It has no writes; it ends."),
                    });
                }
            }
        }
        const RUNNING: &str = "The server may still finish it.";
        for tab in self.query_tabs() {
            let t = tab.read(cx);
            if t.is_running() {
                let on = t.connection(cx).map(|id| format!(" on {}", name(id))).unwrap_or_default();
                ends.push((format!("A statement is running{on}, in {}", t.title()), RUNNING));
            }
        }
        for (id, terminal) in &self.terminals {
            let t = terminal.read(cx);
            if t.is_running() {
                ends.push((format!("A statement is running on {}, in {}", name(*id), t.title()), RUNNING));
            }
        }
        ends.extend(Self::exporting_now(cx));
        #[cfg(unix)]
        if let Some(runs) = crate::agents::code::run::CodeRuns::try_global(cx) {
            for run in runs.read(cx).live() {
                let on: Vec<String> = run.connections.iter().map(|id| name(*id)).collect();
                let on = if on.is_empty() { String::new() } else { format!(" on {}", on.join(", ")) };
                ends.push((format!("{} is running code{on}", run.agent), "The run stops."));
            }
        }
        // A question waiting for an answer in a tab goes unanswered.
        if let Some(waiting) = self.prompt_waiting(cx) {
            let mut what = waiting.what;
            if let Some(first) = what.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            ends.push((what, "It closes unanswered; nothing runs."));
        }
        ends
    }

    /// Quit's leaving path (drafts, unsaved tabs, open writes); only if the
    /// user goes on: install, then quit and open the new app.
    fn leave_and_install(&mut self, staged: Staged, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_before_leaving(
            &[],
            window,
            cx,
            Box::new(|this, go_on, window, cx| {
                if go_on {
                    this.install_update(staged, window, cx);
                }
            }),
        );
    }

    fn install_update(&mut self, staged: Staged, window: &mut Window, cx: &mut Context<Self>) {
        let state = updater(cx);
        let (system, app) = {
            let u = state.read(cx);
            (u.system(), u.app())
        };
        let app = match app {
            Ok(app) => app,
            Err(_) => {
                let why = "This copy of Jnana can no longer be replaced where it is".to_string();
                state.update(cx, |u, cx| u.install_failed(why.clone(), cx));
                say("The update wasn’t installed", format!("{why}. Jnana is still running."), window, cx);
                return;
            }
        };
        state.update(cx, |u, cx| u.installing(cx));
        // Nothing new is started meanwhile: the window is behind this.
        let title: SharedString = format!("Installing Jnana {}…", staged.version).into();
        let width = rems(28.).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .w(width)
                .p_0()
                .close_button(false)
                .overlay_closable(false)
                .keyboard(false)
                .bg(transparent_black())
                .border_0()
                .shadow_none()
                .child(ActionCard::dialog("update-installing", title.clone()).line("Jnana restarts when it is done."))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (s, path, version) = (system.clone(), app.clone(), staged.version.clone());
            let installed = cx.background_spawn(async move { jnana_update::install(s.as_ref(), &staged, &path) }).await;
            _ = this.update_in(cx, |this, window, cx| {
                window.close_dialog(cx);
                match installed {
                    Ok(()) => {
                        state.update(cx, |u, cx| u.installed_now(version, cx));
                        this.quit_into(&app, window, cx);
                    }
                    Err(e) => {
                        let why = e.to_string();
                        state.update(cx, |u, cx| u.install_failed(why.clone(), cx));
                        say("The update wasn’t installed", format!("{why}. Jnana is still running."), window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// The new app is in place: a transaction that gained writes meanwhile
    /// is asked about as before, then Jnana quits and opens it.
    fn quit_into(&mut self, app: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.conns.tabs().iter().flat_map(|t| super::connection::uncommitted_sessions(t.id, cx)).collect();
        let (system, app) = (updater(cx).read(cx).system(), app.to_path_buf());
        jnana_query::txn::guard_each(keys, jnana_query::txn::GuardReason::Leave, window, cx, move |window, cx| {
            match system.open_after_exit(std::process::id(), &app) {
                Ok(()) => cx.quit(),
                // Installed, but it can't be opened again by itself: stay.
                Err(e) => say("The update is installed", format!("Jnana couldn’t arrange to open again: {e}. Quit and open it yourself."), window, cx),
            }
        });
    }
}

/// A dialog that states what happened and closes.
fn say(title: &'static str, line: String, window: &mut Window, cx: &mut App) {
    let line: SharedString = line.into();
    let width = rems(28.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, _| {
        let card = ActionCard::dialog("update-said", title).line(line.clone()).quiet("Close").on_quiet(|_, window, cx| window.close_dialog(cx));
        dialog.w(width).p_0().close_button(false).bg(transparent_black()).border_0().shadow_none().child(card)
    });
}
