//! The palette's result list as drawn: each [`Row`] kind (header, top hit,
//! item, scope prefix, note, hint, "showing N of M", the empty-results
//! line), the row's name with its match and SQL highlighting, and the
//! row's click.
//!
//! Not here: connection and query rows (`conns.rs`, `queries.rs`), the
//! preview pane and the footer (the parent `view.rs`), building the rows
//! (`index.rs`).

use jnana_ui::system::{EmptyState, MetaLine};

use super::*;

impl PaletteView {
    pub(super) fn render_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let selected_row = self.selectable.get(self.selected).copied();
        self.rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let selected = Some(ix) == selected_row;
                match row {
                    Row::Header { label, conn, show_all } => self.render_header(label, conn.as_ref(), *show_all, cx),
                    Row::Top { item, hits } => self.render_top(ix, &self.items[*item], hits, cx),
                    Row::Item { item, hits, .. } if self.items[*item].kind == Kind::Conn => {
                        self.render_conn(ix, &self.items[*item], hits, selected, cx)
                    }
                    Row::Item { item, hits, .. } if self.items[*item].kind == Kind::Query => {
                        self.render_query_row(ix, &self.items[*item], hits, selected, cx)
                    }
                    Row::Section { label, after } => self.render_section(label, after, cx),
                    Row::Item { item, hits, with_conn } => {
                        self.render_item(ix, &self.items[*item], hits, *with_conn, selected, window, cx)
                    }
                    Row::Prefix(scope) => self.render_prefix(ix, *scope, selected, cx),
                    Row::Group { label, meta } => self.render_group(label, meta, cx),
                    Row::Folder { path, count, folded } => self.render_folder(ix, path, *count, *folded, selected, cx),
                    Row::NewConn { item } => self.render_new_conn(ix, &self.items[*item], selected, cx),
                    Row::Address { shown } => self.render_address(ix, shown, selected, cx),
                    Row::Note { title, help } => v_flex()
                        .px(rems(0.5333))
                        .pt(rems(0.8))
                        .pb(rems(0.5333))
                        .gap(rems(0.2667))
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(cx.theme().foreground).child(title.clone()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(help.clone()))
                        .into_any_element(),
                    // A line that tells what to type elsewhere: muted, not
                    // selectable, as the "Typed in the terminal" row is drawn.
                    Row::Hint { text, meta } => h_flex()
                        .flex_none()
                        // 32px, as drawn.
                        .h(rems(2.1333))
                        .px(rems(0.5333))
                        .gap(rems(0.5333))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(AppIcon::Terminal).text_color(cx.theme().muted_foreground))
                        .child(div().flex_1().min_w_0().truncate().child(text.clone()))
                        .child(div().flex_none().text_xs().child(meta.clone()))
                        .into_any_element(),
                    Row::More { shown, total } => div()
                        .px(rems(0.5333))
                        .py(rems(0.4))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Showing {} of {} — keep typing to narrow",
                            jnana_db::fmt::count(*shown as u64),
                            jnana_db::fmt::count(*total as u64)
                        ))
                        .into_any_element(),
                }
            })
            .collect()
    }

    fn render_header(
        &self,
        label: &SharedString,
        conn: Option<&SharedString>,
        show_all: Option<(usize, Scope)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .flex_none()
            // 24px, as drawn: the label sits on the bottom edge.
            .h(rems(1.6))
            .items_end()
            .justify_between()
            .px(rems(0.5333))
            .pb(rems(0.2667))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .child(label.clone())
                    .when_some(conn, |this, conn| {
                        this.child(div().font_weight(FontWeight::NORMAL).child(format!(" · {conn}")))
                    }),
            )
            .when_some(show_all, |this, (count, scope)| {
                let prefix = scope.prefix().map(String::from).unwrap_or_default();
                let text = if count > index::RECENT_CAP { format!("Show all {count}") } else { "Show all".into() };
                this.child(
                    Button::new(ElementId::Name(format!("palette-show-all-{prefix}").into()))
                        .ghost()
                        .xsmall()
                        .compact()
                        .tab_stop(false)
                        .text_color(theme.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .label(text)
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.muted_foreground)
                                .child(prefix.clone()),
                        )
                        .tooltip(format!("Show all (same as typing {prefix})"))
                        .on_click(cx.listener(move |this, _, window, cx| this.set_scope(scope, window, cx))),
                )
            })
            .into_any_element()
    }

    /// The row's name, with the matched characters in the accent colour.
    pub(super) fn name_text(&self, label: &SharedString, hits: &[usize], cx: &App) -> StyledText {
        let hit = HighlightStyle { color: Some(cx.theme().primary), ..Default::default() };
        StyledText::new(label.clone()).with_highlights(matcher::byte_ranges(label, hits).into_iter().map(|r| (r, hit)))
    }

    /// A recent query's SQL in the editor's colours, made the first time a
    /// row or the preview shows it, again only when the theme changes.
    /// Within this frame's budget, unless `force` (the selected row, the
    /// preview); never before the shared highlighter is made, which
    /// `render` does on the next frame. `None`: shown plain for now.
    pub(super) fn query_hl(&self, item: &Item, force: bool, cx: &App) -> Option<Rc<QueryHl>> {
        let Target::Query { key, sql, .. } = &item.target else { return None };
        let theme = cx.theme();
        if let Some(hl) = sql_hl::cached(key, theme) {
            return Some(hl);
        }
        self.hl.take(force, sql_hl::ready()).then(|| sql_hl::make(*key, sql, theme))
    }

    /// The selected tab's, scratch file's or .sql file's preview lines in
    /// the editor's colours, made once per text (one entry: only the
    /// selected item's preview shows). `None`: not SQL, or shown plain until
    /// the shared highlighter is made.
    pub(super) fn text_hl(&self, item: &Item, lines: &[SharedString], cx: &App) -> Option<Rc<Vec<PreviewLine>>> {
        if !previews_sql(item) || lines.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let key = {
            use std::hash::{Hash as _, Hasher as _};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            sql_hl::theme_id(theme).hash(&mut h);
            lines.hash(&mut h);
            h.finish()
        };
        let cached = self.text_hl.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, hl)| hl.clone());
        if cached.is_some() {
            return cached;
        }
        if !self.hl.take(true, sql_hl::ready()) {
            return None;
        }
        let hl = Rc::new(sql_hl::text_lines(lines, theme));
        *self.text_hl.borrow_mut() = Some((key, hl.clone()));
        Some(hl)
    }

    /// The row's name: a recent query's SQL in the editor's colours with the
    /// match laid over it (board 7.11), else the name with the matched
    /// characters in the accent colour.
    pub(super) fn row_name(&self, item: &Item, hits: &[usize], selected: bool, cx: &App) -> StyledText {
        match self.query_hl(item, selected, cx) {
            // The hits are on the label: the same text, collapsed the same way.
            Some(hl) if hl.line == item.label => {
                let theme = cx.theme();
                let matches = matcher::byte_ranges(&hl.line, hits);
                let (text, styles) = sql_hl::row_line(&hl, &matches, hits, selected, theme.foreground, theme.muted_foreground);
                StyledText::new(text).with_highlights(styles)
            }
            _ => self.name_text(&item.label, hits, cx),
        }
    }

    pub(super) fn row_id(item: &Item) -> ElementId {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        item.key.hash(&mut h);
        ElementId::from(("palette-row", h.finish() as usize))
    }

    pub(super) fn on_row_click(&self, ix: usize, cx: &mut Context<Self>) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, window, cx| {
            if let Some(pos) = this.selectable.iter().position(|&r| r == ix) {
                this.selected = pos;
                this.panel = None;
                this.run(RowAction::Primary, window, cx);
            }
        })
    }

    fn render_top(&self, ix: usize, item: &Item, hits: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selectable.get(self.selected) == Some(&ix);
        let action = actions_for(item).first().map(|e| e.label.clone()).unwrap_or_default();
        let detail = item.detail_text(true);
        let detail = if detail.is_empty() { kind_word(item).to_string() } else { format!("{} · {detail}", kind_word(item)) };
        h_flex()
            .id(Self::row_id(item))
            .test_support()
            .aria_label(item.label.clone())
            .flex_none()
            // 40px, as drawn.
            .h(rems(2.6667))
            .mt(rems(0.2667))
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(row_mark("palette-mark", item.icon, item.tab, selected, rems(1.), Icon::new(item.icon).text_color(theme.foreground), cx))
            .child(
                div()
                    .flex_none()
                    .text_base()
                    .text_color(theme.foreground)
                    .when(item.mono, |d| d.font_family(theme.mono_font_family.clone()).text_sm())
                    .child(self.row_name(item, hits, selected, cx)),
            )
            .when(item.open, |this| this.child(StatusDot::accent().label("Open in a tab").id("palette-open-dot")))
            .child(div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(detail))
            .child(div().flex_1())
            .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(action))
            .child(Keycap::chord("enter"))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item(
        &self,
        ix: usize,
        item: &Item,
        hits: &[usize],
        with_conn: bool,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let two_lines = !item.sub.is_empty();
        let in_tabs = self.scope == Scope::Tabs;
        // A connection row names its engine in `@`, else what it is.
        let detail = match item.kind {
            Kind::ConnTab if !in_tabs => SharedString::from("Connection tab"),
            _ => item.detail_text(with_conn),
        };
        let env = item.env.filter(|_| in_tabs && item.kind == Kind::ConnTab);
        let shortcut = match &item.target {
            Target::Command(c) => self.commands.get(*c).and_then(|c| shortcut(c, window)),
            _ => None,
        };
        let meta = item.meta.clone();
        let line1 = h_flex()
            // 18px, as drawn.
            .h(rems(1.2))
            .min_w_0()
            .gap(rems(0.4))
            .child(
                div()
                    .flex_shrink_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.foreground)
                    .when(item.mono, |d| d.font_family(theme.mono_font_family.clone()).text_xs())
                    .child(self.row_name(item, hits, selected, cx)),
            )
            .when_some(env, |this, env| {
                let color = environment_color(env, &theme);
                this.child(StatusDot::environment(env)).child(div().flex_none().text_xs().text_color(color).child(env.label()))
            })
            .when(item.open, |this| this.child(StatusDot::accent().label("Open in a tab").id("palette-open-dot")))
            .when(!detail.is_empty(), |this| {
                this.child(div().flex_shrink_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(detail))
            });
        // A bad row's words are the error's (danger); otherwise quiet parts.
        let sub: AnyElement = if item.bad {
            div().min_w_0().truncate().text_xs().text_color(theme.danger).child(item.sub_text(with_conn)).into_any_element()
        } else {
            MetaLine::new(format!("palette-sub-{ix}")).items(item.sub_parts(with_conn)).truncate().into_any_element()
        };
        h_flex()
            .id(Self::row_id(item))
            .test_support()
            .aria_label(item.label.clone())
            .flex_none()
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .map(|this| {
                if two_lines {
                    // 44px, icon and meta on the first line.
                    this.h(rems(2.9333)).items_start().pt(rems(0.3333))
                } else {
                    // 28px.
                    this.h(rems(1.8667)).items_center()
                }
            })
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(
                div()
                    .flex_none()
                    .when(two_lines, |d| d.mt(rems(0.1333)))
                    .child(row_mark(
                        "palette-mark",
                        item.icon,
                        item.tab,
                        selected,
                        rems(0.875),
                        Icon::new(item.icon).small().text_color(if selected { theme.foreground } else { theme.muted_foreground }),
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .flex_shrink_1()
                    .min_w_0()
                    .gap(rems(0.1333))
                    .child(line1)
                    .when(two_lines, |this| this.child(sub)),
            )
            .child(div().flex_1())
            .when(!meta.is_empty(), |this| {
                this.child(div().flex_none().h(rems(1.2)).text_xs().text_color(theme.muted_foreground).child(meta))
            })
            .children(shortcut)
            .into_any_element()
    }

    fn render_prefix(&self, ix: usize, scope: Scope, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let prefix = scope.prefix().map(String::from).unwrap_or_default();
        h_flex()
            .id(ElementId::Name(format!("palette-prefix-{prefix}").into()))
            .test_support()
            .aria_label(SharedString::from(format!("{prefix} {}", scope.label())))
            .flex_none()
            .h(rems(1.8667))
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(pos) = this.selectable.iter().position(|&r| r == ix) {
                    this.selected = pos;
                    this.run(RowAction::Primary, window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    // 20px box, as drawn.
                    .size(rems(1.3333))
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.primary)
                    .child(prefix),
            )
            .child(div().flex_none().text_color(theme.foreground).child(scope.label()))
            .child(div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(scope.description()))
            .into_any_element()
    }

    /// One line of help when nothing matches, pointing to another scope.
    pub(super) fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.query(cx).trim().to_string();
        let names: Vec<String> = {
            let all = sources::connection_names(cx);
            self.open.order().iter().filter_map(|id| all.get(id).cloned()).collect()
        };
        let what = match self.scope {
            Scope::Tables if names.is_empty() => format!("No tables match “{query}”. Open a connection to search its tables."),
            Scope::Tables => format!("No tables match “{query}” in {}.", join_or(&names)),
            Scope::Actions => format!("No actions match “{query}”."),
            Scope::Tabs => format!("No tabs match “{query}”."),
            Scope::Connections => format!("No connections match “{query}”."),
            Scope::Files => format!("No files match “{query}”."),
            Scope::Queries => format!("No queries match “{query}”."),
            Scope::All | Scope::Help => format!("Nothing matches “{query}”."),
        };
        // Point to another scope: recent queries, or tables from there.
        let (other, other_words) = if self.scope == Scope::Queries { ('#', "tables") } else { ('!', "queries") };
        let help = if self.chip().is_some() {
            h_flex()
                .gap_1()
                .items_center()
                .flex_wrap()
                .child("Press")
                .child(Keycap::chord("backspace"))
                .child("to search everything, or start with")
                .child(Keycap::text(other.to_string()))
                .child(format!("to search {other_words}."))
        } else {
            h_flex().gap_1().items_center().flex_wrap().child("Start with").child(Keycap::text("?")).child("to see the prefixes.")
        };
        div()
            .id("palette-no-results")
            .test_support()
            .aria_label(SharedString::from(what.clone()))
            .w_full()
            .child(EmptyState::new("palette-no-results-state", AppIcon::Search, what).inline().rich_description(help))
            .into_any_element()
    }
}
