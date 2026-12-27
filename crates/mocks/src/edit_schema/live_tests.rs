//! The board's first state used by hand: pointer and keys on the cells, and
//! what the page then says will run.
//!
//! Not here: how the parts look and behave alone (their own tests in
//! `jnana_ui::system`), that the board draws (`crate::tests`).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, SharedString, TestAppContext, Window};

use super::{EDIT_SCHEMA, live_page};
use crate::Board;

/// The first state without the others. One of them is a question held open for
/// its picture: a press anywhere else closes it, the next frame opens it again
/// and it takes the keyboard. Between real presses that passes before the
/// button is up; a test's click is one update, and the keyboard would go to
/// the question after it.
static LIVE: Board = Board { id: "edit-schema-live", size: (1150., 700.), render: live_page, ..EDIT_SCHEMA };

/// Lines of the sheet, from 0, and its cells.
const CUSTOMER: usize = 1;
const COURIER: usize = 7;
const NOTE: usize = 8;
const LAST: usize = 10;
const NAME: usize = 1;
const KIND: usize = 2;
const TARGET: usize = 5;
const COMMENT: usize = 6;

const SECONDARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

struct Page<'a> {
    window: AnyWindowHandle,
    cx: &'a mut TestAppContext,
}

fn cell(row: usize, at: usize) -> SharedString {
    format!("es-live-page-columns-cell-{row}-{at}").into()
}

fn page(cx: &mut TestAppContext) -> Page<'_> {
    crate::tests::setup(cx);
    let window = crate::tests::open(&LIVE, cx);
    Page { window, cx }
}

impl Page<'_> {
    fn act(&mut self, with: impl FnOnce(&mut Window, &mut App)) {
        self.cx.update_window(self.window, |_, window, cx| with(window, cx)).expect("the window is open");
        self.cx.run_until_parked();
    }

    fn look<R>(&mut self, at: impl FnOnce(&Window) -> R) -> R {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                at(window)
            })
            .expect("the window is open")
    }

    fn click(&mut self, id: impl Into<SharedString>) {
        let id = id.into();
        self.act(|window, cx| window.click(id, cx));
    }

    fn open(&mut self, row: usize, at: usize) {
        self.act(|window, cx| window.double_click(cell(row, at), cx));
    }

    fn press(&mut self, key: &str) {
        self.act(|window, cx| window.press(key, cx));
    }

    fn secondary(&mut self, key: &str) {
        self.press(&format!("{SECONDARY}-{key}"));
    }

    fn input(&mut self, text: &str) {
        self.act(|window, cx| window.input(text, cx));
    }

    /// The cell filled with `text` by Enter, and the one that opens after it
    /// left again.
    fn fill(&mut self, row: usize, at: usize, text: &str) {
        self.open(row, at);
        self.input(text);
        self.press("enter");
        self.leave();
    }

    /// Esc until no cell is open: once for its list, once for itself.
    fn leave(&mut self) {
        for _ in 0..2 {
            if self.look(|window| window.try_find("es-live-open").is_some()) {
                self.press("escape");
            }
        }
        assert!(self.look(|window| window.try_find("es-live-open").is_none()));
    }

    /// The statements, in their order.
    fn sql(&mut self) -> Vec<String> {
        self.look(|window| {
            (0..)
                .map_while(|n| window.try_find(SharedString::from(format!("es-live-page-plan-sql-{n}"))))
                .map(|sql| sql.label().unwrap_or_default().to_string())
                .collect()
        })
    }

    fn said(&mut self, row: usize, at: usize) -> String {
        self.look(|window| window.find(cell(row, at)).label().unwrap_or_default().to_string())
    }

    fn has_line(&mut self, row: usize) -> bool {
        self.look(|window| window.try_find(cell(row, NAME)).is_some())
    }

    /// Whether the cell typed into is this one.
    fn is_open(&mut self, row: usize, at: usize) -> bool {
        self.look(|window| window.try_find("es-live-open").is_some_and(|open| open.bounds().origin == window.find(cell(row, at)).bounds().origin))
    }
}

fn alter(clause: &str) -> String {
    format!("ALTER TABLE public.orders\n  {clause};")
}

#[gpui_kit::test]
fn undo_and_redo_go_through_the_same_changes(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.fill(NOTE, NAME, "memo");
    let renamed = vec![alter("RENAME COLUMN note TO memo")];
    assert_eq!(page.sql(), renamed);
    page.secondary("z");
    assert!(page.sql().is_empty());
    page.secondary("shift-z");
    assert_eq!(page.sql(), renamed);
    page.secondary("shift-z");
    assert_eq!(page.sql(), renamed, "nothing more to redo");
}

#[gpui_kit::test]
fn a_column_left_without_a_name_goes_and_an_old_one_keeps_its_name(cx: &mut TestAppContext) {
    let mut page = page(cx);
    for leave in ["escape", "enter"] {
        page.click("es-live-page-columns-add-0");
        assert!(page.is_open(LAST + 1, NAME));
        page.press(leave);
        assert!(!page.has_line(LAST + 1), "{leave}");
        assert!(page.sql().is_empty());
    }
    page.open(NOTE, NAME);
    page.press("backspace");
    page.press("enter");
    assert!(page.said(NOTE, NAME).starts_with("Column: note. A column needs a name"));
    assert!(page.sql().is_empty());
    // Naming a new column is one change with adding it.
    page.click("es-live-page-columns-add-0");
    page.input("weight");
    page.press("tab");
    page.leave();
    assert_eq!(page.sql(), [alter("ADD COLUMN weight text")]);
    page.secondary("z");
    assert!(!page.has_line(LAST + 1) && page.sql().is_empty());
}

#[gpui_kit::test]
fn a_column_is_dropped_by_the_name_the_server_has(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.fill(NOTE, NAME, "memo");
    page.click(cell(NOTE, NAME));
    page.secondary("backspace");
    assert_eq!(page.sql(), [alter("DROP COLUMN note")], "and is not renamed first");
    // The key can go too, and what that costs is said.
    page.click(cell(0, NAME));
    page.secondary("backspace");
    assert_eq!(page.sql()[0], alter("DROP COLUMN id"));
    assert!(page.look(|window| window.try_find("es-live-page-plan-warns-0-1").is_some()));
}

#[gpui_kit::test]
fn names_are_quoted_where_they_must_be(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.fill(NOTE, NAME, "order");
    page.fill(COURIER, NAME, "Sent by");
    assert_eq!(page.sql(), [alter("RENAME COLUMN courier_id TO \"Sent by\""), alter("RENAME COLUMN note TO \"order\"")]);
}

/// As in the table tab's grid: Enter opens the cell below, Tab the next one
/// and then the next line's first, and going over cells changes nothing.
#[gpui_kit::test]
fn enter_and_tab_move_as_in_the_grid(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.open(CUSTOMER, KIND);
    page.press("enter");
    assert!(page.is_open(CUSTOMER + 1, KIND));
    page.leave();
    page.open(CUSTOMER, COMMENT);
    page.press("tab");
    assert!(page.is_open(CUSTOMER + 1, NAME));
    page.press("shift-tab");
    assert!(page.is_open(CUSTOMER, COMMENT));
    page.press("escape");
    page.open(LAST, COMMENT);
    page.press("tab");
    assert!(!page.is_open(LAST, COMMENT), "past the end it closes");
    assert!(page.sql().is_empty());
    page.open(LAST, NAME);
    page.press("enter");
    assert!(page.is_open(LAST + 1, NAME), "after the last a new one");
}

#[gpui_kit::test]
fn types_and_targets_are_chosen_from_a_list(cx: &mut TestAppContext) {
    let mut page = page(cx);
    // The first match is lit: one Enter takes it, keeps it and goes on.
    page.open(COURIER, TARGET);
    page.input("cour");
    page.press("enter");
    assert!(page.is_open(NOTE, TARGET));
    page.leave();
    assert_eq!(page.sql(), [alter("ADD FOREIGN KEY (courier_id)\n  REFERENCES public.couriers (id)")]);
    page.secondary("z");
    // The arrows choose without typing; the list starts with this table's own.
    page.open(NOTE, KIND);
    page.press("down");
    page.press("enter");
    page.leave();
    assert_eq!(page.sql(), [alter("ALTER COLUMN note TYPE bigint")]);
    // Tab does the same to the right.
    page.open(NOTE, KIND);
    page.input("dat");
    page.press("tab");
    assert!(page.is_open(NOTE, KIND + 2), "its default");
    page.leave();
    assert_eq!(page.sql(), [alter("ALTER COLUMN note TYPE date")]);
    // A click on an entry keeps it, and the cell closes.
    page.open(NOTE, KIND);
    page.input("uu");
    page.click("es-live-list-0-row");
    assert!(!page.is_open(NOTE, KIND));
    assert_eq!(page.sql(), [alter("ALTER COLUMN note TYPE uuid")]);
    // A type that isn't listed can be typed, also past a match: Esc closes the
    // list alone.
    for (typed, closes, kind) in [("citext", false, "citext"), ("inter", true, "inter")] {
        page.open(NOTE, KIND);
        page.input(typed);
        if closes {
            page.press("escape");
            assert!(page.is_open(NOTE, KIND));
        }
        page.press("enter");
        page.leave();
        assert_eq!(page.sql(), [alter(&format!("ALTER COLUMN note TYPE {kind}"))]);
    }
    // A key can't point to what isn't there.
    page.open(COURIER, TARGET);
    page.input("nowhere.id");
    page.press("enter");
    assert!(page.said(COURIER, TARGET).contains("No key can point to"));
}

/// An entry that needs a number stays open with its place selected; without
/// one it isn't kept, and the cell says so.
#[gpui_kit::test]
fn a_type_with_a_length_waits_for_it(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.open(NOTE, KIND);
    page.input("varchar(");
    page.press("enter");
    assert!(page.is_open(NOTE, KIND) && page.sql().is_empty());
    page.input("40");
    page.press("enter");
    page.leave();
    assert_eq!(page.sql(), [alter("ALTER COLUMN note TYPE varchar(40)")]);
    page.secondary("z");
    page.open(NOTE, KIND);
    page.input("varchar(");
    page.press("enter");
    page.press("enter");
    assert!(page.said(NOTE, KIND).contains("needs a number for n"));
    assert!(page.sql().is_empty());
}

#[gpui_kit::test]
fn a_change_leads_back_to_its_cell(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.fill(NOTE, KIND, "citext");
    page.click(cell(0, NAME));
    page.click("es-live-page-plan-does-0-0");
    assert_eq!(page.look(|window| window.find(cell(NOTE, KIND)).selected()), Some(true));
}
