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
static LIVE: Board = Board { id: "edit-schema-live", size: (1400., 960.), render: live_page, ..EDIT_SCHEMA };

/// Lines of the sheet, from 0, and its cells.
const CUSTOMER: usize = 1;
const COURIER: usize = 7;
const NOTE: usize = 8;
const LAST: usize = 10;
const KEY: usize = 0;
const NAME: usize = 1;
const KIND: usize = 2;
const NOT_NULL: usize = 3;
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

/// The page as it opens: the table alone.
fn untouched(cx: &mut TestAppContext) -> Page<'_> {
    crate::tests::setup(cx);
    let window = crate::tests::open(&LIVE, cx);
    Page { window, cx }
}

/// The page with What runs open, to read the statements in.
fn page(cx: &mut TestAppContext) -> Page<'_> {
    let mut page = untouched(cx);
    page.click("es-tab-panel");
    page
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

    fn is_there(&mut self, id: &'static str) -> bool {
        self.look(|window| window.try_find(id).is_some())
    }

    fn said(&mut self, row: usize, at: usize) -> String {
        self.look(|window| window.find(cell(row, at)).label().unwrap_or_default().to_string())
    }

    fn has_line(&mut self, row: usize) -> bool {
        self.look(|window| window.try_find(cell(row, NAME)).is_some())
    }

    /// Whether the cell typed into is this one.
    fn is_open(&mut self, row: usize, at: usize) -> bool {
        // The field starts in its cell, inside the line between two columns.
        self.look(|window| window.try_find("es-live-open").is_some_and(|open| window.find(cell(row, at)).bounds().contains(&open.bounds().origin)))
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
    assert!(page.said(NOTE, NAME).starts_with("Name: note. A column needs a name"));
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
    // With What runs open Comment is partly under the bins, and a press at its
    // middle would be one on them.
    let mut page = untouched(cx);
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
    assert!(!page.is_there("es-live-page-draft"), "nothing is changed");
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
    // The arrows choose without typing; the list starts with what it is, then
    // what every value fits.
    page.open(NOTE, KIND);
    page.press("down");
    page.press("down");
    page.press("enter");
    page.leave();
    assert_eq!(page.sql(), [alter("ALTER COLUMN note TYPE varchar")]);
    // Tab does the same to the right.
    page.open(NOTE, KIND);
    page.input("dat");
    page.press("tab");
    assert_eq!(page.look(|window| window.find(cell(NOTE, NOT_NULL)).selected()), Some(true), "at the box, which Space turns");
    page.press("tab");
    assert!(page.is_open(NOTE, NOT_NULL + 1), "then its default");
    page.press("shift-tab");
    page.press("shift-tab");
    assert!(page.is_open(NOTE, KIND), "and back over the box");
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
    assert!(page.said(NOTE, KIND).contains("needs its numbers"));
    assert!(page.sql().is_empty());
}

/// The first press shows what runs, the second sends it: never what isn't in
/// sight. A panel the user closed stays closed.
#[gpui_kit::test]
fn what_runs_is_shown_before_it_is_sent(cx: &mut TestAppContext) {
    let mut page = untouched(cx);
    assert!(!page.is_there("es-live-page-panel") && !page.is_there("es-live-page-draft"), "nothing but the table");
    page.fill(NOTE, NAME, "memo");
    assert!(page.is_there("es-live-page-draft-review") && !page.is_there("es-live-page-panel"), "a change opens nothing");
    page.secondary("enter");
    assert_eq!(page.sql(), [alter("RENAME COLUMN note TO memo")]);
    assert!(page.said(NOTE, NAME).contains("was note"), "not sent yet");
    page.click("es-live-page-close");
    assert!(!page.is_there("es-live-page-panel"));
    page.click("es-live-page-draft-review");
    page.secondary("enter");
    assert_eq!(page.look(|window| window.find("es-live-page-plan-step-0").label().map(str::to_string)), Some("Statement 1 of 1, done: Rename note to memo".into()));
    assert_eq!(page.said(NOTE, NAME), "Name: memo");
    assert!(!page.is_there("es-live-page-draft"));
}

/// What will be refused is said at its cell and in the page's bar; sent all
/// the same, nothing is changed and the draft stays.
#[gpui_kit::test]
fn a_refusal_is_known_before_and_changes_nothing(cx: &mut TestAppContext) {
    let mut page = untouched(cx);
    page.click(cell(NOTE, NOT_NULL));
    assert!(page.said(NOTE, NOT_NULL).ends_with("was no. 212 rows have no note, so this will be refused."));
    page.click(cell(0, NAME));
    page.click("es-live-page-draft-refusal");
    assert_eq!(page.look(|window| window.find(cell(NOTE, NOT_NULL)).selected()), Some(true));
    page.secondary("enter");
    page.secondary("enter");
    assert_eq!(page.look(|window| window.find("es-live-page-plan-step-0").label().map(str::to_string)), Some("Statement 1 of 1, failed: Require a value in note".into()));
    assert!(page.said(NOTE, NOT_NULL).contains("yes, was no") && page.is_there("es-live-page-draft"));
}

/// A deleted column asks first, wherever the press came from.
#[gpui_kit::test]
fn a_lost_column_is_asked_about(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.click(cell(NOTE, NAME));
    page.click(format!("es-live-page-columns-drop-{NOTE}"));
    assert_eq!(page.sql(), [alter("DROP COLUMN note")]);
    page.secondary("enter");
    assert!(page.is_there("es-live-page-bar-guard-confirm") && page.has_line(LAST));
    page.click("es-live-page-bar-guard-confirm");
    assert!(!page.has_line(LAST), "one column fewer");
}

/// The bin is at every line's end, and in its place a dropped line has the way
/// back.
#[gpui_kit::test]
fn a_dropped_column_is_kept_from_the_same_place(cx: &mut TestAppContext) {
    let mut page = page(cx);
    let at = |page: &mut Page, part: &str| {
        let id = SharedString::from(format!("es-live-page-columns-{part}-{NOTE}"));
        page.look(|window| window.find(id).bounds().center())
    };
    let bin = at(&mut page, "drop");
    page.click(format!("es-live-page-columns-drop-{NOTE}"));
    assert_eq!(at(&mut page, "undo"), bin);
    page.click(format!("es-live-page-columns-undo-{NOTE}"));
    assert!(page.sql().is_empty());
}

/// "Points to" and the tab show the same key: made in one it is in the other,
/// and its statement leads to its tab from any other.
#[gpui_kit::test]
fn a_foreign_key_is_one_in_both_places(cx: &mut TestAppContext) {
    let mut page = page(cx);
    let point = alter("ADD FOREIGN KEY (courier_id)\n  REFERENCES public.couriers (id)");
    page.open(COURIER, TARGET);
    page.input("couriers");
    page.press("enter");
    page.leave();
    assert!(page.is_there("es-live-page-foreign-row-1"));
    assert_eq!(page.said(COURIER, KEY), "Key: foreign key to couriers.id");
    page.click("es-live-page-kinds-tab-2");
    assert!(page.is_there("es-live-page-unique-nothing"));
    page.click("es-live-page-plan-does-0-0");
    assert_eq!(page.look(|window| window.find("es-live-page-foreign-cell-1-0").selected()), Some(true));
    // Dropped there, it points nowhere here.
    page.click("es-live-page-foreign-drop-1");
    assert!(page.sql().is_empty());
    assert_eq!(page.said(COURIER, TARGET), "Points to: empty");
    // Made there: its column, then what it points to.
    page.click("es-live-page-kinds-add");
    page.input("cour");
    page.press("enter");
    page.input("couriers");
    page.press("enter");
    page.leave();
    assert_eq!(page.sql(), [point]);
    assert_eq!(page.said(COURIER, TARGET), "Points to: couriers.id, was empty");
}

/// A type the values can't be turned into can be drafted, and is said to be
/// refused; typing lights one that fits before it.
#[gpui_kit::test]
fn a_type_that_does_not_fit_is_said_to_be_refused(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.fill(COURIER, KIND, "uuid");
    assert!(page.said(COURIER, KIND).contains("needs a USING"));
    assert!(page.is_there("es-live-page-draft-refusal"));
    page.secondary("z");
    // "t": text fits a number, the times don't.
    page.fill(COURIER, KIND, "t");
    assert_eq!(page.sql(), [alter("ALTER COLUMN courier_id TYPE text")]);
    assert!(!page.is_there("es-live-page-draft-refusal"));
}

/// In an index a comma takes what is lit and asks for the next; Enter is the
/// end of it.
#[gpui_kit::test]
fn an_index_over_two_columns_is_typed_in_one_go(cx: &mut TestAppContext) {
    let mut page = page(cx);
    let index = "CREATE INDEX orders_customer_id_placed_at_idx\n  ON public.orders (customer_id, placed_at);";
    page.click("es-live-page-kinds-tab-1");
    page.click("es-live-page-kinds-add");
    for typed in ["cust", ",", "pla"] {
        page.input(typed);
    }
    page.press("enter");
    assert!(!page.is_there("es-live-open"));
    assert_eq!(page.sql(), [index]);
    page.secondary("z");
    assert!(page.sql().is_empty(), "one change");
    // By the pointer: each press adds one, and the list stays.
    page.click("es-live-page-kinds-add");
    page.click("es-live-list-1-row");
    page.input("pla");
    page.click("es-live-list-0-row");
    assert!(page.is_there("es-live-open"));
    page.press("enter");
    assert_eq!(page.sql(), [index]);
}

/// A type can be typed with what belongs to it, and a new column that points
/// somewhere is of that type.
#[gpui_kit::test]
fn the_rest_of_a_column_is_filled_with_its_type(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.click("es-live-page-columns-add-0");
    page.input("weight");
    page.press("tab");
    page.input("numeric(8,3) not null default 0");
    page.press("enter");
    page.input("zone");
    page.press("enter");
    page.leave();
    page.open(LAST + 2, TARGET);
    page.input("zones");
    page.press("enter");
    page.leave();
    assert_eq!(page.sql()[0], alter("ADD COLUMN weight numeric(8,3) NOT NULL DEFAULT 0,\n  ADD COLUMN zone text"));
    page.open(LAST + 2, TARGET);
    page.input("currencies");
    page.press("enter");
    page.leave();
    assert!(page.said(LAST + 2, KIND).contains("char(3)"));
}

/// A click that only meant the line doesn't take the primary key away.
#[gpui_kit::test]
fn the_primary_key_takes_a_second_click(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.click(cell(0, KEY));
    assert!(page.sql().is_empty());
    page.click(cell(0, KEY));
    assert_eq!(page.sql(), [alter("DROP CONSTRAINT orders_pkey")]);
}

#[gpui_kit::test]
fn a_change_leads_back_to_its_cell(cx: &mut TestAppContext) {
    let mut page = page(cx);
    page.fill(NOTE, KIND, "citext");
    page.click(cell(0, NAME));
    page.click("es-live-page-plan-does-0-0");
    assert_eq!(page.look(|window| window.find(cell(NOTE, KIND)).selected()), Some(true));
}
