//! The Connections scope's drawing (boards `ConnPlusMenu`, `ConnPlusSwitch`,
//! `ConnPlusScanning`, `ConnGroups`): the strip above the list, the section
//! headers, the user's groups (folded with ← →), the connection rows, "+ New connection…" and the details panel with its
//! actions. What they say is decided in `palette::conns`.

use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};
use gpui_kit::base::TestSupportExt as _;
use jnana_connections::{ConnectionRegistry, Discovery, Field, Typed, read_typed};
use jnana_ui::{AppIcon, StatusDot, Tone as DotTone, environment_color};
use uuid::Uuid;

use jnana_ui::system::{FactList, IconButton, Keycap, ListRow, ScanStrip, SectionHeader};

use super::{NewConnectionHere, PaletteView, ScanAgain};
use crate::palette::actions::{RowAction, actions_for};
use crate::palette::conns::{self, ConnGroup, ConnInfo, ConnState, Details, OpenFacts, ProfileFacts, Status, Strip, Tone};
use crate::palette::index::{self, Item, Scope, Target};
use crate::palette::memory;

fn tone_color(tone: Tone, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Danger => theme.danger,
        Tone::Muted => theme.muted_foreground,
    }
}

/// A key as the details' action list names it: "Enter", "⌘Enter", "⌘C"
/// ("Ctrl+Enter" off macOS).
pub(super) fn key_text(key: &str) -> String {
    let (secondary, rest) = match key.strip_prefix("secondary-") {
        Some(rest) => (true, rest),
        None => (false, key),
    };
    let mut name = rest.to_string();
    if let Some(first) = name.get(0..1) {
        name = format!("{}{}", first.to_uppercase(), &name[1..]);
    }
    match (secondary, cfg!(target_os = "macos")) {
        (false, _) => name,
        (true, true) => format!("⌘{name}"),
        (true, false) => format!("Ctrl+{name}"),
    }
}

/// The engine glyph's box (20px, as drawn).
/// The database's mark in its brand colour, the same in every state
/// (engine-icons canvas A); `strong` (an open or selected row, the details'
/// header) no longer changes it.
fn mark_el(mark: jnana_db::EngineMark, _strong: bool, cx: &App) -> impl IntoElement + use<> {
    jnana_ui::engine_icon(mark, cx).small()
}

/// "✓ Signs in", in its tone.
fn status_el(status: &Status, cx: &App) -> impl IntoElement + use<> {
    let color = tone_color(status.tone, cx);
    h_flex()
        .flex_none()
        .gap(rems(0.4))
        .text_xs()
        .text_color(color)
        .child(status.mark)
        .child(status.text.clone())
}

impl PaletteView {
    /// What the strip above the list says now.
    pub(super) fn strip(&self, cx: &App) -> Strip {
        let Some(discovery) = Discovery::try_global(cx) else { return Strip::Never };
        let d = discovery.read(cx);
        let p = d.progress();
        // As the start view reads it: a scan ran (this run or before) even
        // when its end time isn't kept; then the last check's time.
        let scanned = d.has_scanned() || p.done > 0 || p.finished_at.is_some();
        let at = p.finished_at.or_else(|| scanned.then(|| d.checked_at().map(|(t, _)| t)).flatten());
        let finished = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
        let total = if p.total == 0 { p.places.len() } else { p.total };
        let done = if scanned && p.done == 0 { total } else { p.done };
        conns::strip(p.running, p.now.clone(), done, total, p.found, finished, memory::now_secs())
    }

    /// Scan again (⌘R, the strip's button, the Scan for databases action).
    pub(super) fn scan_again(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = Discovery::try_global(cx) {
            d.update(cx, |d, cx| d.scan_again(cx));
        }
    }

    fn stop_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = Discovery::try_global(cx) {
            d.update(cx, |d, cx| d.stop(cx));
        }
    }

    pub(super) fn on_scan_again(&mut self, _: &ScanAgain, _: &mut Window, cx: &mut Context<Self>) {
        if self.scope == Scope::Connections {
            self.scan_again(cx);
        } else {
            cx.propagate();
        }
    }

    /// ⌘N: the Connections scope; once there, the New connection dialog.
    pub(super) fn on_new_connection_here(&mut self, _: &NewConnectionHere, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope != Scope::Connections {
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
            self.set_scope(Scope::Connections, window, cx);
            return;
        }
        if self.address.is_some() {
            self.open_address(false, window, cx);
        } else if !self.unreadable {
            open_new_connection(window, cx);
        }
    }

    pub(super) fn render_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let strip = self.strip(cx);
        let (lead, rest) = strip.text();
        let base = v_flex()
            .id("palette-conn-strip")
            .test_support()
            .aria_label(SharedString::from(format!("{lead} {rest}")))
            .flex_none()
            .mt(rems(0.4))
            .mb(rems(0.2667))
            .px(rems(0.6667))
            .py(rems(0.4))
            .gap(rems(0.4))
            .rounded(theme.radius)
            .bg(theme.muted)
            .text_xs();
        match strip {
            Strip::Scanning { fraction, .. } => base
                .child(
                    ScanStrip::new("palette-scan", "Looking for databases…")
                        .detail(lead)
                        .count(rest)
                        .progress(fraction)
                        .on_stop(cx.listener(|this, _, _, cx| this.stop_scan(cx))),
                )
                .into_any_element(),
            Strip::Done { .. } => base
                .child(
                    h_flex()
                        .gap(rems(0.4))
                        .child(Icon::new(AppIcon::Success).xsmall().text_color(theme.success))
                        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(lead))
                        .child(div().flex_none().text_color(theme.muted_foreground).child(format!("· {rest} ·")))
                        .child(
                            Button::new("palette-where-jnana-looks")
                                .ghost()
                                .xsmall()
                                .compact()
                                .tab_stop(false)
                                .text_color(theme.primary)
                                .label("Where Jnana looks…")
                                .on_click(cx.listener(|_, _, window, cx| open_where_jnana_looks(window, cx))),
                        )
                        .child(div().flex_1())
                        .child(scan_button("Look again", cx))
                        .child(Keycap::chord("secondary-r")),
                )
                .into_any_element(),
            Strip::Never => base
                .child(
                    h_flex()
                        .gap(rems(0.4))
                        .child(div().min_w_0().truncate().text_color(theme.muted_foreground).child(lead))
                        .child(div().flex_1())
                        .child(scan_button("Look for databases", cx))
                        .child(Keycap::chord("secondary-r")),
                )
                .into_any_element(),
        }
    }

    /// The group a fold key acts on: the selected group's header, or the
    /// group of the selected connection (not one under Open).
    pub(super) fn fold_target(&self, _: &App) -> Option<SharedString> {
        match self.selected_row()? {
            index::Row::Folder { path, .. } => Some(path.clone()),
            row => {
                let info = self.items.get(row.item()?)?.conn.as_ref()?;
                if info.group == ConnGroup::Open { None } else { info.folder.clone().map(SharedString::from) }
            }
        }
    }

    /// Folds or unfolds group `path` (shared with the Connections page); a
    /// fold selects the group's header, so the selection stays listed.
    pub(super) fn fold(&mut self, path: &str, fold: bool, cx: &mut Context<Self>) {
        if fold
            && let Some(pos) = self.selectable.iter().position(|&r| matches!(&self.rows[r], index::Row::Folder { path: p, .. } if p == path))
        {
            self.selected = pos;
            self.panel = None;
        }
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.set_folded(path, fold, cx));
    }

    /// One of the user's groups: chevron, folder, its path, how many.
    pub(super) fn render_folder(
        &self,
        ix: usize,
        path: &SharedString,
        count: usize,
        folded: bool,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let marks = h_flex()
            .flex_none()
            .gap_1p5()
            .child(
                Icon::new(if folded { gpui_kit::component::IconName::ChevronRight } else { gpui_kit::component::IconName::ChevronDown })
                    .xsmall()
                    .text_color(muted),
            )
            .child(Icon::new(AppIcon::Schema).small().text_color(muted));
        ListRow::new(format!("palette-folder-{path}"), conns::folder_label(path))
            .selected(selected)
            .leading(marks)
            .trailing(div().flex_none().text_xs().text_color(muted).child(count.to_string()))
            .on_click(self.on_row_click(ix, cx))
            .into_any_element()
    }

    pub(super) fn render_group(&self, label: &SharedString, meta: &SharedString, _cx: &mut Context<Self>) -> AnyElement {
        SectionHeader::new(format!("palette-group-{label}"), label.clone()).meta(meta.clone()).into_any_element()
    }

    /// One connection on one line: engine, the open dot, name, environment,
    /// address, "just found"; "This tab" and the status on the right.
    pub(super) fn render_conn(&self, ix: usize, item: &Item, hits: &[usize], selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(info) = item.conn.as_ref() else { return div().into_any_element() };
        // A question of its SSH tunnel stands for the status.
        let status = match self.ssh_wait(item, cx) {
            Some(waiting) => Some(Status { mark: "!", text: jnana_connections::ssh_button_words(&waiting).into(), tone: Tone::Warning }),
            None => conns::status_of(info),
        };
        let env = item.env.filter(|e| e.is_marked());
        h_flex()
            .id(Self::row_id(item))
            .test_support()
            .aria_label(item.label.clone())
            .flex_none()
            // 30px, as drawn.
            .h(rems(2.))
            .pr(rems(0.5333))
            // Under one of the user's groups: past its chevron.
            .pl(if self.scope == Scope::Connections && info.group != ConnGroup::Open && info.folder.is_some() {
                rems(1.6)
            } else {
                rems(0.5333)
            })
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected && info.fresh, |this| this.bg(theme.muted))
            .when(!selected && !info.fresh, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(mark_el(info.mark, selected || info.group == ConnGroup::Open, cx))
            .when(info.group == ConnGroup::Open, |this| {
                let tone = match info.state {
                    ConnState::Connected => DotTone::Success,
                    ConnState::Failed(_) => DotTone::Danger,
                    ConnState::NotAnswering => DotTone::Warning,
                    _ => DotTone::Muted,
                };
                this.child(StatusDot::new(tone).id("palette-conn-state-dot"))
            })
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(if selected { theme.primary } else { theme.foreground })
                    .child(self.name_text(&item.label, hits, cx)),
            )
            .when_some(env, |this, env| this.child(div().flex_none().text_sm().text_color(environment_color(env, &theme)).child(env.label())))
            .child(
                div()
                    .flex_shrink_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(info.address.clone()),
            )
            .when(info.fresh, |this| {
                this.child(
                    div()
                        .flex_none()
                        .px(rems(0.4))
                        .rounded(theme.radius * 0.5)
                        .bg(jnana_ui::tokens::primary_tint(cx))
                        .text_xs()
                        .text_color(theme.primary)
                        .child("just found"),
                )
            })
            .child(div().flex_1())
            .when(item.current, |this| this.child(div().flex_none().text_xs().text_color(theme.muted_foreground).child("This tab")))
            .children(status.map(|s| status_el(&s, cx)))
            .into_any_element()
    }

    /// The question a connection's row waits on, its SSH tunnel's.
    pub(super) fn ssh_wait(&self, item: &Item, cx: &App) -> Option<jnana_db::SshWaiting> {
        let Target::Connection(id) = item.target else { return None };
        jnana_connections::SshAsks::try_global(cx)?.read(cx).of_profile(id).cloned()
    }

    /// In Connections, what is typed may be a database's address: it comes
    /// first. One that can't be read says why, and nothing else is offered,
    /// so ↵ can't lose it.
    pub(super) fn read_address(&mut self, query: &str) {
        self.address = None;
        self.unreadable = false;
        if self.scope != Scope::Connections {
            return;
        }
        let matches = self.rows.iter().any(|r| r.item().is_some_and(|i| self.items[i].kind == index::Kind::Conn));
        match read_typed(query, Field::Search { matches }) {
            Typed::Address(address) => {
                self.rows.insert(0, index::Row::Address { shown: address.shown().into() });
                self.address = Some(address);
            }
            Typed::Unreadable(why) => {
                self.rows = vec![index::Row::Note { title: why.into(), help: SharedString::default() }];
                self.unreadable = true;
            }
            Typed::Search => {}
        }
    }

    /// New connection filled in from the typed address; `connect`: and
    /// connecting, as ↵ on the first page does.
    pub(super) fn open_address(&mut self, connect: bool, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt as _;
        let Some(address) = self.address.clone() else { return };
        window.close_dialog(cx);
        address.open(connect, window, cx);
    }

    /// The typed address's row: what ↵ does, then the address, without its
    /// password.
    pub(super) fn render_address(&self, ix: usize, shown: &SharedString, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .id("palette-address")
            .test_support()
            .aria_label(SharedString::from(format!("{}: {shown}", index::ADDRESS_ROW)))
            .flex_none()
            .h(rems(2.))
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .text_sm()
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(Icon::new(AppIcon::Add).small().text_color(theme.primary))
            .child(div().flex_none().text_color(theme.primary).child(index::ADDRESS_ROW))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(shown.clone()),
            )
            .into_any_element()
    }

    /// "+ New connection…", the last row, with "⌘N again".
    pub(super) fn render_new_conn(&self, ix: usize, item: &Item, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .flex_none()
            .child(div().h_px().my(rems(0.2667)).bg(theme.border))
            .child(
                h_flex()
                    .id(Self::row_id(item))
                    .test_support()
                    .aria_label(item.label.clone())
                    .h(rems(2.))
                    .px(rems(0.5333))
                    .gap(rems(0.5333))
                    .rounded(theme.radius)
                    .text_sm()
                    .text_color(theme.primary)
                    .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
                    .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
                    .on_click(self.on_row_click(ix, cx))
                    .child(Icon::new(AppIcon::Add).small().text_color(theme.primary))
                    .child(div().flex_1().child(item.label.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} again", index::chord_text("secondary-n"))),
                    ),
            )
            .into_any_element()
    }

    /// The details panel of the selected connection, its actions under it.
    pub(super) fn render_conn_details(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(info) = item.conn.as_ref() else { return div().into_any_element() };
        let Target::Connection(id) = item.target else { return div().into_any_element() };
        let details = self.conn_details(id, item, info, cx);
        let header = v_flex()
            .flex_none()
            .gap(rems(0.4))
            .pt(rems(0.9333))
            .px(rems(1.0667))
            .pb(rems(0.8))
            .child(
                h_flex()
                    .gap_2()
                    .child(mark_el(info.mark, true, cx))
                    .child(div().min_w_0().truncate().text_base().font_weight(FontWeight::SEMIBOLD).child(item.label.clone()))
                    .when(item.open, |this| this.child(StatusDot::accent().label("Open in a tab").id("palette-open-dot"))),
            )
            .children(details.status.as_ref().map(|s| status_el(s, cx)));
        let facts = v_flex()
            .flex_none()
            .gap(rems(0.4))
            .mx(rems(1.0667))
            .py(rems(0.6667))
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .child(details.facts.iter().fold(FactList::new("palette-conn-facts"), |list, (k, v)| {
                if k.as_ref() == "Host" { list.fact_mono(k.clone(), v.clone()) } else { list.fact(k.clone(), v.clone()) }
            }))
            .when_some(details.note.clone(), |this, note| {
                this.child(
                    div()
                        .pt(rems(0.4))
                        .text_xs()
                        .text_color(tone_color(note.tone, cx))
                        .child(format!("{} {}", note.mark, note.text)),
                )
            });
        let entries = actions_for(item);
        let actions = v_flex()
            .flex_none()
            .mx(rems(1.0667))
            .py(rems(0.6667))
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .child(div().pb(rems(0.2667)).text_xs().text_color(theme.muted_foreground).child("Actions"))
            .children(entries.into_iter().map(|e| {
                let action: RowAction = e.action;
                h_flex()
                    .id(ElementId::Name(format!("palette-conn-action-{}", e.label).into()))
                    .test_support()
                    .aria_label(e.label.clone())
                    .h(rems(1.4667))
                    .mx(rems(-0.4))
                    .px(rems(0.4))
                    .rounded(theme.radius)
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.run(action, window, cx)))
                    .child(div().flex_1().text_color(theme.foreground).child(e.label.clone()))
                    .children(e.key.map(|k| div().text_xs().text_color(theme.muted_foreground).child(key_text(k))))
            }));
        v_flex()
            .id("palette-preview")
            .test_support()
            .aria_label(SharedString::from(format!("Details: {}", item.label)))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .child(header)
            .child(facts)
            .child(actions)
            .into_any_element()
    }

    /// The details of connection `id`, from its profile and, open, its
    /// sessions.
    fn conn_details(&self, id: Uuid, item: &Item, info: &ConnInfo, cx: &App) -> Details {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let Some(p) = registry.profile(id) else { return Details { status: None, facts: Vec::new(), note: None } };
        if info.group == ConnGroup::Open {
            let sessions = registry.sessions(id);
            let first = sessions.first().map(|s| s.info.clone()).unwrap_or_default();
            let txns: Vec<&jnana_db::TxnInfo> = sessions.iter().filter_map(|s| s.state.as_ref()?.txn.as_ref()).collect();
            let tabs = self
                .open
                .connections
                .iter()
                .filter(|c| c.id == id)
                .flat_map(|c| c.tabs.iter())
                .map(|t| t.read(cx).title().to_string())
                .collect();
            let facts = OpenFacts {
                user: Some(first.current_user.clone()).filter(|u| !u.is_empty()).or_else(|| Some(p.user.clone())),
                last_on: item.used,
                sessions: sessions.len(),
                limit: registry.session_limit(id),
                running: sessions.iter().filter(|s| s.state.as_ref().is_some_and(|st| st.running.is_some())).count(),
                transactions: txns.len(),
                changes: txns.iter().map(|t| t.writes.len() as u64).sum(),
                uncounted: txns.iter().any(|t| t.uncounted()),
                tabs,
                database: if first.current_database.is_empty() { p.database.clone() } else { first.current_database.clone() },
                schema: first.current_schema.clone(),
                server: first.version.clone(),
                environment: p.environment,
                read_only: p.read_only,
            };
            return conns::open_details(info, &facts, memory::now_secs());
        }
        let ssh = p.ssh.as_ref().map(|s| {
            let hops = s.hops();
            let last = hops.last().map(|h| h.label()).unwrap_or_default();
            let jumps: Vec<String> = hops[..hops.len().saturating_sub(1)].iter().map(|h| h.label()).collect();
            if jumps.is_empty() { last } else { format!("{last}, via {}", jumps.join(", ")) }
        });
        let tls = match &p.ca_cert {
            Some(ca) if p.tls_mode.verifies() => format!("{} · {}", p.tls_mode.label(), crate::scripts::display_path(ca)),
            _ => p.tls_mode.label().to_string(),
        };
        let facts = ProfileFacts {
            engine: p.engine,
            host: p.host.clone(),
            port: p.port,
            database: p.database.clone(),
            user: p.user.clone(),
            environment: p.environment,
            read_only: p.read_only,
            ssh,
            tls,
            group: p.group.clone(),
            opens_in: p.opens_in().map(str::to_string),
            last_used: p
                .last_used
                .and_then(|t| t.elapsed().ok())
                .map(|d| crate::palette::sources::ago(d.as_secs() as i64)),
        };
        conns::details(info, &facts, memory::now_secs())
    }
}

/// Scan again, the strip's button.
fn scan_button(label: &'static str, cx: &mut Context<PaletteView>) -> IconButton {
    IconButton::labelled("palette-scan-again", AppIcon::Refresh, label)
        .outline()
        .keep_focus_in_place()
        .on_click(cx.listener(|this, _, _, cx| this.scan_again(cx)))
}

/// The New connection dialog, over the palette's place (⌘N in the
/// Connections scope).
fn open_new_connection(window: &mut Window, cx: &mut App) {
    use gpui_kit::component::WindowExt as _;
    window.close_dialog(cx);
    crate::dialogs::new_connection(window, cx);
}

/// The places Jnana looks (board `ConnFindSources`).
fn open_where_jnana_looks(window: &mut Window, cx: &mut App) {
    use gpui_kit::component::WindowExt as _;
    window.close_dialog(cx);
    crate::dialogs::where_jnana_looks(window, cx);
}
