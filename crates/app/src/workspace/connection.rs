//! Connection upkeep in the window: Reconnect and Disconnect behind the
//! open-transaction guard, "Reconnect to apply" after an open connection was
//! edited, and the notice bar that offers it.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
    Window, div,
};
use jnana_connections::{ConnectionRegistry, SessionKey};
use jnana_query::txn::{self, GuardReason};
use jnana_ui::AppIcon;
use jnana_ui::system::{Band, IconButton, Tone};
use uuid::Uuid;

use super::Workspace;

/// Whether any session of `id` holds a transaction: one Jnana recorded (a
/// pending commit) or one the user's own statements opened.
pub(crate) fn has_open_transaction(id: Uuid, cx: &App) -> bool {
    !sessions_with_transaction(id, cx).is_empty()
}

/// The sessions of `id` whose open transaction holds writes, or may (MySQL
/// and MariaDB), Confirm commits on or off (`Transactions::uncommitted`):
/// Oracle commits on a clean disconnect, so these are never closed without
/// asking (the orchestrator's decision; `pending` covered Confirm commits
/// only).
pub(crate) fn uncommitted_sessions(id: Uuid, cx: &App) -> Vec<SessionKey> {
    txn::Transactions::try_global(cx)
        .map(|t| {
            let t = t.read(cx);
            // Not one the user already went on over (a COMMIT under way).
            t.open_sessions(id).into_iter().filter(|k| t.uncommitted(*k).is_some() && !txn::is_let_go(*k, cx)).collect()
        })
        .unwrap_or_default()
}

/// The tab whose writes `key`'s uncommitted transaction holds, as the
/// transaction book recorded it.
pub(crate) fn uncommitted_tab(key: SessionKey, cx: &App) -> Option<gpui_kit::EntityId> {
    txn::Transactions::try_global(cx).and_then(|t| t.read(cx).uncommitted(key).and_then(|p| p.tab()))
}

/// The sessions of `id` that hold a transaction, by id.
pub(crate) fn sessions_with_transaction(id: Uuid, cx: &App) -> Vec<SessionKey> {
    let mut keys: Vec<SessionKey> = uncommitted_sessions(id, cx);
    // Any other open one Jnana recorded (a BEGIN with no writes yet).
    for key in txn::pending_sessions(id, cx) {
        if !keys.contains(&key) && !txn::is_let_go(key, cx) {
            keys.push(key);
        }
    }
    let connections = ConnectionRegistry::global(cx).read(cx);
    for view in connections.sessions(id) {
        let live = view.state.as_ref().is_some_and(|s| s.txn.is_some() && s.link != jnana_db::Link::Lost);
        if live && !keys.contains(&view.key) && !txn::is_let_go(view.key, cx) {
            keys.push(view.key);
        }
    }
    keys.sort();
    keys
}

/// "Changes to nfs-prod are saved. Reconnect to apply them."
pub(crate) fn apply_text(name: &str) -> String {
    format!("Changes to {name} are saved. Reconnect to apply them.")
}

impl Workspace {
    /// Reconnects `id`: a lost session is replaced, an edited connection
    /// reopens with its new settings. With a transaction open, asks first
    /// (Cancel keeps the session).
    pub fn request_reconnect(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // Only lost sessions are replaced (their transactions went with
        // them): a live transaction elsewhere is not in the way.
        // So are sessions the server or their SSH tunnel has stopped
        // answering for: those are asked about too, and given up by name.
        let registry = ConnectionRegistry::global(cx).read(cx);
        let silent = registry.silent_sessions(id);
        let replaces_all = self.apply_pending.contains(&id)
            || ((registry.connection(id).is_none() || registry.tunnel_silent(id)) && silent.is_empty());
        let silent = if replaces_all { Vec::new() } else { silent };
        // A silent session is asked about when the screen has a transaction
        // there, or one can't be ruled out. What is given up is what is seen
        // here: the database leaves any other alone.
        let keys: Vec<SessionKey> = if replaces_all {
            sessions_with_transaction(id, cx)
        } else if silent.is_empty() {
            Vec::new()
        } else {
            let shown = sessions_with_transaction(id, cx);
            let asked = |s: &&jnana_db::SilentSession| s.open || shown.contains(&SessionKey::new(id, s.session));
            silent.iter().filter(asked).map(|s| SessionKey::new(id, s.session)).collect()
        };
        let by_name = !silent.is_empty();
        let go = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let lost: Vec<_> = this.conns.get(id).map(|c| c.all().filter(|t| t.read(cx).session_is_lost()).cloned().collect()).unwrap_or_default();
            if silent.is_empty() {
                this.reconnect_now(id, cx);
            } else {
                this.release_held(id, cx);
                ConnectionRegistry::global(cx).update(cx, |c, cx| c.reconnect_giving_up_silent(id, silent, cx));
                cx.notify();
            }
            // A tab whose lost session the pool closed has nothing for the
            // connection to replace: the user chose Reconnect, so it takes
            // one, once the answer is in and the connection's own is under
            // way.
            for tab in lost {
                tab.update(cx, |t, cx| t.join_connections_reconnect(window, cx));
            }
        };
        if keys.is_empty() {
            go(self, window, cx);
            return;
        }
        let this = cx.entity().downgrade();
        let then = move |window: &mut Window, cx: &mut App| {
            _ = this.update(cx, |this, cx| go(this, window, cx));
        };
        if by_name {
            txn::guard_silent(keys, window, cx, then);
        } else {
            txn::guard_each(keys, GuardReason::Reconnect, window, cx, then);
        }
    }

    /// Ends `id`'s session, asking first while a transaction is open.
    pub fn request_disconnect(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let go = move |cx: &mut App| {
            txn::forget_connection(id, cx);
            jnana_connections::acts::record(jnana_connections::acts::Subject::Connection(id), jnana_connections::acts::Did::Disconnected, Some(jnana_connections::acts::Who::User), cx);
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        };
        if !has_open_transaction(id, cx) {
            // An agent's questions there are answered first: none outlives
            // the session.
            self.answer_agent_waits(id, crate::agents::closing::Gone::Ended, window, cx);
            go(cx);
            return;
        }
        let keys = sessions_with_transaction(id, cx);
        let this = cx.entity().downgrade();
        txn::guard_each(keys, GuardReason::CloseConnection, window, cx, move |window, cx| {
            // A transaction opened while the question was up is asked about too.
            _ = this.update(cx, |this, cx| this.request_disconnect(id, window, cx));
        });
    }

    /// Connects (or reconnects) `id` now: the user's click is the go-ahead,
    /// so its restored tabs stop waiting.
    pub(super) fn reconnect_now(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.release_held(id, cx);
        let connections = ConnectionRegistry::global(cx);
        let replaces_all = self.apply_pending.contains(&id)
            || connections.read(cx).connection(id).is_none()
            || (connections.read(cx).tunnel_silent(id) && connections.read(cx).silent_sessions(id).is_empty());
        if replaces_all {
            txn::forget_connection(id, cx);
        }
        if self.apply_pending.remove(&id) {
            // New settings: a fresh session from the saved profile.
            self.apply_dismissed.remove(&id);
            connections.update(cx, |c, cx| {
                c.disconnect(id, cx);
                c.connect(id, jnana_connections::Asked::ByPerson, cx);
            });
        } else if connections.read(cx).connection(id).is_some() {
            connections.update(cx, |c, cx| c.reconnect(id, jnana_connections::Asked::ByPerson, cx));
        } else {
            connections.update(cx, |c, cx| c.connect(id, jnana_connections::Asked::ByPerson, cx));
        }
        cx.notify();
    }

    /// Whether `id` is a Production connection restored at launch that has
    /// not been connected yet: it waits for its Connect button, whatever
    /// brings it forward (a tab click, the palette, Back, a shortcut).
    pub(super) fn waits_for_click(&self, id: Uuid, cx: &App) -> bool {
        self.held.contains(&id)
            && super::restore_ui::is_production(id, cx)
            && self.connection_state(id, cx) != jnana_ui::status::ConnState::Connected
    }

    /// The user's own press to open `id`: an idle one connects as theirs, so
    /// that what an SSH tunnel asks comes up at once. Called before the tab
    /// opens; not where a click or a password is still wanted first, nor for
    /// an open they stopped.
    pub(crate) fn pressed_to_open(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let wants_password = self.conns.get(id).is_none() && jnana_connections::password_prompt::needs_password(id, cx);
        if wants_password || self.waits_for_click(id, cx) || self.terminals_of(id).iter().any(|t| t.read(cx).stopped_by_user()) {
            return;
        }
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect_pressed(id, cx));
    }

    /// Points the window at `id`. `switch_to` connects, except a connection
    /// whose last connect failed (defect 5: it keeps Failed and its Retry);
    /// a connection that waits for its click drops that attempt at once.
    pub(super) fn point_at(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // Its panels come with it (and go back when an agent's opening is
        // undone behind the user's).
        self.sync_connection_panels(cx);
        let waits = self.waits_for_click(id, cx);
        // Run 12d: an open the user stopped (Esc) stays stopped; only their
        // Retry (or an agent's run) connects it.
        let stopped = self.terminals_of(id).iter().any(|t| t.read(cx).stopped_by_user());
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.switch_to(id, stopped, cx);
            if waits {
                c.disconnect(id, cx);
            }
        });
    }

    /// Makes `id` the connection in front, as the user asked: it connects
    /// and its held tabs run again, unless it waits for its click.
    pub(super) fn bring_forward(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let waits = self.waits_for_click(id, cx);
        self.point_at(id, cx);
        if !waits {
            self.release_held(id, cx);
        }
    }

    /// Lets `id`'s held tabs (restored at launch) run again.
    pub(super) fn release_held(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.held.remove(&id);
        self.release_held_terminals(id, cx);
        let Some(tabs) = self.conns.get(id).map(|t| t.strip()) else { return };
        for tab in tabs {
            tab.update(cx, |tab, cx| tab.set_held(false, cx));
        }
    }

    /// Notes the settings each live session was opened with, and flags the
    /// open connections whose saved settings changed since ("Reconnect to
    /// apply").
    pub(super) fn check_applied(&mut self, cx: &mut Context<Self>) {
        let connections = ConnectionRegistry::global(cx).read(cx);
        let mut changed = false;
        for id in self.open_connections() {
            let Some(profile) = connections.profile(id) else { continue };
            let mut now = profile.clone();
            // Confirm commits is an older setting that no longer changes
            // anything, so it never asks to reconnect.
            // Nor does the unused Keep results flag (phase 23).
            if let Some(then) = self.applied.get(&id) {
                now.keep_results = then.keep_results;
                now.confirm_commits = then.confirm_commits;
            }
            let live = connections.connection(id).is_some();
            match self.applied.get(&id) {
                // Connected with these settings: remember them.
                None if live => {
                    self.applied.insert(id, now);
                }
                Some(then) if live && !then.connect_settings_eq(&now) => {
                    changed |= self.apply_pending.insert(id);
                }
                Some(_) if !live => {
                    self.applied.remove(&id);
                    changed |= self.apply_pending.remove(&id);
                }
                _ => {}
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// The bar over the front tab after its connection was edited:
    /// "Changes to nfs-prod are saved. Reconnect to apply them." with
    /// Reconnect and Dismiss (the tab keeps its "Reconnect to apply" note).
    pub(super) fn render_apply_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.conns.active_id()?;
        if !self.apply_pending.contains(&id) || self.apply_dismissed.contains(&id) {
            return None;
        }
        let name = ConnectionRegistry::global(cx).read(cx).profile(id)?.display_name();
        let text: SharedString = apply_text(&name).into();
        let theme = cx.theme().clone();
        Some(
            div()
                .id("apply-notice")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .child(
                    Band::sub_header("apply-notice-band")
                        .tone(Tone::Info)
                        .as_bar()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .child(Icon::new(AppIcon::Reconnect).small().text_color(theme.link))
                                // Cut short of room, the whole in its tooltip.
                                .child({
                                    let whole = text.clone();
                                    div()
                                        .id("apply-notice-words")
                                        .min_w_0()
                                        .truncate()
                                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(whole.clone()).build(window, cx))
                                        .child(text)
                                }),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .gap_1p5()
                                .child(
                                    Button::new("apply-reconnect")
                                        .outline()
                                        .small()
                                        .label("Reconnect")
                                        .on_click(cx.listener(move |this, _, window, cx| this.request_reconnect(id, window, cx))),
                                )
                                .child(
                                    IconButton::new("apply-dismiss", AppIcon::Close, "Dismiss")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.apply_dismissed.insert(id);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apply_notice_names_the_connection() {
        assert_eq!(apply_text("nfs-prod"), "Changes to nfs-prod are saved. Reconnect to apply them.");
    }
}
