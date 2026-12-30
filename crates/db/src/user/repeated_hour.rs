//! MySQL and MariaDB's TIMESTAMP keys in the hour that comes twice: a
//! wall-clock time that names two moments finds one row, perhaps not the one
//! picked, and the count of rows can't tell. An edit by such a key is refused
//! before it is sent.
//!
//! Not here: running an edit's step (`transactions`), the statements of a
//! plan ([`crate::sql`]).

use super::*;
use crate::bind::BoundStatement;

impl UserSession {
    /// Why `step` can't say which row it means, when a key of it is such a
    /// time. `Err` with the server's words when it couldn't be asked.
    pub(super) async fn names_two_moments(&self, plan: &sql::EditPlan, step: &sql::EditStep) -> Result<Option<String>, String> {
        if plan.engine != Engine::MySql || step.verb == "INSERT" {
            return Ok(None);
        }
        let dialect = plan.engine.dialect();
        let style = self.literal_style();
        let mut keys: Vec<String> = Vec::new();
        for column in plan.key_columns.iter().filter(|c| c.type_name.eq_ignore_ascii_case("TIMESTAMP")) {
            let of_column = step.statement.binds.iter().filter(|b| b.column == column.column);
            // Every bind of a DELETE is a key; an UPDATE's WHERE comes after
            // what it sets.
            let skip = if step.verb == "UPDATE" { of_column.clone().count().saturating_sub(1) } else { 0 };
            keys.extend(of_column.skip(skip).filter_map(|b| b.value.as_deref()).map(|v| dialect.quote_literal(v, style)));
        }
        if keys.is_empty() {
            return Ok(None);
        }
        let asked: Vec<String> = keys.iter().map(|k| format!("SELECT {k} AS v")).collect();
        // Clocks go back by an hour, in places by half of one.
        let twice: Vec<String> =
            ["+ 3600", "- 3600", "+ 1800", "- 1800"].iter().map(|shift| format!("FROM_UNIXTIME(UNIX_TIMESTAMP(v) {shift}) = v")).collect();
        let sql = format!("SELECT v FROM ({}) k WHERE {} LIMIT 1", asked.join(" UNION ALL "), twice.join(" OR "));
        match self.run_bound(&BoundStatement { sql, binds: Vec::new() }, 1).await.0.outcome {
            Outcome::Rows(rs) => Ok(rs.cell(0, 0).map(|v| {
                format!(
                    "Not changed: the time {v} comes twice in this session's time zone, where the clocks go back, so as a key it may mean another row. \
                     To change it, set the connection’s Session time zone to +00:00 (Edit connection), then open the table again."
                )
            })),
            Outcome::Error(e) | Outcome::Unknown(e) => Err(e),
            Outcome::Affected(_) => Ok(None),
        }
    }
}
