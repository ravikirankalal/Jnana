//! A result's room for long values, and the stand-ins it leaves, without a
//! server: a value is whole or a stand-in that says it isn't, and never cut;
//! the stand-in's mark is never part of what leaves.

use jnana_db::sql::{EditColumn, RowChange, TableRef, edit_plan};
use jnana_db::{
    Column, Engine, ResultBudget, SHORT_VALUE_TEXT, STAND_IN, VALUE_TEXT_MAX, is_stand_in, not_shown, stand_in_words, undecodable,
};

/// `bytes` bytes as a binary cell holds them.
fn hex(bytes: usize) -> Option<Box<str>> {
    Some(format!("0x{}", "AB".repeat(bytes)).into())
}

fn text(characters: usize) -> Option<Box<str>> {
    Some("x".repeat(characters).into())
}

fn words(cell: Option<Box<str>>) -> String {
    let cell = cell.expect("a cell");
    assert!(is_stand_in(&cell), "{cell}");
    stand_in_words(&cell).to_string()
}

#[test]
fn long_values_stop_at_the_budget_and_say_so() {
    let blob = Column::new("data", "BLOB");
    let mut budget = ResultBudget::new(12_000);
    assert_eq!(budget.hold(&blob, hex(3_000)), hex(3_000), "it fits: whole");
    assert_eq!(
        words(budget.hold(&blob, hex(3_000))),
        "<not shown: 3000 bytes of binary data; SELECT this column for this one row to see it>"
    );
    // What is left still takes a smaller long value, and a short one is free.
    assert_eq!(budget.hold(&blob, hex(2_500)), hex(2_500));
    assert_eq!(budget.hold(&blob, hex(16)), hex(16));
    assert_eq!(budget.hold(&blob, None), None);
}

#[test]
fn long_text_json_and_xml_are_counted_too() {
    let long = SHORT_VALUE_TEXT + 1;
    let mut budget = ResultBudget::new(0);
    for type_name in ["TEXT", "VARCHAR", "LONGTEXT", "CLOB", "JSON", "JSONB", "XML"] {
        let column = Column::new("t", type_name);
        assert_eq!(
            words(budget.hold(&column, text(long))),
            format!("<not shown: {long} characters of text; SELECT this column for this one row to see it>"),
            "{type_name}"
        );
        assert_eq!(budget.hold(&column, text(SHORT_VALUE_TEXT)), text(SHORT_VALUE_TEXT), "{type_name}");
    }
}

#[test]
fn a_value_too_large_for_a_cell_says_so_and_one_within_it_is_whole() {
    let column = Column::new("t", "TEXT");
    let mut budget = ResultBudget::default();
    assert_eq!(budget.hold(&column, text(1_000_000)), text(1_000_000));
    assert!(words(budget.hold(&column, text(VALUE_TEXT_MAX + 1))).ends_with("more than a cell holds>"));
}

/// A file's rows aren't kept, so what a cell is too small for is whole there.
#[test]
fn an_export_holds_values_a_cell_would_not() {
    let (text_column, blob) = (Column::new("t", "TEXT"), Column::new("b", "BLOB"));
    let mut budget = ResultBudget::per_value();
    for _ in 0..5 {
        assert_eq!(budget.hold(&text_column, text(VALUE_TEXT_MAX + 1)), text(VALUE_TEXT_MAX + 1));
        assert_eq!(budget.hold(&blob, hex(2 << 20)), hex(2 << 20));
    }
}

#[test]
fn the_mark_is_a_noncharacter_that_no_words_keep() {
    for stand_in in [not_shown("x"), undecodable("y")] {
        assert!(stand_in.starts_with(STAND_IN) && is_stand_in(&stand_in));
        assert!(!stand_in_words(&stand_in).contains(STAND_IN));
    }
    assert!(!is_stand_in("<not shown: text a user wrote>"));
}

/// A stand-in is never sent: not as a value, not as a key, on any engine.
#[test]
fn no_plan_writes_a_stand_in_or_finds_a_row_by_one() {
    let target = TableRef::new("s", "t");
    let columns = vec![EditColumn::new("k", "VARCHAR", None), EditColumn::new("v", "TEXT", None)];
    let stand_in = Some(not_shown("9000 characters of text"));
    for engine in Engine::ALL {
        let written = RowChange::Update { key: vec![Some("1".into())], values: vec![(1, stand_in.clone())] };
        let keyed = RowChange::Delete { key: vec![stand_in.clone()] };
        let inserted = RowChange::Insert { values: vec![(1, stand_in.clone())] };
        for change in [written, keyed, inserted] {
            assert!(edit_plan(engine, &target, &columns, &[0], &[change.clone()]).is_err(), "{change:?}");
        }
    }
}
