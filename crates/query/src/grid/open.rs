//! Drawing the cell being typed into (board `cell-editing`, the library's
//! `OpenCell`): the field in the cell's place, grown over its neighbours for a
//! long value and down for one of several lines, its offers of NULL and
//! default, and the keys that are the grid's while it is open.
//!
//! Not here: what the keys do (`tab_edit`, `editing`), the field itself
//! (`field`), the other cells (`delegate`), the words about the old value
//! under the rows (`crate::table_query`).

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, Input, MoveDown, MoveUp, OutdentInline, Paste, Textarea};
use gpui_kit::Bounds;
use jnana_ui::system::OpenCell;

use super::field::{MOST_ROWS, has_breaks};
use super::*;
/// The narrowest field of several lines, in rem.
const LINES_WIDE: f32 = 16.;

impl ResultsGrid {
    pub(super) fn render_open_cell(&self, c: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> gpui_kit::AnyElement {
        let (Some(editor), Some(typing)) = (self.editor.as_ref(), self.typing(cx)) else { return div().into_any_element() };
        let shown = editor.field.clone();
        let kind = self.columns[c].kind;
        let right = self.right_aligned(kind) && !typing.lines;
        let mono = cx.theme().mono_font_family.clone();
        // As wide as the value (its longest line), so a long one grows the
        // field over its neighbours, but never past the grid.
        let family = if self.mono(kind) { mono.clone() } else { cx.theme().font_family.clone() };
        let size = rems(COMPACT_TEXT).to_pixels(window.rem_size());
        let widest = editor
            .read
            .measured
            .split('\n')
            .map(|line| {
                let run = TextRun { len: line.len(), font: font(family.clone()), ..Default::default() };
                window.text_system().layout_line(line, size, &[run], None).width
            })
            .fold(Pixels::ZERO, |widest, width| if width > widest { width } else { widest });
        let mut wide = widest + rems(0.4).to_pixels(window.rem_size());
        if typing.lines {
            let least = rems(LINES_WIDE).to_pixels(window.rem_size());
            wide = if least > wide { least } else { wide };
        }
        // What stands beside the value takes room too.
        let offers = usize::from(typing.empty && !typing.not_null) + usize::from(typing.empty && typing.new);
        let beside = rems(3.5 * offers as f32 + if typing.misfit.is_some() { 1. } else { 0. }).to_pixels(window.rem_size());
        let tall = editor.read.lines.min(MOST_ROWS);
        let room = Room::of(self.viewport.get(), editor.at.get(), whole_pixels(wide, window), beside, tall, typing.lines, right, window);
        // Taller than the grid has room for, it grows less and scrolls.
        if let Field::Lines(area) = &shown
            && editor.rows.replace(room.rows) != room.rows
        {
            area.update(cx, |area, cx| area.set_auto_grow(1, room.rows, cx));
        }
        let name = SharedString::from(format!("Edit {}", self.columns[c].name));
        let wide = room.wide;
        let field = div().min_w(wide).when(room.capped, |field| field.max_w(wide).overflow_hidden()).child(match &shown {
            Field::Line(input) => {
                let table = cx.entity().downgrade();
                Input::new(input)
                    .appearance(false)
                    .bordered(false)
                    .xsmall()
                    .px_0()
                    .w_full()
                    .aria_label(name)
                    .when(right, |i| i.text_right())
                    // A paste with line breaks turns the field into several
                    // lines: a one-line field would strip them.
                    .on_paste(move |item, window, cx| {
                        let Some(text) = item.text().filter(|t| has_breaks(t)) else { return false };
                        let table = table.clone();
                        window.defer(cx, move |window, cx| _ = table.update(cx, |t, cx| Self::add_breaking(t, &text, window, cx)));
                        true
                    })
                    .into_any_element()
            }
            Field::Lines(area) => Textarea::new(area).appearance(false).bordered(false).xsmall().px_0().w_full().aria_label(name).into_any_element(),
        });
        let mut cell = OpenCell::new("open-cell", field).leftward(room.leftward);
        if right {
            cell = cell.numeric();
        }
        if room.upward {
            cell = cell.upward();
        }
        if typing.lines {
            cell = cell.tall();
        }
        if typing.changed {
            cell = cell.changed();
        }
        if typing.misfit.is_some() {
            cell = cell.wrong();
        }
        if typing.agent.is_some() {
            cell = cell.agent();
        }
        if typing.empty && !typing.not_null {
            let table = cx.entity().downgrade();
            cell = cell.offer("NULL", move |_, window, cx| _ = table.update(cx, |t, cx| Self::null_here(t, window, cx)));
        }
        if typing.empty && typing.new {
            let table = cx.entity().downgrade();
            cell = cell.offer("default", move |_, window, cx| _ = table.update(cx, |t, cx| Self::default_here(t, window, cx)));
        }
        let lines = typing.lines;
        let at = editor.at.clone();
        let open = div()
            .absolute()
            .inset_0()
            // Where the cell stands, for the room the next frame gives the
            // field; one more frame when that moved.
            .on_prepaint(move |bounds, window, _| {
                if at.replace(Some(bounds)) != Some(bounds) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .when(self.mono(kind), |this| this.font_family(mono.clone()).text_size(rems(COMPACT_TEXT)));
        Self::typing_keys(open, &cx.entity(), lines).child(cell).into_any_element()
    }

    /// The keys that are the grid's while a field is typed into, in the cell
    /// or in the panel: one set for both. `lines`: the field holds several
    /// lines, whose arrows move the cursor.
    pub(crate) fn typing_keys(around: Div, table: &Entity<TableState<Self>>, lines: bool) -> Div {
        type Table = Entity<TableState<ResultsGrid>>;
        fn with(table: &Table, cx: &mut App, act: impl FnOnce(&mut TableState<ResultsGrid>, &mut Context<TableState<ResultsGrid>>)) {
            table.update(cx, |t, cx| act(t, cx));
        }
        let (enter, down, up, tab, back_tab, paste, escape, alt) =
            (table.clone(), table.clone(), table.clone(), table.clone(), table.clone(), table.clone(), table.clone(), table.clone());
        around
            // Enter is the grid's: the field passes a plain one on to the
            // platform, which types a newline over the selected value.
            //
            // In the panel ↵ (and ⇧↵) is a new line and ⌘↵ keeps, running
            // nothing. In a cell ↵ keeps and goes on, and ⌘↵ keeps and goes
            // on to run the query, the keyboard on the cell.
            .capture_action(move |pressed: &Enter, window, cx| {
                let (panel, breaks) = {
                    let grid = enter.read(cx).delegate();
                    (grid.typing_in_panel(), grid.enter_breaks())
                };
                if pressed.secondary {
                    if panel {
                        cx.stop_propagation();
                    }
                    if !(panel && pressed.shift) {
                        with(&enter, cx, |table, cx| Self::keep_on_cell(table, window, cx));
                    }
                } else {
                    cx.stop_propagation();
                    let next = !pressed.shift;
                    with(&enter, cx, |table, cx| match breaks {
                        true => {
                            let end = table.delegate().line_break();
                            Self::add_breaking(table, end, window, cx);
                        }
                        false => Self::step_from_cell(table, next, window, cx),
                    });
                }
            })
            // The arrows leave a one-line field; in several lines they move
            // the cursor.
            .when(!lines, |this| {
                this.capture_action(move |_: &MoveDown, window, cx| {
                    cx.stop_propagation();
                    with(&down, cx, |table, cx| Self::step_from_cell(table, true, window, cx));
                })
                .capture_action(move |_: &MoveUp, window, cx| {
                    cx.stop_propagation();
                    with(&up, cx, |table, cx| Self::step_from_cell(table, false, window, cx));
                })
            })
            // Tab and Shift-Tab: ahead of the field and of Root's focus moves.
            .capture_action(move |_: &IndentInline, window, cx| {
                cx.stop_propagation();
                with(&tab, cx, |table, cx| Self::tab_from_cell(table, false, window, cx));
            })
            .capture_action(move |_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                with(&back_tab, cx, |table, cx| Self::tab_from_cell(table, true, window, cx));
            })
            // A paste with breaks by the keys, ahead of the one-line field.
            .when(!lines, |this| {
                this.capture_action(move |_: &Paste, window, cx| {
                    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()).filter(|t| has_breaks(t)) else { return };
                    cx.stop_propagation();
                    with(&paste, cx, |table, cx| Self::add_breaking(table, &text, window, cx));
                })
            })
            // Esc is caught as the field's own action, ahead of it, so it
            // never keeps the text: a key listener would not see it, as the
            // table's Escape (drop the selection) is bound around the field.
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                with(&escape, cx, |table, cx| {
                    table.delegate_mut().cancel_edit();
                    table.focus_handle(cx).focus(window, cx);
                    cx.notify();
                });
            })
            // Alt-Enter types a line break.
            .capture_key_down(move |e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" && e.keystroke.modifiers.alt {
                    cx.stop_propagation();
                    with(&alt, cx, |table, cx| {
                        let end = table.delegate().line_break();
                        Self::add_breaking(table, end, window, cx);
                    });
                }
            })
    }
}

/// What the grid leaves the open cell's field.
struct Room {
    wide: Pixels,
    /// It is narrower than its value.
    capped: bool,
    leftward: bool,
    upward: bool,
    /// The most rows a field of several lines may grow to.
    rows: usize,
}

impl Room {
    /// `grid` and `cell`: where they were last drawn; before that, as much as
    /// is asked. `right`: the value is aligned right, so it grows leftwards
    /// unless that side has no room and the other has.
    #[allow(clippy::too_many_arguments)]
    fn of(grid: Option<Bounds<Pixels>>, cell: Option<Bounds<Pixels>>, wide: Pixels, beside: Pixels, rows: usize, lines: bool, right: bool, window: &Window) -> Self {
        let mut room = Room { wide, capped: false, leftward: right, upward: false, rows: MOST_ROWS };
        let (Some(grid), Some(cell)) = (grid, cell) else { return room };
        let rem = window.rem_size();
        // The cell's padding at both ends, the ring, and what stands beside.
        let edges = rems(1.25).to_pixels(rem) + beside;
        let (to_right, to_left) = (grid.right() - cell.left(), cell.right() - grid.left());
        let need = wide + edges;
        room.leftward = match right {
            true => !(need > to_left && to_right > to_left),
            false => need > to_right && to_left > to_right,
        };
        let side = if room.leftward { to_left } else { to_right };
        if need > side {
            room.capped = true;
            room.wide = whole_pixels((side - edges).max(Pixels::ZERO), window);
        }
        if lines {
            let line = rems(COMPACT_TEXT * 1.5).to_pixels(rem);
            let spare = rems(0.5).to_pixels(rem);
            let (below, above) = (grid.bottom() - cell.top(), cell.bottom() - grid.top());
            room.upward = line * rows as f32 + spare > below && above > below;
            let height = if room.upward { above } else { below };
            room.rows = (((height - spare) / line) as usize).clamp(1, MOST_ROWS);
        }
        room
    }
}
