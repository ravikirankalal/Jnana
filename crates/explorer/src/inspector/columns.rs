//! The columns: the filter and Copy all names, the columns used most, the list
//! (only the lines in sight built), and the chosen column whole at the foot.
//! The lines and where keys lead are worked out when what they come from
//! changes, never for a frame.
//!
//! Not here: the lines' look (`jnana_ui::system::ColumnRow`), counting uses
//! (`jnana_db::History`), remembering the fold (the shell).

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Enter, Escape, Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollStrategy, SharedString,
    Styled as _, Task, TestSupportExt as _, UniformListScrollHandle, Window, div, rems, uniform_list,
};
use jnana_connections::{ConnectionRegistry, SchemaCatalog, SessionKey};
use jnana_db::history::ColumnsOf;
use jnana_db::{ConstraintKind, TableDetails};
use jnana_ui::AppIcon;
use jnana_ui::intent::Intent;
use jnana_ui::system::{ColumnKey, ColumnRow, ColumnsHeading, FactList, IconButton, Tone};
use uuid::Uuid;

use super::{COPIED_FOR, Inspector, TableName};

/// From so many columns there is a filter and a Frequently used: fewer are
/// read at a glance.
const MANY: usize = 12;
/// How far back, and how many, the columns used most are counted.
const DAYS: u32 = 30;
const MOST: usize = 5;

/// A line of the list; a column by its place in the table.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Often,
    Used(usize, u32),
    All,
    Column(usize),
}

impl Line {
    fn column(self) -> Option<usize> {
        match self {
            Self::Used(ix, _) | Self::Column(ix) => Some(ix),
            Self::Often | Self::All => None,
        }
    }
}

pub(super) struct Columns {
    pub find: Entity<InputState>,
    lines: Rc<Vec<Line>>,
    /// Where each column's foreign key leads: the table and its column.
    leads: HashMap<String, (TableName, String)>,
    selected: Option<String>,
    /// The lit line, by its place, while the arrows walk the list.
    at: Option<usize>,
    /// Just copied: a column's name, or all of them ("").
    copied: Option<(String, Task<()>)>,
    often: Vec<(String, u32)>,
    often_read: Option<Task<()>>,
    /// History recorded something since `often` was read.
    often_stale: bool,
    folded: bool,
    scroll: UniformListScrollHandle,
    /// The number of columns the filter's placeholder says.
    placeholder: usize,
}

impl Columns {
    pub fn new(find: Entity<InputState>) -> Self {
        Self {
            find,
            lines: Rc::default(),
            leads: HashMap::new(),
            selected: None,
            at: None,
            copied: None,
            often: Vec::new(),
            often_read: None,
            often_stale: false,
            folded: false,
            scroll: UniformListScrollHandle::new(),
            placeholder: 0,
        }
    }

    /// Another table: nothing of the last one stays.
    pub fn forget(&mut self) {
        (self.selected, self.at, self.copied, self.often_read) = (None, None, None, None);
        self.often.clear();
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
    /// Frequently used is folded or open, as remembered.
    pub fn set_often_folded(&mut self, folded: bool, cx: &mut Context<Self>) {
        if self.columns.folded != folded {
            self.columns.folded = folded;
            self.relist(cx);
            cx.notify();
        }
    }

    /// The lines and where keys lead, from what is read and typed.
    pub(super) fn relist(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.details().cloned() else {
            self.columns.lines = Rc::default();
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
        let lines: Vec<Line> = if !typed.is_empty() {
            all.filter(|(_, c)| c.name.to_lowercase().contains(&typed)).map(|(ix, _)| Line::Column(ix)).collect()
        } else {
            let mut lines = Vec::new();
            // Only the table's columns as they are now, most used first.
            let used: Vec<Line> = if d.columns.len() >= MANY {
                let places: HashMap<&str, usize> = d.columns.iter().enumerate().map(|(ix, c)| (c.name.as_str(), ix)).collect();
                self.columns.often.iter().filter_map(|(name, uses)| Some(Line::Used(*places.get(name.as_str())?, *uses))).collect()
            } else {
                Vec::new()
            };
            if !used.is_empty() {
                lines.push(Line::Often);
                if !self.columns.folded {
                    lines.extend(used);
                }
                lines.push(Line::All);
            }
            lines.extend(all.map(|(ix, _)| Line::Column(ix)));
            lines
        };
        self.columns.lines = Rc::new(lines);
        self.columns.at = self.columns.at.filter(|at| *at < self.columns.lines.len());
    }

    /// The filter says how many columns it looks through.
    pub(super) fn name_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.details().map_or(0, |d| d.columns.len());
        if count != self.columns.placeholder {
            self.columns.placeholder = count;
            self.columns.find.update(cx, |find, cx| find.set_placeholder(format!("Find among {count} columns"), window, cx));
        }
    }

    /// History recorded something: a table with the section counts again.
    pub(super) fn uses_changed(&mut self, cx: &mut Context<Self>) {
        if self.details().is_some_and(|d| d.columns.len() >= MANY) {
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
    /// when the table's columns arrive and after History recorded something.
    pub(super) fn load_often(&mut self, cx: &mut Context<Self>) {
        let Some(object) = self.object.clone() else { return };
        let (connection, schema, table) = object.clone();
        let Some(d) = self.details().cloned().filter(|d| d.columns.len() >= MANY) else { return };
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
        self.columns.often_read = Some(cx.spawn(async move |this, cx| {
            let often = cx
                .background_spawn(async move {
                    let columns: Vec<String> = d.columns.iter().map(|c| c.name.clone()).collect();
                    let of = ColumnsOf { schema: &schema, table: &table, columns: &columns, unqualified };
                    // Unreadable History: no section, as with nothing counted.
                    history.frequent_columns(connection, &of, DAYS, MOST).unwrap_or_default()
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

    /// ↑ ↓: the next column line, chosen.
    fn walk(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(d) = self.details().cloned() else { return };
        let lines = self.columns.lines.clone();
        let next = match (self.columns.at, down) {
            (None, _) => lines.iter().position(|line| line.column().is_some()),
            (Some(at), true) => lines.iter().enumerate().skip(at + 1).find(|(_, line)| line.column().is_some()).map(|(ix, _)| ix),
            (Some(at), false) => lines.iter().take(at).rposition(|line| line.column().is_some()),
        };
        let Some((at, column)) = next.and_then(|at| Some((at, d.columns.get(lines[at].column()?)?))) else { return };
        self.columns.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        self.pick(at, column.name.clone(), cx);
    }

    fn row(&self, at: usize, d: &TableDetails, ix: usize, uses: Option<u32>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let column = d.columns.get(ix)?;
        let name = column.name.clone();
        // A column can stand in two places: each has its own ids.
        let (place, copy_id) = match uses {
            Some(_) => ("used", "used-copy"),
            None => ("col", "copy-name"),
        };
        let id = SharedString::from(format!("inspector-{place}-{name}"));
        let copied = self.columns.copied.as_ref().is_some_and(|(copied, _)| *copied == name);
        let lead = self.columns.leads.get(&name);
        let key = if column.primary_key {
            Some(ColumnKey::Primary)
        } else {
            (lead.is_some() || column.foreign_key).then_some(ColumnKey::Foreign)
        };
        let (choose, copy) = (name.clone(), name.clone());
        let label = if copied { "Copied".to_string() } else { format!("Copy name {name}") };
        let copy_button = IconButton::new(SharedString::from(format!("inspector-{copy_id}-{name}")), if copied { AppIcon::Copied } else { AppIcon::Copy }, label)
            .tone(if copied { Tone::Success } else { Tone::Normal })
            .tooltip(if copied { "Copied" } else { "Copy name" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy(Some(copy.clone()), cx)
            }));
        let mut row = ColumnRow::new(id.clone(), name.clone(), column.data_type.clone())
            .key(key)
            .nullable(column.nullable)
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
            let id = SharedString::from(format!("inspector-{}-{name}", if uses.is_some() { "used-insert" } else { "insert" }));
            row = row.action(
                IconButton::new(id, AppIcon::Insert, format!("Insert {name} at the cursor"))
                    .tooltip("Insert at cursor\nor double-click the name")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.insert_name(&insert, cx)
                    })),
            );
        }
        if let Some((table, _)) = lead {
            let (table, connection) = (table.clone(), self.object.as_ref()?.0);
            row = row.leads_to(
                table.name.clone(),
                cx.listener(move |_, _, _, cx| {
                    cx.emit(Intent::ChooseDetails { connection, schema: table.schema.clone(), name: table.name.clone() })
                }),
            );
        }
        if let Some(uses) = uses {
            row = row.uses(uses);
        }
        let (panel, can_insert, menu_name) = (cx.weak_entity(), self.can_insert, name);
        Some(
            div()
                .id(SharedString::from(format!("{id}-menu")))
                .w_full()
                .child(row)
                .context_menu(move |menu, _, _| {
                    let (panel, copied, inserted) = (panel.clone(), menu_name.clone(), menu_name.clone());
                    let menu = menu.item(PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    }));
                    if !can_insert {
                        return menu;
                    }
                    menu.item(PopupMenuItem::new("Insert at cursor").on_click(move |_, _, cx| {
                        _ = panel.update(cx, |this, cx| this.insert_name(&inserted, cx));
                    }))
                })
                .into_any_element(),
        )
    }

    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(d) = self.details().cloned() else { return Vec::new() };
        let lines = self.columns.lines.clone();
        let start = range.start.min(lines.len());
        let folded = self.columns.folded;
        lines[start..range.end.min(lines.len())]
            .iter()
            .enumerate()
            .filter_map(|(offset, line)| {
                let at = start + offset;
                match *line {
                    Line::Often => {
                        let fold = cx.weak_entity();
                        let heading = ColumnsHeading::new("inspector-often", "Frequently used").meta("uses, last 30 days");
                        let heading = heading.foldable(folded, move |folded, _, cx| {
                            _ = fold.update(cx, |this, cx| {
                                this.set_often_folded(folded, cx);
                                cx.emit(Intent::FoldFrequentlyUsed(folded));
                            });
                        });
                        Some(heading.into_any_element())
                    }
                    Line::All => Some(ColumnsHeading::new("inspector-all", "All columns").into_any_element()),
                    Line::Used(ix, uses) => self.row(at, &d, ix, Some(uses), cx),
                    Line::Column(ix) => self.row(at, &d, ix, None, cx),
                }
            })
            .collect()
    }

    pub(super) fn render_columns(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let count = d.columns.len();
        let all = self.columns.copied.as_ref().is_some_and(|(name, _)| name.is_empty());
        let copy_all = IconButton::in_bar("inspector-copy-names", if all { AppIcon::Copied } else { AppIcon::Copy }, if all { "Copied all names" } else { "Copy all column names" })
            .tone(if all { Tone::Success } else { Tone::Normal })
            .on_click(cx.listener(|this, _, _, cx| this.copy(None, cx)));
        let left = if count >= MANY {
            let search = Icon::new(AppIcon::Search).xsmall().text_color(muted);
            div().flex_1().min_w_0().child(Input::new(&self.columns.find).small().prefix(search).cleanable(true)).into_any_element()
        } else {
            let said = format!("{count} column{}", if count == 1 { "" } else { "s" });
            Label::new(said).id("inspector-count").flex_1().text_xs().text_color(muted).into_any_element()
        };
        let bar = h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.4))
            .pl(rems(if count >= MANY { 0.375 } else { 0.75 }))
            .pr(rems(0.375))
            .gap_1()
            .border_b_1()
            .border_color(border)
            .child(left)
            .child(copy_all);
        let lines = self.columns.lines.len();
        let list = if lines == 0 && count > 0 {
            let typed = self.columns.find.read(cx).value();
            Label::new(format!("No column’s name has “{typed}” in it.")).id("inspector-no-column").p_3().text_xs().text_color(muted).into_any_element()
        } else {
            uniform_list("inspector-columns", lines, cx.processor(|this, range, _, cx| this.rows(range, cx)))
                .track_scroll(&self.columns.scroll)
                .size_full()
                .py_1()
                .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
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
            .child(div().flex_1().min_h_0().child(list))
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
                .test_support()
                .flex_none()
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
