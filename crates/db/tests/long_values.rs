//! A result's room for long values, without a server: a value is whole or a
//! marker that says it isn't, and never cut.

use jnana_db::{Column, ResultBudget, SHORT_VALUE_TEXT, is_unshown};

/// `bytes` bytes as a binary cell holds them.
fn hex(bytes: usize) -> Option<Box<str>> {
    Some(format!("0x{}", "AB".repeat(bytes)).into())
}

#[test]
fn long_binary_values_stop_at_the_budget_and_say_so() {
    let blob = Column::new("data", "BLOB");
    let mut budget = ResultBudget::new(12_000);
    assert_eq!(budget.hold(&blob, hex(3_000)), hex(3_000), "it fits: whole");
    let marker = budget.hold(&blob, hex(3_000)).expect("a cell");
    assert_eq!(&*marker, "<not shown: 3000 bytes of binary data>");
    assert!(is_unshown(&marker));
    // What is left still takes a smaller long value, and a short one is free.
    assert_eq!(budget.hold(&blob, hex(2_500)), hex(2_500));
    assert_eq!(budget.hold(&blob, hex(16)), hex(16));
    assert_eq!(budget.hold(&blob, None), None);
}

#[test]
fn a_lob_is_counted_and_text_is_left_whole() {
    let long = "x".repeat(SHORT_VALUE_TEXT + 1);
    let cell = || Some(Box::<str>::from(long.as_str()));
    let mut budget = ResultBudget::new(0);
    let clob = budget.hold(&Column::new("c", "CLOB"), cell()).expect("a cell");
    assert!(is_unshown(&clob), "{clob}");
    // A marker in a text column would be taken for its value.
    for type_name in ["TEXT", "VARCHAR", "LONGTEXT", "JSONB"] {
        assert_eq!(budget.hold(&Column::new("t", type_name), cell()), cell(), "{type_name}");
    }
}
