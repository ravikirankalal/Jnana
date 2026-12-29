//! The names of Oracle's time zone regions, which a `TIMESTAMP WITH TIME
//! ZONE` carries as ids: asked once for a session, on a connection of its own
//! so that nothing runs on the person's, and only when such a value comes.
//!
//! Not here: reading the values (the driver), and writing them back
//! (`dialect`).

use std::collections::HashMap;

use oracle_rs::{Connection, Value};

/// Each region's name with a value that is in it, as the server stores one.
/// The id is in the value's 17th and 18th bytes, low byte first.
const NAMES: &str = "SELECT tzname, DUMP(FROM_TZ(TIMESTAMP '2000-01-01 00:00:00', tzname))
FROM (SELECT DISTINCT tzname FROM v$timezone_names)";

/// Europe/London's id, as a stored value of it has it: the answer is used
/// only when it says the same.
const LONDON: u16 = 369;

/// The id in a `DUMP` of a zoned value: `Typ=188 Len=20: 208,7,…`.
pub(super) fn dumped_id(dump: &str) -> Option<u16> {
    let bytes: Vec<u16> = dump.split_once(':')?.1.split(',').map(|b| b.trim().parse().ok()).collect::<Option<_>>()?;
    Some(bytes.get(16)? | bytes.get(17)?.checked_shl(8)?)
}

/// The names by id; empty when the server doesn't answer as expected.
pub(super) async fn read(session: &Connection) -> HashMap<u16, String> {
    let mut names = HashMap::new();
    let Ok(mut result) = session.query(NAMES, &[]).await else { return names };
    let (cursor_id, columns) = (result.cursor_id, result.columns.clone());
    loop {
        for row in &result.rows {
            if let (Some(Value::String(name)), Some(Value::String(dump))) = (row.get(0), row.get(1))
                && let Some(id) = dumped_id(dump)
            {
                names.insert(id, name.to_ascii_uppercase());
            }
        }
        if !result.has_more_rows || cursor_id == 0 {
            break;
        }
        match session.fetch_more(cursor_id, &columns, 500).await {
            Ok(next) => result = next,
            Err(_) => return HashMap::new(),
        }
    }
    if names.get(&LONDON).map(String::as_str) != Some("EUROPE/LONDON") {
        names.clear();
    }
    names
}

/// A region value's text from the driver (`{id} {moment in UTC}`) as the grid
/// shows it, or what is known of it when the region's name isn't.
pub(super) fn shown(value: &str, names: &HashMap<u16, String>) -> String {
    let (id, utc) = value.split_once(' ').unwrap_or(("", value));
    match id.parse().ok().and_then(|id: u16| names.get(&id)) {
        Some(name) => format!("{utc} UTC {name}"),
        None => crate::not_shown(&format!("TIMESTAMP WITH TIME ZONE: {utc} UTC, in a region whose name isn't known")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Europe/London's value: the id is 369, `113,1` low byte first.
    #[test]
    fn a_region_is_named_by_its_id() {
        let dump = "Typ=188 Len=20: 208,7,1,1,0,0,0,0,0,0,0,0,0,0,0,0,113,1,0,0";
        assert_eq!(dumped_id(dump), Some(LONDON));
        let names = HashMap::from([(LONDON, "EUROPE/LONDON".to_string())]);
        assert_eq!(shown("369 2026-07-01 11:00:00.000000", &names), "2026-07-01 11:00:00.000000 UTC EUROPE/LONDON");
        assert!(crate::is_stand_in(&shown("7 2026-07-01 11:00:00.000000", &names)));
    }
}
