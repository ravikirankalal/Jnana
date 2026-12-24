//! Phase 21 (decision 19, board BH f6): Disconnect asks one question for
//! the whole connection, naming what is at stake, then closes its tabs.
//!
//! "Disconnect postgres on localhost?" / "Its 4 tabs close." and a line for
//! each stake: an open transaction (it rolls back), a tab that isn't saved,
//! a statement running (it stops), an agent holding the connection (it
//! loses it). "Forget these tabs" (the old "Close and forget tabs") keeps
//! them from coming back next time. Cancel, Review tabs, Disconnect.
//!
//! On Disconnect: each unsaved tab asks Save / Don't save / Cancel as
//! closing it does (unsaved text is never dropped without that answer),
//! then each open transaction rolls back, then the connection closes. A
//! Cancel or a failed rollback stops there.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    v_flex,
};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::QueryTab;
use jnana_ui::system::DialogWords;
use uuid::Uuid;

use super::{Workspace, connection};
use crate::scripts;

/// What a Disconnect would cost, in the dialog's words.
struct Stakes {
    tabs: usize,
    lines: Vec<String>,
    unsaved: Vec<Entity<QueryTab>>,
    /// The first tab at stake, for Review tabs.
    review: Option<Review>,
}

#[derive(Clone)]
enum Review {
    Query(Entity<QueryTab>),
    Terminal(Entity<jnana_terminal::TerminalTab>),
}

impl Workspace {
    fn disconnect_stakes(&self, id: Uuid, cx: &mut Context<Self>) -> Stakes {
        let queries: Vec<Entity<QueryTab>> = self.conns.get(id).map(|c| c.strip()).unwrap_or_default();
        let terminals = self.terminals_of(id);
        let tabs = queries.len() + terminals.len();
        let mut lines = Vec::new();
        let mut review = None;
        // Open transactions: a terminal's by its name, the query tabs' as
        // their session.
        let keys = connection::sessions_with_transaction(id, cx);
        for key in &keys {
            let terminal = terminals.iter().find(|t| t.read(cx).session_key() == Some(*key)).cloned();
            let name = match &terminal {
                Some(t) => self.terminal_title_of(t).to_string(),
                None => "A query session".to_string(),
            };
            lines.push(format!("\u{25CB} {name} has an open transaction: it rolls back."));
            if review.is_none() {
                review = terminal.map(Review::Terminal);
            }
        }
        // Values typed and kept after a rollback are in no transaction: they
        // go with the tab.
        for tab in &queries {
            let t = tab.read(cx);
            let (_, kept) = t.uncommitted_changes(cx);
            if kept > 0 {
                let changes = if kept == 1 { "1 change".to_string() } else { format!("{kept} changes") };
                lines.push(format!("{changes} in {} haven\u{2019}t run: they are discarded.", t.title()));
                review.get_or_insert_with(|| Review::Query(tab.clone()));
            }
        }
        for tab in queries.iter().filter(|q| q.read(cx).is_running()) {
            lines.push(format!("{} is running: it stops.", tab.read(cx).title()));
            review.get_or_insert_with(|| Review::Query(tab.clone()));
        }
        for t in terminals.iter().filter(|t| t.read(cx).is_running()) {
            lines.push(format!("{} is running: it stops.", self.terminal_title_of(t)));
            review.get_or_insert_with(|| Review::Terminal(t.clone()));
        }
        let unsaved: Vec<Entity<QueryTab>> = queries.iter().filter(|q| scripts::needs_close_prompt(q, cx)).cloned().collect();
        for tab in &unsaved {
            lines.push(format!("\u{2022} {} isn\u{2019}t saved.", tab.read(cx).title()));
            review.get_or_insert_with(|| Review::Query(tab.clone()));
        }
        if let Some(hold) = crate::agents::hold_of(id, cx) {
            let agent = crate::agents::shown_name(Some(id), &hold.agent, cx);
            lines.push(format!("{agent} loses the connection."));
        }
        Stakes { tabs, lines, unsaved, review }
    }

    /// The header ▾'s Disconnect… (and the palette's Close connection):
    /// the question, then the close. `forget` starts the "Forget these
    /// tabs" box ticked.
    pub(super) fn request_disconnect_dialog(&mut self, id: Uuid, forget: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.get(id).is_none() {
            return;
        }
        let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let stakes = self.disconnect_stakes(id, cx);
        let title: SharedString = format!("Disconnect {name}?").into();
        let first: SharedString =
            if stakes.tabs == 1 { "Its tab closes.".into() } else { format!("Its {} tabs close.", stakes.tabs).into() };
        let lines: Vec<SharedString> = stakes.lines.into_iter().map(SharedString::from).collect();
        let unsaved = stakes.unsaved;
        let review = stakes.review;
        let forget = Rc::new(Cell::new(forget));
        let this = cx.entity().downgrade();
        // 440px as drawn (at Jnana's 15px rem), as the transaction guard.
        let width = rems(29.3333).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let body = format!("{first} {}", lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(" "));
            let review_button = review.clone().map(|r| {
                let this = this.clone();
                Button::new("disconnect-review").outline().label("Review tabs").on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    _ = this.update(cx, |ws, cx| ws.review_tab(&r, window, cx));
                })
            });
            let go = {
                let this = this.clone();
                let unsaved = unsaved.clone();
                let forget = forget.clone();
                move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut gpui_kit::App| {
                    window.close_dialog(cx);
                    let unsaved = unsaved.clone();
                    let forget = forget.get();
                    _ = this.update(cx, |ws, cx| ws.disconnect_after_unsaved(id, unsaved, forget, window, cx));
                }
            };
            let forget_box = {
                let forget = forget.clone();
                Checkbox::new("disconnect-forget").label("Forget these tabs").checked(forget.get()).on_click(move |on, window, _| {
                    forget.set(*on);
                    window.refresh();
                })
            };
            dialog
                .w(width)
                .centered()
                .close_button(false)
                .title(DialogWords::new("disconnect-title", title.clone()))
                .child(
                    v_flex()
                        .id("disconnect-body")
                        .test_support()
                        .role(gpui_kit::Role::Group)
                        .aria_label(SharedString::from(body))
                        .gap_1()
                        .text_sm()
                        .text_color(muted)
                        .child(div().child(first.clone()))
                        .children(lines.iter().map(|l| div().child(l.clone())))
                        .child(div().pt_2().child(forget_box)),
                )
                .footer(
                    DialogFooter::new()
                        .w_full()
                        .child(Button::new("disconnect-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(div().flex_1())
                        .children(review_button)
                        .child(Button::new("disconnect-go").danger().label("Disconnect").on_click(go)),
                )
        });
    }

    /// Review tabs: the first tab at stake comes forward.
    fn review_tab(&mut self, review: &Review, window: &mut Window, cx: &mut Context<Self>) {
        match review {
            Review::Query(tab) => {
                self.conns.show_query(tab);
                self.focus_front(window, cx);
                cx.notify();
            }
            Review::Terminal(t) => self.select_terminal(t, window, cx),
        }
    }

    /// Each unsaved tab asks in turn (Save, Don't save, Cancel); then the
    /// transactions roll back and the connection closes.
    fn disconnect_after_unsaved(&mut self, id: Uuid, mut unsaved: Vec<Entity<QueryTab>>, forget: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A tab saved or closed meanwhile no longer asks.
        unsaved.retain(|t| scripts::needs_close_prompt(t, cx));
        if unsaved.is_empty() {
            self.disconnect_rolling_back(id, forget, window, cx);
            return;
        }
        let tab = unsaved.remove(0);
        self.show_query_for_prompt(&tab, window, cx);
        self.unsaved_prompt(
            tab,
            window,
            cx,
            Box::new(move |this, go_on, window, cx| {
                if go_on {
                    this.disconnect_after_unsaved(id, unsaved, forget, window, cx);
                }
            }),
        );
    }

    /// The tab a prompt is about, in front while it asks.
    fn show_query_for_prompt(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        self.conns.show_query(tab);
        self.focus_front(window, cx);
        cx.notify();
    }

    fn disconnect_rolling_back(&mut self, id: Uuid, forget: bool, window: &mut Window, cx: &mut Context<Self>) {
        let keys = connection::sessions_with_transaction(id, cx);
        if keys.is_empty() {
            // Nothing to roll back: close now, inside this update (the
            // callback path below would update the Workspace re-entrantly).
            self.close_connection(id, forget, window, cx);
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
                _ = this.update(cx, |this, cx| this.close_connection(id, forget, window, cx));
            });
        });
    }
}
