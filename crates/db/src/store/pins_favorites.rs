//! What the user keeps per table or result shape: the pinned result-grid
//! columns ([`ColumnPins`]) and the favourite tables ([`FavoriteTables`],
//! with the move a connection merge makes), each with the [`Store`] methods
//! that load and save it.
//!
//! Not here: the preferences ([`super::preferences`]), the connection
//! profiles and their links ([`super::profiles`]), the file helpers
//! (`store.rs`).

use super::*;

/// The result-grid columns the user pinned, one set per result shape, most
/// recently changed first. The key is opaque here; the query crate derives it
/// (source table or column names). Column names are kept in pin order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnPins {
    sets: Vec<PinnedSet>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PinnedSet {
    key: String,
    columns: Vec<String>,
}

impl ColumnPins {
    /// The pinned column names remembered under `key`, in pin order.
    pub fn get(&self, key: &str) -> &[String] {
        self.sets.iter().find(|s| s.key == key).map(|s| s.columns.as_slice()).unwrap_or_default()
    }

    /// Remembers `columns` under `key` as the most recent set; no columns
    /// forgets the key.
    pub fn set(&mut self, key: &str, columns: Vec<String>) {
        self.sets.retain(|s| s.key != key);
        if !columns.is_empty() {
            self.sets.insert(0, PinnedSet { key: key.to_string(), columns });
            self.sets.truncate(COLUMN_PINS_MAX);
        }
    }

    /// The keys in stored order, most recent first.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.sets.iter().map(|s| s.key.as_str())
    }

    /// Moves the set under `from` to `to`, keeping its place in the order
    /// (a connection merge, phase 15g). When `to` already has a set, that one
    /// wins and `from`'s is dropped; an absent `from` changes nothing.
    pub fn rename(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        if self.sets.iter().any(|s| s.key == to) {
            self.sets.retain(|s| s.key != from);
        } else if let Some(s) = self.sets.iter_mut().find(|s| s.key == from) {
            s.key = to.to_string();
        }
    }

    pub fn len(&self) -> usize {
        self.sets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }
}

/// The tables and views the user marked as favorites, per connection profile,
/// in the order they were added. An object is identified by its schema and
/// name; its kind is kept so an object that is not loaded (or no longer
/// exists) can still be drawn and opened. Favorites of a removed profile stay
/// in the file, unused.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FavoriteTables {
    favorites: Vec<FavoriteTable>,
    /// The columns pinned in Table details, in the order they were pinned.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    columns: Vec<PinnedColumn>,
}

/// One pinned column of one connection profile's table. Kept though the
/// column (or its table) is gone, as a favorite is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedColumn {
    connection: uuid::Uuid,
    schema: String,
    table: String,
    column: String,
}

impl PinnedColumn {
    fn is_of(&self, connection: uuid::Uuid, schema: &str, table: &str) -> bool {
        self.connection == connection && self.schema == schema && self.table == table
    }
}

/// One favorite: a table, view or materialized view of one connection profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FavoriteTable {
    connection: uuid::Uuid,
    schema: String,
    name: String,
    kind: ObjectKind,
}

impl FavoriteTable {
    pub fn new(connection: uuid::Uuid, schema: impl Into<String>, name: impl Into<String>, kind: ObjectKind) -> Self {
        Self { connection, schema: schema.into(), name: name.into(), kind }
    }

    /// The connection profile's id.
    pub fn connection(&self) -> uuid::Uuid {
        self.connection
    }

    pub fn schema(&self) -> &str {
        &self.schema
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The kind the object had when it was last marked or seen.
    pub fn kind(&self) -> ObjectKind {
        self.kind
    }

    fn is(&self, connection: uuid::Uuid, schema: &str, name: &str) -> bool {
        self.connection == connection && self.schema == schema && self.name == name
    }
}

impl FavoriteTables {
    /// The favorites of `connection`, in the order they were added.
    pub fn of(&self, connection: uuid::Uuid) -> impl Iterator<Item = &FavoriteTable> {
        self.favorites.iter().filter(move |f| f.connection == connection)
    }

    pub fn contains(&self, connection: uuid::Uuid, schema: &str, name: &str) -> bool {
        self.favorites.iter().any(|f| f.is(connection, schema, name))
    }

    /// Adds `favorite` after the others. Returns false when it already was
    /// one; its kind is updated and it keeps its place.
    pub fn add(&mut self, favorite: FavoriteTable) -> bool {
        match self.favorites.iter_mut().find(|f| f.is(favorite.connection, &favorite.schema, &favorite.name)) {
            Some(existing) => {
                existing.kind = favorite.kind;
                false
            }
            None => {
                self.favorites.push(favorite);
                true
            }
        }
    }

    /// Removes a favorite. Returns false when it was not one.
    pub fn remove(&mut self, connection: uuid::Uuid, schema: &str, name: &str) -> bool {
        let before = self.favorites.len();
        self.favorites.retain(|f| !f.is(connection, schema, name));
        self.favorites.len() != before
    }

    /// Adds `favorite`, or removes it when it already is one. Returns whether
    /// it is a favorite now.
    pub fn toggle(&mut self, favorite: FavoriteTable) -> bool {
        if self.remove(favorite.connection, &favorite.schema, &favorite.name) {
            false
        } else {
            self.favorites.push(favorite);
            true
        }
    }

    /// The pinned columns of a table, in the order they were pinned.
    pub fn pinned_columns<'a>(&'a self, connection: uuid::Uuid, schema: &'a str, table: &'a str) -> impl Iterator<Item = &'a str> {
        self.columns.iter().filter(move |c| c.is_of(connection, schema, table)).map(|c| c.column.as_str())
    }

    /// Pins the column after the others, or unpins it. Returns whether it is
    /// pinned now.
    pub fn toggle_column(&mut self, connection: uuid::Uuid, schema: &str, table: &str, column: &str) -> bool {
        let before = self.columns.len();
        self.columns.retain(|c| !(c.is_of(connection, schema, table) && c.column == column));
        if self.columns.len() != before {
            return false;
        }
        self.columns.push(PinnedColumn { connection, schema: schema.into(), table: table.into(), column: column.into() });
        true
    }

    pub fn len(&self) -> usize {
        self.favorites.len()
    }

    pub fn is_empty(&self) -> bool {
        self.favorites.is_empty()
    }
}

/// What [`FavoriteTables::move_connection`] changed, for its undo.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedFavorites {
    from: uuid::Uuid,
    to: uuid::Uuid,
    /// (schema, name) of the favorites now under `to` that were `from`'s.
    moved: Vec<(String, String)>,
    /// `from`'s favorites `to` already had, with their places in the list.
    dropped: Vec<(usize, FavoriteTable)>,
    /// The pins now under `to` that were `from`'s, and those `to` had.
    moved_columns: Vec<PinnedColumn>,
    dropped_columns: Vec<PinnedColumn>,
}

impl FavoriteTables {
    /// A connection merge (phase 15a): `from`'s favorites become `to`'s, in
    /// place; one both had stays once (`to`'s).
    pub fn move_connection(&mut self, from: uuid::Uuid, to: uuid::Uuid) -> MovedFavorites {
        let mut moved = MovedFavorites { from, to, moved: Vec::new(), dropped: Vec::new(), moved_columns: Vec::new(), dropped_columns: Vec::new() };
        if from == to {
            return moved;
        }
        for mut pin in std::mem::take(&mut self.columns) {
            if pin.connection == from {
                pin.connection = to;
                if self.columns.contains(&pin) {
                    moved.dropped_columns.push(PinnedColumn { connection: from, ..pin });
                    continue;
                }
                moved.moved_columns.push(pin.clone());
            } else if moved.moved_columns.contains(&pin) {
                // `to` had it too, later in the list: it keeps the one place.
                moved.moved_columns.retain(|c| *c != pin);
                moved.dropped_columns.push(PinnedColumn { connection: from, ..pin });
                continue;
            }
            self.columns.push(pin);
        }
        let theirs: std::collections::HashSet<(String, String)> =
            self.of(to).map(|f| (f.schema.clone(), f.name.clone())).collect();
        let mut kept = Vec::with_capacity(self.favorites.len());
        for (i, f) in std::mem::take(&mut self.favorites).into_iter().enumerate() {
            if f.connection != from {
                kept.push(f);
            } else if theirs.contains(&(f.schema.clone(), f.name.clone())) {
                moved.dropped.push((i, f));
            } else {
                moved.moved.push((f.schema.clone(), f.name.clone()));
                kept.push(FavoriteTable { connection: to, ..f });
            }
        }
        self.favorites = kept;
        moved
    }

    /// Splits a [`FavoriteTables::move_connection`] back: the moved ones are
    /// `from`'s again and the dropped ones return to their places.
    pub fn undo_move(&mut self, moved: &MovedFavorites) {
        for pin in self.columns.iter_mut() {
            if moved.moved_columns.contains(pin) {
                pin.connection = moved.from;
            }
        }
        for pin in &moved.dropped_columns {
            if !self.columns.contains(pin) {
                self.columns.push(pin.clone());
            }
        }
        for f in self.favorites.iter_mut() {
            if f.connection == moved.to && moved.moved.iter().any(|(s, n)| *s == f.schema && *n == f.name) {
                f.connection = moved.from;
            }
        }
        for (i, f) in &moved.dropped {
            if !self.contains(f.connection, &f.schema, &f.name) {
                let at = (*i).min(self.favorites.len());
                self.favorites.insert(at, f.clone());
            }
        }
    }
}

impl Store {
    pub fn column_pins_path(&self) -> PathBuf {
        self.dir.join(COLUMN_PINS_FILE)
    }

    /// Remembered column pins, or none when nothing is saved yet.
    pub fn load_column_pins(&self) -> Result<ColumnPins> {
        Ok(read_by_entry(&self.column_pins_path())?.unwrap_or_default())
    }

    pub fn save_column_pins(&self, pins: &ColumnPins) -> Result<()> {
        save_json(&self.dir, COLUMN_PINS_FILE, pins)
    }

    pub fn favorites_path(&self) -> PathBuf {
        self.dir.join(FAVORITES_FILE)
    }

    /// Favorite tables, or none when nothing is saved yet: every one that can
    /// be read. A file that is not JSON is an error; callers treat it as no
    /// favorites, and a save keeps a copy of it first.
    pub fn load_favorites(&self) -> Result<FavoriteTables> {
        Ok(read_by_entry(&self.favorites_path())?.unwrap_or_default())
    }

    pub fn save_favorites(&self, favorites: &FavoriteTables) -> Result<()> {
        save_json(&self.dir, FAVORITES_FILE, favorites)
    }
}
