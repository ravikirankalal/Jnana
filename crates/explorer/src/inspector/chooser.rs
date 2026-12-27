//! The list of tables under the panel's head: the most opened first, then
//! every table and view by schema, the session's first; typing makes one list.
//! It is made again when what it is made of changes, never for a frame, and
//! only the lines in sight are built.
//!
//! Not here: its look (`jnana_ui::system::FindList`), counting the opens
//! (`crate::frequent`), keeping the choice (the shell).

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Enter, Escape, Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollStrategy, SharedString,
    Styled as _, Task, TestSupportExt as _, UniformListScrollHandle, Window, div, rems,
};
use jnana_connections::SchemaCatalog;
use jnana_db::{MetaPriority, ObjectKind};
use jnana_ui::AppIcon;
use jnana_ui::intent::Intent;
use jnana_ui::system::{FindList, ListRow, MarkColumn, ObjectMark, StatusDot};

use super::{Inspector, TableName};
use crate::frequent;

/// A line of the list.
#[derive(Clone)]
enum Choice {
    Heading(SharedString, &'static str),
    Table { table: TableName, kind: ObjectKind, open: bool, says_schema: bool },
}

pub(super) struct Chooser {
    pub open: bool,
    pub field: Entity<InputState>,
    lines: Rc<Vec<Choice>>,
    /// The places of the tables among the lines.
    tables: Vec<usize>,
    /// The lit table, by its place among [`Self::tables`].
    lit: usize,
    scroll: UniformListScrollHandle,
    /// The tables opened most, with their counts.
    often: Vec<(TableName, u64)>,
    read: Option<Task<()>>,
}

impl Chooser {
    pub fn new(field: Entity<InputState>) -> Self {
        Self { open: false, field, lines: Rc::default(), tables: Vec::new(), lit: 0, scroll: UniformListScrollHandle::new(), often: Vec::new(), read: None }
    }
}

impl Inspector {
    /// Opens the list with the keyboard in its field (the head, ⌘⇧I, the
    /// palette).
    pub fn open_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection else { return };
        self.remember_focus(window, cx);
        self.chooser.open = true;
        self.chooser.lit = 0;
        self.chooser.often.clear();
        self.chooser.field.update(cx, |field, cx| {
            field.set_value("", window, cx);
            field.focus(window, cx);
        });
        SchemaCatalog::global(cx).update(cx, |catalog, cx| catalog.ensure(connection, MetaPriority::Soon, cx));
        self.relist_choices(cx);
        self.load_opened(cx);
        cx.notify();
    }

    /// Closes the list; the keyboard goes back where it was.
    pub(super) fn close_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chooser.open = false;
        self.chooser.read = None;
        self.give_back(window, cx);
        cx.notify();
    }

    pub(super) fn typed_in_chooser(&mut self, cx: &mut Context<Self>) {
        self.chooser.lit = 0;
        self.chooser.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.relist_choices(cx);
        cx.notify();
    }

    /// The tables opened most, read off the main thread.
    fn load_opened(&mut self, cx: &mut Context<Self>) {
        let Some(connection) = self.connection else { return };
        let Some(history) = jnana_connections::StatementLog::try_global(cx).and_then(|log| log.read(cx).history()) else { return };
        let Some(tables) = SchemaCatalog::global(cx).read(cx).snapshot(connection) else { return };
        let current = super::columns::current_schema(self.connections.read(cx), connection);
        self.chooser.read = Some(cx.spawn(async move |this, cx| {
            let often = cx
                .background_spawn(async move {
                    let used = history.frequently_opened(connection, frequent::DAYS, 500).unwrap_or_default();
                    frequent::resolve(&used, &tables.objects, current.as_deref())
                        .into_iter()
                        .map(|(ix, uses)| {
                            let object = &tables.objects[ix];
                            (TableName { schema: object.schema.clone().into(), name: object.name.clone().into() }, uses)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            _ = this.update(cx, |this, cx| {
                if this.connection == Some(connection) {
                    this.chooser.often = often;
                    this.relist_choices(cx);
                    cx.notify();
                }
            });
        }));
    }

    /// Makes the lines again, while the list is open.
    pub(super) fn relist_choices(&mut self, cx: &mut Context<Self>) {
        if !self.chooser.open {
            return;
        }
        let lines = self.choices(cx);
        self.chooser.tables = lines.iter().enumerate().filter(|(_, line)| matches!(line, Choice::Table { .. })).map(|(ix, _)| ix).collect();
        self.chooser.lit = self.chooser.lit.min(self.chooser.tables.len().saturating_sub(1));
        self.chooser.lines = Rc::new(lines);
    }

    fn choices(&self, cx: &App) -> Vec<Choice> {
        let Some(connection) = self.connection else { return Vec::new() };
        let Some(snapshot) = SchemaCatalog::global(cx).read(cx).snapshot(connection) else { return Vec::new() };
        let typed = self.chooser.field.read(cx).value().trim().to_lowercase();
        let open: std::collections::HashSet<(&str, &str)> = self.open_tables.iter().map(|t| (&*t.schema, &*t.name)).collect();
        let line = |schema: &str, name: &str, kind, says_schema| Choice::Table {
            table: TableName { schema: schema.to_string().into(), name: name.to_string().into() },
            kind,
            open: open.contains(&(schema, name)),
            says_schema,
        };
        let opened: std::collections::HashMap<(&str, &str), u64> =
            self.chooser.often.iter().map(|(t, uses)| ((&*t.schema, &*t.name), *uses)).collect();
        if !typed.is_empty() {
            // Names that begin so first, then those opened most.
            let mut found: Vec<_> = snapshot
                .objects
                .iter()
                .filter_map(|o| {
                    let lower = o.name.to_lowercase();
                    let uses = opened.get(&(o.schema.as_str(), o.name.as_str())).copied().unwrap_or_default();
                    lower.contains(&typed).then(|| (!lower.starts_with(&typed), std::cmp::Reverse(uses), lower, o))
                })
                .collect();
            found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
            return found.into_iter().map(|(.., o)| line(&o.schema, &o.name, o.kind, true)).collect();
        }
        let mut out = Vec::new();
        if !self.chooser.often.is_empty() {
            out.push(Choice::Heading("Frequently opened".into(), "last 30 days"));
            for (table, _) in &self.chooser.often {
                if let Some(o) = snapshot.find(&table.schema, &table.name) {
                    out.push(line(&o.schema, &o.name, o.kind, false));
                }
            }
        }
        let current = super::columns::current_schema(self.connections.read(cx), connection);
        let mut all: Vec<_> = snapshot
            .objects
            .iter()
            .map(|o| {
                let elsewhere = !current.as_deref().is_some_and(|c| o.schema.eq_ignore_ascii_case(c));
                (elsewhere, o.schema.as_str(), o.name.to_lowercase(), o)
            })
            .collect();
        all.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        let mut schema = None;
        for (_, of, _, o) in all {
            if schema != Some(of) {
                schema = Some(of);
                out.push(Choice::Heading(of.to_string().into(), ""));
            }
            out.push(line(&o.schema, &o.name, o.kind, false));
        }
        out
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.chooser.tables.len();
        if count == 0 {
            return;
        }
        self.chooser.lit = if down { (self.chooser.lit + 1).min(count - 1) } else { self.chooser.lit.saturating_sub(1) };
        self.chooser.scroll.scroll_to_item(self.chooser.tables[self.chooser.lit], ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The table is chosen: the shell keeps it and shows it.
    fn choose(&mut self, table: TableName, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection else { return };
        self.close_chooser(window, cx);
        cx.emit(Intent::ChooseDetails { connection, schema: table.schema, name: table.name });
    }

    fn take_lit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.chooser.tables.get(self.chooser.lit).and_then(|ix| self.chooser.lines.get(*ix));
        if let Some(Choice::Table { table, .. }) = line {
            let table = table.clone();
            self.choose(table, window, cx);
        }
    }

    pub(super) fn render_chooser(&self, cx: &mut Context<Self>) -> AnyElement {
        let lines = self.chooser.lines.clone();
        let count = lines.len();
        let lit = self.chooser.tables.get(self.chooser.lit).copied();
        let said = match lit.and_then(|ix| lines.get(ix)) {
            Some(Choice::Table { table, kind, .. }) => {
                format!("{}, {} in {}, {} of {}", table.name, kind.label(), table.schema, self.chooser.lit + 1, self.chooser.tables.len())
            }
            _ => "0 tables".to_string(),
        };
        let panel = cx.weak_entity();
        let rows = move |range: Range<usize>, _: &mut Window, cx: &mut App| {
            let muted = cx.theme().muted_foreground;
            range
                .filter_map(|ix| {
                    let id = |part: &str| SharedString::from(format!("inspector-choice-{ix}{part}"));
                    Some(match lines.get(ix)? {
                        Choice::Heading(title, meta) => {
                            let meta = Label::new(*meta).id(id("-says")).text_xs().text_color(muted);
                            ListRow::new(id(""), title.clone()).heading().trailing(meta)
                        }
                        Choice::Table { table, kind, open, says_schema } => {
                            let (panel, picked) = (panel.clone(), table.clone());
                            let dot = open.then(|| StatusDot::accent().label("Open in a tab").id(id("-open")));
                            ListRow::new(id(""), table.name.clone())
                                .selected(lit == Some(ix))
                                .leading(ObjectMark::table(*kind).front(lit == Some(ix)))
                                .meta(says_schema.then(|| table.schema.clone()))
                                .trailing(MarkColumn::new(div().children(dot)))
                                .on_click(move |_, window, cx| _ = panel.update(cx, |panel, cx| panel.choose(picked.clone(), window, cx)))
                        }
                    })
                })
                .collect()
        };
        let field = Input::new(&self.chooser.field)
            .small()
            .appearance(false)
            .prefix(Icon::new(AppIcon::Search).xsmall().text_color(cx.theme().muted_foreground));
        let typed = self.chooser.field.read(cx).value();
        let unread = self.connection.is_some_and(|id| SchemaCatalog::global(cx).read(cx).snapshot(id).is_none());
        let empty = match unread {
            true => "Reading the tables…".to_string(),
            false => format!("No table or view has “{typed}” in its name."),
        };
        let list = FindList::new("inspector-list", field, count, rows).empty(empty).said(said).scroll(&self.chooser.scroll);
        div().absolute().top(jnana_ui::BAR_HEIGHT).left(rems(0.375)).right(rems(0.375)).max_w(rems(26.)).child(list).into_any_element()
    }

    /// The panel with the list open over it: its keys are the list's, and a
    /// press anywhere but the list closes it (on the name, the name's own).
    pub(super) fn with_chooser(&self, panel: gpui_kit::Stateful<gpui_kit::Div>, list: AnyElement, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let beside = div()
            .id("inspector-list-beside")
            .test_support()
            .absolute()
            .top(jnana_ui::BAR_HEIGHT)
            .left_0()
            .right_0()
            .bottom_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| this.close_chooser(window, cx)));
        panel
            // Before what was pressed takes the keyboard for itself.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_chooser(window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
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
                this.close_chooser(window, cx);
            }))
            .child(beside)
            .child(list)
    }
}
