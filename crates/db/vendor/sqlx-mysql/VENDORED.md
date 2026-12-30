# sqlx-mysql (vendored)

- **Upstream:** `sqlx-mysql` 0.9.1 from crates.io, unchanged except for the patch below. The licences are `LICENSE-APACHE` and `LICENSE-MIT`, as upstream ships them.
- **Used through:** `[patch.crates-io] sqlx-mysql = { path = "crates/db/vendor/sqlx-mysql" }` in the root `Cargo.toml`, with the same version and features as the registry copy.
- **Why:** the terminal shows MariaDB/MySQL warnings the way the mysql client does: it runs `SHOW WARNINGS` only when the statement's OK or EOF packet reports a warning count above 0. sqlx parses that count but never exposes it.
  - Without the count, `SHOW WARNINGS` repeats stale diagnostics: a statement that uses no tables does not clear the server's diagnostics area.
  - The project owner approved this patch (phase 6 terminal QA, bug 1).
- **Patch:** it adds `MySqlQueryResult::warnings()`, the packet's count. Every patched line carries a `// jnana` comment.
- **Patch 2 (module sweep):** it adds `MySqlTypeInfo::is_binary_string()` (`src/type_info.rs`): a string or BLOB column in the binary character set (63). The grid shows such values as hex (`0x41`), as the mysql client's `--binary-as-hex`, even when the bytes happen to be valid UTF-8; the column's BINARY flag alone cannot tell, since text with a `_bin` collation carries it too. The project owner approved patch 2 (5 Dec 2026): binary columns show as hex everywhere.
- **Patch 3 (several result sets):** `MySqlQueryResult::result_columns()` gives the columns of the result set a packet ended (`src/query_result.rs`, `src/connection/executor.rs`). A `CALL`'s or a compound statement's result set with no rows yields no row to read its columns from, and could not be told apart from the OK of a statement without a result set.
- **Patch 4 (data type check):** `MySqlTypeInfo::name()` (`src/type_info.rs`) calls a string or BLOB column `BINARY`, `VARBINARY` or `BLOB` only when `is_binary_string()` says so. It went by the BINARY flag, so `_bin` text was taken for bytes: a value reading `0x41` was written as the byte `A`, and found another row by that key. MariaDB's JSON (`utf8mb4_bin`) is `LONGTEXT` now.
- **Patch 5 (long first column):** the row loop (`src/connection/executor.rs`) takes a packet starting with `0xFE` for the end of the rows only when it is shorter than `0xFFFFFF` bytes, as the protocol says. A row whose first column is 16 MiB or more starts with the same byte: it ended the result with no rows. `wait_until_ready` (`src/connection/stream.rs`), which skips the rest of a result, takes the same closing packet: it wanted one under 9 bytes. Tested in `crates/db/tests/mysql_long_row.rs`.
- **Patch 6 (transaction status):** `MySqlConnection::in_transaction()` (`src/connection/mod.rs`) is public: the `SERVER_STATUS_IN_TRANS` bit of the last OK or EOF packet, Jnana's truth for whether a transaction is open. A statement that commits by itself and then fails has committed all the same, and only the next OK packet says so. `ping` (`src/connection/mod.rs`) keeps the status flags of its OK, as a statement's are kept (upstream throws them away): Jnana pings after every failure, so no `DO 0` is needed, which emptied the diagnostics the person reads next.
- **Upgrading sqlx:** re-apply the patch to the new `sqlx-mysql`, or drop this copy once upstream exposes the count.

```diff
--- a/src/connection/executor.rs
+++ b/src/connection/executor.rs
@@ -196,6 +196,7 @@
                     let done = MySqlQueryResult {
                         rows_affected,
                         last_insert_id: ok.last_insert_id,
+                        warnings: ok.warnings, // jnana
                     };
 
                     r#yield!(Either::Left(done));
@@ -225,20 +226,21 @@
                     let packet = self.inner.stream.recv_packet().await?;
 
                     if packet[0] == 0xfe {
-                        let (rows_affected, last_insert_id, status) = if packet.len() < 9 {
+                        let (rows_affected, last_insert_id, status, warnings) = if packet.len() < 9 { // jnana: + warnings
                             // EOF packet
                             let eof = packet.eof(self.inner.stream.capabilities)?;
-                            (0, 0, eof.status)
+                            (0, 0, eof.status, eof.warnings) // jnana: + warnings
                         } else {
                             // OK packet
                             let ok = packet.ok()?;
-                            (ok.affected_rows, ok.last_insert_id, ok.status)
+                            (ok.affected_rows, ok.last_insert_id, ok.status, ok.warnings) // jnana: + warnings
                         };
 
                         self.inner.status_flags = status;
                         r#yield!(Either::Left(MySqlQueryResult {
                             rows_affected,
                             last_insert_id,
+                            warnings, // jnana
                         }));
 
                         if status.contains(Status::SERVER_MORE_RESULTS_EXISTS) {
--- a/src/query_result.rs
+++ b/src/query_result.rs
@@ -4,6 +4,7 @@
 pub struct MySqlQueryResult {
     pub(super) rows_affected: u64,
     pub(super) last_insert_id: u64,
+    pub(super) warnings: u16, // jnana: the OK/EOF packet's warning count
 }
 
 impl MySqlQueryResult {
@@ -14,6 +15,12 @@
     pub fn rows_affected(&self) -> u64 {
         self.rows_affected
     }
+
+    // jnana: the warnings this statement raised (the OK or EOF packet's
+    // count), as the mysql client reads it before running SHOW WARNINGS.
+    pub fn warnings(&self) -> u16 {
+        self.warnings
+    }
 }
 
 impl Extend<MySqlQueryResult> for MySqlQueryResult {
@@ -21,6 +28,7 @@
         for elem in iter {
             self.rows_affected += elem.rows_affected;
             self.last_insert_id = elem.last_insert_id;
+            self.warnings = self.warnings.saturating_add(elem.warnings); // jnana
         }
     }
 }
```
