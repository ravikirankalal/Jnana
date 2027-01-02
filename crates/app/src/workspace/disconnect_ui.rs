//! Close connection (board `close-connection`): closes a connection's tabs
//! and ends its session, asking first only where something is lost or stops.
//! The tabs are always remembered, so no text is at stake: it is written to
//! disk before anything goes, and a write that fails stops the close.
//!
//! "Close Shop?" has one line for each stake, from what can't be got back to
//! what merely stops: changes in an open transaction roll back, grid changes
//! that haven't run are discarded, edits whose save fails are lost (a file
//! changed on disk keeps them in a draft, so it is no stake), a running
//! query stops, an agent loses the connection. The first line
//! carries the most weight; "Show" brings its tab forward. Cancel, Close
//! connection. With nothing at stake it closes at once, and the status bar
//! offers Reopen.
//!
//! The same dialog, with only what would stop, asks before several tabs close
//! together ("Close 3 tabs to the right?"; `close_others.rs`).
//!
//! Not here: what is written and remembered (`restore_ui.rs`), the close
//! itself (`workspace.rs`), ending a session with the tabs kept
//! (`connection.rs`), the status bar's note (`status_bar.rs`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, EntityId, FontWeight,InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::{NotWritten, QueryTab};
use jnana_ui::system::{AgentMark, Answers, DialogWords, MarkColumn, MarkKind, Question as _, StateMark};
use uuid::Uuid;

use super::bar_order::BarTab;
use super::{Workspace, connection};
use crate::agents::closing::Gone;

/// Something a tab's close costs, by what it is: its run, an agent's card,
/// or edits that can't reach their file.
pub(super) type Stop = (EntityId, MarkKind);

fn stop_of(stake: &Stake) -> Option<Stop> {
    let id = match stake.show.as_ref()? {
        Review::Query(q) => q.entity_id(),
        Review::Terminal(t) => t.entity_id(),
        Review::Edit(t) => t.entity_id(),
    };
    match &stake.mark {
        Mark::State(kind) => Some((id, *kind)),
        Mark::Agent(_) => None,
    }
}

/// What the question's go button runs.
type Then = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// One thing closing would cost.
struct Stake {
    mark: Mark,
    words: SharedString,
    /// The tab to show, where there is one.
    show: Option<Review>,
}

/// What stands in front of a stake's words.
enum Mark {
    State(MarkKind),
    Agent(String),
}

#[derive(Clone)]
enum Review {
    Query(Entity<QueryTab>),
    Terminal(Entity<jnana_terminal::TerminalTab>),
    Edit(Entity<jnana_schema::EditSchemaTab>),
}

fn changes(n: usize) -> String {
    if n == 1 { "1 change".to_string() } else { format!("{n} changes") }
}

impl Workspace {
    /// What closing `id` would cost, the most important first.
    fn close_stakes(&self, id: Uuid, cx: &mut Context<Self>) -> Vec<Stake> {
        let queries: Vec<Entity<QueryTab>> = self.conns.get(id).map(|c| c.strip()).unwrap_or_default();
        let terminals = self.terminals_of(id);
        let mut stakes = Vec::new();
        // A schema change being applied, first: what stopping it means.
        for tab in self.applying_edits(Some(id), cx) {
            let (what, stopping) = Self::applying_words(&tab, cx);
            let words = format!("{what}. {}", stopping.trim_end_matches('.'));
            stakes.push(Stake { mark: Mark::State(MarkKind::Running), words: words.into(), show: Some(Review::Edit(tab)) });
        }
        // A COMMIT under way can't be taken back: nothing is said to roll back.
        let committing = self.commits_under_way(Some(id), cx);
        for (key, what, then) in &committing {
            let terminal = terminals.iter().find(|t| t.read(cx).session_key() == Some(*key)).cloned();
            let query = queries.iter().find(|q| q.read(cx).session_key(cx) == Some(*key)).cloned();
            let show = terminal.map(Review::Terminal).or_else(|| query.map(Review::Query));
            let words = format!("{what}. {}", then.trim_end_matches('.'));
            stakes.push(Stake { mark: Mark::State(MarkKind::Running), words: words.into(), show });
        }
        // Open transactions: they roll back.
        let mut keys = connection::sessions_with_transaction(id, cx);
        keys.retain(|key| !committing.iter().any(|(k, _, _)| k == key));
        for key in &keys {
            let terminal = terminals.iter().find(|t| t.read(cx).session_key() == Some(*key)).cloned();
            let query = queries.iter().find(|q| q.read(cx).session_key(cx) == Some(*key)).cloned();
            // Which one, when there are several.
            let place = match (&terminal, &query) {
                _ if keys.len() == 1 => String::new(),
                (Some(t), _) => format!(" in {}", self.bar_title_of(t, cx)),
                (None, Some(q)) => format!(" in {}", self.query_tab_title(id, q, cx)),
                (None, None) => String::new(),
            };
            let writes = ConnectionRegistry::global(cx).read(cx).txn(*key).filter(|x| !x.uncounted()).map(|x| x.writes.to_vec().len());
            let words = match writes {
                Some(1) => format!("1 change rolls back{place}"),
                Some(n) if n > 1 => format!("{n} changes roll back{place}"),
                _ => format!("An open transaction rolls back{place}"),
            };
            let show = terminal.map(Review::Terminal).or_else(|| query.map(Review::Query));
            stakes.push(Stake { mark: Mark::State(MarkKind::Uncommitted), words: words.into(), show });
        }
        // Values typed and kept, in no transaction: they go with the tab.
        for tab in &queries {
            let t = tab.read(cx);
            let (_, kept) = t.uncommitted_changes(cx);
            if kept > 0 {
                let verb = if kept == 1 { "hasn\u{2019}t run is" } else { "haven\u{2019}t run are" };
                let words = format!("{} in {} that {verb} discarded", changes(kept), self.query_tab_title(id, tab, cx));
                stakes.push(Stake { mark: Mark::State(MarkKind::NotRun), words: words.into(), show: Some(Review::Query(tab.clone())) });
            }
        }
        // Edits that can't reach their file.
        for tab in &queries {
            // Tried once more first: a save that works now loses nothing.
            // A file changed on disk loses nothing: its text is kept, and
            // comes back with the tab (`keep_typed`).
            let Some(why @ NotWritten::Failed(_)) = tab.update(cx, |t, cx| t.save_for_close(cx)) else { continue };
            let words = format!("{}. Its latest edits are lost", why.words(&self.query_tab_title(id, tab, cx)));
            stakes.push(Stake { mark: Mark::State(MarkKind::Failed), words: words.into(), show: Some(Review::Query(tab.clone())) });
        }
        stakes.extend(self.stop_stakes(id, &queries, &terminals, cx));
        // One that has left is not connected: closing takes nothing from it.
        if let Some(hold) = crate::agents::hold_of(id, cx).filter(|h| h.left.is_none()) {
            let agent = crate::agents::shown_name(Some(id), &hold.agent, cx);
            stakes.push(Stake { words: format!("{agent} loses the connection").into(), mark: Mark::Agent(agent), show: None });
        }
        stakes
    }

    /// What closing these tabs of `id` would stop: statements running, and
    /// what an agent waits for the user to answer.
    fn stop_stakes(
        &self,
        id: Uuid,
        queries: &[Entity<QueryTab>],
        terminals: &[Entity<jnana_terminal::TerminalTab>],
        cx: &mut Context<Self>,
    ) -> Vec<Stake> {
        let mut stakes = Vec::new();
        // What runs stops.
        let mut running: Vec<(SharedString, Review)> =
            queries.iter().filter(|q| q.read(cx).is_running()).map(|q| (self.query_tab_title(id, q, cx), Review::Query(q.clone()))).collect();
        for t in terminals.iter().filter(|t| t.read(cx).is_running()) {
            running.push((self.bar_title_of(t, cx), Review::Terminal(t.clone())));
        }
        let one = running.len() == 1;
        for (title, review) in running {
            let words: SharedString = if one { "The running query stops".into() } else { format!("The query running in {title} stops").into() };
            stakes.push(Stake { mark: Mark::State(MarkKind::Running), words, show: Some(review) });
        }
        // What an agent asked and the user hasn't answered: it won't run.
        let holder = crate::agents::hold_of(id, cx).map(|h| h.agent);
        let named = |program: Option<String>, cx: &gpui_kit::App| {
            program.or_else(|| holder.clone()).map_or_else(|| "The agent".to_string(), |p| crate::agents::shown_name(Some(id), &p, cx))
        };
        let mut waiting: Vec<(String, &str, Review)> = Vec::new();
        for t in terminals {
            let tab = t.read(cx);
            if tab.awaits_approval() || tab.ask().is_some() {
                let program = tab.agent_name().map(str::to_string);
                waiting.push((named(program, cx), "statement", Review::Terminal(t.clone())));
            }
        }
        for q in queries {
            let tab = q.read(cx);
            if let Some(agent) = tab.delete_asking() {
                waiting.push((named(Some(agent.to_string()), cx), "deletion", Review::Query(q.clone())));
            } else if tab.results_controls().read(cx).agent_asking() {
                waiting.push((named(None, cx), "change", Review::Query(q.clone())));
            }
        }
        for (agent, what, review) in waiting {
            let words = format!("{agent}\u{2019}s {what} waiting for your answer won\u{2019}t run");
            stakes.push(Stake { mark: Mark::State(MarkKind::Waiting), words: words.into(), show: Some(review) });
        }
        stakes
    }

    /// Edits of these file tabs that can't reach their files: closing keeps
    /// them only for ⌘⇧T.
    fn unsaved_stakes(&self, queries: &[Entity<QueryTab>], cx: &mut Context<Self>) -> Vec<Stake> {
        let mut stakes = Vec::new();
        for tab in queries {
            // Tried once more first: a save that works now loses nothing.
            let Some(why) = tab.update(cx, |t, cx| t.save_for_close(cx)) else { continue };
            let file = tab.read(cx).file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let words = match why {
                NotWritten::ChangedOnDisk => format!("Edits not saved: {file} changed on disk"),
                NotWritten::BeingChecked => format!("Edits not saved: {file} is being checked for changes on disk"),
                NotWritten::Failed(reason) => format!("Edits not saved: {file} couldn\u{2019}t be saved: {reason}"),
                NotWritten::NotUtf8 => format!("Edits not saved: {file} isn\u{2019}t UTF-8 text"),
                NotWritten::Gone => format!("Edits not saved: {file} was deleted or moved"),
            };
            stakes.push(Stake { mark: Mark::State(MarkKind::Failed), words: words.into(), show: Some(Review::Query(tab.clone())) });
        }
        stakes
    }

    /// Before several tabs of `id` close together: where something would be
    /// stopped, or kept only for ⌘⇧T, and isn't yet in `agreed`, one
    /// question naming it all, then `then` with what was agreed to. Whether
    /// it asked. What needs a choice (open changes, unsaved text with no
    /// file) is asked about tab by tab.
    pub(super) fn ask_before_stopping(
        &mut self,
        id: Uuid,
        closing: &[BarTab],
        agreed: &[Stop],
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, Vec<Stop>, &mut Window, &mut Context<Self>) + 'static,
    ) -> bool {
        let queries: Vec<Entity<QueryTab>> = closing.iter().filter_map(|t| if let BarTab::Query(q) = t { Some(q.clone()) } else { None }).collect();
        let terminals: Vec<_> = closing.iter().filter_map(|t| if let BarTab::Terminal(t) = t { Some(t.clone()) } else { None }).collect();
        let mut stakes = self.unsaved_stakes(&queries, cx);
        stakes.extend(self.stop_stakes(id, &queries, &terminals, cx));
        let stops: Vec<Stop> = stakes.iter().filter_map(stop_of).collect();
        if stops.iter().all(|stop| agreed.contains(stop)) {
            return false;
        }
        let go = if closing.len() == 1 { "Close tab" } else { "Close tabs" };
        let then = move |ws: &mut Self, window: &mut Window, cx: &mut Context<Self>| then(ws, stops.clone(), window, cx);
        self.ask_over_stakes(id, title.to_string().into(), stakes, go, Rc::new(then), window, cx);
        true
    }

    /// Close connection, from anywhere: at once with nothing at stake, else
    /// after the question.
    pub fn request_close_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.get(id).is_none() {
            return;
        }
        let stakes = self.close_stakes(id, cx);
        if stakes.is_empty() {
            self.close_rolling_back(id, window, cx);
            return;
        }
        let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let title: SharedString = format!("Close {name}?").into();
        let close = move |ws: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            // Said above: not asked about, and not rolled back.
            ws.let_go_of_commits(Some(id), cx);
            let applying = ws.applying_edits(Some(id), cx);
            ws.stop_applying_then(applying, window, cx, move |ws, window, cx| ws.close_rolling_back(id, window, cx));
        };
        self.ask_over_stakes(id, title, stakes, "Close connection", Rc::new(close), window, cx);
    }

    /// The dialog of `stakes` on `id`: a line each with its Show, then Cancel
    /// and `go_label`, which runs `then`.
    fn ask_over_stakes(
        &mut self,
        id: Uuid,
        title: SharedString,
        stakes: Vec<Stake>,
        go_label: &'static str,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let said: SharedString = stakes.iter().map(|s| format!("{}.", s.words)).collect::<Vec<_>>().join(" ").into();
        let stakes = Rc::new(stakes);
        let this = cx.entity().downgrade();
        // 440px as drawn (at Jnana's 15px rem), as the transaction guard.
        let width = rems(29.3333).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, cx| {
            let theme = cx.theme();
            let (ink, muted) = (theme.popover_foreground, theme.muted_foreground);
            let lines: Vec<AnyElement> = stakes
                .iter()
                .enumerate()
                .map(|(i, stake)| {
                    let mark = match &stake.mark {
                        Mark::State(kind) => StateMark::new(*kind).tight().into_any_element(),
                        Mark::Agent(agent) => AgentMark::new(format!("close-mark-{i}"), agent.clone()).small().into_any_element(),
                    };
                    let show = stake.show.clone().map(|review| {
                        let this = this.clone();
                        Button::new(SharedString::from(format!("close-show-{i}")))
                            .ghost()
                            .xsmall()
                            .label("Show")
                            .text_color(muted)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                _ = this.update(cx, |ws, cx| ws.review_tab(id, &review, window, cx));
                            })
                    });
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(MarkColumn::new(mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(if i == 0 { ink } else { muted })
                                .font_weight(if i == 0 { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                                .child(DialogWords::new(format!("close-line-{i}"), stake.words.clone())),
                        )
                        .children(show)
                        .into_any_element()
                })
                .collect();
            let go = {
                let (this, then) = (this.clone(), then.clone());
                move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut gpui_kit::App| {
                    window.close_dialog(cx);
                    _ = this.update(cx, |ws, cx| then(ws, window, cx));
                }
            };
            dialog
                .w(width)
                .centered()
                .close_button(false)
                .title(DialogWords::new("close-title", title.clone()))
                // The lines' Show buttons take the keys like the footer's.
                .child(Answers::new(
                    v_flex()
                        .id("close-body")
                        .test_support()
                        .role(gpui_kit::Role::Group)
                        .aria_label(said.clone())
                        .gap_1()
                        .text_sm()
                        .children(lines),
                ))
                .question(
                    DialogFooter::new()
                        .w_full()
                        .child(div().flex_1())
                        .child(Button::new("close-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("close-go").danger().label(go_label).on_click(go)),
                )
        });
    }

    /// Show: the tab at stake comes forward, on its connection.
    fn review_tab(&mut self, id: Uuid, review: &Review, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.active_id() != Some(id) {
            self.switch_connection(id, window, cx);
        }
        match review {
            Review::Query(tab) => {
                self.conns.show_query(tab);
                self.focus_front(window, cx);
                cx.notify();
            }
            Review::Terminal(t) => self.select_terminal(t, window, cx),
            Review::Edit(t) => self.select_edit(t, window, cx),
        }
    }

    /// Answers every question an agent waits at on `id`, which is going
    /// (`gone`), before anything there is cancelled or closed.
    pub(super) fn answer_agent_waits(&mut self, id: Uuid, gone: Gone, window: &mut Window, cx: &mut Context<Self>) {
        let terminals = self.terminals_of(id);
        let files: Vec<Entity<QueryTab>> = self.conns.get(id).map(|c| c.strip()).unwrap_or_default();
        crate::agents::closing::connection_gone(id, gone, &terminals, &files, window, cx);
    }

    /// The connection stays open: what was typed could not be kept.
    pub(super) fn say_not_closed(&mut self, id: Uuid, why: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        log::warn!("{id} not closed: {why}");
        self.show_note(&format!("{name} stays open. {why}"), window, cx);
    }

    /// Keeps what was typed, rolls the open transactions back, then closes.
    /// A failed write or rollback stops there, with the tabs open.
    fn close_rolling_back(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // Before anything is rolled back or stopped.
        if let Err(why) = self.keep_typed(id, cx) {
            self.say_not_closed(id, &why, window, cx);
            return;
        }
        // What an agent waits for here is answered first: the user took the
        // connection away, and everything after says so.
        self.answer_agent_waits(id, Gone::Closed, window, cx);
        let keys = connection::sessions_with_transaction(id, cx);
        if keys.is_empty() {
            // Nothing to roll back: close now, inside this update (the
            // callback path below would update the Workspace re-entrantly).
            self.close_connection(id, window, cx);
            return;
        }
        // Running statements stop first: a rollback waits for the
        // session's running statement, which may never end on its own.
        for q in self.conns.get(id).map(|c| c.strip()).unwrap_or_default() {
            if q.read(cx).is_running() {
                q.update(cx, |t, cx| t.cancel(cx));
            }
        }
        for t in self.terminals_of(id) {
            if t.read(cx).is_running() {
                t.update(cx, |t, cx| t.cancel(cx));
            }
        }
        // Each terminal's writes before the rollback: said when it comes back (14l).
        self.watch_close_rollbacks(id, cx);
        let this = cx.entity().downgrade();
        jnana_query::txn::roll_back_each(keys, window, cx, move |window, cx| {
            // The rollbacks may answer at once (already ended), still
            // inside this Workspace update: close once it has ended. A
            // failed rollback never gets here, so its tabs stay open.
            window.defer(cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.close_connection(id, window, cx));
            });
        });
    }
}
