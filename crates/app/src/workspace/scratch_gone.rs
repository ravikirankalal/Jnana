//! The window's side of the scratch tab's end: the old files are moved into
//! scripts away from its thread, a session tab that names one waits for its
//! script, and the person is told once, in a toast that stays until closed,
//! what moved or couldn't.
//!
//! Not here: the move itself (`scratch_move.rs`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::{AppContext as _, Context, Entity, Focusable as _, SharedString, Task, Window};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;
use crate::scratch_move::{self, Outcome};
use crate::scripts;

struct MovedToast;
struct StillMovingToast;

/// How long a move may take before the person is told it is still going.
const SLOW: Duration = Duration::from_secs(10);

impl Workspace {
    /// Starts moving the scratch files in `dir` into scripts. The task ends
    /// with the words said of it (none: there was nothing to say).
    pub fn move_scratch_files(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) -> Task<Vec<String>> {
        let Some(job) = scratch_move::job(dir, cx) else { return Task::ready(Vec::new()) };
        self.scratch_moving += 1;
        let moving = cx.background_spawn(async move { job.run() });
        let slow = cx.background_executor().timer(SLOW);
        cx.spawn_in(window, async move |this, cx| {
            slow.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.scratch_moving > 0 {
                    let words = "Your old scratch text is still being moved into scripts. A tab that had it fills when that is done.";
                    window.push_notification(toast::<StillMovingToast>("Still moving", words.into(), NotificationType::Info), cx);
                }
            });
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = moving.await;
            this.update_in(cx, |this, window, cx| this.scratch_moved(outcome, window, cx)).unwrap_or_default()
        })
    }

    fn scratch_moved(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        self.scratch_moving -= 1;
        // The Scripts panel lists the new files at once.
        for new in outcome.moved.iter().chain(&outcome.unowned) {
            jnana_scripts::note_written(new, cx);
        }
        if self.scratch_moving == 0 {
            self.read_waiting(window, cx);
        }
        let moved = moved_words(&outcome);
        let failed = failed_words(&outcome);
        let said: Vec<String> = moved.iter().chain(failed.iter()).cloned().collect();
        // One notice for both, so neither covers the other.
        let (title, kind): (SharedString, _) = match (&moved, outcome.failed.len()) {
            (_, 0) => ("The scratch tab is gone".into(), NotificationType::Info),
            (None, 1) => ("A scratch file couldn’t be moved".into(), NotificationType::Warning),
            (None, n) => (format!("{n} scratch files couldn’t be moved").into(), NotificationType::Warning),
            (Some(_), 1) => ("The scratch tab is gone; one file couldn’t be moved".into(), NotificationType::Warning),
            (Some(_), n) => (format!("The scratch tab is gone; {n} files couldn’t be moved").into(), NotificationType::Warning),
        };
        if !said.is_empty() {
            window.push_notification(toast::<MovedToast>(title, said.join(" "), kind), cx);
        }
        cx.notify();
        said
    }

    /// Reads the waiting tabs' scripts away from the window's thread (their
    /// folder may be slow), then fills each.
    fn read_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting: Vec<PathBuf> = self.scratch_waiting.iter().map(|(_, old)| old.clone()).collect();
        if waiting.is_empty() {
            return;
        }
        let reading = cx.background_spawn(async move {
            waiting
                .into_iter()
                .map(|old| {
                    let new = scratch_move::now(&old);
                    let read = new.is_file().then(|| jnana_scripts::read_script(&new));
                    (old, new, read)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // One by one: a session saved in between still names the rest.
                for (old, new, read) in read {
                    if let Some(at) = this.scratch_waiting.iter().position(|(_, waiting)| *waiting == old) {
                        let (tab, _) = this.scratch_waiting.remove(at);
                        this.fill_waiting(tab, &new, read, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// A tab for a session's old file `old`, held until the move is done.
    pub(super) fn waiting_tab(&mut self, id: Uuid, old: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Entity<QueryTab> {
        let tab = cx.new(|cx| QueryTab::new(Some(id), String::new(), false, window, cx));
        self.scratch_waiting.push((tab.clone(), old));
        tab
    }

    /// The file `tab` is still waiting for, as long as nothing was typed in it.
    pub(super) fn waits_for(&self, tab: &Entity<QueryTab>, cx: &gpui_kit::App) -> Option<PathBuf> {
        let (_, old) = self.scratch_waiting.iter().find(|(waiting, _)| waiting == tab)?;
        tab.read(cx).sql(cx).is_empty().then(|| old.clone())
    }

    /// Puts the script at `new` (`read`: its text, `None` when there is no
    /// file) where the waiting tab `tab` stands, moving
    /// neither the front tab, the current connection nor the keyboard (unless
    /// the tab it was in goes). What was typed in the waiting tab meanwhile
    /// stays there, and the script opens beside it, as it does beside a tab
    /// an agent holds.
    fn fill_waiting(&mut self, tab: Entity<QueryTab>, new: &Path, read: Option<std::io::Result<String>>, window: &mut Window, cx: &mut Context<Self>) {
        // Closed while it waited.
        let Some((id, _)) = self.conns.locate(&tab) else { return };
        let blank = tab.read(cx).file_path().is_none() && tab.read(cx).sql(cx).is_empty();
        let active = self.conns.active_id();
        let was_shown = self.active_tab() == Some(&tab);
        // Noted before anything goes: a tab in front need not have the
        // keyboard (a side panel's filter may).
        let had_keyboard = tab.read(cx).editor().focus_handle(cx).is_focused(window) || tab.focus_handle(cx).contains_focused(window, cx);
        let nobody = window.focused(cx).is_none();
        let Some((front, other)) = self.conns.get(id).map(|c| (c.front_query().cloned(), c.other_front)) else { return };
        let Some(at) = self.bar_tabs(id).iter().position(|t| t.entity_id() == tab.entity_id()) else { return };
        let file = read.map(|read| {
            let file = scripts::open_read_tab(new, read, id, window, cx);
            let held = self.held.contains(&id);
            file.update(cx, |q, cx| {
                q.set_held(held, cx);
                q.run_when_shown();
            });
            // Not `add_tab`, which brings the tab to the keyboard.
            self.conns.add_query(id, file.clone());
            self.place_in_bar_at(id, file.entity_id(), at);
            self.follow_tab(&file, window, cx);
            file
        });
        // A file that held nothing brings no tab, but leaves one to type in.
        let gone = blank && !crate::agents::file_held(tab.entity_id(), cx) && (file.is_some() || self.bar_tabs(id).len() > 1);
        if gone && let Some(removed) = self.conns.remove_query(&tab) {
            self.forget_in_bar(removed.entity_id());
            self.drop_queries(&[removed], cx);
        }
        match (other, front) {
            (Some(other), _) => {
                self.conns.show_other(id, other);
            }
            (None, Some(front)) if !(gone && front == tab) => {
                self.conns.show_query(&front);
            }
            (None, _) => {
                if let Some(file) = &file {
                    self.conns.show_query(file);
                }
            }
        }
        if let Some(active) = active {
            self.conns.activate(active);
        }
        if gone && (had_keyboard || (was_shown && nobody)) {
            self.focus_front(window, cx);
        }
        self.sync_open_tables(cx);
        self.persist_session(cx);
    }
}

fn toast<T: 'static>(title: impl Into<SharedString>, message: String, kind: NotificationType) -> Notification {
    Notification::new().id::<T>().title(title).message(SharedString::from(message)).with_type(kind).autohide(false).placement(gpui_kit::Anchor::BottomRight)
}

fn listed(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| scripts::display_path(p)).collect::<Vec<_>>().join(", ")
}

fn moved_words(outcome: &Outcome) -> Option<String> {
    let mut said = Vec::new();
    if !outcome.moved.is_empty() {
        said.push(format!("Its text is now an ordinary script in the connection’s scripts: {}.", listed(&outcome.moved)));
    }
    if !outcome.unowned.is_empty() {
        said.push(format!("Of connections no longer here: {} (File › Open opens it).", listed(&outcome.unowned)));
    }
    (!said.is_empty()).then(|| said.join(" "))
}

fn failed_words(outcome: &Outcome) -> Option<String> {
    let said: Vec<String> = outcome.failed.iter().map(|(what, why)| format!("{what} is kept as it was: {why}.")).collect();
    (!said.is_empty()).then(|| format!("{} Jnana tries again at the next start.", said.join(" ")))
}
