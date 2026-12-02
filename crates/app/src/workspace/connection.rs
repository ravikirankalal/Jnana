//! Connection upkeep in the window: Reconnect and Disconnect behind the
//! open-transaction guard, "Reconnect to apply" after an open connection was
//! edited, and the notice bar that offers it.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
    Window, div, rems,
};
use jnana_connections::Connections;
use jnana_query::txn::{self, GuardReason, Transactions};
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::Workspace;

/// Whether `id`'s session holds a transaction: one Jnana recorded (a
/// pending commit) or one the user's own statements opened.
pub(crate) fn has_open_transaction(id: Uuid, cx: &App) -> bool {
    if Transactions::try_global(cx).is_some_and(|t| t.read(cx).pending(id).is_some()) {
        return true;
    }
    let connections = Connections::global(cx).read(cx);
    !connections.is_lost(id) && connections.connection(id).is_some_and(|c| c.in_transaction())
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
        if !has_open_transaction(id, cx) {
            self.reconnect_now(id, cx);
            return;
        }
        let this = cx.entity().downgrade();
        txn::guard(id, GuardReason::Reconnect, window, cx, move |_, cx| {
            _ = this.update(cx, |this, cx| this.reconnect_now(id, cx));
        });
    }

    /// Ends `id`'s session, asking first while a transaction is open.
    pub fn request_disconnect(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let go = move |cx: &mut App| {
            Transactions::ensure(cx).update(cx, |t, cx| t.forget(id, cx));
            Connections::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        };
        if !has_open_transaction(id, cx) {
            go(cx);
            return;
        }
        txn::guard(id, GuardReason::CloseConnection, window, cx, move |_, cx| go(cx));
    }

    /// Connects (or reconnects) `id` now: the user's click is the go-ahead,
    /// so its restored tabs stop waiting.
    pub(super) fn reconnect_now(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.release_held(id, cx);
        Transactions::ensure(cx).update(cx, |t, cx| t.forget(id, cx));
        let connections = Connections::global(cx);
        if self.apply_pending.remove(&id) {
            // New settings: a fresh session from the saved profile.
            self.apply_dismissed.remove(&id);
            connections.update(cx, |c, cx| {
                c.disconnect(id, cx);
                c.connect(id, cx);
            });
        } else if connections.read(cx).connection(id).is_some() {
            connections.update(cx, |c, cx| c.reconnect(id, cx));
        } else {
            connections.update(cx, |c, cx| c.connect(id, cx));
        }
        cx.notify();
    }

    /// Lets `id`'s held tabs (restored at launch) run again.
    pub(super) fn release_held(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.held.remove(&id);
        let Some(tabs) = self.conns.get(id).map(|t| t.queries.clone()) else { return };
        for tab in tabs {
            tab.update(cx, |tab, cx| tab.set_held(false, cx));
        }
    }

    /// Notes the settings each live session was opened with, and flags the
    /// open connections whose saved settings changed since ("Reconnect to
    /// apply").
    pub(super) fn check_applied(&mut self, cx: &mut Context<Self>) {
        let connections = Connections::global(cx).read(cx);
        let mut changed = false;
        for id in self.open_connections() {
            let Some(profile) = connections.profile(id) else { continue };
            let now = super::connection_settings(profile);
            let live = connections.connection(id).is_some();
            match self.applied.get(&id) {
                // Connected with these settings: remember them.
                None if live => {
                    self.applied.insert(id, now);
                }
                Some(then) if live && *then != now => {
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

    /// The open connections edited since their session opened.
    pub fn needs_reconnect_to_apply(&self, id: Uuid) -> bool {
        self.apply_pending.contains(&id)
    }

    /// The bar over the front tab after its connection was edited:
    /// "Changes to nfs-prod are saved. Reconnect to apply them." with
    /// Reconnect and Dismiss (the tab keeps its "Reconnect to apply" note).
    pub(super) fn render_apply_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.conns.active_id()?;
        if !self.apply_pending.contains(&id) || self.apply_dismissed.contains(&id) {
            return None;
        }
        let name = Connections::global(cx).read(cx).profile(id)?.display_name();
        let text: SharedString = apply_text(&name).into();
        let theme = cx.theme().clone();
        Some(
            h_flex()
                .id("apply-notice")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .justify_between()
                .gap_2()
                // 34px, as the window's other notices.
                .h(rems(2.2667))
                .pl_3()
                .pr_1p5()
                .text_xs()
                .text_color(theme.foreground)
                .bg(jnana_ui::tokens::primary_tint(cx))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(Icon::new(AppIcon::Reconnect).small().text_color(theme.primary))
                        .child(div().min_w_0().truncate().child(text)),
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
                            Button::new("apply-dismiss")
                                .ghost()
                                .xsmall()
                                .icon(AppIcon::Close)
                                .accessibility_label("Dismiss")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_dismissed.insert(id);
                                    cx.notify();
                                })),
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
