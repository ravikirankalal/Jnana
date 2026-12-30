# sqlx-postgres (vendored)

- **Upstream:** `sqlx-postgres` 0.9.1 from crates.io, unchanged except for the patch below. The licences are `LICENSE-APACHE` and `LICENSE-MIT`, as upstream ships them.
- **Used through:** `[patch.crates-io] sqlx-postgres = { path = "crates/db/vendor/sqlx-postgres" }` in the root `Cargo.toml`, with the same version and features as the registry copy.
- **Why:** the terminal prints server notices (`RAISE NOTICE`, `WARNING`, …) before a statement's result, as psql does. sqlx decodes each NoticeResponse but only logs it (target `sqlx::postgres::notice`); the notice never reaches the caller.
  - Phase 6 terminal QA, F10.
- **Patch:** the stream keeps the notices it receives (at most 1000 until they are taken), and `PgConnection::take_notices()` hands them over, oldest first, as `PgDatabaseError` values (severity, message, detail, hint, code). Logging is unchanged. Every patched line carries a `// jnana` comment.
- **Parameter status:** `PgConnection::parameter_status(name)` hands over what the server last reported (upstream keeps it private). Jnana reads `standard_conforming_strings` from it to read a statement as the server will.
- **Time zone:** upstream sends `TimeZone=UTC` at startup; Jnana leaves it out (`src/connection/establish.rs`, `// jnana`), so a session has the zone the server gives it, as psql's does. Jnana decodes no time with sqlx's `chrono` types; code that did would have to mind the zone.
- **Lints:** a path dependency gets no lint cap, so two upstream warnings with Jnana's feature set are allowed: `unused_imports` in `src/lib.rs`, `dead_code` on `PgNumeric::size_hint`.
- **Command tags and transaction status:** `PgConnection::take_command_tags()` and `server_transaction_status()`. A COMMIT of a failed transaction is answered with the tag `ROLLBACK` and no error, which upstream drops; Jnana reads it, and the `ReadyForQuery` status, to say what became of a transaction. Re-apply on upgrade: without it a rolled-back COMMIT reads as committed.
- **COPY in a query:** a `CopyInResponse` met by the executor is answered with `CopyFail` and read on (upstream ends the stream with a protocol error and leaves the server waiting for data); a `COPY … TO STDOUT`'s data is dropped. Jnana refuses both before sending; this is for one that gets past.
- **Upgrading sqlx:** re-apply the patch to the new `sqlx-postgres`, or drop this copy once upstream offers a notice handler.

```diff
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,7 @@
 //! **PostgreSQL** database driver.
+// jnana: a path dependency gets no lint cap; with our features upstream
+// imports `Json` unused (see also `PgNumeric::size_hint`).
+#![allow(unused_imports)] // jnana
 
 #[macro_use]
 extern crate sqlx_core;
--- a/src/types/numeric.rs
+++ b/src/types/numeric.rs
@@ -88,6 +88,7 @@
         (0..10_000).contains(&digit)
     }
 
+    #[allow(dead_code)] // jnana: unused with our features (no lint cap on a path crate)
     pub(crate) fn size_hint(decimal_digits: u64) -> usize {
         let mut size_hint = Saturating(decimal_digits);
--- a/src/connection/mod.rs
+++ b/src/connection/mod.rs
@@ -90,6 +90,13 @@
         self.inner.stream.server_version_num
     }
 
+    /// jnana: the notices (`RAISE NOTICE`, warnings) the server sent since
+    /// the last call, oldest first; each has its severity, message, detail
+    /// and hint.
+    pub fn take_notices(&mut self) -> Vec<crate::PgDatabaseError> { // jnana
+        std::mem::take(&mut self.inner.stream.notices) // jnana
+    } // jnana
+
     // will return when the connection is ready for another query
     pub(crate) async fn wait_until_ready(&mut self) -> Result<(), Error> {
         if !self.inner.stream.write_buffer_mut().is_empty() {
--- a/src/connection/stream.rs
+++ b/src/connection/stream.rs
@@ -37,7 +37,14 @@
     pub(crate) parameter_statuses: BTreeMap<String, String>,
 
     pub(crate) server_version_num: Option<u32>,
+
+    // jnana: the notices received since the last `take_notices`, oldest
+    // first, at most NOTICES_KEPT (the rest are dropped).
+    pub(crate) notices: Vec<PgDatabaseError>,
 }
+
+// jnana: how many notices a connection keeps until they are taken.
+pub(crate) const NOTICES_KEPT: usize = 1000;
 
 impl PgStream {
     pub(super) async fn connect(options: &PgConnectOptions) -> Result<Self, Error> {
@@ -62,6 +69,7 @@
             notifications: None,
             parameter_statuses: BTreeMap::default(),
             server_version_num: None,
+            notices: Vec::new(), // jnana
         })
     }
 
@@ -201,6 +209,10 @@
                         );
                     }
 
+                    if self.notices.len() < NOTICES_KEPT { // jnana
+                        self.notices.push(PgDatabaseError(notice)); // jnana
+                    } // jnana
+
                     continue;
                 }
 
```
