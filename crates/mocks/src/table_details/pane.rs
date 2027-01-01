//! Table details as a pane that can be used, for board `table-details`: every
//! state of the board is one of these, started in that state. The table is
//! switched from its name or by a foreign key, the columns are found, folded
//! and chosen; names are copied for real. Nothing is read from a server.
//!
//! Not here: how it looks (`jnana_ui::system`), the tables (`data`), which
//! states there are (the parent), and the real pane's reads
//! (docs/PHASE38.md).

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, relative, rems, uniform_list,
};
use jnana_db::ObjectKind;
use jnana_ui::AppIcon;
use jnana_ui::system::{
    Band, ColumnKey, ColumnRow, ColumnsHeading, EmptyState, ErrorNote, ExactText, FactList, FindList, IconButton, LeadsTo, ListRow, LoadingRow, MarkColumn, MetaLine,
    ObjectHead, ObjectMark, SheetTab, SheetTabs, StatusDot, Tone,
};
use jnana_ui::Accent;

use super::data::{self, ARCHIVED, Group, LISTED, Listed, SCHEMAS, Table};

/// From so many columns the pane has its Frequently used: fewer are read at a
/// glance.
const MANY: usize = 12;
/// Frequently opened tables on top of the list.
const OPENED: usize = 5;

/// The tab in front of the pane.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Front {
    Table(&'static str),
    /// A query tab; the table tab used last.
    Query(&'static str),
}

impl Front {
    pub(super) fn table(self) -> &'static str {
        match self {
            Self::Table(name) | Self::Query(name) => name,
        }
    }
}

/// What the pane can say of its table.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Read {
    Shown,
    Loading,
    Failed,
    NotConnected,
    /// The chosen table is no longer there.
    Gone,
    /// No table at all.
    Nothing,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    Columns,
    Keys,
    Ddl,
}

/// How the places look: as decided, and the two it is compared with on the
/// board `panel-places`.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    /// As the results' tabs (`SheetTabs`).
    Segments,
    /// As the window's tabs.
    Window,
    /// As it was: the kit's own, on its own height.
    Before,
}

/// A state to start in.
#[derive(Clone, Copy)]
pub(super) struct Start {
    pub look: Look,
    pub shown: &'static str,
    pub front: Front,
    pub read: Read,
    pub place: Place,
    pub folded: bool,
    pub all_folded: bool,
    /// The pinned columns, in the order they were pinned.
    pub pinned: &'static [&'static str],
    pub selected: Option<&'static str>,
    pub find: &'static str,
    /// The list of tables is open, with this typed.
    pub choosing: Option<&'static str>,
}

impl Start {
    pub const fn new(shown: &'static str, front: Front) -> Self {
        Self { look: Look::Segments, shown, front, read: Read::Shown, place: Place::Columns, folded: false, all_folded: false, pinned: &[], selected: None, find: "", choosing: None }
    }
}

pub(super) struct Pane {
    id: SharedString,
    start: Start,
    table: Rc<Table>,
    /// It stays on a table that was chosen here, whatever tab is in front.
    kept: bool,
    selected: Option<SharedString>,
    pins: Vec<SharedString>,
    /// Just copied: a column's name, or all of them ("").
    copied: Option<SharedString>,
    find: Entity<InputState>,
    choose: Entity<InputState>,
    choosing: bool,
    /// The lit table, by its place among the tables listed.
    lit: usize,
    scroll: UniformListScrollHandle,
    _heard: [Subscription; 2],
}

/// A column line in sight, and whether it stands in the upper section.
#[derive(Clone, Copy)]
struct Line {
    column: usize,
    upper: bool,
}

/// A line of the tables' list.
#[derive(Clone)]
enum Choice {
    Heading(SharedString, &'static str),
    Table { schema: &'static str, name: SharedString, kind: ObjectKind, open: bool, says_schema: bool },
}

impl Pane {
    pub fn new(id: &'static str, start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = data::table(start.shown);
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder(&table)).default_value(start.find));
        let choose = cx.new(|cx| InputState::new(window, cx).placeholder("Find a table or view").default_value(start.choosing.unwrap_or_default()));
        let heard = [
            cx.subscribe(&find, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&choose, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.lit = 0;
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                cx.notify();
            }),
        ];
        Self {
            id: id.into(),
            start,
            kept: start.shown != start.front.table(),
            table,
            selected: start.selected.map(SharedString::from),
            pins: start.pinned.iter().map(|name| SharedString::from(*name)).collect(),
            copied: None,
            find,
            choose,
            choosing: start.choosing.is_some(),
            lit: 0,
            scroll: UniformListScrollHandle::new(),
            _heard: heard,
        }
    }

    fn part(&self, what: &str) -> SharedString {
        SharedString::from(format!("{}-{what}", self.id))
    }

    /// Shows a table: one that was chosen stays, the front tab's is followed.
    fn go(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.table = data::table(name);
        self.kept = name != self.start.front.table();
        self.start.read = Read::Shown;
        // The place chosen stays; a view has no keys to stay on.
        if self.table.kind == ObjectKind::View && self.start.place == Place::Keys {
            self.start.place = Place::Columns;
        }
        self.selected = None;
        self.pins.clear();
        self.copied = None;
        self.choosing = false;
        let placeholder = placeholder(&self.table);
        self.find.update(cx, |find, cx| {
            find.set_value("", window, cx);
            find.set_placeholder(placeholder, window, cx);
        });
        cx.notify();
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go(self.start.front.table(), window, cx);
    }

    fn open_list(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = open;
        self.lit = 0;
        if open {
            self.choose.update(cx, |choose, cx| {
                choose.set_value("", window, cx);
                choose.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn copy(&mut self, column: Option<SharedString>, cx: &mut Context<Self>) {
        let text = match &column {
            Some(name) => name.to_string(),
            None => self.table.columns.iter().map(|c| c.name.to_string()).collect::<Vec<_>>().join(", "),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(column.unwrap_or_default());
        cx.notify();
    }

    // --- the head -----------------------------------------------------------

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.start.read == Read::Nothing {
            return Band::header(self.part("head"))
                .child(Label::new("Details").id(self.part("title")).flex_1().text_sm().font_weight(FontWeight::SEMIBOLD))
                .into_any_element();
        }
        ObjectHead::new(self.part("head"), self.table.kind, self.table.name.clone(), cx.listener(|this, _, window, cx| {
            let open = !this.choosing;
            this.open_list(open, window, cx)
        }))
        .within(self.table.schema)
        .choosing(self.choosing)
        .command(IconButton::in_bar(self.part("refresh"), AppIcon::Refresh, "Read the details again").loading(self.start.read == Read::Loading).on_click(|_, _, _| {}))
        .into_any_element()
    }

    /// Why this table is shown, while it isn't simply the front tab's.
    fn why(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.start.read == Read::Nothing || !self.kept {
            return None;
        }
        let name = &self.table.name;
        let words = match self.start.front {
            Front::Table(front) => format!("Stays on {name}. The tab in front is {front}."),
            Front::Query(_) => format!("Stays on {name}, whatever tab is in front."),
        };
        let button = Button::new(self.part("why-do"))
            .ghost()
            .xsmall()
            .text_color(cx.theme().link)
            .label("Follow tabs")
            .on_click(cx.listener(|this, _, window, cx| this.follow(window, cx)));
        let pin = div().flex_none().child(Icon::new(AppIcon::Pin).xsmall());
        Some(
            Band::sub_header(self.part("why"))
                .filled()
                .child(h_flex().flex_1().min_w_0().gap_1p5().child(pin).child(Label::new(words).id(self.part("why-words")).min_w_0().truncate().text_xs()))
                .child(button)
                .into_any_element(),
        )
    }

    fn places(&self) -> Vec<(Place, &'static str, Option<usize>)> {
        // A plain view has neither keys nor indexes.
        let keys = (self.table.kind != ObjectKind::View).then(|| (Place::Keys, "Keys & indexes", (!self.table.keys.is_empty()).then_some(self.table.keys.len())));
        [Some((Place::Columns, "Columns", None)), keys, Some((Place::Ddl, "DDL", None))].into_iter().flatten().collect()
    }

    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let places = self.places();
        let selected = places.iter().position(|(place, ..)| *place == self.start.place).unwrap_or(0);
        let order: Vec<Place> = places.iter().map(|(place, ..)| *place).collect();
        let choose = cx.listener(move |this, ix: &usize, _, cx| {
            if let Some(place) = order.get(*ix) {
                this.start.place = *place;
            }
            cx.notify();
        });
        match self.start.look {
            Look::Segments => places
                .into_iter()
                .fold(SheetTabs::new(self.part("tabs"), selected, move |n, window, cx| choose(&n, window, cx)).in_panel(), |tabs, (place, label, count)| {
                    let tab = SheetTab::place(label).count(count);
                    tabs.tab(if place == Place::Keys { tab.short("Keys") } else { tab })
                })
                .into_any_element(),
            Look::Window => self.window_tabs(places, selected, cx),
            Look::Before => {
                let muted = cx.theme().muted_foreground;
                TabBar::new(self.part("tabs"))
                    .w_full()
                    .small()
                    .selected_index(selected)
                    .children(places.into_iter().map(|(_, label, count)| {
                        Tab::new().small().label(label).children(count.map(|n| div().ml(rems(0.375)).text_xs().text_color(muted).child(n.to_string())))
                    }))
                    .on_click(choose)
                    .into_any_element()
            }
        }
    }

    /// The places as the window's tabs look: words on the bar, the front one
    /// over its line. A picture to choose by, drawn here alone.
    fn window_tabs(&self, places: Vec<(Place, &'static str, Option<usize>)>, selected: usize, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let tabs = places.into_iter().enumerate().map(|(n, (_, label, count))| {
            let front = n == selected;
            h_flex()
                .relative()
                .flex_none()
                .h_full()
                .px(rems(0.6))
                .gap_1p5()
                .items_center()
                .text_color(if front { theme.tab_active_foreground } else { theme.tab_foreground })
                .child(div().text_size(jnana_ui::TAB_LABEL_SIZE).child(label))
                .children(count.map(|n| div().text_xs().text_color(theme.muted_foreground).child(n.to_string())))
                .when(front, |tab| tab.child(div().absolute().bottom_0().left_0().right_0().h(jnana_ui::ACTIVE_TAB_LINE).bg(theme.ring)))
        });
        h_flex().flex_none().w_full().h(jnana_ui::BAR_HEIGHT).px_1().border_b_1().border_color(theme.border).children(tabs).into_any_element()
    }

    // --- columns ------------------------------------------------------------

    fn typed(&self, cx: &App) -> String {
        self.find.read(cx).value().trim().to_lowercase()
    }

    /// The upper section's lines: the pinned columns, then those used most.
    fn upper(&self, cx: &App) -> Vec<Line> {
        if !self.typed(cx).is_empty() {
            return Vec::new();
        }
        let line = |name: &str| self.table.columns.iter().position(|c| c.name == name).map(|column| Line { column, upper: true });
        let mut lines: Vec<Line> = self.pins.iter().filter_map(|name| line(name)).collect();
        if self.table.columns.len() >= MANY || !lines.is_empty() {
            let unpinned = self.table.used.iter().filter(|name| !self.pins.iter().any(|pin| pin == **name));
            lines.extend(unpinned.filter_map(|name| line(name)).take(OPENED));
        }
        lines
    }

    /// The list's lines.
    fn lines(&self, cx: &App) -> Vec<Line> {
        let typed = self.typed(cx);
        let columns = self.table.columns.iter().enumerate();
        if typed.is_empty() && self.start.all_folded && !self.upper(cx).is_empty() {
            return Vec::new();
        }
        columns.filter(|(_, c)| c.name.to_lowercase().contains(&typed)).map(|(column, _)| Line { column, upper: false }).collect()
    }

    fn toggle_pin(&mut self, name: SharedString, cx: &mut Context<Self>) {
        match self.pins.iter().position(|pin| *pin == name) {
            Some(at) => drop(self.pins.remove(at)),
            None => self.pins.push(name),
        }
        cx.notify();
    }

    fn column(&self, id: SharedString, line: Line, cx: &mut Context<Self>) -> Option<AnyElement> {
        let column = self.table.columns.get(line.column)?;
        let selected = self.selected.as_ref() == Some(&column.name);
        let copied = self.copied.as_ref() == Some(&column.name);
        let (choose, copy) = (column.name.clone(), column.name.clone());
        let key = if column.primary { Some(ColumnKey::Primary) } else { column.leads.map(|_| ColumnKey::Foreign) };
        let icon = if copied { AppIcon::Copied } else { AppIcon::Copy };
        let copy_button = IconButton::new(SharedString::from(format!("{id}-copy")), icon, if copied { "Copied" } else { "Copy name" })
            .tone(if copied { Tone::Success } else { Tone::Normal })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy(Some(copy.clone()), cx)
            }));
        let mut row = ColumnRow::new(id.clone(), column.name.clone(), column.data_type)
            .key(key)
            .selected(selected)
            .action(copy_button)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(choose.clone());
                cx.notify();
            }));
        if matches!(self.start.front, Front::Query(_)) {
            row = row.action(IconButton::new(SharedString::from(format!("{id}-insert")), AppIcon::Insert, "Insert at cursor").on_click(|_, _, _| {}));
        }
        if let Some((table, _)) = column.leads {
            row = row.leads_to(table, cx.listener(move |this, _, window, cx| this.go(table, window, cx)));
        }
        let pinned = self.pins.contains(&column.name);
        let pin = column.name.clone();
        let said = format!("{} {}", if pinned { "Unpin" } else { "Pin" }, column.name);
        let button = IconButton::new(SharedString::from(format!("{id}-pin")), AppIcon::Pin, said)
            .pressed(pinned)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_pin(pin.clone(), cx)
            }));
        row = if pinned { row.pinned(button) } else { row.action(button) };
        Some(row.into_any_element())
    }

    fn line(&self, line: Line, cx: &mut Context<Self>) -> Option<AnyElement> {
        let place = if line.upper { "used" } else { "column" };
        self.column(self.part(&format!("{place}-{}", line.column)), line, cx)
    }

    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lines = self.lines(cx);
        lines.get(range).unwrap_or_default().iter().filter_map(|line| self.line(*line, cx)).collect()
    }

    fn fold(&mut self, folded: bool, cx: &mut Context<Self>) {
        self.start.folded = folded;
        cx.notify();
    }

    fn columns(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let count = self.table.columns.len();
        let all = self.copied.as_ref().is_some_and(|name| name.is_empty());
        let copy_all = IconButton::in_bar(self.part("copy-all"), if all { AppIcon::Copied } else { AppIcon::Copy }, if all { "Copied all names" } else { "Copy all column names" })
            .tone(if all { Tone::Success } else { Tone::Normal })
            .on_click(cx.listener(|this, _, _, cx| this.copy(None, cx)));
        let search = Icon::new(AppIcon::Search).xsmall().text_color(muted);
        let find = div().flex_1().min_w_0().child(Input::new(&self.find).small().prefix(search).cleanable(true));
        let bar = h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.4))
            .px(rems(0.375))
            .gap_1()
            .border_b_1()
            .border_color(border)
            .child(find)
            .child(copy_all);
        let lines = self.lines(cx).len();
        let list = if lines == 0 && !self.typed(cx).is_empty() {
            Label::new(format!("No column’s name has “{}” in it.", self.find.read(cx).value())).id(self.part("no-column")).p_3().text_xs().text_color(muted).into_any_element()
        } else {
            uniform_list(self.part("columns"), lines, cx.processor(|this, range, _, cx| this.rows(range, cx))).size_full().py_1().into_any_element()
        };
        let upper = self.upper(cx);
        let content = if upper.is_empty() {
            div().flex_1().min_h_0().w_full().child(list).into_any_element()
        } else {
            let often = ColumnsHeading::new(self.part("often"), "Frequently used and pinned")
                .foldable(self.start.folded, cx.listener(|this, folded: &bool, _, cx| this.fold(*folded, cx)).pipe());
            let all = ColumnsHeading::new(self.part("all"), "All columns")
                .meta(format!("{count} columns"))
                .foldable(self.start.all_folded, cx.listener(|this, folded: &bool, _, cx| this.fold_all(*folded, cx)).pipe());
            let shown = if self.start.folded { Vec::new() } else { upper };
            let rows: Vec<AnyElement> = shown.into_iter().filter_map(|line| self.line(line, cx)).collect();
            let used = self.part("used-lines");
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .pt_1()
                .child(
                    v_flex()
                        .min_h_0()
                        .overflow_hidden()
                        .w_full()
                        .max_h(relative(0.45))
                        .child(often)
                        .child(v_flex().id(used).min_h_0().w_full().overflow_y_scroll().children(rows)),
                )
                .child(div().flex_none().w_full().pt_2().child(all))
                .child(div().flex_1().min_h(rems(7.)).w_full().child(list))
                .into_any_element()
        };
        // As the app: the list gives way, nothing is drawn over what stands
        // under it.
        let content = v_flex().flex_1().min_h(rems(4.)).w_full().overflow_hidden().child(content);
        v_flex().flex_1().min_h_0().overflow_hidden().child(bar).child(content).children(self.in_hand(cx)).into_any_element()
    }

    fn fold_all(&mut self, folded: bool, cx: &mut Context<Self>) {
        self.start.all_folded = folded;
        cx.notify();
    }

    /// All that is known of the chosen column.
    fn in_hand(&self, cx: &App) -> Option<AnyElement> {
        let column = self.table.column(self.selected.as_ref()?)?;
        let mut facts = FactList::new(self.part("facts")).fact_mono("Type", format!("{}{}", column.data_type, if column.nullable { ", can be null" } else { "" }));
        if !column.default.is_empty() {
            facts = facts.fact_mono("Default", column.default);
        }
        if let Some((table, to)) = column.leads {
            facts = facts.fact_mono("Leads to", format!("{table}.{to}"));
        }
        let indexed: Vec<&str> = self.table.keys.iter().filter(|k| k.group == Group::Index && k.over.split(", ").any(|c| c.split(' ').next() == Some(&*column.name))).map(|k| k.over).collect();
        if !indexed.is_empty() {
            facts = facts.fact_mono("Indexed", indexed.join("; "));
        }
        if !column.comment.is_empty() {
            facts = facts.fact("Comment", column.comment);
        }
        Some(
            v_flex()
                .id(self.part("in-hand"))
                .overflow_y_scroll()
                .test_support()
                .min_h_0()
                .w_full()
                .px(rems(0.75))
                .py_2()
                .gap_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(Label::new(column.name.clone()).id(self.part("in-hand-name")).truncate().text_sm().font_weight(FontWeight::SEMIBOLD))
                .child(facts)
                .into_any_element(),
        )
    }

    // --- keys and indexes, DDL ----------------------------------------------

    fn keys(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.table.keys.is_empty() {
            return Label::new("No keys and no indexes.").id(self.part("no-keys")).p_3().text_xs().text_color(cx.theme().muted_foreground).into_any_element();
        }
        let groups = [(Group::LeadsTo, "Leads to"), (Group::PointsHere, "Points here"), (Group::Index, "Indexes"), (Group::Check, "Checks")];
        let mut out = v_flex().w_full().py_1();
        for (group, title) in groups {
            let keys: Vec<_> = self.table.keys.iter().enumerate().filter(|(_, k)| k.group == group).collect();
            if keys.is_empty() {
                continue;
            }
            out = out.child(ColumnsHeading::new(self.part(title), title));
            for (n, key) in keys {
                let id = self.part(&format!("key-{n}"));
                let (icon, ink) = match key.group {
                    Group::LeadsTo | Group::PointsHere => (AppIcon::ForeignKey, Accent::ForeignKey.color(cx)),
                    Group::Index if key.primary => (AppIcon::PrimaryKey, Accent::TabTable.color(cx)),
                    Group::Index => (AppIcon::Index, cx.theme().muted_foreground),
                    Group::Check => (AppIcon::Checks, cx.theme().muted_foreground),
                };
                let mut row = ListRow::new(id.clone(), key.over).mono().leading(MarkColumn::new(Icon::new(icon).xsmall().text_color(ink))).summary(Tone::Muted, key.said);
                if let Some(table) = key.table {
                    row = row.after_title(LeadsTo::new(SharedString::from(format!("{id}-leads")), table, cx.listener(move |this, _, window, cx| this.go(table, window, cx))));
                }
                if !key.size.is_empty() {
                    row = row.trailing(Label::new(key.size).id(SharedString::from(format!("{id}-size"))).text_xs().text_color(cx.theme().muted_foreground));
                }
                out = out.child(div().w_full().px(rems(0.25)).child(row));
            }
        }
        div().id(self.part("keys")).size_full().overflow_y_scroll().child(out).into_any_element()
    }

    fn ddl(&self, cx: &App) -> AnyElement {
        let columns: Vec<String> = self.table.columns.iter().map(|c| format!("  {} {}{}", c.name, c.data_type, if c.nullable { "" } else { " NOT NULL" })).collect();
        let what = if self.table.kind == ObjectKind::Table { "TABLE" } else { "VIEW" };
        let text = format!("CREATE {what} {}.{} (\n{}\n);", self.table.schema, self.table.name, columns.join(",\n"));
        let bar = h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.4))
            .pl(rems(0.75))
            .pr(rems(0.375))
            .gap_1()
            .child(Label::new("Built from the catalog").id(self.part("ddl-from")).flex_1().text_xs().text_color(cx.theme().muted_foreground))
            .child(IconButton::in_bar(self.part("ddl-copy"), AppIcon::Copy, "Copy the DDL").on_click(|_, _, _| {}))
            .child(IconButton::in_bar(self.part("ddl-open"), AppIcon::Query, "Open in a query tab, not run").on_click(|_, _, _| {}));
        v_flex().size_full().child(bar).child(div().px(rems(0.75)).child(ExactText::new(self.part("ddl"), text))).into_any_element()
    }

    // --- the list of tables -------------------------------------------------

    fn choices(&self, cx: &App) -> Vec<Choice> {
        let typed = self.choose.read(cx).value().trim().to_lowercase();
        let line = |l: &Listed, says_schema| Choice::Table { schema: l.schema, name: l.name.into(), kind: l.kind, open: l.open, says_schema };
        let old = |n, says_schema| Choice::Table { schema: "archive", name: data::archived(n), kind: ObjectKind::Table, open: false, says_schema };
        if !typed.is_empty() {
            // One list: names that begin so first, then those opened most.
            let mut found: Vec<&Listed> = LISTED.iter().filter(|l| l.name.contains(&*typed)).collect();
            found.sort_by_key(|l| (!l.name.starts_with(&*typed), std::cmp::Reverse(l.opened)));
            let old = (0..ARCHIVED).filter(|n| data::archived(*n).contains(&*typed)).map(|n| old(n, true));
            return found.into_iter().map(|l| line(l, true)).chain(old).collect();
        }
        let mut often: Vec<&Listed> = LISTED.iter().filter(|l| l.opened > 0).collect();
        often.sort_by_key(|l| std::cmp::Reverse(l.opened));
        let mut out = vec![Choice::Heading("Frequently opened".into(), "last 30 days")];
        out.extend(often.into_iter().take(OPENED).map(|l| line(l, false)));
        for schema in SCHEMAS {
            out.push(Choice::Heading(schema.into(), ""));
            out.extend(LISTED.iter().filter(|l| l.schema == schema).map(|l| line(l, false)));
            if schema == "archive" {
                out.extend((0..ARCHIVED).map(|n| old(n, false)));
            }
        }
        out
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let places: Vec<usize> = self.choices(cx).iter().enumerate().filter(|(_, c)| matches!(c, Choice::Table { .. })).map(|(ix, _)| ix).collect();
        if places.is_empty() {
            return;
        }
        self.lit = if down { (self.lit + 1).min(places.len() - 1) } else { self.lit.saturating_sub(1) };
        self.scroll.scroll_to_item(places[self.lit], ScrollStrategy::Nearest);
        cx.notify();
    }

    fn take_lit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.choices(cx).into_iter().filter_map(|c| match c {
            Choice::Table { name, .. } => Some(name),
            Choice::Heading(..) => None,
        });
        if let Some(name) = name.into_iter().nth(self.lit) {
            self.go(&name, window, cx);
        }
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let choices = Rc::new(self.choices(cx));
        let tables = choices.iter().filter(|c| matches!(c, Choice::Table { .. })).count();
        let lit = choices.iter().enumerate().filter(|(_, c)| matches!(c, Choice::Table { .. })).nth(self.lit).map(|(ix, _)| ix);
        let said = match lit.map(|ix| &choices[ix]) {
            Some(Choice::Table { schema, name, kind, .. }) => format!("{name}, {} in {schema}, {} of {tables}", kind.label(), self.lit + 1),
            _ => "0 tables".to_string(),
        };
        let (id, pane, count) = (self.part("choice"), cx.weak_entity(), choices.len());
        let rows = move |range: Range<usize>, _: &mut Window, cx: &mut App| {
            let muted = cx.theme().muted_foreground;
            range
                .filter_map(|ix| {
                    let row = |title: SharedString| ListRow::new(SharedString::from(format!("{id}-{ix}")), title);
                    Some(match choices.get(ix)? {
                        Choice::Heading(title, meta) => {
                            let meta = Label::new(*meta).id(SharedString::from(format!("{id}-{ix}-says"))).text_xs().text_color(muted);
                            row(title.clone()).heading().trailing(meta)
                        }
                        Choice::Table { schema, name, kind, open, says_schema } => {
                            let (pane, picked) = (pane.clone(), name.clone());
                            let dot = open.then(|| StatusDot::accent().label("Open in a tab").id(SharedString::from(format!("{id}-{ix}-open"))));
                            row(name.clone())
                                .selected(lit == Some(ix))
                                .leading(ObjectMark::table(*kind).front(lit == Some(ix)))
                                .meta(says_schema.then_some(*schema))
                                .trailing(MarkColumn::new(div().children(dot)))
                                .on_click(move |_, window, cx| _ = pane.update(cx, |pane, cx| pane.go(&picked, window, cx)))
                        }
                    })
                })
                .collect()
        };
        let field = Input::new(&self.choose).small().appearance(false).prefix(Icon::new(AppIcon::Search).xsmall().text_color(cx.theme().muted_foreground));
        let list = FindList::new(self.part("list"), field, count, rows).empty(format!("No table or view has “{}” in its name.", self.choose.read(cx).value())).said(said).scroll(&self.scroll);
        div().absolute().top(jnana_ui::BAR_HEIGHT).left(rems(0.375)).right(rems(0.375)).max_w(rems(26.)).child(list).into_any_element()
    }

    // --- the pane -----------------------------------------------------------

    /// What stands in the content's place while there is none.
    fn message(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = &self.table.name;
        let inset = |note: AnyElement| Some(div().p_3().child(note).into_any_element());
        match self.start.read {
            Read::Shown => None,
            Read::Loading => Some(LoadingRow::new("Reading the columns…").id(self.part("reading")).into_any_element()),
            Read::Failed => inset(
                ErrorNote::new(self.part("failed"), format!("Couldn’t read {name}"))
                    .body("ERROR:  permission denied for schema public")
                    .fix("Retry", |_, _, _| {})
                    .quiet_action("Copy error", |_, _, _| {})
                    .into_any_element(),
            ),
            Read::NotConnected => Some(
                EmptyState::new(self.part("offline"), AppIcon::Connections, "Not connected")
                    .description("The details are read from the server.")
                    .action(self.part("connect"), "Connect", |_, _, _| {})
                    .into_any_element(),
            ),
            Read::Gone => Some(
                EmptyState::new(self.part("gone"), AppIcon::Table, format!("{name} is no longer there"))
                    .description("It was dropped or renamed.")
                    .action(self.part("gone-follow"), "Follow tabs", cx.listener(|this, _, window, cx| this.follow(window, cx)))
                    .into_any_element(),
            ),
            Read::Nothing => Some(
                EmptyState::new(self.part("nothing"), AppIcon::Table, "No table yet")
                    .description("Open a table, or choose one here.")
                    .action(self.part("nothing-choose"), "Choose a table", cx.listener(|this, _, window, cx| this.open_list(true, window, cx)))
                    .into_any_element(),
            ),
        }
    }
}

fn placeholder(table: &Table) -> SharedString {
    format!("Find among {} columns", table.columns.len()).into()
}

/// A listener told a value as a component's handler that is given it.
trait Pipe {
    fn pipe(self) -> impl Fn(bool, &mut Window, &mut App) + 'static;
}

impl<F: Fn(&bool, &mut Window, &mut App) + 'static> Pipe for F {
    fn pipe(self) -> impl Fn(bool, &mut Window, &mut App) + 'static {
        move |value, window, cx| self(&value, window, cx)
    }
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message = self.message(cx);
        let shown = message.is_none();
        let content = match self.start.place {
            _ if !shown => None,
            Place::Columns => Some(self.columns(cx)),
            Place::Keys => Some(self.keys(cx)),
            Place::Ddl => Some(self.ddl(cx)),
        };
        let theme = cx.theme();
        let (ground, ink, border) = (theme.sidebar, theme.sidebar_foreground, theme.border);
        let foot = (shown && !self.table.facts.is_empty()).then(|| {
            let facts = MetaLine::new(self.part("size")).items(self.table.facts.iter().copied());
            div().flex_none().w_full().px(rems(0.75)).py_1p5().border_t_1().border_color(border).child(facts)
        });
        let tabs = (!matches!(self.start.read, Read::Nothing | Read::Gone)).then(|| self.tabs(cx));
        v_flex()
            .id(self.id.clone())
            .test_support()
            .relative()
            .size_full()
            .bg(ground)
            .text_color(ink)
            .child(self.head(cx))
            .children(self.why(cx))
            .children(tabs)
            .child(v_flex().flex_1().min_h_0().w_full().children(message).children(content))
            .children(foot)
            .when(self.choosing, |pane| {
                pane.capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                    cx.stop_propagation();
                    this.step(true, cx);
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                    cx.stop_propagation();
                    this.step(false, cx);
                }))
                .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                    cx.stop_propagation();
                    this.take_lit(window, cx);
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.open_list(false, window, cx);
                }))
                .child(self.list(cx))
            })
    }
}
