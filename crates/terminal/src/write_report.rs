//! The words for a count of changed rows ("1 row", "3 rows"), shared by the
//! terminal and the app's agent answers.
//!
//! Not here: how a block's changed rows are read (`block.rs`), or the tab's
//! other plain words (`tab/words.rs`).

/// "1 row", "3 rows".
pub fn rows_word(n: u64) -> String {
    if n == 1 { "1 row".into() } else { format!("{n} rows") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_counted_in_words() {
        assert_eq!(rows_word(1), "1 row");
        assert_eq!(rows_word(0), "0 rows");
        assert_eq!(rows_word(3), "3 rows");
    }
}
