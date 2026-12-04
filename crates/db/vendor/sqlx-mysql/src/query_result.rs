use std::iter::{Extend, IntoIterator};

#[derive(Debug, Default)]
pub struct MySqlQueryResult {
    pub(super) rows_affected: u64,
    pub(super) last_insert_id: u64,
    pub(super) warnings: u16, // jnana: the OK/EOF packet's warning count
}

impl MySqlQueryResult {
    pub fn last_insert_id(&self) -> u64 {
        self.last_insert_id
    }

    pub fn rows_affected(&self) -> u64 {
        self.rows_affected
    }

    // jnana: the warnings this statement raised (the OK or EOF packet's
    // count), as the mysql client reads it before running SHOW WARNINGS.
    pub fn warnings(&self) -> u16 {
        self.warnings
    }
}

impl Extend<MySqlQueryResult> for MySqlQueryResult {
    fn extend<T: IntoIterator<Item = MySqlQueryResult>>(&mut self, iter: T) {
        for elem in iter {
            self.rows_affected += elem.rows_affected;
            self.last_insert_id = elem.last_insert_id;
            self.warnings = self.warnings.saturating_add(elem.warnings); // jnana
        }
    }
}
