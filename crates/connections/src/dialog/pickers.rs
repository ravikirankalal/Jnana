//! The two lists the form offers: recent hosts under Host (the kit's
//! `Input::list`), and the `tnsnames.ora` aliases (the kit's `Select`).

use gpui_kit::component::{
    ActiveTheme as _, IndexPath, h_flex,
    input::InputState,
    list::{ListDelegate, ListItem, ListState},
    select::SelectItem,
};
use gpui_kit::{
    App, Context, ElementId, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Task, Window, div,
};
use jnana_db::RecentHost;

use crate::core_api::TnsAlias;

/// Recent hosts, filtered by what is typed; choosing one fills Host.
pub struct RecentHostsDelegate {
    hosts: Vec<RecentHost>,
    matches: Vec<usize>,
    selected: Option<IndexPath>,
    input: Entity<InputState>,
}

impl RecentHostsDelegate {
    pub fn new(hosts: Vec<RecentHost>, input: Entity<InputState>) -> Self {
        let matches = (0..hosts.len()).collect();
        Self { hosts, matches, selected: None, input }
    }

    fn host(&self, ix: IndexPath) -> Option<&RecentHost> {
        self.matches.get(ix.row).and_then(|i| self.hosts.get(*i))
    }
}

impl ListDelegate for RecentHostsDelegate {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        let q = query.trim().to_ascii_lowercase();
        self.matches = self
            .hosts
            .iter()
            .enumerate()
            .filter(|(_, h)| q.is_empty() || (h.host.to_ascii_lowercase().contains(&q) && h.host.to_ascii_lowercase() != q))
            .map(|(i, _)| i)
            .collect();
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matches.len()
    }

    fn render_section_header(
        &mut self,
        _: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        (!self.matches.is_empty()).then(|| {
            div().px_2().pt_1().pb(gpui_kit::rems(0.125)).text_xs().text_color(cx.theme().muted_foreground).child("Recent hosts")
        })
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let host = self.host(ix)?.clone();
        let theme = cx.theme();
        let id = ElementId::Name(format!("recent-host-{}", host.host).into());
        Some(
            ListItem::new(id).selected(self.selected == Some(ix)).child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().font_family(theme.mono_font_family.clone()).child(host.host.clone()))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(host.connections.join(", "))),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix;
        cx.notify();
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(host) = self.selected.and_then(|ix| self.host(ix)).map(|h| h.host.clone()) else { return };
        self.input.update(cx, |s, cx| s.replace_all(host, window, cx));
    }
}

/// A `tnsnames.ora` alias in the TNS alias select: the name, and where it points.
#[derive(Debug, Clone)]
pub struct TnsItem {
    name: SharedString,
    address: SharedString,
}

impl From<&TnsAlias> for TnsItem {
    fn from(a: &TnsAlias) -> Self {
        Self { name: a.name.clone().into(), address: a.summary().into() }
    }
}

impl SelectItem for TnsItem {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .w_full()
            .gap_2()
            .child(div().flex_1().font_family(theme.mono_font_family.clone()).child(self.name.clone()))
            .child(
                div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(self.address.clone()),
            )
    }

    fn value(&self) -> &SharedString {
        &self.name
    }
}
