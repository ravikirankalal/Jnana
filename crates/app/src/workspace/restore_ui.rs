//! Restore on launch in the window: the connections and tabs that were
//! open come back without connecting, and a Production connection in front
//! waits for a click on the Restore card ("nfs-prod isn’t connected", the
//! restored connections and their states, "Connect all except Production"
//! and "Connect nfs-prod").

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::{QueryTab, TableTarget};
use jnana_ui::status::{ConnState, StatusMark};
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::Workspace;
use crate::restore::{self, SavedConnection, SavedSession, SavedTab};
use crate::scripts;

/// How the Restore card names a restored connection's state.
pub(crate) fn restore_state_label(state: &ConnState, production: bool) -> &'static str {
    match state {
        ConnState::Idle if production => "Waits for you",
        ConnState::Idle => "Connects on first use",
        other => other.words(),
    }
}

pub(super) fn is_production(id: Uuid, cx: &App) -> bool {
    ConnectionRegistry::global(cx).read(cx).profile(id).and_then(|p| p.environment) == Some(jnana_db::Environment::Production)
}

impl Workspace {
    /// At launch: brings back the connections that were open (without
    /// connecting them), or, when nothing was ever saved, opens the first
    /// saved connection as before. Either way a Production connection is
    /// never connected without a click.
    pub(super) fn restore_on_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connections = ConnectionRegistry::global(cx);
        // `Connections` opens its first profile as it loads; the window
        // decides instead. Dropping that attempt before it ran costs nothing.
        let started = connections.read(cx).active();
        let dev = std::env::var_os("JNANA_DEV_CONNECT").is_some();
        if dev {
            if let Some(id) = started {
                self.open_connection(id, window, cx);
            }
            return;
        }
        if let Some(id) = started {
            connections.update(cx, |c, cx| c.disconnect(id, cx));
        }
        match restore::load(cx) {
            Some(session) => self.restore_session(session, window, cx),
            None => {
                if let Some(id) = started {
                    self.restore_session(
                        SavedSession { connections: vec![SavedConnection { id, tabs: Vec::new() }], front: Some(id) },
                        window,
                        cx,
                    );
                }
            }
        }
    }

    /// Opens `session`'s connections and tabs, held: nothing connects. The
    /// connection in front connects at once unless it is Production.
    pub fn restore_session(&mut self, session: SavedSession, window: &mut Window, cx: &mut Context<Self>) {
        let known: Vec<Uuid> = ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| p.id).collect();
        for saved in session.connections.iter().filter(|c| known.contains(&c.id)) {
            let id = saved.id;
            if !self.conns.open(id) {
                continue;
            }
            self.held.insert(id);
            self.restored.push(id);
            // Its scratch tab first, always there.
            let mut opened = usize::from(self.ensure_scratch_tab(id, true, window, cx).is_some());
            for tab in &saved.tabs {
                let query = match tab {
                    // The scratch tab is already there.
                    SavedTab::File(path) if crate::scratch::connection_of(path, cx).is_some() => continue,
                    SavedTab::File(path) if path.is_file() => scripts::open_file_tab(path, id, window, cx),
                    SavedTab::File(_) => continue,
                    // Its blocks come back; its connection opens when it is
                    // focused, a Production one after Connect (decision 8).
                    SavedTab::Terminal(terminal) => {
                        let terminal = *terminal;
                        let tab = cx.new(|cx| jnana_terminal::TerminalTab::new(terminal, id, true, window, cx));
                        self.add_terminal(id, tab, false, window, cx);
                        continue;
                    }
                    // Read-only: it reads History, never the server.
                    SavedTab::History { key, sql } => {
                        self.restore_history(id, *key, sql.clone(), window, cx);
                        continue;
                    }
                    SavedTab::Table { schema, name } => {
                        let target = TableTarget::new(schema.clone(), name.clone());
                        cx.new(|cx| {
                            let mut tab = QueryTab::new_table(id, target, window, cx);
                            tab.set_held(true, cx);
                            tab
                        })
                    }
                };
                query.update(cx, |q, cx| {
                    q.set_held(true, cx);
                    // A table tab reads the server when it is first shown,
                    // not all at once at launch.
                    q.run_when_shown();
                });
                self.add_tab(id, query, window, cx);
                opened += 1;
            }
            if opened == 0 {
                let query = cx.new(|cx| {
                    let mut tab = QueryTab::new(Some(id), String::new(), false, window, cx);
                    tab.set_held(true, cx);
                    tab
                });
                self.add_tab(id, query, window, cx);
            }
        }
        let front = session.front.filter(|f| self.conns.position(*f).is_some()).or_else(|| self.conns.active_id());
        let Some(front) = front else { return };
        self.conns.activate(front);
        // Point the window at it without opening a session (set_active
        // connects; the attempt is dropped at once when this must wait).
        let production = is_production(front, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.set_active(front, cx);
            if production {
                c.disconnect(front, cx);
            }
        });
        if !production {
            self.release_held(front, cx);
        }
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Writes which connections and tabs are open, for the next launch.
    pub(super) fn persist_session(&self, cx: &App) {
        if self.restoring {
            return;
        }
        let connections = self
            .conns
            .tabs()
            .iter()
            .map(|c| SavedConnection {
                id: c.id,
                tabs: c
                    .queries
                    .iter()
                    .filter_map(|q| {
                        if let Some(t) = q.read(cx).table_target() {
                            return Some(SavedTab::Table { schema: t.schema().to_string(), name: t.name().to_string() });
                        }
                        scripts::tab_file(q, cx).map(SavedTab::File)
                    })
                    .chain(self.terminals_of(c.id).iter().filter(|t| t.read(cx).agent().is_none()).map(|t| SavedTab::Terminal(t.read(cx).id())))
                    .chain(self.saved_histories_of(c.id, cx))
                    .collect(),
            })
            .collect();
        restore::save(&SavedSession { connections, front: self.conns.active_id() }, cx);
    }

    /// Connects every restored connection that is not Production.
    pub fn connect_all_except_production(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<Uuid> = self.restored.iter().copied().filter(|id| !is_production(*id, cx)).collect();
        for id in ids {
            if self.connection_state(id, cx) == ConnState::Idle {
                self.reconnect_now(id, cx);
            }
        }
        cx.notify();
    }

    /// Whether the Restore card shows: the connection in front was restored,
    /// is Production and is still waiting.
    pub fn shows_restore_card(&self, cx: &App) -> bool {
        self.conns.active_id().is_some_and(|id| {
            self.held.contains(&id) && is_production(id, cx) && self.connection_state(id, cx) == ConnState::Idle
        })
    }

    /// The Restore card over the front tab: 460px, centred near the top.
    pub(super) fn render_restore_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_restore_card(cx) {
            return None;
        }
        let front = self.conns.active_id()?;
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        let name = connections.profile(front)?.display_name();
        let rows: Vec<AnyElement> = self
            .restored
            .iter()
            .filter_map(|id| {
                let profile = connections.profile(*id)?;
                let state = crate::session::state_of(connections, *id);
                let production = profile.environment == Some(jnana_db::Environment::Production);
                let env = profile.environment.filter(|e| e.is_marked());
                let env_color = if production { theme.danger } else { theme.warning };
                let label = restore_state_label(&state, production);
                Some(
                    h_flex()
                        .id(SharedString::from(format!("restore-row-{id}")))
                        .test_support()
                        .aria_label(SharedString::from(format!("{} · {label}", profile.display_name())))
                        // 30px rows, as drawn.
                        .h(rems(2.))
                        .px(rems(0.6667))
                        .gap_2()
                        .child(StatusMark::new(state))
                        .child(div().font_weight(FontWeight::MEDIUM).child(profile.display_name()))
                        .children(env.map(|e| div().text_xs().text_color(env_color).child(e.label())))
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(theme.muted_foreground).child(label))
                        .into_any_element(),
                )
            })
            .collect();
        let first = self.restore_focus_first.clone();
        let focus: FocusHandle = self.restore_focus.clone();
        if first.replace(false) {
            focus.focus(window, cx);
        }
        let card = v_flex()
            .id("restore-card")
            .test_support()
            .role(gpui_kit::Role::Dialog)
            .aria_label(SharedString::from(format!("{name} isn’t connected")))
            .w(rems(30.6667))
            .items_center()
            .gap(rems(0.6667))
            .p_6()
            .rounded(theme.radius_lg)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(
                div()
                    .size(rems(2.4))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(jnana_ui::tokens::danger_tint(cx))
                    .child(Icon::new(AppIcon::Power).text_color(theme.danger)),
            )
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(format!("{name} isn’t connected")))
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child("Production never reconnects on its own after a restart. Your tabs and scripts are here."),
            )
            .child(
                v_flex()
                    .w_full()
                    .py_1()
                    .rounded(theme.radius)
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("restore-connect-others")
                            .outline()
                            .label("Connect all except Production")
                            .on_click(cx.listener(|this, _, _, cx| this.connect_all_except_production(cx))),
                    )
                    .child(
                        Button::new("restore-connect-front")
                            .primary()
                            .label(format!("Connect {name}"))
                            .track_focus(&focus)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.reconnect_now(front, cx);
                                this.focus_front(window, cx);
                            })),
                    ),
            );
        Some(
            div()
                .absolute()
                .top(rems(8.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(card)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_connections_say_when_they_connect() {
        assert_eq!(restore_state_label(&ConnState::Idle, true), "Waits for you");
        assert_eq!(restore_state_label(&ConnState::Idle, false), "Connects on first use");
        assert_eq!(restore_state_label(&ConnState::Connected, false), "Connected");
        assert_eq!(restore_state_label(&ConnState::Connecting, true), "Connecting…");
    }
}
