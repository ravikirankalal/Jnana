//! The foreign keys over a table tab's grid: where its columns lead (the
//! header's words), what the pointed and the selected cell offer (the arrow or
//! ⌄, built for those two cells alone), and the [`FollowEvent`] a follow
//! raises (docs/PHASE33.md). Nothing is offered until a follow handler is set.
//!
//! Not here: reading the keys (`jnana_connections::keys`), bringing them to
//! the grid and the line under the rows (`crate::table_query`), acting on a
//! follow, and the header and button themselves (`jnana_ui::system`).

use gpui_kit::{Bounds, ClickEvent, DispatchPhase, HitboxBehavior, MouseMoveEvent, Point, canvas};
use jnana_db::ForeignKey;
use jnana_ui::system::IconButton;

use super::*;
use crate::formats::unshown;

/// Characters of a value in an arrow's name and the line under the rows.
const SAID_CHARS: usize = 40;

/// Hears what is followed from a grid.
pub type FollowHandler = Rc<dyn Fn(FollowEvent, &mut Window, &mut App)>;

/// What a grid asks to have followed.
#[derive(Debug, Clone)]
pub enum FollowEvent {
    /// From a cell: the keys it leads out by, and whether rows point to it.
    Cell(Follow),
    /// The empty state's "Back to …".
    Back,
}

/// A cell to follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    /// The data row.
    pub row: usize,
    /// The data column.
    pub column: usize,
    /// The keys the cell leads out by; none when a value is NULL or wasn't
    /// shown, or the column is no key. Several: the menu chooses.
    pub out: Vec<FollowKey>,
    /// Other rows may point to this cell's value.
    pub incoming: bool,
    /// In a new tab rather than this one.
    pub new_tab: bool,
}

/// A key to follow out, with the whole values on screen for its columns, in
/// the key's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowKey {
    pub key: Arc<ForeignKey>,
    pub values: Vec<String>,
}

/// What a cell offers, in the words of the line under the rows.
pub(crate) enum Offer {
    /// The table led to, and the condition there ("id = 118").
    Out(String, String),
    /// Several keys lead on: the menu says where.
    Several,
    /// Rows point to it.
    Incoming,
    /// A key column holding NULL.
    Null,
}

/// The grid's part of the keys.
#[derive(Default)]
pub(super) struct GridKeys {
    links: Option<Links>,
    handler: Option<FollowHandler>,
    /// There is a table before this one to go back to.
    back: bool,
    /// Where the grid was last drawn, and its header's height.
    drawn: std::cell::Cell<Option<(Bounds<Pixels>, Pixels)>>,
    /// The cell under the pointer that has a way, as (view row, table column).
    pointed: Option<(usize, usize)>,
    /// The selected cell, the same way.
    selected: Option<(usize, usize)>,
}

/// The table's keys, matched to the grid's data columns.
struct Links {
    schema: String,
    out: Vec<(Arc<ForeignKey>, Vec<usize>)>,
    /// The columns each incoming key points at.
    into: Vec<Vec<usize>>,
    /// Each data column's header words: the target, and the whole of it.
    header: Vec<Option<(SharedString, SharedString)>>,
}

impl Links {
    fn label(&self, table: &(String, String)) -> String {
        if table.0 == self.schema { table.1.clone() } else { format!("{}.{}", table.0, table.1) }
    }

    fn header_of(&self, c: usize, column: &str) -> Option<(SharedString, SharedString)> {
        let keys: Vec<&Arc<ForeignKey>> = self.out.iter().filter(|(_, cols)| cols.contains(&c)).map(|(k, _)| k).collect();
        let to = |k: &ForeignKey| match k.to_cols.as_slice() {
            [one] => format!("{}.{one}", self.label(&k.to)),
            many => format!("{} ({})", self.label(&k.to), many.join(", ")),
        };
        let first = keys.first()?;
        let mut tables: Vec<&(String, String)> = keys.iter().map(|k| &k.to).collect();
        tables.sort();
        tables.dedup();
        let target = if tables.len() == 1 { self.label(&first.to) } else { format!("{} tables", tables.len()) };
        let said = match keys.as_slice() {
            [k] if k.from_cols.len() == 1 => format!("{column} points to {}", to(k)),
            [k] => format!("{} point to {}", k.from_cols.join(", "), to(k)),
            _ => format!("{column} points to {}", keys.iter().map(|k| to(k)).collect::<Vec<_>>().join(" and ")),
        };
        Some((target.into(), said.into()))
    }
}

fn short(value: &str) -> String {
    display_text(value, SAID_CHARS).unwrap_or_else(|| value.to_string())
}

impl ResultsGrid {
    /// Who hears a follow. Without one no cell offers an arrow.
    pub fn set_follow_handler(&mut self, handler: Option<FollowHandler>) {
        self.keys.handler = handler;
        if self.keys.handler.is_none() {
            self.keys.pointed = None;
        }
    }

    /// The keys of the grid's table in `schema`: `out` of it and `into` it.
    /// Column widths stay as they are.
    pub(crate) fn set_foreign_keys(&mut self, schema: &str, out: &[Arc<ForeignKey>], into: &[Arc<ForeignKey>]) {
        let columns = |names: &[String]| names.iter().map(|n| self.column_index(n)).collect::<Option<Vec<usize>>>();
        let mut links = Links {
            schema: schema.to_string(),
            out: out.iter().filter_map(|k| Some((k.clone(), columns(&k.from_cols)?))).collect(),
            into: into.iter().filter_map(|k| columns(&k.to_cols)).collect(),
            header: Vec::new(),
        };
        links.header = self.columns.iter().enumerate().map(|(c, col)| links.header_of(c, &col.name)).collect();
        self.keys.links = (!links.out.is_empty() || !links.into.is_empty()).then_some(links);
    }

    /// No keys over this grid (not read, forgotten, or grouped rows).
    pub(crate) fn clear_foreign_keys(&mut self) {
        self.keys.links = None;
        self.keys.pointed = None;
    }

    /// Where data column `c` leads: the header's target and its words in full.
    pub(crate) fn leads(&self, c: usize) -> Option<(SharedString, SharedString)> {
        self.keys.links.as_ref()?.header.get(c)?.clone()
    }

    /// The value on screen in a cell: what was typed over the row's.
    pub fn on_screen(&self, data_row: usize, c: usize) -> Option<&str> {
        match self.mark(data_row, c).and_then(|m| m.typed.as_ref()) {
            Some(typed) => typed.as_deref(),
            None => self.cell(data_row, c),
        }
    }

    /// The whole values of `columns` in a row; `Err(true)` when one is NULL,
    /// `Err(false)` when one couldn't be shown.
    fn whole_values(&self, data_row: usize, columns: &[usize]) -> Result<Vec<&str>, bool> {
        columns
            .iter()
            .map(|&c| {
                let value = self.on_screen(data_row, c).ok_or(true)?;
                if unshown(&self.columns[c], Some(value)) { Err(false) } else { Ok(value) }
            })
            .collect()
    }

    fn keys_out(&self, data_row: usize, c: usize) -> Vec<FollowKey> {
        let Some(links) = &self.keys.links else { return Vec::new() };
        links
            .out
            .iter()
            .filter(|(_, cols)| cols.contains(&c))
            .filter_map(|(key, cols)| {
                let values = self.whole_values(data_row, cols).ok()?;
                Some(FollowKey { key: key.clone(), values: values.into_iter().map(str::to_string).collect() })
            })
            .collect()
    }

    fn pointed_to(&self, data_row: usize, c: usize) -> bool {
        self.keys.links.as_ref().is_some_and(|l| l.into.iter().any(|cols| cols.contains(&c) && self.whole_values(data_row, cols).is_ok()))
    }

    /// What a follow from the cell at (view row, table column) would be;
    /// `None` where there is no value cell.
    pub fn follow_from(&self, row: usize, col: usize, new_tab: bool) -> Option<Follow> {
        let (row, column) = (self.data_row(row)?, self.data_col(col)?);
        Some(Follow { row, column, out: self.keys_out(row, column), incoming: self.pointed_to(row, column), new_tab })
    }

    /// What the cell offers, once a handler can act on it.
    pub(crate) fn offer(&self, row: usize, col: usize) -> Option<Offer> {
        self.keys.handler.as_ref()?;
        let links = self.keys.links.as_ref()?;
        let (r, c) = (self.data_row(row)?, self.data_col(col)?);
        let out = self.keys_out(r, c);
        match out.as_slice() {
            [one] => {
                let condition: Vec<String> = one.key.to_cols.iter().zip(&one.values).map(|(c, v)| format!("{c} = {}", short(v))).collect();
                return Some(Offer::Out(links.label(&one.key.to), condition.join(" and ")));
            }
            [] => {}
            _ => return Some(Offer::Several),
        }
        if self.pointed_to(r, c) {
            return Some(Offer::Incoming);
        }
        let null = links.out.iter().any(|(_, cols)| cols.contains(&c) && self.whole_values(r, cols) == Err(true));
        null.then_some(Offer::Null)
    }

    /// Whether keys can be followed from this grid at all.
    pub(crate) fn follows_cells(&self) -> bool {
        self.keys.handler.is_some() && self.keys.links.is_some()
    }

    /// Whether a cell of data column `c` can carry a key's arrow.
    pub(super) fn has_way_column(&self, c: usize) -> bool {
        self.follows_cells()
            && self.keys.links.as_ref().is_some_and(|links| links.out.iter().any(|(_, cols)| cols.contains(&c)) || links.into.iter().any(|cols| cols.contains(&c)))
    }

    /// The table's selected cell, which keeps its arrow. Whether it changed.
    pub(crate) fn set_selected_way(&mut self, at: Option<(usize, usize)>) -> bool {
        std::mem::replace(&mut self.keys.selected, at) != at
    }

    /// The arrow or ⌄ of the cell at (view row, table column), its icon and
    /// name: only the pointed and the selected cell have one.
    pub(super) fn way_at(&self, row: usize, col: usize) -> Option<(AppIcon, String)> {
        let at = Some((row, col));
        if self.keys.pointed != at && self.keys.selected != at {
            return None;
        }
        let (r, c) = (self.data_row(row)?, self.data_col(col)?);
        if self.editor.as_ref().is_some_and(|e| e.cell == (r, c)) {
            return None;
        }
        let value = || short(self.on_screen(r, c).unwrap_or_default());
        match self.offer(row, col)? {
            Offer::Out(table, condition) => Some((AppIcon::Follow, format!("Go to {table} {condition}"))),
            Offer::Several => Some((AppIcon::Follow, format!("Where {} leads…", value()))),
            Offer::Incoming => Some((AppIcon::Expanded, format!("Rows that point to {}…", value()))),
            Offer::Null => None,
        }
    }

    /// The button at the left end of a cell with a way: the value stays
    /// where it is.
    pub(super) fn render_way(&self, cell: gpui_kit::AnyElement, row: usize, col: usize, way: (AppIcon, String), cx: &mut Context<TableState<Self>>) -> gpui_kit::AnyElement {
        let pad = self.row_size().table_cell_padding();
        let (icon, label) = way;
        let button = IconButton::new(format!("follow-{row}-{col}"), icon, label).keep_focus_in_place().on_click(cx.listener(
            move |table, _: &ClickEvent, window, cx| {
                // ⌘ and Shift pick rows: the press did that already.
                let held = window.modifiers();
                if held.shift || held.secondary(cx) {
                    return;
                }
                cx.stop_propagation();
                table.delegate().follow(row, col, false, window, cx);
            },
        ));
        div()
            .absolute()
            .inset_0()
            .pt(pad.top)
            .pb(pad.bottom)
            .pl(rems(1.6))
            .pr(pad.right)
            .child(cell)
            .child(
                div()
                    .absolute()
                    .left(rems(0.15))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |table, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            table.delegate().follow(row, col, true, window, cx);
                        }),
                    )
                    .child(button),
            )
            .into_any_element()
    }

    fn follow(&self, row: usize, col: usize, new_tab: bool, window: &mut Window, cx: &mut App) {
        if let Some(follow) = self.follow_from(row, col, new_tab) {
            self.raise(FollowEvent::Cell(follow), window, cx);
        }
    }

    /// Hands `event` to the handler once the table's own update has ended.
    pub(super) fn raise(&self, event: FollowEvent, window: &mut Window, cx: &mut App) {
        if let Some(handler) = self.keys.handler.clone() {
            window.defer(cx, move |window, cx| handler(event, window, cx));
        }
    }

    /// Whether there is a table before this one to go back to.
    pub(crate) fn set_way_back(&mut self, back: bool) {
        self.keys.back = back;
    }

    /// The empty state's way back, while there is one and something can act
    /// on it.
    pub(super) fn way_back(&self) -> Option<FollowHandler> {
        self.keys.handler.clone().filter(|_| self.keys.back)
    }
}

/// The value cell at `position` in a table drawn over `bounds` with a header
/// `header` tall, as (view row, table column).
fn cell_at(table: &TableState<ResultsGrid>, header: Pixels, bounds: Bounds<Pixels>, position: Point<Pixels>, cx: &App) -> Option<(usize, usize)> {
    let grid = table.delegate();
    let top = bounds.top() + header;
    if !bounds.contains(&position) || position.y < top {
        return None;
    }
    let scrolled = table.vertical_scroll_handle.0.borrow().base_handle.offset().y;
    let row = ((position.y - top - scrolled) / grid.row_size().table_row_height()).floor();
    if row < 0. || row as usize >= grid.row_count() {
        return None;
    }
    let mut x = position.x - bounds.left();
    if x >= super::still::fixed_width(table, cx) {
        x -= table.horizontal_scroll_handle.offset().x;
    }
    let mut end = px(0.);
    let col = super::still::widths(table, cx).into_iter().position(|w| {
        end += w;
        x < end
    })?;
    Some((row as usize, col))
}

/// The bottom left corner of the cell at (view row, table column), where a
/// menu of it opens; `None` before the grid was drawn with keys.
pub(crate) fn cell_corner(table: &TableState<ResultsGrid>, row: usize, col: usize, cx: &App) -> Option<Point<Pixels>> {
    let grid = table.delegate();
    let (bounds, header) = grid.keys.drawn.get()?;
    let widths = super::still::widths(table, cx);
    let mut x = widths.iter().take(col).fold(px(0.), |x, w| x + *w);
    if x >= super::still::fixed_width(table, cx) {
        x += table.horizontal_scroll_handle.offset().x;
    }
    let scrolled = table.vertical_scroll_handle.0.borrow().base_handle.offset().y;
    let y = header + grid.row_size().table_row_height() * (row + 1) as f32 + scrolled;
    Some(gpui_kit::point(bounds.left() + x, bounds.top() + y))
}

fn point_at(table: &Entity<TableState<ResultsGrid>>, header: Pixels, bounds: Bounds<Pixels>, over: bool, window: &mut Window, cx: &mut App) {
    table.read(cx).delegate().keys.drawn.set(Some((bounds, header)));
    let at = {
        let state = table.read(cx);
        let at = over
            .then(|| cell_at(state, header, bounds, window.mouse_position(), cx))
            .flatten()
            .filter(|&(row, col)| matches!(state.delegate().offer(row, col), Some(Offer::Out(..) | Offer::Several | Offer::Incoming)));
        if state.delegate().keys.pointed == at {
            return;
        }
        at
    };
    let table = table.clone();
    window.defer(cx, move |_, cx| {
        table.update(cx, |t, cx| {
            t.delegate_mut().keys.pointed = at;
            cx.notify();
        })
    });
}

/// The one listener over a grid that says which cell the pointer is on, so no
/// cell listens for itself.
pub(crate) fn pointing_at(table: &Entity<TableState<ResultsGrid>>, header: Pixels) -> impl IntoElement {
    let table = table.clone();
    canvas(
        |bounds, window: &mut Window, _: &mut App| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            // The rows may have moved under a resting pointer.
            point_at(&table, header, bounds, hitbox.is_hovered(window), window, cx);
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && e.pressed_button.is_none() {
                    point_at(&table, header, bounds, hitbox.is_hovered(window), window, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
    .top_0()
    .left_0()
}
