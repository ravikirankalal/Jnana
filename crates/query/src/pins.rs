//! Pinned result columns: which columns come first and stay at the left edge
//! of the grid, and how those choices are remembered across runs and restarts.
//!
//! A result's pins are remembered under a key: the connection and the table
//! when the statement plainly reads one table, else the set of column names
//! (so the same shape of result gets the same pins wherever it comes from).
//! Names a remembered set holds but a result lacks are ignored, and kept for
//! the next result that has them. The file is `column-pins.json` in the
//! settings directory ([`jnana_db::Store`]); saving is best effort.

use gpui_kit::{App, Global};
use jnana_db::{ColumnPins, Engine, Store};
use jnana_ui::AppPrefs;
use uuid::Uuid;

use crate::logic::single_source_table;

/// The key a result's pins are remembered under.
pub(crate) fn pin_key<'a>(connection: Option<Uuid>, sql: &str, engine: Engine, columns: impl IntoIterator<Item = &'a str>) -> String {
    match (connection, single_source_table(sql, engine)) {
        (Some(id), Some(table)) => format!("table:{id}:{table}"),
        _ => format!("columns:{:016x}", column_set_hash(columns)),
    }
}

/// `key` remembered on connection `from`, rewritten for `to` (phase 15g:
/// duplicate connections merged). `None` for a key of another connection
/// and for a column-set key, which names no connection.
pub(crate) fn moved_key(key: &str, from: Uuid, to: Uuid) -> Option<String> {
    let rest = key.strip_prefix("table:")?.strip_prefix(&from.to_string())?.strip_prefix(':')?;
    Some(format!("table:{to}:{rest}"))
}

/// What [`move_connection`] did, for [`undo_move`]: only these keys go
/// back, so the kept connection's own pins stay with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinsMove {
    /// Keys renamed (the dropped connection's key, the kept one's).
    renamed: Vec<(String, String)>,
    /// The dropped connection's pins on a table the kept one had pinned
    /// too: dropped by the move, put back by the undo.
    dropped: Vec<(String, Vec<String>)>,
}

impl PinsMove {
    /// How many of the dropped connection's keys the move touched.
    pub fn len(&self) -> usize {
        self.renamed.len() + self.dropped.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Phase 15g: the pins remembered on connection `from` (merged into `to`)
/// are remembered on `to`. A table pinned on both keeps `to`'s pins; the
/// others keep their place; pins of other connections and column-set pins
/// are untouched. Saved at once. Returns what moved, for [`undo_move`].
pub fn move_connection(from: Uuid, to: Uuid, cx: &mut App) -> PinsMove {
    if from == to {
        return PinsMove::default();
    }
    let this = remembered_pins(cx);
    let moved = move_keys(&mut this.pins, from, to);
    if !moved.is_empty() {
        save(this);
    }
    moved
}

/// Undo of [`move_connection`]: the keys it moved are the dropped
/// connection's again (with the pins they have now), and pins it dropped
/// come back. The kept connection's own pins stay. Saved at once.
pub fn undo_move(moved: &PinsMove, cx: &mut App) {
    if moved.is_empty() {
        return;
    }
    let this = remembered_pins(cx);
    undo_keys(&mut this.pins, moved);
    save(this);
}

fn save(this: &RememberedPins) {
    if let Some(store) = &this.store {
        // Best effort, as for [`remember`].
        let _ = store.save_column_pins(&this.pins);
    }
}

/// [`move_connection`] on the remembered pins themselves.
fn move_keys(pins: &mut ColumnPins, from: Uuid, to: Uuid) -> PinsMove {
    let keys: Vec<String> = pins.keys().map(str::to_string).collect();
    let mut moved = PinsMove::default();
    for key in keys {
        let Some(new) = moved_key(&key, from, to) else { continue };
        if pins.get(&new).is_empty() {
            moved.renamed.push((key.clone(), new.clone()));
        } else {
            // The kept connection's own pins win; the dropped copy's go.
            moved.dropped.push((key.clone(), pins.get(&key).to_vec()));
        }
        pins.rename(&key, &new);
    }
    moved
}

/// [`undo_move`] on the remembered pins themselves.
fn undo_keys(pins: &mut ColumnPins, moved: &PinsMove) {
    for (old, new) in &moved.renamed {
        pins.rename(new, old);
    }
    for (old, columns) in &moved.dropped {
        if pins.get(old).is_empty() {
            pins.set(old, columns.clone());
        }
    }
}

/// FNV-1a over the sorted, de-duplicated column names: stable across runs
/// and builds (unlike `std`'s hasher), and short whatever the column count.
fn column_set_hash<'a>(columns: impl IntoIterator<Item = &'a str>) -> u64 {
    let mut names: Vec<&str> = columns.into_iter().collect();
    names.sort_unstable();
    names.dedup();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for name in names {
        for byte in name.bytes().chain([0xff]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// The columns (indexes into `columns`) that remembered `names` pin, in pin
/// order. A repeated name pins its next occurrence; unknown names are skipped.
pub(crate) fn resolve(names: &[String], columns: &[&str]) -> Vec<usize> {
    let mut pinned = Vec::new();
    for name in names {
        if let Some(c) = (0..columns.len()).find(|c| columns[*c] == name && !pinned.contains(c)) {
            pinned.push(c);
        }
    }
    pinned
}

/// What to remember after the user changed a result's pins: its pinned
/// names in pin order, then the remembered names this result does not have.
pub(crate) fn merge(remembered: &[String], columns: &[&str], pinned: Vec<String>) -> Vec<String> {
    let mut names = pinned;
    names.extend(remembered.iter().filter(|n| !columns.contains(&n.as_str())).cloned());
    names
}

/// Display order of a result's data columns: the pinned ones in pin order,
/// then the rest in the order the server sent them.
pub(crate) fn display_order(count: usize, pinned: &[usize]) -> Vec<usize> {
    let mut is_pinned = vec![false; count];
    let mut order = Vec::with_capacity(count);
    for &c in pinned {
        if c < count && !is_pinned[c] {
            is_pinned[c] = true;
            order.push(c);
        }
    }
    order.extend((0..count).filter(|c| !is_pinned[*c]));
    order
}

/// The pins remembered on disk, loaded on first use.
struct RememberedPins {
    pins: ColumnPins,
    store: Option<Store>,
}

impl Global for RememberedPins {}

fn remembered_pins(cx: &mut App) -> &mut RememberedPins {
    if !cx.has_global::<RememberedPins>() {
        let store = cx.try_global::<AppPrefs>().and_then(|p| p.store().cloned());
        // An unreadable file is treated as empty, never as a failure.
        let pins = store.as_ref().and_then(|s| s.load_column_pins().ok()).unwrap_or_default();
        cx.set_global(RememberedPins { pins, store });
    }
    cx.global_mut::<RememberedPins>()
}

/// The column names remembered as pinned under `key`, in pin order.
pub(crate) fn remembered(key: &str, cx: &mut App) -> Vec<String> {
    remembered_pins(cx).pins.get(key).to_vec()
}

/// Remembers the result's `pinned` names under `key` and saves the file,
/// keeping remembered names the result's `columns` lack.
pub(crate) fn remember(key: &str, columns: &[&str], pinned: Vec<String>, cx: &mut App) {
    let this = remembered_pins(cx);
    let names = merge(this.pins.get(key), columns, pinned);
    this.pins.set(key, names);
    if let Some(store) = &this.store {
        // Best effort: a settings directory that cannot be written only means
        // the pins are not there after a restart.
        let _ = store.save_column_pins(&this.pins);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pinned_columns_come_first_in_pin_order() {
        assert_eq!(display_order(5, &[]), [0, 1, 2, 3, 4]);
        assert_eq!(display_order(5, &[3, 1]), [3, 1, 0, 2, 4]);
        // Out-of-range and repeated pins are ignored.
        assert_eq!(display_order(3, &[2, 7, 2]), [2, 0, 1]);
    }

    #[test]
    fn unpinning_restores_the_original_position() {
        let mut pinned = vec![3, 1];
        pinned.retain(|c| *c != 3);
        assert_eq!(display_order(5, &pinned), [1, 0, 2, 3, 4]);
        pinned.clear();
        assert_eq!(display_order(5, &pinned), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn remembered_names_resolve_and_unknown_ones_are_ignored() {
        let columns = ["ID", "NAME", "ID", "STATUS"];
        assert_eq!(resolve(&names(&["STATUS", "GONE", "ID"]), &columns), [3, 0]);
        // A repeated name pins the next column of that name.
        assert_eq!(resolve(&names(&["ID", "ID", "ID"]), &columns), [0, 2]);
        assert!(resolve(&names(&["x"]), &columns).is_empty());
    }

    #[test]
    fn merging_keeps_names_this_result_lacks() {
        let remembered = names(&["Z", "A", "Y"]);
        let merged = merge(&remembered, &["A", "B"], names(&["B", "A"]));
        assert_eq!(merged, ["B", "A", "Z", "Y"]);
        // Unpinning everything shown keeps the others.
        assert_eq!(merge(&remembered, &["A", "B"], Vec::new()), ["Z", "Y"]);
    }

    #[test]
    fn keys_use_the_table_when_there_is_one() {
        let id = Uuid::nil();
        let key = pin_key(Some(id), "SELECT * FROM Orders WHERE id = 1", Engine::Postgres, ["id", "total"]);
        assert_eq!(key, format!("table:{id}:orders"));
        // Same table, other columns: same key.
        assert_eq!(pin_key(Some(id), "select id from orders", Engine::Postgres, ["id"]), key);
        // Another connection: another key.
        assert_ne!(pin_key(Some(Uuid::from_u128(1)), "select id from orders", Engine::Postgres, ["id"]), key);
    }

    #[test]
    fn merging_connections_moves_their_table_pins_once() {
        let (from, to, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let mut pins = ColumnPins::default();
        pins.set(&format!("table:{from}:orders"), names(&["status"]));
        pins.set(&format!("table:{from}:users"), names(&["email"]));
        pins.set(&format!("table:{to}:users"), names(&["id"]));
        pins.set(&format!("table:{other}:orders"), names(&["total"]));
        pins.set("columns:00000000000000ff", names(&["a"]));
        let before = pins.clone();
        let moved = move_keys(&mut pins, from, to);
        assert_eq!(moved.len(), 2);
        // Rewritten under the kept id.
        assert_eq!(pins.get(&format!("table:{to}:orders")), ["status"]);
        assert!(pins.get(&format!("table:{from}:orders")).is_empty());
        // On both: the kept connection's stays, once.
        assert_eq!(pins.get(&format!("table:{to}:users")), ["id"]);
        assert!(pins.get(&format!("table:{from}:users")).is_empty());
        assert_eq!(pins.len(), 4);
        // Others untouched.
        assert_eq!(pins.get(&format!("table:{other}:orders")), ["total"]);
        assert_eq!(pins.get("columns:00000000000000ff"), ["a"]);
        // Stable across a restart: the same key the next run computes.
        assert_eq!(pin_key(Some(to), "select * from orders", Engine::Postgres, ["status"]), format!("table:{to}:orders"));
        assert_eq!(moved_key("columns:00000000000000ff", from, to), None);
        assert_eq!(moved_key(&format!("table:{other}:orders"), from, to), None);
        // Undo: only what moved goes back; the kept connection's own pins
        // (users) stay with it.
        undo_keys(&mut pins, &moved);
        for key in [format!("table:{from}:orders"), format!("table:{from}:users"), format!("table:{to}:users"), format!("table:{other}:orders")] {
            assert_eq!(pins.get(&key), before.get(&key), "{key}");
        }
        assert!(pins.get(&format!("table:{to}:orders")).is_empty());
    }

    /// What a result pinned on the dropped connection is pinned on the kept
    /// one's next result of that table.
    #[gpui_kit::test]
    fn a_pin_follows_the_merge(cx: &mut gpui_kit::TestAppContext) {
        let (from, to) = (Uuid::from_u128(0x15a), Uuid::from_u128(0x15b));
        cx.update(|cx| {
            let old = pin_key(Some(from), "SELECT * FROM orders", Engine::Postgres, ["id", "status"]);
            remember(&old, &["id", "status"], names(&["status"]), cx);
            let moved = move_connection(from, to, cx);
            assert_eq!(moved.len(), 1);
            let new = pin_key(Some(to), "SELECT * FROM orders", Engine::Postgres, ["id", "status"]);
            assert_eq!(remembered(&new, cx), ["status"]);
            assert!(remembered(&old, cx).is_empty());
            assert_eq!(resolve(&remembered(&new, cx), &["id", "status"]), [1]);
            undo_move(&moved, cx);
            assert_eq!(remembered(&old, cx), ["status"]);
            assert!(remembered(&new, cx).is_empty());
        });
    }

    #[test]
    fn keys_fall_back_to_the_column_set() {
        let join = "SELECT * FROM a JOIN b ON a.id = b.a_id";
        let key = pin_key(Some(Uuid::nil()), join, Engine::Postgres, ["id", "a_id", "note"]);
        assert!(key.starts_with("columns:"), "{key}");
        // Order and repeats do not change the set; the statement does not either.
        assert_eq!(pin_key(None, "SELECT 1", Engine::Oracle, ["note", "id", "a_id", "id"]), key);
        assert_ne!(pin_key(None, join, Engine::Postgres, ["id", "a_id"]), key);
        assert_ne!(pin_key(None, join, Engine::Postgres, ["ida", "_id"]), pin_key(None, join, Engine::Postgres, ["id", "a_id"]));
    }
}
