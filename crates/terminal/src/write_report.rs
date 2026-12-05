//! What a dry run showed, in words (phase 10, boards "Its write waits for
//! your OK, with a dry run" and "A dry run never looks like a run"): the
//! rows it would change and their keys, what SET does to each column, and
//! the row count of the real run. No UI: the approval card and the block's
//! outcome line draw these.

use jnana_db::Engine;
use jnana_db::preview::{WritePreview, write_preview};

use crate::block::{Block, Mark, Table};

/// Keys shown after "Would update 3 rows in orders:".
const KEYS_SHOWN: usize = 5;
/// Old values shown per column ("pending, open → on_hold").
const FROM_SHOWN: usize = 3;

/// "1 row", "3 rows".
pub fn rows_word(n: u64) -> String {
    if n == 1 { "1 row".into() } else { format!("{n} rows") }
}

/// One column SET changes: its values now, in the rows the dry run read,
/// and what it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub column: String,
    /// Distinct values now (at most [`FROM_SHOWN`]); empty when the dry run
    /// read no rows or the column wasn't in them.
    pub from: Vec<String>,
    /// More distinct values than shown.
    pub more_from: bool,
    /// The new value, unquoted, or the expression as written.
    pub to: String,
}

impl Change {
    /// "status pending → on_hold".
    pub fn text(&self) -> String {
        let from = if self.from.is_empty() { String::new() } else { format!("{}{} ", self.from.join(", "), if self.more_from { ", …" } else { "" }) };
        format!("{} {from}→ {}", self.column, self.to)
    }
}

/// What the dry run of one write showed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteReport {
    /// "update", "delete", or `None` when Jnana couldn't read the write.
    pub verb: Option<&'static str>,
    pub table: Option<String>,
    /// Rows its writes changed, when the client said.
    pub rows: Option<u64>,
    /// The key column ("id", else the first) and its values in the rows it
    /// read, and how many more there were.
    pub keys: Option<(String, Vec<String>, usize)>,
    pub changes: Vec<Change>,
    /// The rows it changes as they are now (the preview SELECT's result).
    pub preview: Option<Table>,
}

impl WriteReport {
    /// The report of a finished dry-run `block` of the agent's `sql`.
    pub fn of_block(block: &Block, sql: &str, engine: Engine) -> Self {
        let preview: Option<WritePreview> = write_preview(sql, engine);
        let table = preview.as_ref().and(block.table.clone());
        let keys = table.as_ref().filter(|t| !t.columns.is_empty()).map(|t| {
            let col = t.columns.iter().position(|c| c.eq_ignore_ascii_case("id")).unwrap_or(0);
            let values: Vec<String> = t.rows.iter().take(KEYS_SHOWN).map(|r| r.get(col).cloned().flatten().unwrap_or_else(|| "NULL".into())).collect();
            (t.columns[col].clone(), values, t.rows.len().saturating_sub(KEYS_SHOWN))
        });
        let changes = preview
            .as_ref()
            .map(|p| {
                p.changes
                    .iter()
                    .map(|a| {
                        let mut from: Vec<String> = Vec::new();
                        let mut more_from = false;
                        if let Some(t) = &table
                            && let Some(i) = t.columns.iter().position(|c| c.eq_ignore_ascii_case(&a.column))
                        {
                            for r in &t.rows {
                                let v = r.get(i).cloned().flatten().unwrap_or_else(|| "NULL".into());
                                if !from.contains(&v) {
                                    if from.len() == FROM_SHOWN {
                                        more_from = true;
                                        break;
                                    }
                                    from.push(v);
                                }
                            }
                        }
                        Change { column: a.column.clone(), from, more_from, to: a.literal.clone().unwrap_or_else(|| a.value.clone()) }
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self { verb: preview.as_ref().map(|p| p.verb), table: preview.map(|p| p.table), rows: block.rows_changed(), keys, changes, preview: table }
    }

    /// "Would update 3 rows in orders: 88102, 88140, 88177"; without a
    /// preview, "Would change 3 rows"; `None` when nothing said a count.
    pub fn would(&self) -> Option<String> {
        let rows = self.rows?;
        let verb = self.verb.unwrap_or("change");
        let mut s = format!("Would {verb} {}", rows_word(rows));
        if let Some(t) = &self.table {
            s.push_str(&format!(" in {t}"));
        }
        if let Some((_, values, more)) = self.keys.as_ref().filter(|(_, v, _)| !v.is_empty() && rows > 0) {
            s.push_str(&format!(": {}", values.join(", ")));
            if *more > 0 {
                s.push_str(&format!(" and {more} more"));
            }
        }
        Some(s)
    }
}

/// How a block ran, for its outcome line: "Changed 3 rows in shop-pg and
/// committed." `None` when the client gave no count.
pub fn changed_line(block: &Block, connection: &str, committed: bool, without_asking: bool) -> Option<String> {
    if block.mark != Mark::Ok {
        return None;
    }
    let rows = block.rows_changed()?;
    let tail = if committed {
        " and committed"
    } else if without_asking {
        " without asking"
    } else {
        ""
    };
    Some(format!("Changed {} in {connection}{tail}.", rows_word(rows)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::Affected;

    fn dry_block() -> Block {
        let mut b = Block::new(1, String::new(), String::new());
        b.mark = Mark::Ok;
        b.table = Some(Table {
            columns: vec!["id".into(), "status".into()],
            rows: vec![
                vec![Some("88102".into()), Some("pending".into())],
                vec![Some("88140".into()), Some("pending".into())],
                vec![Some("88177".into()), Some("open".into())],
            ],
        });
        b.affected = vec![Affected { statement: "update".into(), rows: 3 }];
        b
    }

    #[test]
    fn the_card_names_the_rows_and_the_change() {
        let r = WriteReport::of_block(&dry_block(), "UPDATE orders SET status = 'on_hold' WHERE customer_id = 4410", Engine::Postgres);
        assert_eq!(r.would().as_deref(), Some("Would update 3 rows in orders: 88102, 88140, 88177"));
        assert_eq!(r.changes[0].text(), "status pending, open → on_hold");
    }

    #[test]
    fn without_a_preview_only_the_count() {
        let mut b = dry_block();
        b.table = None;
        let r = WriteReport::of_block(&b, "INSERT INTO t VALUES (1)", Engine::Postgres);
        assert_eq!(r.would().as_deref(), Some("Would change 3 rows"));
        assert!(r.changes.is_empty());
    }

    #[test]
    fn the_run_says_how_many_rows_changed() {
        let b = dry_block();
        assert_eq!(changed_line(&b, "shop-pg", true, false).as_deref(), Some("Changed 3 rows in shop-pg and committed."));
        assert_eq!(changed_line(&b, "shop-maria", false, true).as_deref(), Some("Changed 3 rows in shop-maria without asking."));
        assert_eq!(rows_word(1), "1 row");
    }
}
