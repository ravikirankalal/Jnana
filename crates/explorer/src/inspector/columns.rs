//! The columns: the filter and Copy all names; "Frequently used and pinned",
//! fixed above; "All columns" and its list (only the lines in sight built);
//! and the chosen column whole at the foot. The lines and where keys lead are
//! worked out when what they come from changes, never for a frame.
//!
//! Not here: the lines' look (`jnana_ui::system::ColumnRow`), counting uses
//! (`jnana_db::History`), keeping the pins (`crate::favorites`), remembering
//! the folds (the shell).

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Enter, Escape, Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, UniformListScrollHandle, Window, div, relative, rems, uniform_list,
};
use jnana_connections::{ConnectionRegistry, SchemaCatalog, SessionKey};
use jnana_db::history::ColumnsOf;
use jnana_db::{ConstraintKind, TableDetails};
use jnana_ui::actions::OpenContextMenu;
use jnana_ui::intent::Intent;
use jnana_ui::{AppIcon, ItemAnchor};
use jnana_ui::system::{ColumnKey, ColumnRow, ColumnsHeading, FactList, IconButton, Tone};
use uuid::Uuid;

use super::{COPIED_FOR, Inspector, TableName};
use crate::favorites;

/// From so many columns those used most stand on top: fewer are read at a
/// glance. The filter is always there.
const MANY: usize = 12;
/// How far back, and how many of those not pinned, the columns used most are
/// counted.
const DAYS: u32 = 30;
const MOST: usize = 5;
/// The upper part's share of the columns' height at most, the lines the list
/// under it keeps, and a line's height (rem).
const UPPER: f32 = 0.45;
const KEPT_LINES: f32 = 4.;
const LINE: f32 = 1.75;
/// The least of the whole list's room, in rem: what stands under it scrolls
/// before this goes.
const LEAST_LIST: f32 = 4.;

/// A column line in sight: its place in the table, and whether it stands in
/// the upper section.
#[derive(Clone, Copy, PartialEq)]
struct Line {
    column: usize,
    upper: bool,
}

pub(super) struct Columns {
    pub find: Entity<InputState>,
    /// The lines in sight, in order: the upper section's, then the list's.
    lines: Rc<Vec<Line>>,
    /// How many of them are the upper section's.
    used: usize,
    /// The two headings stand: something is pinned or used, nothing typed.
    sections: bool,
    /// The table's pinned columns, in the order they were pinned (a column
    /// that is gone stays among them).
    pins: Vec<String>,
    /// Where each column's foreign key leads: the table and its column.
    leads: HashMap<String, (TableName, String)>,
    selected: Option<String>,
    /// Where the selected column's line is, for ⇧F10.
    menu_anchor: ItemAnchor,
    /// The lit line, by its place, while the arrows walk the list.
    at: Option<usize>,
    /// Just copied: a column's name, or all of them ("").
    copied: Option<(String, Task<()>)>,
    /// The columns used most, most used first.
    often: Vec<String>,
    often_read: Option<Task<()>>,
    /// History recorded something since `often` was read.
    often_stale: bool,
    folded: bool,
    all_folded: bool,
    scroll: UniformListScrollHandle,
    /// The number of columns the filter's placeholder says.
    placeholder: usize,
}

impl Columns {
    pub fn new(find: Entity<InputState>) -> Self {
        Self {
            find,
            lines: Rc::default(),
            used: 0,
            sections: false,
            pins: Vec::new(),
            leads: HashMap::new(),
            selected: None,
            menu_anchor: ItemAnchor::default(),
            at: None,
            copied: None,
            often: Vec::new(),
            often_read: None,
            often_stale: false,
            folded: false,
            all_folded: false,
            scroll: UniformListScrollHandle::new(),
            placeholder: 0,
        }
    }

    /// Another table: nothing of the last one stays.
    pub fn forget(&mut self) {
        (self.selected, self.at, self.copied, self.often_read) = (None, None, None, None);
        self.often.clear();
        self.pins.clear();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

/// The session's current schema on `id`, or the one it opens in.
pub(super) fn current_schema(connections: &ConnectionRegistry, id: Uuid) -> Option<String> {
    let key = connections.primary(id).unwrap_or(SessionKey::first(id));
    connections.current_schema(key).map(|s| s.to_string()).or_else(|| connections.profile(id).and_then(|p| p.opens_in()).map(str::to_string))
}

/// "sales.customers(id, region)" as the table and its columns; a name without
/// a schema is in `schema`.
pub(super) fn referenced(reference: &str, schema: &str) -> Option<(TableName, Vec<String>)> {
    let (table, columns) = reference.split_once('(')?;
    let plain = |name: &str| name.trim().trim_matches(['"', '`']).to_string();
    let (of, name) = table.trim().rsplit_once('.').map(|(of, name)| (plain(of), plain(name))).unwrap_or_else(|| (schema.to_string(), plain(table)));
    let columns = columns.trim_end().trim_end_matches(')').split(',').map(plain).collect();
    Some((TableName { schema: of.into(), name: name.into() }, columns))
}

impl Inspector {
    /// "Frequently used and pinned" is folded or open, as remembered.
    pub fn set_often_folded(&mut self, folded: bool, cx: &mut Context<Self>) {
        if self.columns.folded != folded {
            self.columns.folded = folded;
            self.relist(cx);
            cx.notify();
        }
    }

    /// "All columns" is folded or open, as remembered.
    pub fn set_all_folded(&mut self, folded: bool, cx: &mut Context<Self>) {
        if self.columns.all_folded != folded {
            self.columns.all_folded = folded;
            self.relist(cx);
            cx.notify();
        }
    }

    /// The shown table's pinned columns that it has now, in the order they
    /// were pinned (for the automation driver's read of the panel).
    pub fn pinned(&self) -> Vec<String> {
        let Some(d) = self.details() else { return Vec::new() };
        self.columns.pins.iter().filter(|pin| d.columns.iter().any(|c| c.name == **pin)).cloned().collect()
    }

    /// The lines, the pins and where keys lead, from what is read, typed and
    /// kept.
    pub(super) fn relist(&mut self, cx: &mut Context<Self>) {
        let pins = match &self.object {
            Some((connection, schema, table)) => favorites::pinned_columns(*connection, schema, table, cx),
            None => Vec::new(),
        };
        self.columns.pins = pins;
        let Some(d) = self.details().cloned() else {
            self.columns.lines = Rc::default();
            (self.columns.used, self.columns.sections) = (0, false);
            self.columns.leads.clear();
            return;
        };
        let mut leads = HashMap::new();
        for c in d.constraints.iter().filter(|c| c.kind == ConstraintKind::ForeignKey) {
            let Some((table, to)) = c.references.as_deref().and_then(|r| referenced(r, &d.schema)) else { continue };
            for (column, to) in c.columns.iter().zip(to) {
                leads.entry(column.clone()).or_insert_with(|| (table.clone(), to));
            }
        }
        self.columns.leads = leads;
        let typed = self.columns.find.read(cx).value().trim().to_lowercase();
        let all = d.columns.iter().enumerate();
        let line = |column| Line { column, upper: false };
        let (lines, used, sections): (Vec<Line>, usize, bool) = if !typed.is_empty() {
            (all.filter(|(_, c)| c.name.to_lowercase().contains(&typed)).map(|(ix, _)| line(ix)).collect(), 0, false)
        } else {
            // Only the table's columns as they are now: the pinned ones, then
            // those used most.
            let places: HashMap<&str, usize> = d.columns.iter().enumerate().map(|(ix, c)| (c.name.as_str(), ix)).collect();
            let upper = |name: &String| Some(Line { column: *places.get(name.as_str())?, upper: true });
            let mut lines: Vec<Line> = self.columns.pins.iter().filter_map(upper).collect();
            if d.columns.len() >= MANY || !lines.is_empty() {
                let unpinned = self.columns.often.iter().filter(|name| !self.columns.pins.contains(*name));
                lines.extend(unpinned.filter_map(upper).take(MOST));
            }
            let sections = !lines.is_empty();
            if self.columns.folded {
                lines.clear();
            }
            let used = lines.len();
            // Without the two headings nothing is folded away.
            if !(sections && self.columns.all_folded) {
                lines.extend(all.map(|(ix, _)| line(ix)));
            }
            (lines, used, sections)
        };
        self.columns.lines = Rc::new(lines);
        (self.columns.used, self.columns.sections) = (used, sections);
        self.columns.at = self.columns.at.filter(|at| *at < self.columns.lines.len());
    }

    /// The filter says how many columns it looks through.
    pub(super) fn name_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.details().map_or(0, |d| d.columns.len());
        if count != self.columns.placeholder {
            self.columns.placeholder = count;
            let words = if count == 1 { "Find among 1 column".to_string() } else { format!("Find among {count} columns") };
            self.columns.find.update(cx, |find, cx| find.set_placeholder(words, window, cx));
        }
    }

    /// Whether the columns used most are asked for: many columns, or a pin
    /// (the section stands then).
    fn counted(&self) -> bool {
        !self.columns.pins.is_empty() || self.details().is_some_and(|d| d.columns.len() >= MANY)
    }

    /// History recorded something: a table with the section counts again.
    pub(super) fn uses_changed(&mut self, cx: &mut Context<Self>) {
        if self.counted() {
            self.columns.often_stale = true;
            cx.notify();
        }
    }

    /// Called as the pane is drawn.
    pub(super) fn recount(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.columns.often_stale) {
            self.load_often(cx);
        }
    }

    /// The columns used most, read from History off the main thread. Asked
    /// when the table's columns arrive, when the pins change and after History
    /// recorded something.
    pub(super) fn load_often(&mut self, cx: &mut Context<Self>) {
        let Some(object) = self.object.clone() else { return };
        let (connection, schema, table) = object.clone();
        if !self.counted() {
            return;
        }
        let Some(d) = self.details().cloned() else { return };
        let Some(history) = jnana_connections::StatementLog::try_global(cx).and_then(|log| log.read(cx).history()) else { return };
        // A name without a schema means this table as Frequently opened takes
        // it: the current schema's, else the first of that name.
        let current = current_schema(self.connections.read(cx), connection);
        let snapshot = SchemaCatalog::global(cx).read(cx).snapshot(connection);
        let unqualified = snapshot.is_none_or(|tables| {
            let same = |o: &&jnana_db::DbObject| o.name.eq_ignore_ascii_case(&table);
            let meant = current
                .as_deref()
                .and_then(|current| tables.objects.iter().filter(same).find(|o| o.schema.eq_ignore_ascii_case(current)))
                .or_else(|| tables.objects.iter().find(same));
            meant.is_none_or(|o| o.schema.eq_ignore_ascii_case(&schema))
        });
        // Enough to leave five once the pinned ones are set aside.
        let asked = MOST + self.columns.pins.len();
        self.columns.often_read = Some(cx.spawn(async move |this, cx| {
            let often = cx
                .background_spawn(async move {
                    let columns: Vec<String> = d.columns.iter().map(|c| c.name.clone()).collect();
                    let of = ColumnsOf { schema: &schema, table: &table, columns: &columns, unqualified };
                    // Unreadable History: nothing counted.
                    let used = history.frequent_columns(connection, &of, DAYS, asked).unwrap_or_default();
                    used.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
                })
                .await;
            _ = this.update(cx, |this, cx| {
                if this.object.as_ref() == Some(&object) && this.columns.often != often {
                    this.columns.often = often;
                    this.relist(cx);
                    cx.notify();
                }
            });
        }));
    }

    /// Pins the column, or unpins it.
    fn toggle_pin(&mut self, column: &str, cx: &mut Context<Self>) {
        if let Some((connection, schema, table)) = self.object.clone() {
            favorites::toggle_column_pin(connection, &schema, &table, column, cx);
        }
    }

    /// Copy name, or all of them comma-separated; says so for a moment.
    fn copy(&mut self, column: Option<String>, cx: &mut Context<Self>) {
        let Some(d) = self.details() else { return };
        let text = match &column {
            Some(name) => name.clone(),
            None => d.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "),
        };
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let clear = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            _ = this.update(cx, |this, cx| {
                this.columns.copied = None;
                cx.notify();
            });
        });
        self.columns.copied = Some((column.unwrap_or_default(), clear));
        cx.notify();
    }

    /// Insert at cursor: the column name, quoted when the engine needs it.
    /// Nothing while the tab in front has no editor (a table tab).
    fn insert_name(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.can_insert {
            return;
        }
        let engine = self.object.as_ref().and_then(|o| self.connections.read(cx).profile(o.0).map(|p| p.engine));
        let text = match engine {
            Some(engine) => jnana_db::sql::quote_ident(name, engine),
            None => name.to_string(),
        };
        cx.emit(Intent::InsertText(text));
    }

    /// The shown table's Edit schema tab; `column`: the line to select. None
    /// for a view.
    pub(super) fn edit_schema(&mut self, column: Option<SharedString>, cx: &mut Context<Self>) {
        if self.kind != jnana_db::ObjectKind::Table {
            return;
        }
        if let Some((connection, schema, name)) = self.object.clone() {
            cx.emit(Intent::EditSchema { connection, schema, name, column });
        }
    }

    /// Double-click and ↵: into the editor, or (a table tab has none) Edit
    /// schema on the column.
    fn open_column(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.can_insert {
            self.insert_name(name, cx)
        } else {
            self.edit_schema(Some(name.to_string().into()), cx)
        }
    }

    fn pick(&mut self, at: usize, name: String, cx: &mut Context<Self>) {
        self.columns.at = Some(at);
        self.columns.selected = Some(name);
        cx.notify();
    }

    /// ↑ ↓: the next line in sight, chosen.
    fn walk(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(d) = self.details().cloned() else { return };
        let lines = self.columns.lines.clone();
        let next = match (self.columns.at, down) {
            (None, _) => Some(0),
            (Some(at), true) => Some(at + 1),
            (Some(at), false) => at.checked_sub(1),
        };
        let Some((at, column)) = next.and_then(|at| Some((at, d.columns.get(lines.get(at)?.column)?))) else { return };
        if let Some(listed) = at.checked_sub(self.columns.used) {
            self.columns.scroll.scroll_to_item(listed, ScrollStrategy::Nearest);
        }
        self.pick(at, column.name.clone(), cx);
    }

    fn row(&self, at: usize, d: &TableDetails, line: Line, cx: &mut Context<Self>) -> Option<AnyElement> {
        let column = d.columns.get(line.column)?;
        let name = column.name.clone();
        // A column can stand in both sections: each line has its own ids.
        let (place, part) = if line.upper { ("used", "used-") } else { ("col", "") };
        let id = SharedString::from(format!("inspector-{place}-{name}"));
        let button_id = |what: &str| SharedString::from(format!("inspector-{part}{what}-{name}"));
        let copied = self.columns.copied.as_ref().is_some_and(|(copied, _)| *copied == name);
        let pinned = self.columns.pins.contains(&name);
        let lead = self.columns.leads.get(&name);
        let key = if column.primary_key {
            Some(ColumnKey::Primary)
        } else {
            (lead.is_some() || column.foreign_key).then_some(ColumnKey::Foreign)
        };
        let (choose, copy, pin) = (name.clone(), name.clone(), name.clone());
        let label = if copied { "Copied".to_string() } else { format!("Copy name {name}") };
        let copy_id = if line.upper { button_id("copy") } else { button_id("copy-name") };
        // Each says its column: the tooltips are the same on every line.
        let copy_said = if copied { "Copied".to_string() } else { format!("Copy name {name}") };
        let copy_button = IconButton::new(copy_id, if copied { AppIcon::Copied } else { AppIcon::Copy }, label)
            .named(copy_said)
            .tone(if copied { Tone::Success } else { Tone::Normal })
            .tooltip(if copied { "Copied" } else { "Copy name" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy(Some(copy.clone()), cx)
            }));
        let mut row = ColumnRow::new(id.clone(), name.clone(), column.data_type.clone())
            .key(key)
            .selected(self.columns.selected.as_ref() == Some(&name))
            .action(copy_button)
            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                this.pick(at, choose.clone(), cx);
                if event.click_count() == 2 {
                    this.open_column(&choose, cx);
                }
            }));
        if self.can_insert {
            let insert = name.clone();
            row = row.action(
                IconButton::new(button_id("insert"), AppIcon::Insert, format!("Insert {name} at the cursor"))
                    .tooltip("Insert at cursor\nor double-click the name")
                    .named(format!("Insert {name} at the cursor"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.insert_name(&insert, cx)
                    })),
            );
        }
        let pin_button = IconButton::new(button_id("pin"), AppIcon::Pin, format!("{} {name}", if pinned { "Unpin" } else { "Pin" }))
            .pressed(pinned)
            .tooltip(if pinned { "Unpin column" } else { "Pin column" })
            .named(format!("{} {name}", if pinned { "Unpin" } else { "Pin" }))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_pin(&pin, cx)
            }));
        // A pinned column's pin stays in sight.
        row = if pinned { row.pinned(pin_button) } else { row.action(pin_button) };
        if let Some((table, _)) = lead {
            let (table, connection) = (table.clone(), self.object.as_ref()?.0);
            row = row.leads_to(
                table.name.clone(),
                cx.listener(move |_, _, _, cx| {
                    cx.emit(Intent::ChooseDetails { connection, schema: table.schema.clone(), name: table.name.clone() })
                }),
            );
        }
        let current = self.columns.selected.as_ref() == Some(&name);
        let (panel, can_insert, menu_name) = (cx.weak_entity(), self.can_insert, name);
        let line = div().id(SharedString::from(format!("{id}-menu"))).w_full().child(row);
        Some(
            self.columns
                .menu_anchor
                .mark(line, current)
                .context_menu(move |menu, _, _| {
                    let (panel, copied, inserted, toggled) = (panel.clone(), menu_name.clone(), menu_name.clone(), menu_name.clone());
                    let pinning = panel.clone();
                    let mut menu = menu.item(PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    }));
                    if can_insert {
                        menu = menu.item(PopupMenuItem::new("Insert at cursor").on_click(move |_, _, cx| {
                            _ = panel.update(cx, |this, cx| this.insert_name(&inserted, cx));
                        }));
                    }
                    menu.item(PopupMenuItem::new(if pinned { "Unpin column" } else { "Pin column" }).on_click(move |_, _, cx| {
                        _ = pinning.update(cx, |this, cx| this.toggle_pin(&toggled, cx));
                    }))
                })
                .into_any_element(),
        )
    }

    /// The lines of `range`, places among all the lines in sight.
    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(d) = self.details().cloned() else { return Vec::new() };
        let lines = self.columns.lines.clone();
        let start = range.start.min(lines.len());
        lines[start..range.end.min(lines.len())]
            .iter()
            .enumerate()
            .filter_map(|(offset, line)| self.row(start + offset, &d, *line, cx))
            .collect()
    }

    /// The upper section, fixed; then "All columns" and, under it, the list
    /// that scrolls.
    fn render_lines(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let (used, sections) = (self.columns.used, self.columns.sections);
        let listed = self.columns.lines.len() - used;
        let list = (listed > 0).then(|| {
            uniform_list("inspector-columns", listed, cx.processor(move |this, range: Range<usize>, _, cx| {
                this.rows(range.start + used..range.end + used, cx)
            }))
            .track_scroll(&self.columns.scroll)
            .size_full()
            .py_1()
        });
        if !sections {
            return div().flex_1().min_h_0().w_full().children(list).into_any_element();
        }
        let often = cx.weak_entity();
        let often = ColumnsHeading::new("inspector-often", "Frequently used and pinned").foldable(self.columns.folded, move |folded, _, cx| {
            _ = often.update(cx, |this, cx| {
                this.set_often_folded(folded, cx);
                cx.emit(Intent::FoldFrequentlyUsed(folded));
            });
        });
        let all = cx.weak_entity();
        let count = d.columns.len();
        let all = ColumnsHeading::new("inspector-all", "All columns").meta(jnana_db::fmt::counted(count as u64, "column")).foldable(
            self.columns.all_folded,
            move |folded, _, cx| {
                _ = all.update(cx, |this, cx| {
                    this.set_all_folded(folded, cx);
                    cx.emit(Intent::FoldAllColumns(folded));
                });
            },
        );
        let lines = self.columns.lines.clone();
        let rows: Vec<AnyElement> = lines[..used].iter().enumerate().filter_map(|(at, line)| self.row(at, d, *line, cx)).collect();
        let upper = v_flex()
            .id("inspector-used-part")
            .test_support()
            // In a low window it gives way, and its lines scroll.
            .min_h_0()
            .overflow_hidden()
            .w_full()
            .max_h(relative(UPPER))
            .child(often)
            .child(v_flex().id("inspector-used-lines").min_h_0().w_full().overflow_y_scroll().children(rows));
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .pt_1()
            .child(upper)
            // A hair more air, so the two sections part at a glance.
            .child(div().flex_none().w_full().pt_2().child(all))
            .child(div().flex_1().min_h(rems(KEPT_LINES * LINE)).w_full().children(list))
            .into_any_element()
    }

    pub(super) fn render_columns(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let count = d.columns.len();
        let all = self.columns.copied.as_ref().is_some_and(|(name, _)| name.is_empty());
        let copy_all = IconButton::in_bar("inspector-copy-names", if all { AppIcon::Copied } else { AppIcon::Copy }, if all { "Copied all names" } else { "Copy all column names" })
            .tone(if all { Tone::Success } else { Tone::Normal })
            .on_click(cx.listener(|this, _, _, cx| this.copy(None, cx)));
        let search = Icon::new(AppIcon::Search).xsmall().text_color(muted);
        let field = Input::new(&self.columns.find).small().prefix(search).cleanable(true);
        let find = div().id("inspector-find").test_support().flex_1().min_w_0().child(field);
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
        let typed = self.columns.find.read(cx).value();
        // The chosen column records its place again, if it is drawn.
        self.columns.menu_anchor.clear();
        let list = if self.columns.lines.is_empty() && count > 0 && !typed.trim().is_empty() {
            let words = Label::new(format!("No column’s name has “{typed}” in it.")).id("inspector-no-column").p_3().text_xs().text_color(muted);
            div().flex_1().min_h_0().child(words).into_any_element()
        } else {
            self.render_lines(d, cx)
        };
        // The list gives way to what stands under it, down to a few lines;
        // nothing is drawn over the chosen column or the foot.
        let list = v_flex().id("inspector-columns-room").test_support().flex_1().min_h(rems(LEAST_LIST)).w_full().overflow_hidden().child(list);
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            // ⇧F10: the chosen column's menu.
            .on_action({
                let anchor = self.columns.menu_anchor.clone();
                move |_: &OpenContextMenu, window, cx| {
                    anchor.open_menu(window, cx);
                }
            })
            // The filter's keys walk the list; Esc empties it, then gives the
            // keyboard back.
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.walk(true, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.walk(false, cx);
            }))
            .capture_action(cx.listener(|this, _: &Enter, _, cx| {
                cx.stop_propagation();
                if let Some(name) = this.columns.selected.clone() {
                    this.open_column(&name, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                if this.columns.find.read(cx).value().is_empty() {
                    this.give_back(window, cx);
                } else {
                    this.columns.find.update(cx, |find, cx| find.set_value("", window, cx));
                    this.relist(cx);
                    cx.notify();
                }
            }))
            .child(bar)
            .child(list)
            .children(self.render_in_hand(d, cx))
            .into_any_element()
    }

    /// All that is known of the chosen column.
    fn render_in_hand(&self, d: &TableDetails, cx: &App) -> Option<AnyElement> {
        let selected = self.columns.selected.as_ref()?;
        let column = d.columns.iter().find(|c| c.name == *selected)?;
        let null = if column.nullable { ", can be null" } else { "" };
        let mut facts = FactList::new("inspector-facts").fact_mono("Type", format!("{}{null}", column.data_type));
        if let Some(default) = &column.default {
            // A generated column's "default" is what it is computed from.
            facts = facts.fact_mono(if column.generated { "Computed" } else { "Default" }, default.clone());
        }
        if let Some((table, to)) = self.columns.leads.get(&column.name) {
            facts = facts.fact_mono("Leads to", format!("{}.{to}", table.name));
        }
        let indexed: Vec<&str> = d
            .indexes
            .iter()
            .filter(|index| index.columns.split(',').any(|c| c.split_whitespace().next().is_some_and(|c| c.trim_matches(['"', '`']) == column.name)))
            .map(|index| index.name.as_str())
            .collect();
        if !indexed.is_empty() {
            facts = facts.fact_mono("Indexed", indexed.join(", "));
        }
        if let Some(comment) = column.comment.clone().filter(|comment| !comment.trim().is_empty()) {
            facts = facts.fact("Comment", comment);
        }
        Some(
            v_flex()
                .id("inspector-in-hand")
                // Taller than the room left, it scrolls.
                .overflow_y_scroll()
                .test_support()
                .min_h_0()
                .w_full()
                .px(rems(0.75))
                .py_2()
                .gap_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(Label::new(column.name.clone()).id("inspector-in-hand-name").truncate().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD))
                .child(facts)
                .into_any_element(),
        )
    }
}
