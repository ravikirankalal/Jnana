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
    prelude::FluentBuilder as _,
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

/// A row of the Group field's list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum GroupRow {
    Group(String, usize),
    NoGroup,
    /// "New group “Sho”": what is typed, not a group yet.
    New(String),
}

/// The Group field's list (board ConnEditGroupSchema): the groups that
/// match what is typed with their counts, No group, and New group “…” for
/// a name that isn't one. Choosing a row writes it into the field.
pub struct GroupsDelegate {
    groups: Vec<(String, usize)>,
    rows: Vec<GroupRow>,
    selected: Option<IndexPath>,
    input: Entity<InputState>,
}

impl GroupsDelegate {
    pub fn new(groups: Vec<(String, usize)>, input: Entity<InputState>) -> Self {
        let mut this = Self { groups, rows: Vec::new(), selected: None, input };
        this.filter("");
        this
    }

    fn filter(&mut self, query: &str) {
        let q = crate::normalize_group(query).unwrap_or_default();
        let lower = q.to_lowercase();
        self.rows = self
            .groups
            .iter()
            .filter(|(g, _)| lower.is_empty() || g.to_lowercase().contains(&lower) || crate::group_label(g).to_lowercase().contains(&lower))
            .map(|(g, n)| GroupRow::Group(g.clone(), *n))
            .collect();
        if lower.is_empty() || "no group".contains(&lower) {
            self.rows.push(GroupRow::NoGroup);
        }
        if !q.is_empty() && !self.groups.iter().any(|(g, _)| g.eq_ignore_ascii_case(&q)) {
            self.rows.push(GroupRow::New(q));
        }
    }
}

impl ListDelegate for GroupsDelegate {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        self.filter(query);
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let row = self.rows.get(ix.row)?.clone();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (id, title, meta): (String, String, Option<String>) = match &row {
            GroupRow::Group(g, n) => {
                let meta = if *n == 1 { "1 connection".to_string() } else { format!("{n} connections") };
                (format!("group-{g}"), crate::group_label(g), Some(meta))
            }
            GroupRow::NoGroup => ("group-none".into(), "No group".into(), None),
            GroupRow::New(name) => ("group-new".into(), format!("New group “{}”", crate::group_label(name)), Some("↵".into())),
        };
        Some(
            ListItem::new(ElementId::Name(id.into())).selected(self.selected == Some(ix)).child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(row == GroupRow::NoGroup, |d| d.text_color(muted))
                            .when(matches!(row, GroupRow::New(_)), |d| d.text_color(theme.primary))
                            .child(title),
                    )
                    .children(meta.map(|m| div().text_xs().text_color(muted).child(m))),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix;
        cx.notify();
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(row) = self.selected.and_then(|ix| self.rows.get(ix.row)).cloned() else { return };
        let text = match row {
            GroupRow::Group(g, _) | GroupRow::New(g) => crate::group_label(&g),
            GroupRow::NoGroup => String::new(),
        };
        self.input.update(cx, |s, cx| s.replace_all(text, window, cx));
    }
}

/// The Opens in field's list: the server's schemas with their table
/// counts, "Server default" first (an empty field).
pub struct SchemasDelegate {
    schemas: Vec<(String, String)>,
    matches: Vec<usize>,
    selected: Option<IndexPath>,
    input: Entity<InputState>,
}

impl SchemasDelegate {
    pub fn new(input: Entity<InputState>) -> Self {
        Self { schemas: Vec::new(), matches: Vec::new(), selected: None, input }
    }

    /// The schemas to offer: (name, "9 tables").
    pub fn set_schemas(&mut self, schemas: Vec<(String, String)>) {
        self.schemas = schemas;
        self.matches = (0..=self.schemas.len()).collect();
    }

    /// `None` is Server default.
    fn row(&self, ix: IndexPath) -> Option<Option<&(String, String)>> {
        let i = *self.matches.get(ix.row)?;
        Some(if i == 0 { None } else { self.schemas.get(i - 1) })
    }
}

impl ListDelegate for SchemasDelegate {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        let q = query.trim().to_lowercase();
        self.matches = (0..=self.schemas.len())
            .filter(|i| *i == 0 && q.is_empty() || *i > 0 && (q.is_empty() || self.schemas[*i - 1].0.to_lowercase().contains(&q)))
            .collect();
        // Exactly what is typed: nothing left to choose.
        if self.matches.len() == 1 && self.matches[0] > 0 && self.schemas[self.matches[0] - 1].0.to_lowercase() == q {
            self.matches.clear();
        }
        if self.schemas.is_empty() {
            self.matches.clear();
        }
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matches.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let row = self.row(ix)?;
        let theme = cx.theme();
        let (id, title, meta) = match row {
            None => ("schema-default".to_string(), "Server default".to_string(), String::new()),
            Some((name, meta)) => (format!("schema-{name}"), name.clone(), meta.clone()),
        };
        Some(
            ListItem::new(ElementId::Name(id.into())).selected(self.selected == Some(ix)).child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(row.is_some(), |d| d.font_family(theme.mono_font_family.clone()))
                            .when(row.is_none(), |d| d.text_color(theme.muted_foreground))
                            .child(title),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(meta)),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = ix;
        cx.notify();
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(row) = self.selected.and_then(|ix| self.row(ix)) else { return };
        let text = row.map(|(name, _)| name.clone()).unwrap_or_default();
        self.input.update(cx, |s, cx| s.replace_all(text, window, cx));
    }
}
