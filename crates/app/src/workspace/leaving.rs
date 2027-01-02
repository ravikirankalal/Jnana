//! Quitting (phase 30): ⌘Q, Quit, the window's close button and ⇧⌘W are one
//! path. Everything is saved and Jnana quits without asking, unless quitting
//! would lose something: a running statement or code, grid edits not
//! committed (they roll back), a file that couldn't be saved, or a
//! transaction with writes (its own question). Also Dock reopening, Quit
//! with a dialog focused, whether a quit from outside is held for that
//! question, and [`quit_now`], the one way Jnana tells the platform to quit.
//!
//! Not here: writing the files, drafts and session (`files.rs`,
//! `restore_ui.rs`), the update's restart card (`update_ui.rs`), hearing the
//! system's quit (`quit_events.rs`).

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, Context, Entity, Global, ParentElement as _, Styled as _, WeakEntity, Window, rems,
    transparent_black,
};
use jnana_connections::{ConnectionRegistry, SessionKey};
use jnana_query::QueryTab;
use jnana_ui::actions::{CloseWindow, Quit};
use jnana_ui::system::ActionCard;
use uuid::Uuid;

use super::Workspace;

/// Something quitting (or restarting) would end, and what happens to it.
pub(super) type Ends = (String, &'static str);

/// The window that quits for actions its focus doesn't reach.
struct MainWindow {
    window: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
}

impl Global for MainWindow {}

/// What Delete connection asks (`TypedTextKept`): a draft on disk, or text
/// the window holds for `id` that no file does.
pub(crate) fn typed_text_kept(id: Uuid, cx: &App) -> bool {
    crate::restore::drafts::any(id, cx)
        || cx.try_global::<MainWindow>().and_then(|m| m.workspace.upgrade()).is_some_and(|ws| ws.read(cx).holds_typed_text(id, cx))
}

/// Alive while a question about quitting is on screen.
struct Asking(Weak<()>);

impl Global for Asking {}

/// Jnana told the platform to quit.
struct Quitting;

impl Global for Quitting {}

/// Whether Jnana has decided to quit (the headless tests: their platform
/// stays).
pub(crate) fn quit_requested(cx: &App) -> bool {
    cx.has_global::<Quitting>()
}

/// Set for good once Jnana has asked the platform to quit.
static OURS: AtomicBool = AtomicBool::new(false);

/// Jnana's own decision to quit. Nothing else calls the platform's quit, so a
/// quit of its own (an update's restart too) is never held.
pub(crate) fn quit_now(cx: &mut App) {
    OURS.store(true, Ordering::SeqCst);
    cx.set_global(Quitting);
    cx.quit();
}

/// Whether [`quit_now`] has run: asked where macOS brings a quit.
#[cfg(target_os = "macos")]
pub(crate) fn ours() -> bool {
    OURS.load(Ordering::SeqCst)
}

/// A quit from outside was held while the install that began then was under
/// way.
struct HeldForInstall(Instant);

impl Global for HeldForInstall {}

/// A quit that comes from outside (log out, restart, shut down, the Dock,
/// another program). `true`: it is held, and the question ⌘Q shows is up.
/// `false`, it goes on: nothing is at stake, there is no window to ask in, or
/// it was held already for the question still there (asked twice, Jnana
/// goes). During an install a second one goes on only once the install has
/// stood [`jnana_db::limits::INSTALL_HOLDS_QUIT`].
pub(crate) fn hold_outside_quit(cx: &mut App) -> bool {
    let Some((window, workspace)) = cx.try_global::<MainWindow>().map(|m| (m.window, m.workspace.clone())) else { return false };
    if cx.try_global::<Asking>().is_some_and(|a| a.0.upgrade().is_some()) {
        return false;
    }
    let held = window.update(cx, |_, window, cx| {
        workspace.update(cx, |this, cx| {
            // Writing is what quitting does anyway; a file that can't be
            // written is one of the things ⌘Q asks about.
            let unsaved = this.save_for_leaving(cx);
            if unsaved.is_empty() && !this.would_ask(cx) {
                return false;
            }
            // An install that hangs must not need Force Quit, and two quick
            // presses must not end one that is swapping the app.
            if let Some(since) = crate::update::updater(cx).read(cx).installing_since() {
                let again = cx.try_global::<HeldForInstall>().is_some_and(|held| held.0 == since);
                let stood = cx.background_executor().now().duration_since(since);
                if again && stood >= jnana_db::limits::INSTALL_HOLDS_QUIT.get() {
                    return false;
                }
                cx.set_global(HeldForInstall(since));
            }
            this.request_quit(window, cx);
            window.activate_window();
            true
        })
    });
    let held = matches!(held, Ok(Ok(true)));
    if held {
        cx.activate(true);
    }
    held
}

/// Quit and Close Window from anywhere the workspace's own handlers don't
/// reach (a dialog, the palette, a second window). Call once at startup.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &CloseWindow, cx| quit(cx));
    // No program that opened an SSH server's way outlives Jnana.
    cx.on_app_quit(|_| {
        jnana_db::end_ssh_programs();
        async {}
    })
    .detach();
}

/// Quits through the main window's checks; before it exists, at once.
fn quit(cx: &mut App) {
    // Deferred: the action may be dispatched while the window is borrowed.
    cx.defer(|cx| {
        let Some((window, workspace)) = cx.try_global::<MainWindow>().map(|m| (m.window, m.workspace.clone())) else {
            quit_now(cx);
            return;
        };
        let asked = window.update(cx, |_, window, cx| workspace.update(cx, |this, cx| this.request_quit(window, cx)).is_ok());
        if !matches!(asked, Ok(true)) {
            quit_now(cx);
        }
    });
}

/// The Dock icon (or opening the app again): the window comes forward.
pub(crate) fn reopen(cx: &mut App) {
    cx.activate(true);
    if let Some(window) = cx.try_global::<MainWindow>().map(|m| m.window) {
        _ = window.update(cx, |_, window, _| window.activate_window());
    }
}

impl Workspace {
    /// Makes `window` the one the close button and a focusless Quit ask.
    pub(super) fn watch_leaving(window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        cx.set_global(MainWindow { window: window.window_handle(), workspace: me.clone() });
        window.on_window_should_close(cx, move |window, cx| {
            let me = me.clone();
            window.defer(cx, move |window, cx| {
                _ = me.update(cx, |this, cx| this.request_quit(window, cx));
            });
            // The window stays: quitting closes it.
            false
        });
    }

    /// Saves everything, then quits; asks first only when something would be
    /// lost.
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.try_global::<Asking>().is_some_and(|a| a.0.upgrade().is_some()) {
            window.activate_window();
            return;
        }
        if Self::installing(cx) {
            self.show_note("Installing the update: Jnana restarts when it is done.", window, cx);
            return;
        }
        let asking = Rc::new(());
        cx.set_global(Asking(Rc::downgrade(&asking)));
        let unsaved = self.save_for_leaving(cx);
        let lost = self.ends(unsaved, cx);
        if lost.is_empty() {
            self.leave(asking, window, cx);
            return;
        }
        window.activate_window();
        let me = cx.entity().downgrade();
        let width = rems(28.).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, _| {
            let (me, asking) = (me.clone(), asking.clone());
            let card = lost
                .iter()
                .fold(ActionCard::dialog("quit-warning", "Quit Jnana?"), |card, (what, happens)| card.ends(what.clone(), *happens))
                .quiet("Cancel")
                .on_quiet(|_, window, cx| window.close_dialog(cx))
                .primary("Quit")
                .on_primary(move |_, window, cx| {
                    window.close_dialog(cx);
                    let asking = asking.clone();
                    _ = me.update(cx, |this, cx| {
                        // Said here: not asked about again, and no Roll back.
                        this.let_go_of_commits(None, cx);
                        // Stopped first, so the draft kept is what is left.
                        let applying = this.applying_edits(None, cx);
                        this.stop_applying_then(applying, window, cx, move |this, window, cx| this.leave(asking, window, cx));
                    });
                });
            // The card is its own frame.
            dialog.w(width).p_0().close_button(false).bg(transparent_black()).border_0().shadow_none().child(card)
        });
    }

    /// What quitting would end, the question's lines: a schema change being
    /// applied first, then the files that couldn't be written (`unsaved`).
    /// Reads only.
    fn ends(&self, unsaved: Vec<Ends>, cx: &App) -> Vec<Ends> {
        let mut lost = self.applying_ends(cx);
        lost.extend(unsaved);
        lost.extend(self.running_now(cx));
        lost.extend(Self::exporting_now(cx));
        lost.extend(self.unapplied_edits(cx));
        lost.extend(self.commits_under_way(None, cx).into_iter().map(|(_, what, then)| (what, then)));
        lost
    }

    /// Whether [`Self::request_quit`] would put something to the user rather
    /// than quit, files that can't be written apart. Reads only.
    fn would_ask(&self, cx: &mut Context<Self>) -> bool {
        Self::installing(cx) || !self.ends(Vec::new(), cx).is_empty() || !self.transactions_asked(&[], cx).is_empty()
    }

    fn installing(cx: &mut App) -> bool {
        *crate::update::updater(cx).read(cx).phase() == crate::update::Phase::Installing
    }

    /// The last step: each grid's uncommitted edits roll back (said by the
    /// question before), any other transaction with writes is asked about,
    /// then quit. `asking` lasts as long as those questions do. A server that
    /// doesn't answer the ROLLBACK is not waited for past
    /// [`jnana_db::limits::QUIT_ROLLBACK`]: it rolls back when the socket
    /// closes.
    fn leave(&mut self, asking: Rc<()>, window: &mut Window, cx: &mut Context<Self>) {
        // Whoever takes it goes on to the end: the last ROLLBACK's answer, or
        // the clock.
        let turn = Rc::new(Cell::new(Some(asking)));
        if self.every_query_tab().iter().any(|t| Self::rolls_back_on_quit(t, cx)) {
            // One clock for every grid together.
            let wait = cx.background_executor().timer(jnana_db::limits::QUIT_ROLLBACK.get());
            let clock = turn.clone();
            cx.spawn_in(window, async move |this, cx| {
                wait.await;
                if let Some(asking) = clock.take() {
                    _ = this.update_in(cx, |this, window, cx| this.finish_leaving(asking, window, cx));
                }
            })
            .detach();
        }
        self.roll_back_grids(turn, window, cx);
    }

    /// Rolls back one grid after another, then finishes, unless the clock has.
    fn roll_back_grids(&mut self, turn: Rc<Cell<Option<Rc<()>>>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asking) = turn.take() else { return };
        let edited = self.every_query_tab().into_iter().find(|t| Self::rolls_back_on_quit(t, cx));
        let Some(tab) = edited else {
            self.finish_leaving(asking, window, cx);
            return;
        };
        turn.set(Some(asking));
        let me = cx.entity().downgrade();
        tab.update(cx, |tab, cx| {
            tab.roll_back_edits_then(move |window, cx| _ = me.update(cx, |this, cx| this.roll_back_grids(turn, window, cx)), window, cx)
        });
    }

    /// Whether quitting rolls `tab`'s grid changes back. Not one whose COMMIT
    /// is under way: the question said its outcome will be unknown.
    fn rolls_back_on_quit(tab: &Entity<QueryTab>, cx: &App) -> bool {
        let t = tab.read(cx);
        t.has_unapplied_edits(cx) && !t.is_committing_edits(cx)
    }

    fn finish_leaving(&mut self, asking: Rc<()>, window: &mut Window, cx: &mut Context<Self>) {
        let given_up: Vec<_> =
            self.every_query_tab().into_iter().filter(|t| t.read(cx).has_unapplied_edits(cx)).map(|t| t.entity_id()).collect();
        self.flush_before_leaving(
            &given_up,
            window,
            cx,
            Box::new(move |_, go_on, _, cx| {
                let _asking = asking;
                if go_on {
                    jnana_query::abandon_exports(cx);
                    quit_now(cx);
                }
            }),
        );
    }

    /// Writes all that quitting keeps (drafts, the session, script files,
    /// terminals) and says what couldn't be written.
    pub(super) fn save_for_leaving(&mut self, cx: &mut Context<Self>) -> Vec<Ends> {
        let mut failed: Vec<Ends> = Vec::new();
        // A change nobody reported is found now, so its text is drafted as
        // any changed file's is.
        for tab in self.every_query_tab() {
            tab.update(cx, |t, cx| t.check_disk_now(cx));
        }
        let mut drafts = self.keep_drafts_for_leaving(cx);
        // A draft comes back only if the session file names it.
        let named = self.persist_session(cx);
        if !named {
            let untitled = |t: &&Entity<QueryTab>| self.leave_drafts.contains_key(&t.entity_id()) && t.read(cx).file_path().is_none();
            drafts += self.every_query_tab().iter().filter(untitled).count();
        }
        if drafts > 0 {
            failed.push((format!("The text of {drafts} untitled tab(s) couldn\u{2019}t be saved"), "It is lost."));
        }
        for tab in self.every_query_tab() {
            // Never written over unasked: its text is kept in a draft, and
            // the question says so only where that failed.
            if tab.read(cx).holds_text(cx) {
                if !named || self.held_draft(&tab, cx).is_none() {
                    let why = match tab.read(cx) {
                        t if t.asks_about_disk() => jnana_query::NotWritten::ChangedOnDisk,
                        t if t.changed_on_disk() => jnana_query::NotWritten::BeingChecked,
                        t if t.file_gone() => jnana_query::NotWritten::Gone,
                        _ => jnana_query::NotWritten::NotUtf8,
                    };
                    let words = why.words(&tab.read(cx).title());
                    failed.push((words, "Its latest edits are lost."));
                }
                continue;
            }
            if let Err(e) = crate::scripts::save_now(&tab, cx) {
                log::warn!("couldn\u{2019}t save before leaving: {e:#}");
                failed.push((format!("{} couldn\u{2019}t be saved: {e}", tab.read(cx).title()), "Its latest edits are lost."));
            }
        }
        for (_, terminal) in self.terminals.clone() {
            terminal.update(cx, |t, cx| t.write_saved(true, cx));
        }
        failed
    }

    /// Schema changes being applied now, and what stopping each means.
    pub(super) fn applying_ends(&self, cx: &App) -> Vec<Ends> {
        self.applying_edits(None, cx).iter().map(|tab| Self::applying_words(tab, cx)).collect()
    }

    /// Statements and code running now.
    pub(super) fn running_now(&self, cx: &App) -> Vec<Ends> {
        const RUNNING: &str = "The server may still finish it.";
        let connections = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        let name = |id: uuid::Uuid| connections.profile(id).map(|p| p.display_name()).unwrap_or_else(|| "a connection".into());
        let mut ends: Vec<Ends> = Vec::new();
        for tab in self.every_query_tab() {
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
        #[cfg(unix)]
        if let Some(runs) = crate::agents::code::run::CodeRuns::try_global(cx) {
            for run in runs.read(cx).live() {
                let on: Vec<String> = run.connections.iter().map(|id| name(*id)).collect();
                let on = if on.is_empty() { String::new() } else { format!(" on {}", on.join(", ")) };
                ends.push((format!("{} is running code{on}", run.agent), "The run stops."));
            }
        }
        ends
    }

    /// Results being written to files, their tabs closed or not.
    pub(super) fn exporting_now(cx: &App) -> Vec<Ends> {
        jnana_query::running_exports(cx).into_iter().map(|what| (what, "It stops: the file is not written.")).collect()
    }

    /// The sessions whose COMMIT is under way, of `only` or of every open
    /// connection.
    fn sessions_committing(&self, only: Option<Uuid>, cx: &App) -> Vec<SessionKey> {
        let connections = ConnectionRegistry::global(cx).read(cx);
        let ids = self.conns.tabs().iter().map(|c| c.id).filter(|id| only.is_none_or(|only| only == *id));
        let keys = ids.flat_map(|id| connections.sessions(id)).map(|view| view.key);
        keys.filter(|key| jnana_query::txn::commit_under_way(*key, cx) || connections.commit_unsent(*key)).collect()
    }

    /// Where each of them is, for the question; not those a grid sends
    /// ([`Self::unapplied_edits`] says them) when `only` is none.
    pub(super) fn commits_under_way(&self, only: Option<Uuid>, cx: &App) -> Vec<(SessionKey, String, &'static str)> {
        let tabs = self.every_query_tab();
        let mut found = Vec::new();
        for key in self.sessions_committing(only, cx) {
            let tab = tabs.iter().find(|t| t.read(cx).session_key(cx) == Some(key));
            if only.is_none() && tab.is_some_and(|t| t.read(cx).is_committing_edits(cx)) {
                continue;
            }
            let terminal = self.terminals.iter().map(|(_, t)| t).find(|t| t.read(cx).session_key() == Some(key));
            let place = match (tab, terminal) {
                (Some(tab), _) => tab.read(cx).title().to_string(),
                (None, Some(terminal)) => self.bar_title_of(terminal, cx).to_string(),
                (None, None) => ConnectionRegistry::global(cx).read(cx).profile(key.connection).map(|p| p.display_name()).unwrap_or_default(),
            };
            let (what, then) = jnana_query::txn::commit_words(key, &place, cx);
            found.push((key, what, then));
        }
        found
    }

    /// The user goes on over the COMMITs under way.
    pub(super) fn let_go_of_commits(&self, only: Option<Uuid>, cx: &mut App) {
        for key in self.sessions_committing(only, cx) {
            jnana_query::txn::let_go(key, cx);
        }
    }

    /// Grid edits not committed: those that ran roll back, those kept after a
    /// rollback aren't written to disk.
    pub(super) fn unapplied_edits(&self, cx: &App) -> Vec<Ends> {
        let changes = |n: usize| if n == 1 { "1 change".to_string() } else { format!("{n} changes") };
        let mut ends: Vec<Ends> = Vec::new();
        for tab in self.every_query_tab() {
            let t = tab.read(cx);
            if !t.has_unapplied_edits(cx) {
                continue;
            }
            // Its COMMIT can't be taken back: nothing is said to roll back.
            if t.is_committing_edits(cx) {
                ends.push(match t.own_session_key(cx) {
                    Some(key) => jnana_query::txn::commit_words(key, &t.title(), cx),
                    None => (format!("A commit is still under way, in {}", t.title()), jnana_query::txn::COMMIT_UNDER_WAY),
                });
                continue;
            }
            let (ran, kept) = t.uncommitted_changes(cx);
            if kept > 0 {
                ends.push((format!("{} not run, in {}", changes(kept), t.title()), if kept == 1 { "It is discarded." } else { "They are discarded." }));
            }
            if ran > 0 || kept == 0 {
                let what = if ran > 0 { format!("{} ran but {} committed, in {}", changes(ran), if ran == 1 { "isn’t" } else { "aren’t" }, t.title()) } else { format!("Changes not committed, in {}", t.title()) };
                ends.push((what, if ran == 1 { "It rolls back." } else { "They roll back." }));
            }
        }
        ends
    }

    /// Every query and table tab of every open connection.
    fn every_query_tab(&self) -> Vec<Entity<QueryTab>> {
        self.conns.tabs().iter().flat_map(|c| c.all().cloned()).collect()
    }
}
