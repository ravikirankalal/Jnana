# Phase 4: architecture rework

Phase 4 implements the architecture review in `docs/HLD-REVIEW.md` (findings R1–R6), one step at a time. When the phase ends, the HLD (`docs/HLD.html`) describes the target architecture, and the code matches it.

**The ownership rule this phase establishes:** the database layer owns every fact about a server or a session and publishes it. The UI owns only presentation and user intent. Nothing is polled except a countdown display.

## How the phase runs

> **Standing instruction (project owner, 4 Dec 2026):** until phase 4 is complete, take the recommended approach on every open question; drafted copy and mockups are auto-approved. Record each such choice in this file.

- **Batches (changed 3 Dec, project owner).** The remaining steps are grouped to cut builds, test runs and hand-offs:
  - **Batch A: steps 2 and 3** (policy gate, server-side safety, session epochs, explicit loss).
  - **Batch B: steps 4 and 5** (control lane, owned runs, metadata scheduling, a session per tab).
  - **Batch C: steps 6 and 7** (engine split, bound edits, split Connections, thin shell).
  - **QA phase** after batch C: every test (workspace suite, live PostgreSQL / MariaDB / Oracle, visual regression, app QA at 2x) runs together, and the fixes land in one QA branch.

  Each batch is one branch (`phase4/batch-A` …) and one pull request, built by **one agent across all crates**, in step order. The tickets stay as GitHub issues for the board; the batch agent updates them. Decisions and mockups for every batch are settled up front, in one round with the project owner.
- **Steps.** Steps run in order, because each one builds on the last.
- **Owners.** Owners are subagents, assigned by the path table below. The orchestrator (the lead session) does the following:
  - writes each step's contract before the step starts;
  - briefs each owner;
  - reviews what comes back;
  - runs the workspace tests;
  - updates the HLD and this tracker;
  - commits and opens the PR.
- **Follow-ups.** Fixes and changes to a ticket go back to the owner who built it.
- **Decisions.** Points that change product behaviour are listed per step. The orchestrator settles them with the project owner before that step's code starts.
- **UI.** Any new or changed UI is drawn as a mockup first (Claude Design canvas, Jnana's tokens). It is built only after the project owner approves it (CLAUDE.md).
- **Tracking.** The tracker at the end of this file is updated as each ticket changes state, in the same turn.
- **Merging.** The project owner decided on 3 Dec 2026 that each step's PR is squash-merged as soon as it meets the definition of done, without a separate go-ahead.

## Owners

| Owner | Paths | Phase 4 scope |
|---|---|---|
| **db-owner** | `crates/db/**` (incl. `vendor/oracle-rs`), `dev/**` | Session actor, events, policy gate, epochs, control lane, metadata scheduler, run handles, engine split |
| **shell-owner** | `crates/ui/**`, `crates/connections/**`, `crates/app/**`, `crates/scripts/**` | Event bridge, Connections projections and their split, status display, session and loss notices, navigation intents |
| **query-owner** | `crates/query/**`, `crates/activity/**` | Transactions projection, gate confirmations, run handles in tabs, sessions per tab, bound edits, Activity by cursor |
| **explorer-owner** | `crates/explorer/**`, `crates/app/src/palette.rs` | Schema invalidation by event, metadata scheduler adoption, generic catalog tree |
| **orchestrator** | `Cargo.toml`, `Cargo.lock`, `CLAUDE.md`, `docs/**`, `.claude/**` | Contracts, reviews, tests, HLD, tracker, git |

## Working rules for owners

1. Edit only the paths you own. If you need a change elsewhere, put it in your report.
2. Implement the step's contract. If the contract is wrong, say so and propose the change; don't work around it.
3. Builds and tests:
   - Run `nice cargo check -p <your crate> --offline -j 4` and targeted tests of your own crates (`nice cargo test -p <crate> --offline -j 4 -- <filter>`).
   - Write full output to the log file the orchestrator names.
   - Never `cargo clean`, and never change profiles or rustflags.
   - Don't run the `jnana-db` lib tests unfiltered: the keychain test takes ~10 min.
4. Live tests run only against the local Docker databases in `CLAUDE.md`, and only with `JNANA_LIVE_TESTS=1`. Never write to a shared or staging database.
5. Don't commit, branch or push. The orchestrator commits after review.
6. Tests come with the code: unit tests for logic, and headless UI tests (`crates/app/tests`) for UI behaviour. Timer logic takes an injected clock, so tests don't sleep.
7. Report in this shape:
   - what changed;
   - what is verified, and how (unit, headless, live, in the app);
   - what isn't done;
   - requests for other owners.

## Definition of done for a batch

- Every ticket in the batch is done and reviewed; the review rules of its steps hold (grep checks).
- `cargo check --workspace --all-targets` is clean (0 errors, 0 warnings). Tests are written with the code but run in the QA phase.
- The HLD sections the batch changes are updated, and this tracker is current.
- One PR per batch, squash-merged once its CI checks pass and review comments are triaged.

## Definition of done for the phase (QA phase)

### QA checklist carried from earlier work
- **Visual regression suite update (decided 4 Dec 2026 under the standing instruction):** the suite dates from 1 Dec (phase 2 layout) and its scenarios wait on catalog SQL log lines that batch C rewrote. As the last QA step: make scenario waits UI-based, re-record goldens for intended changes (checked against the approved mockups), add phase 4 scenarios (session segment and pickers, Review binds, Activity bound rows, lost strip, cancel unavailable). The `regression` workflow stays disabled until then.
- The `regression` workflow is disabled (owner, 3 Dec) until phase 4 is complete: re-enable it (`gh api -X PUT repos/ravikirankalal/Jnana/actions/workflows/regression.yml/enable`) and update the goldens in the QA phase.
- Step 1 review fixes (PR #59): run jnana-db `session::tests` and `sql::tests`, the oracle-rs piggyback test (`cargo test --manifest-path crates/db/vendor/oracle-rs/Cargo.toml`), app `tests/connections.rs::the_guards_answer_never_covers_a_transaction_opened_since`, and `live`.
- By hand (no automated test): a late failure of an old reconnect never marks the new session Failed; moving a tab during "Reconnect and run again" doesn't replay on the other database; runs are refused while a tab waits for reconnect.
- Headless explorer DDL-reload tests (need an explorer test hook).
- PR #62 review (d6203d8; list in PR comment 7403312282): Oracle live TSTZ binds with `TZH:TZM` and `TZR`, with and without fractional seconds; PostgreSQL live edit on a custom type in `public` with a `search_path` that omits `public`; headless stale `ActiveChanged` guard (delete the active profile with two connection tabs open); run `live_bound_edits` (wider fixtures), the staggered catalog debounce test, Oracle dialect tests, `batch_c` Activity badge, `statement_cell` with a quoted name holding "  -- ". Deferred: MySQL binary binds send 0x text (unchanged from literals); stale `bind_types` after outside DDL (fails safe).
- Batch C: run its unit, headless (`crates/app/tests/batch_c.rs`, SchemaCatalog DDL test in connections) and live tests (`live_bound_edits`); check PostgreSQL columns without a catalog type (`bind_type: None` binds as text with bare `$n`, likely fails for non-text columns); watch for test-setup timing regressions (profile saved in one `act`, session simulated in the next); goldens must be unchanged (group-sort, sidebar-row-menu, schema-menu, main-results, status-row); compare at 2x against ReviewBinds, ReviewLiteral, ReviewCopiedLight, ReviewBindError, ActivityBinds (note the CAST placeholders); by hand: explorer lost notice while reconnecting, share/join pickers drawn from the connections crate.
- PR #61 review (accepted/rejected list: PR comment 7401247103): run run.rs (refused registration, cancel retry), meta.rs slot waiters, inspect.rs VIRTUAL; live: lanes with exact session counts on all three engines, Oracle version ≥18 + ControlSession path, MariaDB CHECK clauses on two tables with same-named columns, PG PK with INCLUDE, Oracle explain in a non-default schema; Oracle break: set ORACLE_BREAK_VERIFIED=true in a test build and run `oracle_break_interrupts_sleep_and_session_stays_usable`; app: leave group when the open fails, close a tab while its session opens, disconnect while a guard dialog is up, reconnect a lost S2 while S1 holds a transaction. Deferred: cancel-by-pid can race into the next statement (needs per-statement tagging).
- Batch B: run all its unit, live and headless tests; the Oracle no-privilege live case needs `JNANA_ORACLE_NOPRIV=user/password`; flip `ORACLE_BREAK_VERIFIED` only if the break test passes; compare at 2x against Shell `sessions`, `joinPicker`, `sharePicker`, `noCancel` and SessionsSetting.
- PR #60 review: run the new gate (`WITH … UPDATE`), Run again (`StreamSummary.sent`) and status-Reconnect tests. Known gaps to decide in QA: a writable CTE without WHERE (`WITH x AS (DELETE FROM t RETURNING id) SELECT …`) is not confirmed; a SET rolled back inside a transaction is still offered in "not restored" after a reconnect (CodeRabbit 4791357516, deferred).

- QA round 1 (4 Dec, fixes 08892d8, 43cb9f8, 7173f5d on phase4/batch-C): MySQL executable comments `/*! … */` now reach the gate (a safety gap since batch B); Oracle `ALTER SESSION` no longer counts as committing DDL; table tabs fall back to `Engine::DEFAULT` when the profile is missing (a batch C regression); the remaining failures were stale tests or test support. Open after phase 4: opening the connection dialog at a section (Edit → Safety) doesn't scroll that section into view, because the kit Dialog has no scroll handle.

- QA rounds 2–4 (4 Dec; f926eb6, 3b90769, 8a42e1c, b6e464e; merged into phase4/qa at e715deb). Unit tests: db 219, connections 49, query 115, activity 2, app 124, all passing. Live: 23 of 23 pass against PostgreSQL 16, MariaDB 10.11 and Oracle 23 Free. Product fixes: the Activity one-line view keeps quoted text; a simulated test session never connects; the status bar shows the real commit mode; one shared approved Sessions hint; Review wraps long lines; Activity keeps bound values visible; the lane's early-stop cancel logs with the connection tracer; EXPLAIN ANALYZE of a read passes the re-check; MySQL stored programs split as one statement. Stale tests: explain is logged as Origin::User (batch A 2.1); a read-only write is a gate refusal. Not covered: the local Oracle user has no ALTER SYSTEM (granting it was declined here), so the Oracle control-session cancel and session-kill paths were skipped. Run them with `GRANT ALTER SYSTEM TO jnana`.

- QA round 5 (4 Dec; 1709faa, merged at 5c0b3d6): the Activity row menu opens on right-click (the table's cell selection had swallowed it), the inspector follows the connection in front, the join picker shows no session until you pick and Cancel leaves nothing open, a press hides a connection tab's tooltip, and the Oracle advice wraps as one sentence. Tests after the round 5 build: activity 2, connections 49, query 115, explorer 19, app 127, all passing. Visual regression (3a5d895): the harness profile is tagged Development, so launch skips the Production manual gate; all 17 old goldens were re-recorded for the phase 3–4 status bar; new scenarios cover sessions, review-binds, zz-activity-bound and lost. It has 52 shots and was green on two consecutive runs and again on the round 5 binary (420 s). Not covered: "cancel unavailable" on PostgreSQL can't be forced. Still checked only by hand: the tooltip fix.

- `cargo test --workspace --all-targets` passes; live tests pass against local PostgreSQL, MariaDB and Oracle; visual regression passes; the app is checked at 2x against the approved mockups.

## Steps

### Step 0: green baseline
The phase refactors the core, so the test suite must be trustworthy first.
- **0.1 (query-owner).** Fix the two failing headless tests in `crates/app/tests/grid.rs`, `find_in_results_counts_and_closes_with_escape` and `your_own_query_ends_edit_mode_and_asks_first_with_changes`, or fix the behaviour they catch. The orchestrator runs the full suite and records the baseline.

### Step 1: Session actor and event stream (R2)
Today, session and transaction state is spread across the database layer's upkeep loop, the Connections and Transactions models, and a 1 s poll. After this step it has one owner: the Session.
- **1.1 (db-owner).** A Session actor per connection. It owns:
  - the state machine: Idle, InTxn{txn_id, opened_at, deadline, writes}, Running{run_id}, Lost;
  - the auto-rollback timer, with an injected clock;
  - keep-alive.

  It accepts commands (run, commit{txn_id}, rollback{txn_id}). It publishes typed events: session state changed, transaction opened / committed / rolled back with a cause, DDL executed (from the statement's classification), and log appended{seq}. The state machine is a pure, unit-tested function.
- **1.2 (shell-owner).** One event bridge per connection on the UI thread.
  - Connections and `ConnState` become projections of the events.
  - The 1 s status poll goes, and so does the second consumer of session notices.
- **1.3 (query-owner).** The Transactions model becomes a projection of the transaction events.
  - Its own deadline logic goes; it keeps only a display timer for the countdown.
  - Commit and rollback send the `txn_id` they show.
- **1.4 (explorer-owner).** Schema invalidation comes from the DDL-executed event, not from scanning the Activity log.
- **1.5 (orchestrator).** Update HLD sections 5 (D2, D3), 6, 7 and 8.

The contract is written below, under *Contract: step 1*, before the step starts.

### Step 2: policy gate and server-side safety (R3)
- **2.1 (db-owner).** A policy gate inside the session's execute. It is a pure function from (profile mode, classification, session state) to Allow, NeedsConfirmation{reasons, token} or Refuse.
  - Every path goes through it, including Explain and Jnana's own statements that carry user text.
  - Statements that would switch off read-only mode are refused on read-only profiles.
  - Confirm-commit sessions run with autocommit off from connect: MySQL `autocommit=0`; PostgreSQL begins implicitly before any statement outside a transaction; on Oracle, nothing commits until asked.
  - The server's read-only mode is the primary control.
- **2.2 (query-owner).** Confirmations come from the gate's reasons and resubmit with its token. The UI-side checks for writes without WHERE and implicit commits go.
- **2.3 (shell-owner).** On an Oracle read-only profile, the connection dialog recommends a read-only database user (mockup first).
- **2.4 (orchestrator).** Update HLD sections D8 and 10.

### Step 3: session epochs and explicit loss (R4)
- **3.0 (orchestrator).** Mockups for:
  - the session-lost notice ("transaction N, K writes, rolled back by the server");
  - an outcome-unknown run;
  - user `SET`s not restored, with a replay action;
  - manual reconnect for production.
- **3.1 (db-owner).** Each session has an epoch, and a reconnect starts a new one.
  - Commands that depend on session state carry the epoch, and are refused across epochs.
  - A run in flight when the link drops ends as `OutcomeUnknown`.
  - Reconnect replays only Jnana's own setup. User `SET`s are tracked and reported as not restored.
  - A profile option makes reconnect manual.
  - A `SessionLost` event carries what was lost.
- **3.2 (shell-owner, query-owner).** Render the approved mockups: shell-owner owns the status and notice surfaces, query-owner owns the run outcome in the tab.
- **3.3 (orchestrator).** Update the HLD connection model (section 7) and D2.

### Step 4: control lane, owned runs and metadata scheduling (R5)
- **Decision first:** cancel on drop. A run is cancelled when its handle is dropped. Metadata calls drain rather than abort, because aborting a call midway can desync Oracle's single metadata session.
- **4.0 (orchestrator).** Mockup for "cancel unavailable" on a connection without the needed privilege.
- **4.1 (db-owner).** Cancel and run ownership:
  - **Control lane.** A control lane per connection that carries only cancel. On PostgreSQL and MySQL it is a dedicated session opened at connect. On Oracle, use the protocol break where the server supports it, and otherwise a dedicated control session.
  - **Cancel capability.** Detected at connect.
  - **Metadata channel.** The PostgreSQL/MySQL metadata pool shrinks to one session.
  - **Metadata scheduler.** Priorities, de-duplication, and latest-wins replacement.
  - **`RunHandle`.** Dropping it cancels the run, then drains.
- **4.2 (query-owner, explorer-owner).**
  - Tabs own their `RunHandle`, so closing a tab cancels its run.
  - The details panel and other metadata readers use the scheduler. Their own limits (one read at a time, passed-over tables) go.
- **4.3 (shell-owner).** Show the cancel capability, using the approved mockup.
- **4.4 (orchestrator).** Update HLD sections D1, D3, 6 and 7.

### Step 5: a session per tab (R1)
- **Decision first:** the default and the limit. The proposal: one session per tab on confirm-commit connections, a per-profile maximum, and an opt-in shared group.
- **5.0 (orchestrator).** Mockups for the session count, a tab group sharing a session, and the per-profile setting.
- **5.1 (db-owner).** A connection spawns Session actors up to the profile's limit. Each session has its own transaction, epoch and events.
- **5.2 (query-owner).** A tab attaches to a session. Transactions and pending commits are per session.
- **5.3 (shell-owner).** Status per session, shared groups, and the profile setting.
- **5.4 (orchestrator).** Update HLD sections D3, 7 and 8.

### Step 6: engine split and bound edits (R6)
- **Decision first:** bind variables for generated edits. This reverses D6. Transparency is kept by showing the SQL with its bound values, plus a literal preview for copying.
- **6.1 (db-owner).** Split each engine into four parts:
  - **Dialect:** splitting, classification, implicit commits, literal rendering for display.
  - **Catalog:** introspection into a generic tree whose levels the engine declares.
  - **SessionDriver:** execute, stream, cancel strategy.
  - **Capabilities:** the descriptor the gate and the UI read.

  Engine knowledge leaves the UI crates.
- **6.2 (db-owner, query-owner).** Generated edits run with binds. Review and the log show the SQL, the bound values and a literal preview.
- **6.3 (explorer-owner).** The schema tree is built from the catalog's declared levels.
- **6.4 (orchestrator).** Update HLD sections 4, D6 and 12.

### Step 7: split Connections, thin the shell (R6)
- **7.1 (shell-owner).** Split Connections into four parts:
  - ProfileStore;
  - ConnectionRegistry (a projection);
  - SchemaCatalog per connection (versioned, invalidated by DDL events);
  - StatementLog (a ring read by sequence number).
- **7.2 (query-owner).** Activity reads the log by cursor. Query no longer depends on Activity.
- **7.3 (shell-owner).** The shell only composes and navigates, with typed intents (open table, show details, go to tab).
- **7.4 (orchestrator).** Final HLD update. Retire `docs/HLD-REVIEW.md` findings as done.

## Contract: step 1

**Today.** Session and transaction state is decided in several places at once:
- the database layer's `Connection` keeps `alive`, `status`, `in_txn`, `txn` and `busy`, and its notices;
- the upkeep loop sends the automatic ROLLBACK;
- Connections keeps its own `lost` and `reconnecting` sets;
- `ConnState` merges all of these;
- Transactions builds pending commits from tab output, and its 1 s ticker can send a second automatic ROLLBACK;
- the workspace polls every second, and session notices have two consumers that race;
- the explorer finds DDL by scanning the Activity log.

The `revision` watch channel exists, but nothing uses it.

**After step 1.** The Session in the database layer is the only writer of session state, and it publishes every change as an event. The UI keeps only projections built from those events, plus presentation state (which tab made which write).

### `jnana-db` (db-owner, 1.1)

```rust
// crates/db/src/session.rs (new)
pub struct TxnId(u64);                 // unique per Connection, never reused
pub struct RunId(u64);

pub enum Link { Connected, Reconnecting, Lost, Closed }

pub struct TxnInfo {
    pub id: TxnId,
    pub opened_by: TxnOrigin,          // Confirming (Jnana's auto-BEGIN) | User (their BEGIN) | Implicit (Oracle DML)
    pub opened_at: Instant,
    pub last_activity: Instant,
    pub deadline: Option<Instant>,     // auto-rollback time; None when the profile has none
    pub writes: Vec<String>,           // statements that changed data, in order
    pub rows_changed: u64,
}

pub struct SessionSnapshot {           // complete state; cheap to clone
    pub rev: u64,                      // +1 on every change
    pub link: Link,
    pub txn: Option<TxnInfo>,
    pub running: Option<RunId>,
    pub latency: Option<Duration>,
}

pub enum RollbackCause { User, Timeout, Server, SessionLost, Failed /* apply_edits failure */ }

pub enum SessionEvent {
    State(SessionSnapshot),                       // after every change; always first on a new stream
    TxnOpened(TxnId),
    TxnCommitted(TxnId),
    TxnRolledBack { txn: TxnId, cause: RollbackCause, statements: usize, rows_changed: u64 },
    DdlExecuted { statement: String },            // user DDL that succeeded, from its classification at execution
    LogAppended { seq: u64 },                     // a statement of this connection entered the ActivityLog
    Reconnected { statement: Option<String>, lost_txn: Option<TxnId> },
    ReconnectFailed { message: String },
}

pub trait Clock: Send + Sync { fn now(&self) -> Instant; }   // SystemClock; ManualClock under cfg(test)/test-support
```

- **Pure core.**
  - `SessionCore::apply(&mut self, input: Input, now: Instant, policy: &TxnPolicy) -> Vec<Output>` is the only code that changes session state. `Output` is an event to publish, or an action to run, such as `Rollback { txn, cause: Timeout }`.
  - Inputs cover: statement started and finished (class, transaction effect, rows, ok/err), ping result, tick, link lost, reconnected, reconnect failed, commit and rollback finished, close.
  - Unit tests cover the whole state machine with a manual clock. They need no server and no sleeps.
- **`Session`.**
  - `Session` is owned by `Connection`; there is one per connection in this step.
  - It holds the core behind one lock, runs the upkeep task (tick, keep-alive, auto-rollback), and fans out events.
  - The `alive`, `status`, `in_txn`, `txn`, `busy` and `notices` fields of `Connection` and the `revision` watch go away. Their meaning moves into the core.
- **Subscribing.**
  - `Connection::events(&self) -> SessionEvents`. This is a per-subscriber unbounded stream (tokio `mpsc`), usable from any executor, whose first item is `State(snapshot)`. A subscriber that falls behind loses nothing.
  - `Connection::snapshot(&self) -> SessionSnapshot` is for synchronous reads.
- **Commands.**
  - `commit(&self, txn: TxnId)` and `rollback(&self, txn: TxnId)` return `Err(TxnGone)` when `txn` is no longer the open transaction, and send nothing.
  - The user's own COMMIT or ROLLBACK typed in the editor still goes through `exec`, and the core sees it.
- **Single writer.**
  - The automatic rollback is sent only by the Session.
  - `apply_edits`, `check_alive`, `recover` and `reconnect_staged` report to the core rather than writing flags.
- **Removed or replaced public API:**
  - `take_notices` and `SessionNotice` are replaced by events.
  - `subscribe` is replaced by `events`.
  - `is_alive`, `in_transaction`, `auto_rollback_in`, `status` and `latency` become reads of `snapshot()`, kept for now as thin wrappers.
  - `pending_commit` goes away.
- **Tests.**
  - Core unit tests cover:
    - opening, committing and rolling back for each engine's transaction effects;
    - auto-rollback at the deadline, exactly once;
    - a stale `TxnId` being refused;
    - a lost link during a transaction ending in `TxnRolledBack{SessionLost}`;
    - an `apply_edits` failure.
  - Live tests against local PostgreSQL, MariaDB and Oracle cover the event sequence of a run, a commit and an auto-rollback.

### `jnana-connections`, `jnana-app` (shell-owner, 1.2)
- **Event bridge.** For each connection it opens, Connections starts one GPUI task that reads `events()`. The task ends when the stream does.
- **The projection.** It keeps `SessionSnapshot` per connection. The `lost` and `reconnecting` sets go, and `status` and `is_lost` read the snapshot.
- **Events it emits:**
  - `StatusChanged(id)` when `link`, `running` or `latency` change;
  - `TxnChanged(id)` on any change to the transaction;
  - `DdlExecuted(id)`;
  - `ActivityChanged`, on `LogAppended`, coalesced to at most one per frame;
  - `SessionNotice(id, …)`, for Reconnected and ReconnectFailed.
- **`ConnState`.** Derived only from the projection. `session::state_of` stops reading `Connection` directly.
- **Polling removed.** The workspace's 1 s session poll and its `take_notices` go. `SessionWatch` updates on `StatusChanged`.
- **Status bar.** The status bar's transaction state and latency read the projection.
- **Routing notices.** The workspace sends a `SessionNotice` to the tab that last ran on that connection, or to its front tab if there is none.
- **`notify_activity`.** It stays as a no-op for now, so other crates still compile. Each owner removes their own calls in their ticket.

### `jnana-query` (query-owner, 1.3)
- **What the projection holds.** Transactions keeps, per connection, the `TxnInfo` from `TxnChanged` and the transaction events. It also keeps presentation state that only the UI knows: which tab and which result rows each write came from.
- **The ticker.** It only repaints the countdown while something is pending. It never sends a ROLLBACK and never reads `Connection`.
- **Commit and rollback** call `commit(txn_id)` / `rollback(txn_id)` with the id on screen. `TxnGone` shows "This transaction already ended" and refreshes.
- **`after_run`.** It stops calling `take_notices` and reading `in_transaction()`; notices arrive as `SessionNotice`.
- **Reconnect.** The direct `conn.reconnect()` in `tab.rs` goes through `Connections::reconnect`.
- **Cleanup.** Remove this crate's `notify_activity` calls.

### `jnana-explorer` (explorer-owner, 1.4)
- **DDL.** `check_for_ddl` and `activity_seen` go. On `DdlExecuted(id)`, the active connection reloads after the existing 300 ms delay, and other connections are marked stale.
- **Lost and reconnect.** Handling reads the projection on `StatusChanged`.
- **Cleanup.** Remove this crate's `notify_activity` calls.

### As built (1.1), read this before 1.2 to 1.4

API differences from the contract above, accepted by the orchestrator:
1. `TxnInfo.writes` is a `Writes` (append-only shared list, O(1) clone): `len()`, `is_empty()`, `get(i)`, `to_vec()`.
2. `commit(txn)` / `rollback(txn)` return `Result<(), TxnError>`, `TxnError::{Gone, Failed(String)}`. Gone's `Display` is "This transaction already ended". A second end while one is in flight is also Gone.
3. `Reconnected` / `ReconnectFailed` are published only for Jnana's own recovery after a loss. A user Reconnect publishes `State` (plus `TxnRolledBack{SessionLost}` if it dropped an open transaction).
4. `close()` with an open transaction publishes `TxnRolledBack{SessionLost}`.
5. `RunId` is per statement; `running` is set only while a statement runs.
6. `RollbackCause::Server` is emitted for a MySQL deadlock and for a failed COMMIT the server rolled back (PostgreSQL always, Oracle ORA-02091) — review fix b7db31c.
7. `DdlExecuted` for DDL inside a transaction is sent after `TxnCommitted` and dropped on rollback or loss; DDL outside a transaction is announced at once. `COMMIT/ROLLBACK AND CHAIN` and MySQL `BEGIN` inside a transaction end the old transaction and open a new id. Results from a replaced backend (manual Reconnect) are ignored by epoch.

Also: `conn.events()` returns `SessionEvents` (`recv().await`, `try_recv()`, `impl futures::Stream`); `TxnInfo::remaining(now)`; `ManualClock` under the `test-support` feature; `SessionStatus` is an alias of `Link`. `is_alive`, `in_transaction`, `status`, `latency`, `auto_rollback_in` remain as thin wrappers over `snapshot()` but UI crates must not use them (review rule).

Compile-only shims left for the owners (marked TODO):
- `crates/query/src/tab/session_ui.rs`: local `SessionNotice` stand-in; `after_run` uses an empty notice list (TODO(1.3)).
- `crates/query/src/txn.rs`: `finish` and the window-level commit/rollback helper end whatever is open via `snapshot().txn`; the UI countdown no longer sends ROLLBACK (TODO(1.3)).
- `crates/app/src/workspace.rs`, `poll_sessions`: the `take_notices` loop is removed (TODO(1.2)). Until 1.2/1.3, a lost session ends in query's own reconnect path (`awaiting_reconnect`) instead of the "Reconnected" notice.

### Order and review
1. 1.1 lands first.
2. 1.2, 1.3 and 1.4 then run in parallel against it.
3. The orchestrator checks the result against the code map in the review notes:
   - no UI crate reads `in_transaction`, `is_alive`, `status` or `auto_rollback_in`;
   - `take_notices` is gone;
   - exactly one place sends an automatic ROLLBACK.

## Contract: batch A (steps 2 and 3)

**Today (phase4/step-1).**

*Safety (R3)*
- **Read-only.** `Connection::exec` (`crates/db/src/lib.rs`) refuses `safety::classify(..).writes()`, but only for `Origin::User`.
  - `explain` runs the user's text as `Origin::Internal`, so the check skips it.
  - Oracle `explain` sends `EXPLAIN PLAN … FOR {stmt}` straight to `OraBackend::explain` on the metadata session, without going through `exec`.
- **Server read-only.** `safety::setup_statements` sets server read-only on PostgreSQL (`SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY`) and MySQL (`SET SESSION TRANSACTION READ ONLY`).
  - The profile's `session_sql` runs after these, so it can switch read-only off.
  - Nothing checks the result, and a user statement can switch it off too: `SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE`, `SELECT set_config('default_transaction_read_only','off',false)`, `RESET ALL`, `DISCARD ALL`, `SET SESSION TRANSACTION READ WRITE`, `SET @@session.transaction_read_only=0`.
- **Confirm commits.** `begin_if_confirming` sends one Internal `BEGIN` per run, and only when the classifier finds a write somewhere in the script. That makes `TxnOrigin::Confirming`. Oracle is skipped.
  - So a write the classifier misses runs in autocommit and commits at once: `SELECT f()`, a function inside `SET @x = (SELECT f())`, or MySQL `/*!50000 DELETE FROM t */`, which `classify` reads as the empty `Session` class.
  - On Oracle, `txn_effect("BEGIN … END;")` is `None`, so a PL/SQL block or `CALL` that writes leaves a server transaction the Session does not know about: no `TxnOpened`, no auto-rollback.
- **The UI decides confirmations.** In `crates/query/src/tab.rs`, `start_checked`:
  - calls `logic::unbounded_write`, gated by `AppPrefs::is_confirm_unsafe_dml`;
  - then `implicit_commit_check` / `txn::implicit_commit` (engine rules duplicated from `safety::implicit_commit`);
  - `explain_checked` has its own verb list and the "Run {verb} to measure its plan?" dialog.
- **Bypassing it.** Nothing stops another caller (`table_query.rs` paging, `SELECT COUNT(*) FROM ({stmt}) jnana_rows`, a future import or script runner) from skipping these checks.

*Loss (R4)*
- **Silent recovery.** `Connection::recover` reconnects silently on the next use, and the message always says "Your last statement did not run". That is false for a statement that was in flight when the link dropped.
- **No session identity.** Nothing identifies which session a `TxnId` or a pending question belongs to.
- **Session state disappears.** User `SET`s, `USE`, `ALTER SESSION`, `SET ROLE` and temporary tables vanish without a word.
- **No manual option.** Reconnect is always automatic.

**After batch A.**
- **One gate.** Every statement whose text comes from the user passes one pure policy gate inside `jnana-db` before anything is sent. The UI only shows the gate's reasons and resubmits with its token.
- **Server-side safety.**
  - The server's read-only mode is set last at connect and checked afterwards.
  - Confirm-commit sessions never autocommit a statement Jnana did not classify as harmless.
  - Reads on PostgreSQL and MySQL confirm-commit sessions run inside a server read-only transaction, so a misclassified write fails on the server instead of committing.
- **Epochs.** Each session has an epoch, and a loss is an explicit `SessionLost` event saying what was lost.
- **In-flight runs.** A run that was in flight at the drop ends as `OutcomeUnknown`.
- **What reconnect restores.** It replays only Jnana's setup. The user's own session settings are reported as not restored, with a replay command.
- **Manual reconnect.** A profile can make reconnect manual.

---

### `jnana-db`

#### 1. The gate (new `crates/db/src/gate.rs`, `pub mod gate`)

```rust
/// What the profile asks for (from ConnectionProfile; pure data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub read_only: bool,
    pub confirm_commits: bool,      // ConnectionProfile::confirms_commits(): flag || Production
    pub production: bool,
}
impl Mode { pub fn of(p: &ConnectionProfile) -> Self; }

/// App-level preferences the gate applies (process-wide, set by the shell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatePrefs { pub confirm_unbounded_writes: bool }
pub fn set_prefs(p: GatePrefs);     // ArcSwap/atomic; default = Preferences::default()
pub fn prefs() -> GatePrefs;

/// Where the text came from. Logging keeps using `Origin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Typed,                 // the editor (run, run statement, run script, Run again)
    Generated,             // Jnana SQL built from user input: table query, paging, COUNT(*) wrap,
                           // grid edits, schema switch, replay of user settings
    Explain { analyze: bool },
    Setup,                 // the profile's session SQL at connect / reconnect
    Internal,              // fixed Jnana SQL only (guards, schema reads, ping): never gated
}

/// The session as the gate sees it (from SessionCore; pure data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateState { pub epoch: Epoch, pub txn: Option<TxnId> }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {                                   // NeedsConfirmation, in this order
    UnboundedWrite { verb: String, table: Option<String> },   // UPDATE/DELETE without top-level WHERE; only if prefs say so
    ImplicitCommit { verb: String, engine: Engine },           // DDL / LOCK TABLES that commits at once (MySQL, Oracle) on confirm-commit
    AnalyzeRuns { verb: String },                              // Explain analyze of a statement that is not a plain read
    OutsideTransaction { verb: String },                       // PG statement that cannot run in a transaction block, on confirm-commit (decision D3)
    MayCommitItself { verb: String },                          // CALL / PL/SQL block on confirm-commit MySQL/Oracle (decision D2)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefuseReason {
    ReadOnly,              // writes / DDL on a read-only profile (existing copy: safety::read_only_message)
    ReadOnlySwitch,        // would turn the server's read-only mode off (read-only profile)
    AutocommitSwitch,      // would turn autocommit on (MySQL confirm-commit)
    AnalyzeNeedsTxn,       // Explain analyze of a write outside a transaction, without confirm-commit (existing copy)
    AnalyzeUnavailable,    // Oracle analyze (existing copy)
    SessionReplaced { expected: Epoch, current: Epoch },   // step 3, see 3
    SessionLost,           // manual-reconnect profile whose session is lost (step 3)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal { pub reason: RefuseReason, pub statement: String, pub message: String }  // Display = message

/// How exec wraps one statement (pure; recomputed per statement at exec time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    None,          // run as is (already in a transaction; Session/Transaction class; not confirm-commit)
    ReadTxn,       // PG `BEGIN READ ONLY` / MySQL `START TRANSACTION READ ONLY` … then `ROLLBACK`
    Begin,         // PG `BEGIN` / MySQL `START TRANSACTION` → TxnOrigin::Confirming, waits for Commit
    Bare,          // PG OutsideTransaction, after confirmation
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Confirm(Vec<Reason>),                // pure form; Connection turns it into NeedsConfirmation{reasons, token}
    Refuse(Refusal),
}

/// The pure gate: the whole run, before anything is sent. Folds the transaction
/// state through the statements with `TxnStep::of`, so `BEGIN; ALTER …` on MySQL is seen.
pub fn evaluate(mode: Mode, engine: Engine, prefs: GatePrefs, state: GateState,
                source: Source, statements: &[String], connection_name: &str) -> Verdict;

/// The wrap for one statement now (pure).
pub fn guard(mode: Mode, engine: Engine, class: StatementClass, in_txn: bool, confirmed_bare: bool) -> Guard;

/// Whether `stmt` would switch off read-only / switch on autocommit (pure, lexical, per engine).
pub fn switches_read_only_off(stmt: &str, engine: Engine) -> bool;
pub fn switches_autocommit_on(stmt: &str, engine: Engine) -> bool;
```

**Rules.**
- **Source `Internal`.** Always `Allow`.
  - Review rule: Internal text is a `&'static str`, or is built only from `sql::quote_ident` / `quote_literal` of names Jnana read from the server.
  - `set_current_schema` moves to `Generated`.
- **Order of checks.**
  1. Refusals over the whole script. The first one wins, and nothing runs.
  2. Then every reason over the whole script, de-duplicated by kind, in the order of the `Reason` enum.
- **Read-only.**
  - `class.writes()` → `Refuse(ReadOnly)` for `Typed`, `Generated` and `Explain{analyze:true}`.
  - Plain `Explain{analyze:false}` is allowed.
  - `switches_read_only_off` → `Refuse(ReadOnlySwitch)` for every source except Internal, including `Setup`.
  - PostgreSQL patterns:
    - `SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE`;
    - `SET [SESSION|LOCAL] default_transaction_read_only|transaction_read_only TO|= off|false|0`;
    - `RESET default_transaction_read_only|transaction_read_only|ALL`;
    - `DISCARD ALL`;
    - `BEGIN|START TRANSACTION … READ WRITE`;
    - `SET TRANSACTION READ WRITE`;
    - any `set_config(` whose first argument names one of the two settings.
  - MySQL patterns:
    - `SET [SESSION|GLOBAL] TRANSACTION READ WRITE`;
    - `SET [@@session.|@@|SESSION ]transaction_read_only|tx_read_only = 0|OFF`;
    - `START TRANSACTION READ WRITE`.
  - Oracle: `SET TRANSACTION READ WRITE`, only if decision D5 adopts the Oracle read guard.
- **Confirm-commit.** On MySQL, `switches_autocommit_on` → `Refuse(AutocommitSwitch)` (`SET [SESSION ]autocommit|@@autocommit|@@session.autocommit = 1|ON`).
- **Unbounded writes.** The `UnboundedWrite` rule moves here from `crates/query/src/logic.rs` (`unbounded_write`, with its tests). It applies to `Typed` only, and only when `prefs().confirm_unbounded_writes`.
- **Implicit commits.** `ImplicitCommit` uses `safety::implicit_commit` on confirm-commit profiles, for `Typed` and `Generated`. The verb text moves from `txn::implicit_commit` ("ALTER TABLE", "CREATE VIEW", "TRUNCATE TABLE"…). The engine is carried in the reason, so the UI can keep `implicit_commit_title` unchanged.
- **Explain analyze.**
  - `AnalyzeRuns` applies when the statement is not `plan::is_read_only`. It replaces the verb list in `explain_checked`.
  - Outside a transaction on a profile without confirm-commit → `Refuse(AnalyzeNeedsTxn)`, with today's copy from `Connection::explain`.
  - On confirm-commit, `Guard::Begin` wraps it, so confirming is enough.
  - Oracle analyze → `Refuse(AnalyzeUnavailable)`.
- **Classifier fixes in `safety.rs`.** The gate relies on these.
  - MySQL `/*! … */` executable comments are classified by their content. A statement made only of an executable comment is classified as what it contains.
  - A statement whose words cannot be read is never `Read` or `Session`: it defaults to `Write`.
  - On Oracle, `CALL` and `BEGIN`/`DECLARE` blocks stay `Write`.

**Token and resubmission.**

```rust
pub struct ConfirmToken(u64);           // not Clone, not Copy; consumed by value
pub struct Confirmation { pub reasons: Vec<Reason>, pub token: ConfirmToken }

pub enum Gated<T> { Ran(T), NeedsConfirmation(Confirmation), Refused(Refusal) }
```

- **Where tokens live.** `Session` keeps the issued tokens: `HashMap<u64, Issued>`, where `Issued { script_hash, source, reasons, epoch, txn, expires }`.
  - `script_hash` is a 64-bit SipHash of the exact script text, byte for byte.
  - The id is random (`rand`/uuid low bits), so a token cannot be guessed.
  - Tokens expire `CONFIRM_TTL = 120 s` after issue, on the session `Clock`, so they can be tested with `ManualClock`.
  - Each connection holds at most 8 tokens, dropping the oldest.
- **What a token is valid for.**
  - It is valid only for the same `script_hash` and `source`, the same `epoch`, the same `txn` (`Option<TxnId>`), and before `expires`.
  - It covers exactly the reasons it was issued for. If evaluating the run again finds a reason the token does not cover, the result is a new `NeedsConfirmation`.
  - It is consumed whenever it is presented, valid or not. An invalid token simply leads to a fresh evaluation.
- **Activity.** Asking sends and logs nothing. Using a token logs one Internal entry before the run, `-- confirmed: <reason kinds>`. This is the audit trail, in the same pattern as D5.
- **Refusals.** Each refused statement is logged once as `Origin::User` with `Err(message)`, as today's read-only refusal is.

#### 2. Execute paths: every path goes through the gate

New signatures. The UI-facing ones gain `token`; nothing else changes shape.

```rust
pub async fn run_streaming(&self, script: &str, row_limit: usize, req: RunRequest,
                           tx: mpsc::Sender<StreamEvent>) -> Gated<()>;
pub async fn run_streaming_unrecorded(…same…) -> Gated<()>;        // Source::Generated
pub async fn run_script(&self, script: &str, row_limit: usize, req: RunRequest) -> Gated<Vec<StatementResult>>;
pub async fn run_script_unrecorded(…) -> Gated<Vec<StatementResult>>;   // Source::Generated
pub async fn run_statement_at(&self, src: &str, cursor: usize, row_limit: usize, req: RunRequest)
    -> Gated<Option<(Range<usize>, StatementResult)>>;
pub async fn explain(&self, sql: &str, analyze: bool, req: RunRequest) -> Result<Gated<Plan>>;
pub async fn apply_edits(…) -> Result<AppliedEdits>;   // Source::Generated; a Refusal is the error (downcast to gate::Refusal)
pub async fn set_current_schema(&self, schema: &str) -> Result<()>;      // Source::Generated, Allow except across epochs

#[derive(Default)]
pub struct RunRequest { pub token: Option<ConfirmToken>, pub expect_epoch: Option<Epoch> }
```

- **One private entry.** All of these go through `async fn gated_run(&self, source, statements, req) -> Result<(), GateStop>`. It reads `GateState` from the core, calls `gate::evaluate`, checks or issues the token, and only then sends.
- **What `exec` does per statement.**
  1. It re-checks refusals, as defence in depth. The session state can change between the preflight and the statement.
  2. It computes `gate::guard(..)`.
  3. It sends the guard statements as `Origin::Internal`, reported to the core with their own `Purpose`.
- **What goes.** `begin_if_confirming` and `Connection::implicit_commits` are deleted. `safety::implicit_commits` becomes `pub(crate)`.
- **Oracle explain.** It goes through `gated_run` before `OraBackend::explain`.
- **Session setup.** `run_setup` passes `session_sql` through `gate::evaluate(Source::Setup)`. A `ReadOnlySwitch` or `AutocommitSwitch` there fails the connect at `Stage::Open` with a `ConnectError` that names the statement.
- **Backend `execute` call sites.** These are the only places allowed to call a backend's `execute`:
  - `exec`, for user and guarded statements;
  - `session_row`, for Internal reads;
  - `run_setup`.

#### 3. Server-side safety at connect, and the guards

`safety::setup_statements` keeps its order for engine settings, then the profile's session SQL, then **the safety statements last**:

| Engine | Read-only profile | Confirm-commit profile | Checked after setup (connect and every reconnect) |
|---|---|---|---|
| PostgreSQL | `SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY` | nothing server-side: `Guard::Begin` for writes, `Guard::ReadTxn` for reads, outside a transaction | `SHOW default_transaction_read_only` = `on` |
| MySQL / MariaDB | `SET SESSION TRANSACTION READ ONLY` | `SET SESSION autocommit = 0`, plus the same guards | `SELECT @@session.transaction_read_only` (MySQL 8, MariaDB ≥ 11.1) or `@@session.tx_read_only` (older MariaDB); `SELECT @@session.autocommit` = 0 |
| Oracle | none possible per session: the lexical check only, plus 2.3's recommendation (decision D5: optional per-statement `SET TRANSACTION READ ONLY`) | the driver never autocommits (`ExecuteOptions::auto_commit` is false); see the Oracle transaction rule below | nothing |

- **Failed check.** If the check fails, the connect fails at `Stage::Open`. Copy: "The session setup failed." with detail "Read-only mode could not be turned on." or "Autocommit could not be turned off.", plus the server's answer.
- **Re-checking.** On read-only and MySQL confirm-commit profiles, the same check runs again after every successful user statement of class `Session` or `Transaction`.
  - A drift is restored by re-running the safety statement, logged as Internal.
  - The run then gets a `Refusal` message on that statement: "The server's read-only mode was turned off by this statement and has been turned back on." That copy needs the project owner's approval (decision D7).
- **Guards in detail.**
  - `ReadTxn` sends `BEGIN READ ONLY` / `START TRANSACTION READ ONLY`, then the statement, then `ROLLBACK`.
    - These are reported to the core as `Purpose::Guard`. The core moves `in_flight` and `last_used` only: no `TxnOpened` and no `TxnInfo`.
    - The PostgreSQL backend's `in_txn` stays `false` for a `ReadTxn`, so a fetch that stops early may cancel.
    - A failed closing `ROLLBACK` is treated like any failed statement: ping, then loss.
  - `Begin` sends the Internal `BEGIN` exactly as today. It yields `TxnOrigin::Confirming`.
  - `Guard::None` applies inside an open transaction, and to `Session`/`Transaction` class statements. A PostgreSQL `SET` inside a guard transaction would be undone by the `ROLLBACK`, so those are not wrapped.
- **Oracle transaction rule (core).** On Oracle, a successful statement of class `Write` opens a transaction as `TxnOrigin::Implicit` when none is open. This covers PL/SQL blocks, `CALL` and unknown statements. Change `TxnStep::of` or the core's `finished` (`crates/db/src/session.rs`), with tests.
- **MySQL with autocommit off.** `txn_effect` for MySQL confirm-commit treats a successful `Write` outside a known transaction as `Opens` (Implicit). This covers a write that ran unguarded through a `SET … (SELECT f())`.
  - `sql::txn_effect` takes `autocommit_off: bool`, or `TxnStep::of` takes `Mode`.
  - Where the driver reports it, the backend reports the server's own transaction status after each statement, and the core reconciles. Sources: PostgreSQL's ReadyForQuery status, MySQL's `SERVER_STATUS_IN_TRANS`.
  - If sqlx does not expose it, the owner says so in the report and keeps the conservative rule.
- **Closing on Oracle.** `close()` with an open transaction sends `ROLLBACK` first, logged as Internal, before logoff, on every engine. This holds unless the live test in Tests shows Oracle rolls back on logoff by itself.

#### 4. Epochs and explicit loss (step 3)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(u64);                  // 1 at connect; +1 on every Reconnected (user's or Jnana's)

// SessionSnapshot gains:   pub epoch: Epoch,
//                          pub not_restored: Vec<String>,   // user settings lost at the last reconnect, until replayed or dismissed
// TxnInfo gains:           pub epoch: Epoch,

pub struct LostTxn { pub id: TxnId, pub statements: usize, pub rows_changed: u64, pub writes: Writes }

pub enum InFlight {                     // the statement running when the link dropped
    Unknown { statement: String },                       // autocommit, or the COMMIT itself: may or may not have taken effect
    RolledBack { statement: String, txn: TxnId },        // inside an open transaction (not its COMMIT): undone with it
}

// SessionEvent changes:
SessionLost { epoch: Epoch, txn: Option<LostTxn>, in_flight: Option<InFlight>,
              settings: Vec<String>, temp_objects: Vec<String> },   // published once, when the loss is found
Reconnected { epoch: Epoch, not_restored: Vec<String> },             // replaces Reconnected{statement, lost_txn}; for every reconnect
ReconnectFailed { message: String },                                  // unchanged
```

- **Events around a loss.**
  - `TxnRolledBack { cause: SessionLost }` is still published for the transaction, and it comes before `SessionLost`.
  - `Reconnected` is now published for the user's own Reconnect too, which changes As built (1.1) item 3. It carries the new epoch.
- **What the core tracks while connected.**
  - `settings`: successful user statements of class `Session`, kept in order, with an exact duplicate replacing the earlier copy. Examples: `SET …`, `USE …`, `ALTER SESSION …`, `SET ROLE …`, `RESET …`.
  - `temp_objects`: `CREATE TEMP|TEMPORARY TABLE` statements.
  - Jnana's own setup is not tracked. The list is reset to empty on every new epoch.
- **OutcomeUnknown.** `StreamOutcome` and `Outcome` gain `Unknown(String)`, and `ErrorKind` gains `OutcomeUnknown`.
  - `exec` returns `Unknown` when a statement was sent and the link was found dead after it: the failure path's `check_alive` is false. It reports `InFlight` to the core through `Input::LinkLost { in_flight }`.
  - The `InFlight::RolledBack` case applies only when the statement ran in an open transaction and was not the one ending it.
  - `ErrorKind::SessionLost` keeps its meaning: nothing was sent, because the session was already lost before.
  - The message text for each case comes from the 3.0 mockups. Until then, the db layer returns the facts, and the copy is the UI's.
- **Epoch checks (commands that depend on session state).**
  - **Commit and rollback.** `commit(txn)` / `rollback(txn)` on a `txn` that the session lost return `TxnError::Lost { txn, epoch }`, a new variant whose copy comes from the mockup. Any other stale id stays `Gone`.
  - **Runs.** `RunRequest::expect_epoch` (`Some(e)`, where `e` is not the current epoch) → `Refuse(SessionReplaced)`, and nothing is sent. Callers set it when they continue a transaction they saw open.
  - **Tokens.** Tokens are bound to the epoch (section 1).
- **Reconnect.**
  - It replays only `setup_statements`, meaning the safety statements, timeouts, engine settings and the profile's session SQL, plus the checks in section 3.
  - Then `not_restored = settings` from the lost epoch.
  - `pub async fn replay_settings(&self, epoch: Epoch, req: RunRequest) -> Gated<Vec<StatementResult>>` runs `snapshot().not_restored` as `Source::Generated`, through the gate: a read-only switch is refused. It returns `Refuse(SessionReplaced)` if the epoch moved, and clears `not_restored` on success.
  - `pub fn dismiss_not_restored(&self, epoch: Epoch)`.
- **Manual reconnect.**
  - `ConnectionProfile` gains `pub reconnect: ReconnectMode` (`Automatic | Manual`), serde with a default (decision D9).
  - With `Manual`, a lost session never reconnects by itself. `exec` returns `Refuse(SessionLost)` without sending, and keep-alive only marks the link lost.
  - Only `Connection::reconnect` / `reconnect_staged` replace the session.
- **Removed API.** `pending_commit` is already gone. The `Reconnected { statement, lost_txn }` shape is replaced by the one above.

#### 5. Pure core inputs added
`Input::StatementFinished { …, purpose: Purpose::Guard }`, `Input::LinkLost { in_flight: Option<InFlight> }`, `Input::Reconnected { …, epoch bump }`, `Input::IssueToken {…}`/`Input::TakeToken {…}`, or a separate `TokenBook` struct in `session.rs`, which keeps tokens out of `SessionCore` (owner's choice, stated in the report). `Input::ReplayedSettings`, `Input::DismissNotRestored`.

---

### `jnana-query`

- **Confirmations from the gate only.** `start_checked` loses both checks: `unbounded_write` and `implicit_commit_check`. `launch` calls `run_streaming(…, RunRequest { token, expect_epoch })`.
  - On `NeedsConfirmation`, the tab shows one dialog per reason, in order, using today's dialogs with today's exact copy:
    - `UnboundedWrite` → `confirm_unbounded_write` ("Run {verb} on every row of {t}?", "Run anyway");
    - `ImplicitCommit` → `txn::confirm_implicit_commit` (`implicit_commit_title(verb, engine)`, "Run it on {label}?");
    - `AnalyzeRuns` → the existing explain dialog ("Run {verb} to measure its plan?").
  - When all are answered Run, it resubmits the same script with the token. Cancel sends nothing.
  - `OutsideTransaction` and `MayCommitItself` need mockups (decisions D2 and D3). Until they are approved, the gate does not emit them.
- **Refusals.** `Refused(r)` shows as the run's error message with `r.message`, as today's read-only error does.
- **Deleted.** `logic::unbounded_write` (moved), `txn::implicit_commit` (moved; `implicit_commit_title` stays as copy), `QueryTab::implicit_commit_check`, `confirm_ddl`'s `ddl_confirmed` flag, and the `reads` verb list in `explain_checked`. The `confirmed: bool` parameters become `token: Option<ConfirmToken>`.
- **Explain.** `explain(…, RunRequest)` → `Gated<Plan>`, handled the same way.
- **Table query, paging, COUNT wrap and edits.** These pass `RunRequest::default()`. A `NeedsConfirmation` there is a bug (`debug_assert!`, shown as an error). `read_only_reason` stays, as presentation only.
- **Epochs.** A tab whose `Transactions` projection shows an open transaction passes `expect_epoch` from it. `Refused(SessionReplaced)` and `TxnError::Lost` show the 3.0 copy.
- **OutcomeUnknown.** `StreamOutcome::Unknown` renders the 3.0 "outcome unknown" state. `note_reconnected`'s "Your last statement did not run" is shown only for `ErrorKind::SessionLost`, never for `Unknown`.
- **Not restored.** On `Reconnected { not_restored }` that is not empty, the tab shows the 3.0 "settings not restored" notice. Its Replay calls `replay_settings(epoch, …)` and its Dismiss calls `dismiss_not_restored`.
- **Kept for step 6.** `after_run`'s `classify_statement(..).is_change()` stays for gutter marks (presentation), marked `TODO(step 6)`.

### `jnana-connections`

- **Projection.** It carries `epoch` and `not_restored`.
  - `SessionNotice` becomes `Lost { epoch, txn: Option<LostTxn>, in_flight, settings, temp_objects }`, `Reconnected { epoch, not_restored }` and `ReconnectFailed { message }`.
  - The workspace routes notices exactly as today.
- **Dialog, Safety section (2.3).** When `profile.engine == Oracle && profile.read_only`, the section shows the approved recommendation (mockup first). It needs:
  - `logic::oracle_read_only_advice(&ConnectionProfile) -> Option<Advice>`, which is pure and unit-tested;
  - the advice is `None` for other engines or when read-only is off.
  - Nothing is checked on the server in this batch. Detecting the user's privileges (`SESSION_PRIVS` / `USER_SYS_PRIVS`) is decision D6.
- **Dialog, manual reconnect (3.x).** A `ReconnectMode` control appears per the approved mockup, plus `section_summary(Safety)` / `advanced_summary` text and `diff` lines ("Reconnect", Automatic → Manual).
- **Manual reconnect state.** With `Manual`, a lost connection stays `ConnStatus` lost, and `Connections::reconnect` is the only path.

### `jnana-app` / `jnana-ui`

- **Gate preferences.** At startup and on every `AppPrefs` change, call `jnana_db::gate::set_prefs(GatePrefs { confirm_unbounded_writes })`. The Preferences toggle stays where it is.
- **Status bar and notices.** They render the 3.0 surfaces: the session-lost notice, and manual reconnect for production.

### Docs (orchestrator)
- **HLD.** Update D8 ("Enforce safety in the database layer; the UI only shows the gate's reasons"), section 10 (the safety model: server first, then gate, then guards), D2 and section 7 (epochs, loss, replay, manual reconnect).
- **This file.** Fill in the tracker, and add an "As built" note after the build.

---

### Tests to write (nothing is run until the QA phase)

**`gate.rs` unit tests (pure).** A table of (mode, engine, state, source, script) → verdict:
- **R3 worst cases.**
  - PostgreSQL `SELECT f()` on confirm-commit → `Allow`, with `guard` = `ReadTxn`.
  - `WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d` → `Write`; `Guard::Begin` on confirm-commit; `Refuse(ReadOnly)` on read-only.
  - `CALL p()` on each engine: confirm-commit → `Begin` (PostgreSQL/MySQL), or the Oracle Implicit rule. With D2 adopted → `MayCommitItself`.
  - Oracle `BEGIN UPDATE t SET a=1; END;` and `DECLARE … BEGIN … END;` → `Write`; read-only → `Refuse`.
  - MySQL `/*!50000 DELETE FROM t */` → `Write`; read-only → `Refuse`.
- **Read-only switches.** Every pattern in section 1, per engine → `Refuse(ReadOnlySwitch)`, including from `Source::Setup`. Near misses are allowed:
  - `SET search_path …`;
  - `SELECT set_config('search_path', …)`;
  - `SHOW transaction_read_only`.
- **Autocommit.** MySQL confirm-commit `SET autocommit=1` / `SET @@autocommit = ON` → `Refuse(AutocommitSwitch)`. Not refused without confirm-commit.
- **Unbounded writes.** `UnboundedWrite` only with the preference on and only for `Typed`. The moved `unbounded_write` tests are kept.
- **Implicit commits.** `ImplicitCommit` per engine, matching today's `txn::implicit_commit` test table. `BEGIN; ALTER TABLE …` on MySQL is folded in.
- **Explain.** analyze → `AnalyzeRuns`, `AnalyzeNeedsTxn` or `AnalyzeUnavailable`; plain explain on read-only → `Allow`.
- **Reason handling.** Reason order and de-duplication; a refusal wins over reasons; `Internal` always gets `Allow`.

**Token tests** (`ManualClock`):
- a valid resubmit runs;
- a second use → `NeedsConfirmation` again;
- a changed byte in the text → new question;
- expiry at 120 s;
- a transaction opened or closed in between → new question;
- a new epoch → new question;
- a token from another connection → new question;
- a token that does not cover a new reason → new question.

**`SessionCore` tests.**
- `Purpose::Guard` publishes no transaction events.
- An Oracle `Write` opens an Implicit transaction. On MySQL confirm-commit, a `Write` outside a transaction opens one.
- An epoch bump happens on both kinds of Reconnected.
- `settings` and `temp_objects` are tracked, de-duplicated and reset per epoch.
- `LinkLost { in_flight }` publishes `TxnRolledBack{SessionLost}` and then `SessionLost` with:
  - `RolledBack` for a statement inside a transaction;
  - `Unknown` for autocommit;
  - `Unknown` for an in-flight COMMIT.
- A commit of a lost transaction → `Lost`. A `Manual` profile → no auto-reconnect action.
- `ReplayedSettings` and `Dismiss` clear `not_restored`.

**`safety.rs` tests.** `setup_statements` order (safety last; autocommit for MySQL confirm-commit); the classifier fixes.

**Live tests** (`crates/db/tests/live.rs`, `JNANA_LIVE_TESTS=1`, local Docker only):
- **PostgreSQL read-only.** `SHOW default_transaction_read_only` = on after connect and after reconnect. Typed `INSERT` refused with nothing sent (Activity shows only the refusal). A function `f()` that inserts: `SELECT f()` fails on the server with "read-only transaction". `session_sql` containing `SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE` → connect fails at Open, naming it.
- **PostgreSQL confirm-commit.**
  - A `SELECT` leaves no open transaction: `pg_stat_activity.state` = `idle`, no `TxnOpened`.
  - `SELECT f()` (writing) fails, and the row count is unchanged in a second session.
  - A CTE with DELETE → `TxnOpened(Confirming)`; a second session still sees the row; rollback restores it.
  - `VACUUM` behaves per decision D3.
- **MySQL/MariaDB read-only.** The flag variable is 1 after connect and after reconnect. A writing function behind `SELECT` fails with error 1792. `/*!50000 DELETE …*/` refused.
- **MySQL confirm-commit.** `@@autocommit` = 0. A DELETE stays invisible to a second session until Commit. `SET autocommit=1` refused. DDL shows `ImplicitCommit` before anything is sent.
- **Oracle.**
  - Read-only refuses DML and a PL/SQL block.
  - On confirm-commit, a PL/SQL block that updates → `TxnOpened(Implicit)`; the update is invisible to a second session; rollback restores it.
  - **Close with an open transaction:** the row is not committed, checked from a second session.
- **Loss, every engine.** Use the existing `detects_dropped_session` kill helper:
  - Kill during `SELECT pg_sleep(5)` / `SLEEP(5)` / `DBMS_SESSION.SLEEP(5)` → `Unknown`, `SessionLost{in_flight: Unknown}`.
  - Kill during a transaction with 2 writes → `SessionLost{txn: 2 writes}`; the new epoch is +1; `commit(old)` → `Lost`.
  - A `SET` before the kill → `not_restored` = [that SET]; `replay_settings` restores it (checked with `SHOW`).
  - A `Manual` profile stays lost until `reconnect()`.

**Headless UI tests** (`crates/app/tests`, using the test-support replay; add a gated-run replay hook, `QueryTab::replay_gate(Gated<…>)`):
- **Gate dialogs.** For an UPDATE without WHERE, the gate's reason opens the existing dialog with the same copy. "Run anyway" resubmits once with the token; Cancel sends nothing. The existing `implicit-commit-*` test in `connections.rs` passes against a gate-driven reason.
- **Refusals and lost sessions.** A refusal shows as an error message. `Unknown` renders the outcome-unknown state.
- **Dialog and notices.** Oracle read-only shows the advice; PostgreSQL does not. The not-restored notice's Replay and Dismiss work.

**Unit tests in `connections/dialog/logic.rs`.** `oracle_read_only_advice`, and the summary and diff for `ReconnectMode`.

### Review rules (orchestrator, with grep)
- **No engine or safety knowledge in UI crates.** This grep must find nothing outside the presentation exceptions:

  ```
  rg "unbounded_write|implicit_commit\(|is_confirm_unsafe_dml|plan::is_read_only|safety::|StatementClass|begin_if_confirming" crates/{query,app,connections,explorer,scripts,ui}/src
  ```

  The allowed exceptions are `implicit_commit_title` (copy), `classify_statement` in `after_run` (marked for step 6), and `set_prefs` plus the Preferences toggle in app/ui.
- **Backend `execute`.** `rg "b\.execute\(" crates/db/src/lib.rs` must find only `exec`, `session_row` and `run_setup`.
- **Gated public functions.** Every `pub async fn` on `Connection` that sends text derived from user input returns `Gated<_>`, or returns an error of type `gate::Refusal`. Each one goes through `gated_run`.
- **Guards.** Exactly one function decides guards (`gate::guard`). Exactly one place sends the automatic ROLLBACK, as in step 1.
- **Text from the user.** No `Origin::Internal` / `Source::Internal` call site carries user text.
- **Wrappers.** The step-1 rule still holds: UI crates do not call the thin wrappers.

### Build order (one agent)
1. **Classifier and gate.** `safety.rs` fixes, then `gate.rs` (pure) with its unit tests.
2. **Core and Session.** The `SessionCore` additions (guards, Oracle and MySQL implicit open, epoch, loss tracking, settings) with their unit tests. Then tokens in `Session`.
3. **`Connection` and session setup.** Rewire `exec`, `gated_run`, the new signatures, the explain paths, `apply_edits` and `set_current_schema`. Change setup order, add the post-setup checks, and the ROLLBACK before close.
4. **Loss on `Connection`.** `Unknown` outcomes, `SessionLost` / `Reconnected`, `replay_settings`, `ReconnectMode`.
5. **Live tests written.** Steps 1–4 are `jnana-db` only and compile on their own.
6. **Connections.** The `jnana-connections` projection and notices, then the dialog logic (advice data, `ReconnectMode` summary and diff), with no visuals.
7. **Query tab.** `jnana-query`: gate-driven dialogs, removal of the UI checks, the `Unknown` / `Lost` / `SessionReplaced` handling.
8. **App.** `jnana-app`: `set_prefs` wiring.
9. **Mockup surfaces.** Build them only once each is approved (list below): 2.3 advice, 3.x notices, manual reconnect control, new reason dialogs (D2, D3). Until then, the data paths exist and the gate does not emit unapproved reasons.
10. **Docs.** HLD and tracker updates.

---

### Decisions taken (3 Dec 2026, project owner: "approve all")
- **D1** Reads outside a transaction on confirm-commit PostgreSQL/MySQL run in `BEGIN READ ONLY … ROLLBACK` (`Guard::ReadTxn`).
- **D2** `CALL` and PL/SQL blocks on confirm-commit are writes (Confirming / Implicit transaction, waits for Commit). No `MayCommitItself` dialog; documented instead. The gate never emits `MayCommitItself`.
- **D3** PostgreSQL statements that cannot run in a transaction block are **refused** on confirm-commit (new `RefuseReason::OutsideTransaction`), with copy: "{name} confirms commits, and {verb} can't run inside a transaction. Run it on a connection without Confirm commits." No `OutsideTransaction` reason/dialog.
- **D4** Read-only refusals apply to the whole run before anything is sent.
- **D5** Oracle read-only: lexical check plus the read-only-user recommendation; no per-statement `SET TRANSACTION READ ONLY`.
- **D6** The Oracle recommendation is static: always shown on Oracle read-only profiles.
- **D7** Refusal copy approved as drafted.
- **D8** MySQL confirm-commit sessions run with `autocommit = 0`; an unguarded write shows as pending.
- **D9** `ReconnectMode::Manual` is the default for Production profiles (new and existing, via serde default derived from the Production flag); opt-in elsewhere.
- **D10** Every reconnect, including the user's own, publishes `Reconnected { epoch, not_restored }`.
- **D11** Commit/rollback of a transaction the session lost returns `TxnError::Lost` with its own copy (from the 3.0 mockup).
- **Batch B** Step 4: cancel on drop for runs; metadata calls drain. Step 5: one session per tab on confirm-commit connections, per-profile maximum 4 (configurable), opt-in shared tab groups; other connections keep one shared session.
- **Batch C** Step 6: generated edits use bind variables; review and log show SQL, bound values and a literal preview.

- **Mockups approved (3 Dec 2026):** canvas "Jnana v2 phase 4: safety and sessions" (https://claude.ai/artifact/Sh4trRLqkMxpbJJShRTcCv), all artboards and their copy. Approved behaviours: Replay continues past a refused setting and reports "k of K settings restored"; with every session in use, a new tab asks which session to join (batch B).

### Decisions for the project owner (before code, as asked)

1. **D1. Reads on confirm-commit (PostgreSQL, MySQL).** Proposal: every read outside a transaction runs in a server read-only transaction (`BEGIN READ ONLY … ROLLBACK`). No pending transaction appears, and a misclassified write fails on the server instead of committing.
   - Cost: 2 extra round trips per read statement.
   - A `SELECT set_config(...)` is undone by the ROLLBACK.
   - Alternative: implicit BEGIN before every statement. Then every SELECT leaves a transaction open with a countdown, and on MySQL REPEATABLE READ the user sees a frozen snapshot until Commit.
2. **D2. CALL and PL/SQL on confirm-commit.** These are treated as writes: inside a Confirming or Implicit transaction, with a Commit wait.
   - A procedure that COMMITs internally still commits. This is possible on MySQL and Oracle; on PostgreSQL, a procedure with transaction control fails inside BEGIN.
   - Question: add a `MayCommitItself` confirmation (new dialog, mockup) or accept and document?
   - The same applies to Oracle autonomous transactions behind `SELECT f()`, which only a read-only user prevents.
3. **D3. PostgreSQL statements that cannot run in a transaction block on confirm-commit.** For example `VACUUM`, `CREATE INDEX CONCURRENTLY`, `CREATE/DROP DATABASE`, `ALTER SYSTEM`, `DISCARD ALL`. Options:
   - ask with `OutsideTransaction` ("runs at once, can't be rolled back"; new dialog, mockup) and run them bare;
   - or refuse them on confirm-commit.
4. **D4. Refusing the whole run before anything is sent.** Today a read-only script runs its first statements and stops at the write. Proposal: refuse before sending anything.
5. **D5. Oracle read-only.** Is the lexical check plus a recommended read-only user enough, or should Jnana also send `SET TRANSACTION READ ONLY` before each user statement and `COMMIT` after it?
   - That blocks DML, including in PL/SQL. It does not block DDL or autonomous transactions.
   - Cost: 2 round trips per statement.
6. **D6. Oracle read-only advice: static or detected.** Should the advice always show on Oracle read-only profiles, or only when the signed-in user has write privileges? Detection reads `SESSION_PRIVS` / `USER_TAB_PRIVS` at connect and test.
7. **D7. New refusal copy.**
   - "{name} is read-only. This statement would turn read-only mode off, so it was not run."
   - "{name} confirms commits. This statement would turn autocommit on, so it was not run."
   - The drift message in section 3.
   - The connect-failure detail lines.
8. **D8. MySQL autocommit=0 on every confirm-commit session (incl. Production).** Together with section 3's rule that a write outside a known transaction opens one (Implicit), any unguarded write now shows as pending.
9. **D9. Manual reconnect default.** Should it be `Manual` for Production profiles by default (new and existing), or opt-in everywhere?
10. **D10. The user's own Reconnect.** It now publishes `Reconnected { epoch, not_restored }`, so it shows the "not restored" notice too, not only Jnana's recovery.
11. **D11. Lost transactions on commit.** Should a Commit on a lost transaction say "Lost" (new copy), rather than today's "This transaction already ended"?

### UI surfaces that need a mockup first (orchestrator draws, owner approves)

1. **2.3 Oracle read-only: recommend a read-only database user** (connection dialog, Safety section).
   - **States:**
     - Oracle with Read-only on: shows the advice;
     - Read-only switched on while editing: appears;
     - switched off, or engine changed: gone;
     - TNS / EZConnect / wallet profiles: same;
     - if D6 = detected: "user can write" / "privileges unknown" / no advice when only read privileges.
   - **Facts to show:** Oracle has no session-wide read-only mode. Jnana blocks writes by reading each statement, which cannot see inside procedures or functions. A database user with only SELECT privileges is the reliable guard. Also show the signed-in user's name (`profile.user`).
   - Whether it links to docs or offers a copyable `GRANT SELECT` hint is up to the mockup.
2. **3.0a Session-lost notice.** Shown in the tab and/or status, routed like today's notice.
   - **Facts:** the connection name; the old epoch to the new one, if shown at all; the lost transaction number, its write count and rows changed; "rolled back by the server"; whether Jnana reconnected or is waiting (Manual).
   - **States:**
     - no transaction lost;
     - transaction with N writes lost;
     - reconnect failed (message);
     - manual profile, not reconnected (Reconnect action).
   - Its relation to the existing "Reconnected to {name}. Your last statement did not run; run it again." notice, and to the strip's "The open transaction was rolled back by the server."
3. **3.0b Outcome-unknown run.** Shown in the run's output and messages.
   - **Facts:** the statement text, and the connection dropped while it ran.
   - **States:**
     - *unknown*: an autocommit write or read: it may or may not have taken effect, so check before running again;
     - *in-flight COMMIT unknown*: the transaction may or may not be committed;
     - *rolled back with transaction N*: the effect is known to be undone.
   - Run again is not automatic; whether the mockup offers it, with what copy, and how it differs from the "did not run" state is up to the mockup.
4. **3.0c User settings not restored, with Replay.**
   - **Facts:** the list of statements (`SET …`, `USE …`, `ALTER SESSION …`, `SET ROLE …`), and the temporary tables that are gone (named, no replay).
   - **States:**
     - list shown;
     - Replay running;
     - Replay done;
     - a Replay statement failed or was refused (e.g. read-only switch), with the server or refusal message;
     - Dismiss;
     - the session was replaced again before Replay ("stale").
   - Show what happens with a long list (truncation).
5. **3.0d Manual reconnect for Production.**
   - The profile control in Safety: label and help, the Automatic/Manual values, the default per D9, and its summary text.
   - The lost-and-waiting state in the status bar and tab, with Reconnect.
   - Runs attempted while lost show the refusal ("{name} lost its session. Reconnect to continue.", copy to approve).
6. **New gate reason dialogs, only if decided.** `OutsideTransaction` (D3) and `MayCommitItself` (D2).
   - **Facts:** the verb, the connection label (Production marker), and "can't be rolled back".
   - Cancel first in focus, as in the existing implicit-commit dialog.
7. **Refusal and lost-transaction copy, as text only.** The D7 refusal messages, `TxnError::Lost` (D11) and the `SessionReplaced` refusal. These use existing message styles, so they need copy approval only, not a visual mockup.

## Contract: batch B (steps 4 and 5)

**Today (phase4/batch-A, 58766aa).**

*Cancel and runs (R5)*
- **Cancel shares the metadata lane.**
  - PostgreSQL sends `SELECT pg_cancel_backend(pid)` on the metadata pool (`PgBackend::meta`, `PgPoolOptions::max_connections(2)`). MySQL sends `KILL QUERY id` on `MyBackend::meta`, also a pool of 2.
  - Oracle sends `ALTER SYSTEM CANCEL SQL 'sid,serial'` on `OraBackend::meta`, the one session that also serves every dictionary query. So Cancel waits behind schema browsing.
  - The same lane carries PostgreSQL's early-stop cancel (`PgBackend::execute`, a sink stopped early outside a transaction) and Oracle's statement-timeout watchdog (`Connection::send` → `cancel_backend`).
- **The Oracle break exists but is unused.** The vendored `BreakHandle::send_break` (plain TCP only) is marked EXPERIMENTAL in `oracle-rs/src/connection.rs`. On Oracle Free 23ai the server ignored the in-band marker during `DBMS_SESSION.SLEEP`, and with an urgent byte the session hung. The reset handshake is not implemented.
- **Cancel capability is not known up front.**
  - Oracle `cancel()` fails only when used. Its message is "cancel needs this session's serial number…", or the server's error for a missing ALTER SYSTEM.
  - Nothing is detected at connect, and the UI cannot show it.
- **Runs have no owner.**
  - `QueryTab::launch` runs the work through `jnana_ui::on_tokio`, which is `jnana_db::spawn` plus a JoinHandle. Dropping the tab drops the UI task, but the database task keeps running.
  - Closing a running tab leaves its statement on the server. Under D3 that statement blocks every other tab of the connection, because they all share `PgBackend::session: Mutex<PgConnection>` and its MySQL and Oracle equivalents.
- **Readers throttle themselves.**
  - The inspector reads one part at a time (`Inspector::in_flight`, `waiting`, the "passed-over tables" comment).
  - The table tab's edit check waits until the tab has stayed in front for 1 s (`EDIT_CHECK_AFTER`, `meta_waiting`, `meta_due`, `meta_asked`).
  - Oracle shares column reads for 2 s (`COLUMNS_SHARED_FOR`, `columns_shared`).
  - The explorer (`load_objects`, `load_columns`), completion (`complete.rs`) and the connection dialog (`list_databases`, `list_schemas`) call the metadata functions directly.
  - Oracle `explain` runs `EXPLAIN PLAN` plus `COMMIT` on the metadata session.

*Sessions (R1)*
- **One session per connection.** `Connection` holds one `session::Session` actor and one `Backend`. All tabs of the connection share its transaction, epoch, token book, current schema and serial queue.
- **The UI is keyed by connection only.**
  - `Connections`: `Projection` is a `HashMap<Uuid, SessionSnapshot>`, and the bridge is per connection.
  - `Transactions` (`Book.open: HashMap<Uuid, OpenTxn>`) and the workspace's `last_ran: HashMap<Uuid, …>` are keyed the same way.
  - `QueryTab` knows its connection (`connection: Option<Uuid>`), not its session.
  - So in tab B, a COMMIT (or DDL that commits implicitly on MySQL or Oracle) commits tab A's writes.
- **No limit setting.** `ConnectionProfile` has no session count.

**After batch B.**
- **Control lane.** Each connection has a control lane that carries only cancel. On PostgreSQL and MySQL it is a dedicated session opened at connect. On Oracle it is the protocol break once verified, otherwise a dedicated control session.
- **Cancel capability.** It is detected at connect and published. The UI shows "Cancel unavailable" from the approved mockup.
- **Metadata.** The metadata channel is one session per connection behind a scheduler with priorities, de-duplication and latest-wins slots. Metadata calls always drain and are never aborted.
- **Owned runs.** Every run returns a `RunHandle` owned by its tab. Dropping the handle cancels the run (when cancel is available), then lets it drain. Closing a tab cancels its run.
- **Sessions per tab.**
  - On confirm-commit connections a connection holds up to `max_sessions` user sessions (default 4). Each session has its own Session actor, transaction, epoch, tokens, upkeep and events.
  - A tab attaches to a session. Tabs can share one in an opt-in group.
  - Other connections keep the single shared session, as today.
- **The UI follows the sessions.** Transactions, pending commits, notices and status are kept per session. The profile setting, the session tags, the session list and the shared-group state follow the approved mockups.

---

### `jnana-db`

#### 1. Profile setting (step 5)

```rust
// crates/db/src/profile.rs
pub const DEFAULT_MAX_SESSIONS: u8 = 4;
pub const MAX_SESSIONS_RANGE: std::ops::RangeInclusive<u8> = 1..=16;

pub struct ConnectionProfile { /* … */ pub max_sessions: u8 }   // serde default DEFAULT_MAX_SESSIONS; loaded values clamped to the range
impl ConnectionProfile {
    /// Sessions this connection may hold: `max_sessions` when it confirms
    /// commits, else 1 (other connections keep one shared session).
    pub fn session_limit(&self) -> u8;
}
```
- **Storage.** `ProfileFile` gains `#[serde(default = "default_max_sessions")] max_sessions: u8`, so older files load with 4. Out-of-range values are clamped on load.
- **When a change applies.** The limit is read when the connection opens. A change saved on a connected profile applies through the dialog's existing "Save and reconnect".

#### 2. Lanes and the session split (steps 4 and 5)

A connection becomes one transport, a control lane, a metadata lane and 1..=limit user sessions:

```rust
// crates/db/src/lib.rs
pub struct Connection {
    pub profile: ConnectionProfile,
    transport: Transport,                       // resolved profile, SSH tunnel, cert, endpoint; shared by every lane
    control: control::ControlLane,              // cancel only
    meta: meta::MetaScheduler,                  // one metadata session
    sessions: parking_lot::RwLock<Vec<Arc<UserSession>>>,   // S1 opened at connect; others on demand
    capabilities: parking_lot::RwLock<Capabilities>,
    ids: Arc<IdSource>,                         // TxnId and RunId counters shared by all sessions: unique per Connection
    fanout: Fanout,                             // connection-level subscribers (see 5)
    /* tracer, history, log */
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(u8);                       // 1-based; lowest free number reused
impl SessionId { pub const FIRST: SessionId; pub fn number(self) -> u8; }
impl fmt::Display for SessionId { /* "S1" */ }

pub struct UserSession {                        // one server session with its own Session actor
    pub id: SessionId,
    actor: session::Session,                    // core, TokenBook, subscribers, upkeep (renamed from today's `Session`)
    backend: parking_lot::RwLock<Arc<SessionBackend>>,
    run_lock: tokio::sync::Mutex<()>,           // held for a whole run, see 4
    info: parking_lot::RwLock<ServerInfo>,      // its own pid / thread / SID,serial
    session_schema: parking_lot::RwLock<SessionSchema>,
    address: parking_lot::RwLock<control::Target>,   // what the control lane cancels
}
```
- **Connect splits into steps.** `connect::establish` becomes:
  - `establish_transport` (resolve, reach, tunnel, TLS probe; the stages as today);
  - `open_session(&Transport) -> SessionBackend` (sign in, open, `run_setup`, the post-setup checks);
  - `open_meta(&Transport)`;
  - `open_control(&Transport, &ServerInfo)`.
- **What `connect_staged` does.** It runs `establish_transport`, opens S1 with its stages reported as today, then opens the control and metadata lanes without reporting stages. A failure of either lane is not fatal; see 3.
- **Backends.** `Backend` splits into:
  - `SessionBackend::{Postgres(PgSession), MySql(MySession), Oracle(OraSession)}`, one user connection each;
  - `meta::MetaBackend::{Postgres(PgConnection), MySql(MySqlConnection), Oracle(OraMeta)}`;
  - `control::ControlLane`.
- **Dictionary code moves.** The dictionary readers (`list_objects`, `list_columns`, `table_details`, `*_part`, `ddl`, `explain` for Oracle, and `meta_query*`) become functions over `MetaBackend`, in `crates/db/src/meta/{postgres,mysql,oracle}.rs`. This prepares the Catalog split in step 6.
  - Oracle's `has_default_vc`, `has_identity`, `user` and `ddl_transforms` move to `OraMeta`.
- **The PostgreSQL and MySQL pools go.** No `PgPool` or `MySqlPool` remains. `list_schemas` for another PostgreSQL database keeps its short-lived connection, as a metadata job.

#### 3. Control lane and cancel capability (step 4)

```rust
// crates/db/src/control.rs (new, pub mod control)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelPath {
    ControlSession,                 // PG pg_cancel_backend / MySQL KILL QUERY / Oracle ALTER SYSTEM CANCEL SQL, on the lane's own session
    Break,                          // Oracle TNS break + reset on the user session's socket (plain TCP, verified servers only)
    Unavailable(CancelUnavailable),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelUnavailable {
    NoPrivilege { privilege: &'static str, user: String },   // Oracle without ALTER SYSTEM (approved copy)
    SessionIdUnknown { user: String },                        // Oracle serial not readable (DBMS_DEBUG_JDWP revoked)
    ServerTooOld { version: String },                         // Oracle < 18c: no ALTER SYSTEM CANCEL SQL
    LaneFailed { message: String },                           // the control session could not be opened (any engine); retried on the next cancel
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities { pub cancel: CancelPath, pub session_limit: u8 }

/// Pure: which cancel path a connection has (unit-tested table).
pub fn cancel_path(engine: Engine, version: &str, serial_known: bool, has_alter_system: Option<bool>,
                   break_usable: bool, lane: Result<(), String>, user: &str) -> CancelPath;

pub(crate) enum Target { Pid(i32), Thread(u64), OracleSidSerial(String), OracleBreak(/* BreakHandle */) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelError { Unavailable(CancelUnavailable), NotRunning, Failed(String) }
```
- **Detection at connect.**
  - **PostgreSQL / MySQL.** Open the control session (same options, no session setup). The result is `ControlSession`, or `Unavailable(LaneFailed)`.
  - **Oracle.** The path is `Break` only when all of these hold:
    - `break_handle()` is `Some` (plain TCP);
    - `control::ORACLE_BREAK_VERIFIED` (a `const bool`, `false` in this batch) is true;
    - the vendored driver implements the break *and the reset handshake*. The orchestrator sets the const to true in QA once the live break test passes.
  - **Oracle without a break.** Read the following on S1 as Internal, logged:

    ```sql
    SELECT COUNT(*) FROM session_privs WHERE privilege = 'ALTER SYSTEM'
    ```

    Then decide:
    - `0` → `NoPrivilege { privilege: "ALTER SYSTEM", user }`;
    - empty `sid_serial` → `SessionIdUnknown`;
    - major version < 18 → `ServerTooOld`;
    - otherwise open a dedicated control session → `ControlSession`, or `LaneFailed`.
  - **Capability is per connection.** It is computed once from S1. A later session whose serial cannot be read gets `SessionIdUnknown` from `RunHandle::cancel`.
- **What the lane carries.** Only cancel requests and its own keep-alive ping, sent by the connection's upkeep at the profile's keep-alive interval. It carries nothing else. Every cancel is logged as Internal, as today.
- **Statements that move onto the lane.**
  - PostgreSQL's early-stop cancel in `execute`.
  - The Oracle statement-timeout watchdog. With `Unavailable`, the watchdog sends nothing and logs `-- statement timeout: cancel unavailable` once.
- **`LaneFailed` retries.** The next cancel reopens the lane once. Success publishes the new `Capabilities`.
- **Vendored driver work** (`crates/db/vendor/oracle-rs`). Implement the reset handshake after `send_break`, as python-oracledb does: read until the RESET marker, send RESET, and discard the ORA-01013 response, so the session stays usable.
  - Keep it behind `ORACLE_BREAK_VERIFIED`.
  - Update the EXPERIMENTAL note to say what was verified and what was not.

#### 4. `RunHandle`: cancel on drop, then drain (step 4, decided)

```rust
// crates/db/src/run.rs (new)
pub struct RunHandle { shared: Arc<RunShared>, session: SessionId }       // not Clone
pub struct RunDone<T>(/* oneshot::Receiver<T> */);                         // runtime-agnostic Future<Output = Result<T, RunDropped>>
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct RunDropped;

impl RunHandle {
    pub fn session(&self) -> SessionId;
    pub fn is_finished(&self) -> bool;
    /// Explicit Cancel (button, Esc). Idempotent. The run then ends with
    /// the server's cancellation error, as today.
    pub async fn cancel(&self) -> Result<(), CancelError>;
}
impl Drop for RunHandle { /* not finished → mark dropped; spawn: cancel_if_running(); never abort the run task */ }

impl UserSession {
    pub fn start_streaming(self: &Arc<Self>, script: &str, row_limit: usize, req: RunRequest,
                           tx: mpsc::Sender<StreamEvent>) -> (RunHandle, RunDone<Gated<()>>);           // Source::Typed
    pub fn start_streaming_unrecorded(…same…) -> (RunHandle, RunDone<Gated<()>>);                      // Source::Generated
    pub fn start_script(…) -> (RunHandle, RunDone<Gated<Vec<StatementResult>>>);
    pub fn start_script_unrecorded(…) -> (RunHandle, RunDone<Gated<Vec<StatementResult>>>);
    pub fn start_statement_at(…) -> (RunHandle, RunDone<Gated<Option<(Range<usize>, StatementResult)>>>);
    pub fn start_explain(&self, sql: &str, analyze: bool, req: RunRequest) -> (RunHandle, RunDone<Result<Gated<Plan>>>);
}
```
- **Semantics.**
  - The run task is spawned on the database runtime and is never aborted.
  - Before each statement, guard statements included, it checks `dropped`. Once the handle is dropped, nothing more is sent.
  - A run whose handle is dropped while it still waits for `run_lock` never starts. Nothing is sent or logged.
  - A run whose handle is dropped during a statement gets exactly one cancel request through the control lane, then drains to its end. Its closing guard `ROLLBACK` (for `ReadTxn`) still runs, and the core sees every statement finish.
  - With `CancelPath::Unavailable` it only drains. This is what the mockup says: "Closing the tab doesn't stop it either."
- **Cancel targeting.**
  - A run holds its session's `run_lock` from its first statement to its last.
  - Cancel is sent only when, under the session lock, `snapshot().running` is a `RunId` of *this* run. A cancel therefore never reaches another tab's run.
  - A cancel that arrives after the statement ended is harmless: idle `pg_cancel_backend` and `KILL QUERY` do nothing, and Oracle's error is logged and ignored.
- **Other users of `run_lock`.** `commit`, `rollback`, `apply_edits`, `set_current_schema`, `replay_settings`, `refresh_current_schema` and the upkeep's automatic ROLLBACK take it too. In a shared group, a Commit therefore waits for the other tab's script to finish instead of slipping between its statements.
- **What does not get a handle, and drains.** `commit`, `rollback`, `apply_edits` (a failure rolls the edits back, as today), `set_current_schema` and `replay_settings`.
- **Removed from the public API:** `Connection::{run_streaming, run_streaming_unrecorded, run_script, run_script_unrecorded, run_statement_at, explain, cancel}`. `UserSession` keeps `pub(crate)` async forms for the start functions and for tests.
- **Closing.** `Connection::close` cancels every unfinished run, waits for the drains for at most 5 s, then rolls back open transactions and logs off as today. Past 5 s, it closes the sockets.
  - This is the one place a call is cut. It cannot desync a session, because the session ends.

#### 5. Session actors per tab (step 5)

```rust
impl Connection {
    pub fn capabilities(&self) -> Capabilities;
    pub fn session_limit(&self) -> u8;                              // profile.session_limit()
    pub fn sessions(&self) -> Vec<Arc<UserSession>>;                // open ones, by id
    pub fn session(&self, id: SessionId) -> Option<Arc<UserSession>>;
    /// Opens the next session (lowest free id): sign in, setup, checks,
    /// upkeep. Logged "-- open session S2 …". Refused at the limit.
    pub async fn open_session(&self) -> Result<Arc<UserSession>, OpenSessionError>;
    /// Rolls back an open transaction (Internal, cause SessionLost), logs
    /// off, publishes SessionClosed. Never S1 while the connection is open.
    pub async fn close_session(&self, id: SessionId);
    /// Reconnects every lost session (status bar Reconnect).
    pub async fn reconnect_lost(&self) -> Result<(), ConnectError>;
    pub fn events(&self) -> ConnectionEvents;
    pub async fn close(&self);
}

pub enum OpenSessionError { Limit { limit: u8 }, Connect(ConnectError) }

impl UserSession {          // everything that depends on one server session moves here from Connection
    pub fn snapshot(&self) -> SessionSnapshot;
    pub fn server_info(&self) -> ServerInfo;
    pub fn current_schema(&self) -> Option<String>;
    pub fn search_path(&self) -> Option<String>;
    pub fn schema_switch_sql(&self, schema: &str) -> String;
    pub async fn set_current_schema(&self, schema: &str) -> Result<()>;
    pub async fn commit(&self, txn: TxnId) -> Result<(), TxnError>;
    pub async fn rollback(&self, txn: TxnId) -> Result<(), TxnError>;
    pub async fn apply_edits(…) -> Result<AppliedEdits>;
    pub async fn replay_settings(&self, epoch: Epoch, req: RunRequest) -> Gated<Vec<StatementResult>>;
    pub fn dismiss_not_restored(&self, epoch: Epoch);
    pub async fn reconnect_staged(&self, progress: impl Fn(Stage, StageState) + Send + Sync) -> Result<(), ConnectError>;
    pub async fn check_alive(&self) -> bool;
    /* start_* from 4 */
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionEvent {
    Capabilities(Capabilities),                                        // first item; again on change
    SessionOpened { session: SessionId, info: ServerInfo },            // then that session's State
    Session { session: SessionId, event: SessionEvent },               // unchanged SessionEvent
    SessionClosed { session: SessionId },                              // last item for that session
}
pub struct ConnectionEvents(/* merged, unbounded */);   // recv(), try_recv(), impl Stream; first: Capabilities, then Opened + State per open session
```
- **What is per session.** Each `UserSession` has its own:
  - `SessionCore`, link, transaction, running statement, latency;
  - epoch (starting at `Epoch::FIRST` when that session opens);
  - `not_restored`, `settings` and `temp_objects`;
  - `TokenBook`, upkeep task (keep-alive, auto-rollback) and backend.
- **Shared by all sessions.** `TxnId` and `RunId` come from the connection's shared counters, so an id never appears in two sessions. The `ActivityLog`, history, tunnel and profile are shared too.
- **Event order.** Each session keeps its own order on the merged stream. A session's events never come before its `SessionOpened`, and `SessionClosed` is its last.
  - Lock order: a session's lock, then the fanout lock, never the reverse.
- **Loss and reconnect, per session.**
  - A session found dead publishes its own `TxnRolledBack{SessionLost}` and `SessionLost` and bumps only its own epoch. The other sessions are unaffected until they find their own loss.
  - A dead SSH tunnel marks every session lost. Each reconnect first re-establishes the transport if it is down, once, under the existing `reconnecting` lock.
  - `ReconnectMode::Manual` applies per session.
- **Setup.** Every session runs the full setup: safety statements last, the profile's session SQL through `Source::Setup`, and the post-setup checks. The drift re-check after a `Session`/`Transaction` statement runs on the session that ran it.
- **Limit.** The limit is enforced in `jnana-db` (`OpenSessionError::Limit`). The UI decides which tab attaches where (`jnana-connections`, below).
- **Activity.** `ActivityEntry` and `Tracer` gain `session: Option<SessionId>` (`None` for the metadata and control lanes). This is data only: Activity does not show it in this batch.
- **Thin wrappers.** `Connection::{snapshot, events, in_transaction, is_alive, status, latency, auto_rollback_in, server_info, current_schema}` either go or read S1, marked `TODO(step 7)`. The review rule says UI crates never call them.

#### 6. How batch A's gate, tokens and epochs extend per session
- **`GateState`.** It is `{ epoch, txn }` of *the session the run goes to*. `gate::evaluate` and `gate::guard` stay pure and unchanged.
- **Tokens.** A token is issued and checked by its session's `TokenBook`. Presented to another session, it is consumed nowhere and simply not found, so the result is a new question. A new token test covers this.
- **`RunRequest::expect_epoch` / `expect_txn`.** They name the epoch and transaction of the tab's own session. `Refuse(SessionReplaced)` compares with that session's epoch only.
- **`TxnError::Gone`.** `commit(txn)` on a session that does not hold `txn` → `Gone`. `TxnError::Lost` is per session.
- **One automatic ROLLBACK.** It is still sent from one function (`session::start_upkeep`), which now runs once per session.
- **`gated_run` and `exec` move to `UserSession`.** The backend `execute` call sites stay `exec`, `session_row` and `run_setup`, as in batch A, all on `UserSession` or `SessionBackend`.

#### 7. Metadata scheduler (step 4)

```rust
// crates/db/src/meta.rs (new, pub mod meta) — pure queue core + one worker per connection
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MetaPriority { Later, Soon, Now }          // Now first; FIFO within a priority

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MetaSlot(u64);                           // a reader's latest-wins slot; MetaSlot::new() is unique
#[derive(Debug, Clone, Copy, Default)]
pub struct MetaRequest { pub priority: MetaPriority, pub slot: Option<MetaSlot> }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaError { Superseded, Failed(String) }

pub struct MetaTicket<T>(/* shared oneshot */);     // Future<Output = Result<T, MetaError>>; runtime-agnostic (await it from GPUI directly)

impl Connection {
    pub fn list_objects(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DbObject>>>;
    pub fn list_columns(&self, schema: &str, table: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<ColumnInfo>>>;
    pub fn table_details_part(&self, schema: &str, name: &str, kind: ObjectKind, part: DetailsPart, r: MetaRequest)
        -> MetaTicket<Arc<PartialDetails>>;
    pub fn list_databases(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DatabaseInfo>>>;
    pub fn list_schemas(&self, db: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<SchemaInfo>>>;
}

// pure core, unit-tested without a runtime
pub(crate) struct MetaQueue { /* jobs by priority, waiters per job, slot → queued job */ }
impl MetaQueue {
    pub fn push(&mut self, key: MetaKey, req: MetaRequest) -> (JobId, WaiterId, Vec<(WaiterId, MetaError)> /* superseded */);
    pub fn withdraw(&mut self, waiter: WaiterId);   // ticket dropped
    pub fn next(&mut self) -> Option<(JobId, MetaKey)>;
    pub fn finish(&mut self, job: JobId) -> Vec<WaiterId>;
}
pub(crate) enum MetaKey { Objects, Columns(String, String), Part(String, String, ObjectKind, DetailsPart),
                          Databases, Schemas(String), Explain(u64 /* unique: never shared */), Ping }
```
- **One metadata session.** Each engine opens its metadata session lazily at the first job. One worker task runs one job at a time.
- **De-duplication.** A request with the same `MetaKey` as a queued or running job shares that job's result. A higher priority raises the queued job. This replaces Oracle's `columns_shared` and `COLUMNS_SHARED_FOR`, which go.
- **Latest wins.** A request in a slot replaces that slot's *queued* job if no other waiter shares it. The replaced ticket resolves `Err(Superseded)`. The slot's *running* job is never replaced: it drains and delivers. So a slot has at most one running and one queued job.
- **Drain, never abort (decided).**
  - Dropping a ticket withdraws it from a queued job. When no waiters are left, the job is removed before it starts.
  - Dropping the ticket of a *running* job discards the result; the job always runs to its end.
  - Nothing in `meta.rs` calls `abort()` or drops a job's future before it ends.
- **Failure.** If the metadata session fails a job and its ping fails, the worker reopens it once and retries that job once; internal reads are idempotent. A second failure fails the job.
  - Metadata loss never publishes a `SessionEvent`: the metadata session holds no user state.
- **Jobs that join the queue.**
  - Oracle `EXPLAIN PLAN` (a `Now` job with a unique key, never shared).
  - The metadata keep-alive ping (`Later`, key `Ping`). It replaces Oracle `ping()` pinging `meta` beside the session.
  - `list_schemas` of another PostgreSQL database.
- **Priorities callers use.**

  | Caller | Priority | Slot |
  |---|---|---|
  | Inspector, the part on show | `Now` | one per inspector |
  | Table tab edit check (front tab) | `Now` | one static slot for all table tabs |
  | Completion columns | `Now` | one per query tab |
  | Connection dialog database / schema lists | `Now` | one per dialog |
  | Oracle explain | `Now` | none |
  | Explorer tree load / reload of the active connection; column expand | `Soon` | none (de-dup) |
  | Reload of a stale, non-active connection; metadata ping | `Later` | none |

---

### `jnana-connections` (shell)

- **Bridge.** There is one bridge per connection, reading `Connection::events()` (`ConnectionEvents`).
- **Projection** (`projection.rs`). It is keyed by:

  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
  pub struct SessionKey { pub connection: Uuid, pub session: SessionId }
  ```

  - Per key: `SessionSnapshot` and `ServerInfo`.
  - Per connection: `Capabilities` and the set of open sessions.
  - `Projection::apply` takes `ConnectionEvent`s. The rule for `keep: false` (the last word of a closing session) stays, per session.
- **Aggregate link** for the dot, the tab and the sidebar. It is the worst over the open sessions: `Lost` > `Reconnecting` > `Connected` (`Closed` only when none is open). `session::state_of` uses it.
- **`ConnectionsEvent` changes.**
  - `TxnChanged(SessionKey)`, `TxnEnded(SessionKey, TxnEnding)` and `SessionNotice(SessionKey, SessionNotice)` are now keyed by session.
  - `StatusChanged(Uuid)` fires on any session's status change, a session opened or closed, or capabilities changed.
  - New: `SessionsChanged(Uuid)`, for a session opened or closed, or an attachment or group changed.
  - `DdlExecuted(Uuid)` stays per connection, because the schema cache is per connection.
- **New reads.**
  - `snapshot(key)`, `txn(key)`, `server_info(key)`, `current_schema(key)`.
  - `capabilities(id) -> Option<&Capabilities>`.
  - `sessions(id) -> Vec<SessionView>`, where `SessionView { key, info, state, tabs }`. They are ordered by id, for the popover rows and the picker.
  - `session_limit(id)`.
- **Attachments** (new `crates/connections/src/sessions.rs`). The pure planning logic is unit-tested; the methods sit on `Connections`.

  ```rust
  pub enum TabRole { Query, File, Table, Restored }
  pub enum Plan { Use(SessionKey), Open, Ask, AutoJoin(SessionKey) }
  /// Pure: where a tab that needs a session goes.
  pub fn plan_attach(open: &[SessionSlot], limit: u8, role: TabRole) -> Plan;
  pub struct SessionSlot { pub id: SessionId, pub tabs: usize, pub txn_open: bool }

  impl Connections {
      pub fn session_of(&self, tab: EntityId) -> Option<SessionKey>;
      pub fn attach(&mut self, tab: EntityId, connection: Uuid, role: TabRole, cx) -> Task<Result<SessionKey, AttachError>>;
      pub fn join(&mut self, tab: EntityId, key: SessionKey, cx);          // explicit choice (picker, Share)
      pub fn leave_group(&mut self, tab: EntityId, cx) -> Result<(), LeaveError>;   // to a fresh session; Err(AtLimit)
      pub fn detach(&mut self, tab: EntityId, cx);   // last tab out: close_session (not S1)
      pub fn tabs_of(&self, key: SessionKey) -> Vec<EntityId>;
  }
  ```

  - **When a tab attaches.** Lazily, when it first needs a session: its first run, or its table query. A tab that has not attached shows no tag.
  - **`plan_attach` rules.**
    - With `limit == 1`, every tab goes to S1.
    - Otherwise, reuse an open session with no tabs and no transaction (lowest id). Else `Open` if open < limit. Else `Ask` for `Query`/`File` tabs the user created ("with all sessions in use, a new tab asks which session to join", approved).
    - For `Table` and `Restored` tabs at the limit: `AutoJoin` the session with no open transaction and the fewest tabs, lowest id.
    - Until the picker mockup is approved, `Ask` falls back to `AutoJoin`.
  - **Detaching.** It happens on close, move to another connection, or Leave. When the last tab leaves a session other than S1, the session is closed. S1 stays open while the connection is.
  - **Groups.** They are not persisted. Restored tabs attach again on first use.
- **Dialog, Safety section** (approved `SessionsSetting` / ConnDialog `sessionsSafety`).
  - Label "Sessions"; row "One per tab, up to [n] on the server" (numeric input, 56px, clamped to 1–16 on blur).
  - Hint when enabled: "Each tab gets its own session and transaction, so Commit in one tab never commits another tab’s writes. Tabs you group share one. Each session is one more connection on the server."
  - Disabled, with hint "Only for connections that confirm commits. Here, all tabs share one session.", when Confirm commits is off. On Production, Confirm commits stays locked with "Production connections always confirm commits."
  - `section_summary(Safety)` adds "{n} sessions" when Confirm commits is on: "Confirm commits · Manual reconnect · 4 sessions".
  - `diff` adds `Sessions` from → to (e.g. "4" → "2").
  - Pure logic in `dialog/logic.rs`: `sessions_field(&ConnectionProfile) -> SessionsField { enabled, value, hint }`.

### `jnana-query`

- **Tabs own their runs.** `Running` holds `handle: RunHandle` and `_task` awaits the `RunDone`.
  - `launch` calls `session.start_streaming[_unrecorded](…)` on the tab's session, attaching first.
  - `on_tokio` is no longer used for runs.
  - Dropping the tab drops `Running`, so closing a tab cancels its run, then drains (decided).
  - `QueryTab::cancel` calls `handle.cancel()`. The messages "Cancel requested" and "Couldn’t cancel the statement" stay as they are.
  - Changing a running tab's connection or session drops the handle the same way.
- **Other paths that get a handle.** Explain (`start_explain`), table paging, and "Load 100 more" / "Load all" (`start_script_unrecorded`). The table query (`start_streaming_unrecorded`) also returns a `RunHandle` held by the tab.
- **Cancel unavailable** (approved `CancelUnavailable`, Shell `p4="noCancel"`). The tab reads `Connections::capabilities(id)`.
  - **Cancel button.** It is drawn disabled with `aria-disabled` and described by a tooltip:
    - title "Cancel isn’t available on {name}";
    - lines from `CancelUnavailable`. For `NoPrivilege`, the approved lines are:
      - "Stopping a statement on this server needs the ALTER SYSTEM privilege, and {user} doesn’t have it."
      - "The statement runs until it finishes. Closing the tab doesn’t stop it either."
      - "Ask your DBA for the privilege, or set a statement timeout in Safety." (see blocker B1)
    - The other reasons use the copy in C1 below.
  - **Running statement's gutter badge.** It uses the `busy` state: a ring spinner, `aria-label` "Statement {n} running; cancel unavailable", title "Running. Cancel isn’t available on this connection". This replaces the Cancel badge ("Cancel  Esc").
  - **Esc and the Cancel action.** They do nothing.
  - **The file-run Cancel button** in the path bar follows the same rule.
- **Transactions per session** (`txn.rs`).
  - The `Book` maps (`open`, `unbound`, `ending`, `closed`) and `Transactions::{pending, open, is_busy, record, forget, commit, rollback}` are keyed by `SessionKey`. `TxEvent::connection()` becomes `key()`.
  - Commit and Roll back call `UserSession::commit/rollback` on that session.
- **Strip copy.** With `session_limit > 1`, the strip names the session: "2 statements changed 57 rows in session 2 of nfs-prod (Production)." `OpenTxn::summary` receives "session {k} of {label}".
- **Uncommitted pill.** The connection tab's pill shows when any session of the connection has a pending transaction.
- **Close guard.**
  - `guard` takes a `SessionKey`. It asks only when the closing tab is the last tab attached to a session with an open transaction.
  - Closing a connection asks once per session with an open transaction, in id order.
  - Leaving a session (move, Leave the group) as its last tab with a transaction open uses `GuardReason::LeaveSession` (copy C1).
- **Epochs and tokens.** `run_request` takes `expect_epoch` / `expect_txn` from the tab's own session (`Connections::snapshot(key)`). The gate dialogs, refusals, `TxnError::Lost`, outcome-unknown and not-restored handling from batch A are unchanged, now for that session.
- **Notices.** `apply_session_notice` is unchanged; the workspace routes notices by session.
- **Table tabs.**
  - The edit check reads through the scheduler: `list_columns(…, MetaRequest { priority: Now, slot: Some(EDIT_CHECK_SLOT) })`, where `EDIT_CHECK_SLOT` is a static shared by every table tab.
  - `EDIT_CHECK_AFTER`, `STILL_IN_FRONT`, `meta_waiting`, `meta_due`, `meta_asked`, `_meta_wait` and `check_in_front`'s timer go.
  - `Superseded` puts `TableMeta` back to `Unknown`, so the check runs again when the tab is in front. The test-support `edit_check_state` reports "idle", "loading", "superseded" and "started".
- **Completion** (`complete.rs`). It uses `list_columns` with `Now` and a slot per tab, one request per missing table. The `on_tokio` loop goes.
- **Tab tag** (Shell `p4="sessions"`). With `session_limit > 1`, an attached tab shows a tag "S{n}" after its label.
  - Title "Session {n}, this tab only", or for a group "Session {n}, shared by {a} and {b}" (titles of all its tabs, joined).
  - Grouped tabs use the primary colour on a selection-tinted tag and an inset 2px primary line at the tab's top. Solo tags are muted.

### `jnana-explorer`

- **Inspector.** It reads through `Connection::table_details_part(…, MetaRequest { priority: Now, slot: Some(self.slot) })`, where `slot` is one `MetaSlot` per inspector.
  - `in_flight`, `waiting`, `reading()` and `unblock_waiting` go, and so does their comment.
  - Every shown part asks; the slot keeps at most one queued read.
  - `Superseded` leaves the part unread, and it is asked again when shown.
  - The 2-minute cache (`Entry`, `needs_read`, `evict`) stays.
- **Explorer.** `load_objects` uses `Soon` for the active connection and `Later` otherwise. `load_columns` uses `Soon`. Both await `MetaTicket` directly, without `on_tokio`. DDL invalidation is unchanged.
- **Palette** (`crates/app/src/palette.rs`). It reads only the schema cache. Nothing changes unless it calls metadata, in which case it uses `Soon`.

### `jnana-app` / `jnana-ui` (shell)

- **Workspace.**
  - `last_ran` becomes `HashMap<SessionKey, WeakEntity<QueryTab>>`.
  - `route_session_notice(key, …)` sends to the tab of that session that last ran, else that session's front-most attached tab, else the connection's front tab.
  - Tab close, move and `drop_queries` call `Connections::detach`.
  - `request_close_connection` keeps `close_warning` and asks per session (above).
- **Status bar** (Shell `p4="sessions"`, `p4="noCancel"`).
  - The pid / thread / SID segment, the current schema, and "Transaction open" / "Auto-commit" read the front tab's session (`SessionKey`), or S1 when it is not attached.
  - With `session_limit > 1`, a segment shows the front tab's session:
    - "Session {n} · shared by {k} tabs" in primary, weight 500, for a group;
    - "Session {n}", muted, otherwise.
  - Clicking the segment opens the session list.
  - When `Capabilities::cancel` is `Unavailable`, a plain muted "Cancel unavailable" segment shows while connected. The mockup draws it during a run; it shows always so the user knows before running.
  - The status bar's Reconnect calls `Connection::reconnect_lost` (every lost session).
- **Session list popover.** Role dialog, label "Sessions on {name}", 440px wide, anchored above the status bar.
  - Header: "Sessions on {name}" and "{open} of {limit}".
  - One row per open session:
    - the tag;
    - its tabs (comma-separated titles);
    - its state, one of:
      - "Idle" (muted);
      - "Uncommitted · {rows} rows" (ochre);
      - "Running statement {n}…" (primary);
      - "Session lost" (red; the existing lost words);
    - its pid / thread / SID.
  - The front tab's row is highlighted.
  - Below a separator, the text: "Each tab has its own session, so Commit in one tab never commits another tab’s writes. Tabs in a group share one session and its transaction."
  - Buttons "Leave the group" (for a grouped front tab) and "Share with another tab…".
  - Footer: "With all {limit} in use, a new tab asks which session to join. The limit is in the connection’s Safety settings."
- **Connection tab header.** With `session_limit > 1`, a muted note "{open} of {limit} sessions" follows the environment label (`tabNote`).

### Docs (orchestrator)
- **HLD D1.** The trade-off changes: dropping a run's handle cancels it, then drains. Metadata work always drains. Close is the only cut, and only after a bounded drain.
- **HLD D3.** It is rewritten as "A control lane, a metadata lane and sessions per tab":
  - one user session per tab on confirm-commit connections, up to the profile's limit (default 4), with opt-in shared groups; one shared session elsewhere;
  - a control lane reserved for cancel;
  - one metadata session behind a scheduler.
  - Trade-off: more server sessions, and session variables are per tab.
- **HLD D7.** Readers no longer limit themselves. The scheduler's priorities and latest-wins slots do it, and the edit-check wait is gone.
- **HLD 6.** The cancellation policy is rewritten: `RunHandle`, cancel on drop then drain, metadata drains, the scheduler. The "components limit how many they start" sentence goes.
- **HLD 7.** The engine table gets four columns: user sessions, metadata (one session, scheduled), cancel lane, and how capability is detected. It also gets the per-session epoch and loss, the shared transport, and "Cancel unavailable".
- **HLD 8.** It covers:
  - the Connections projection per session (`SessionKey`), capabilities, attachments and groups;
  - Transactions per session;
  - notice routing per session;
  - `SessionsChanged`.
- **HLD 9.** The "Running a statement" flow gains the handle and the run lock.
- **This file.** Add an "As built (batch B)" note after the build, then the tracker for 4.x and 5.x.

---

### Tests to write (nothing is run until the QA phase)

**`jnana-db` unit tests (pure).**
- **`control::cancel_path` table.**
  - PostgreSQL / MySQL: lane ok → `ControlSession`; lane error → `LaneFailed`.
  - Oracle:
    - break usable and verified → `Break`;
    - TLS, or break not verified, and ALTER SYSTEM present → `ControlSession`;
    - `has_alter_system = Some(false)` → `NoPrivilege`;
    - empty serial → `SessionIdUnknown`;
    - version "Oracle 12.2.0.1" → `ServerTooOld`.
- **`MetaQueue`.**
  - Ordering:
    - `Now` before `Soon` before `Later`, FIFO within;
    - the same key shares one job and raises its priority.
  - Slots:
    - a slot replaces its queued job and the old waiter gets `Superseded`;
    - a slot never replaces its running job;
    - a shared queued job is not superseded while another waiter holds it.
  - Withdrawing:
    - withdrawing the last waiter removes a queued job;
    - withdrawing from a running job leaves it running and `finish` returns no waiters;
    - `Explain` keys are never shared.
- **`RunShared` state.**
  - Dropped before start → never starts.
  - Dropped during statement k → one cancel request for k, no statement k+1, guard ROLLBACK still sent.
  - Dropped after finish → no request.
  - `Unavailable` → drains with no request.
  - Cancel after the statement ended → no request.
  - `cancel()` twice → one request.
- **Sessions.**
  - `TxnId`s from two sessions never collide.
  - A token issued by S2 and presented to S3 → new question.
  - S2's `LinkLost` bumps S2's epoch only.
  - `expect_epoch` checks the run's own session.
  - `commit` of another session's `TxnId` → `Gone`.
  - `open_session` at the limit → `Limit`.
  - Session ids reuse the lowest free number.
  - The merged `ConnectionEvents` order: `Capabilities`, then `Opened` + `State` per session; a session's events never come before its `Opened`; `Closed` is last.
- **Profile.**
  - A missing `max_sessions` → 4; out-of-range values are clamped.
  - `session_limit()` = 1 without confirm commits, `max_sessions` with it (Production always).

**Live tests** (`crates/db/tests/live.rs`, `JNANA_LIVE_TESTS=1`, local Docker only):
- **PostgreSQL / MariaDB.**
  - Server sessions after connect: S1 + control, plus the metadata session after the first metadata call (`pg_stat_activity` / `information_schema.PROCESSLIST` by application name or user).
  - `RunHandle::cancel` on `pg_sleep(30)` / `SLEEP(30)` ends it within 2 s.
  - Dropping the handle mid-run cancels; the next `SELECT 1` on that session succeeds.
  - With 20 `table_details` queued, a cancel still lands within 2 s.
  - A sink stopped early cancels through the control lane: the Activity line comes from the lane.
- **Oracle** (local Free):
  - as SYSTEM → `ControlSession`, and cancel of `DBMS_SESSION.SLEEP(30)` works;
  - as a user without ALTER SYSTEM → `Unavailable(NoPrivilege)`, and dropping the handle during `SLEEP(3)` drains, leaving the session usable;
  - `oracle_break_interrupts_sleep_and_session_stays_usable` (plain TCP, reset handshake): its pass is what sets `ORACLE_BREAK_VERIFIED` in QA;
  - the metadata session survives a dropped ticket mid-`DBMS_METADATA` (the next `ddl` call works).
- **Sessions per tab, every engine, confirm-commit, limit 3.**
  - Open S1–S3, and the 4th → `Limit`.
  - An UPDATE in S2 is invisible to S3. Commit in S3 commits nothing of S2's: a second connection still sees the old row. Then roll back S2.
  - Kill S2's backend → `SessionLost` for S2 only; S3's epoch is still 1.
  - `close_session(S3)` with an open transaction → the row is not committed.

**Headless UI tests** (`crates/app/tests`). These use test-support hooks: `RunHandle::for_test()` with a probe (cancel requested or dropped), a fake metadata replay on `Connections`, and `Connections::simulate_session(key)`.
- Closing a running tab requests one cancel, and the tab is gone at once.
- Cancel unavailable:
  - the Cancel button is disabled with the tooltip lines;
  - the gutter badge reads "Statement 4 running; cancel unavailable";
  - the status bar shows "Cancel unavailable";
  - Esc does nothing.
- Inspector: clicking through 10 tables sends at most one running and one queued read, and the last table's part is shown.
- Table tabs: switching through 5 sends no edit check for the tabs passed, and the front one is checked without a 1 s wait.
- Sessions (limit 4, confirm-commit):
  - tags S1–S3 and their titles;
  - "3 of 4 sessions" on the connection tab;
  - the popover rows and copy;
  - group tags and the status segment "Session 2 · shared by 2 tabs";
  - the strip "… in session 2 of nfs-prod (Production).";
  - Commit in S2's strip leaves S3's pending commit;
  - closing a solo tab with a transaction asks, and closing one tab of a group does not;
  - with limit 1, no tags, note or segment.
- Notices: a `SessionLost` for S2 goes to S2's last-run tab, not the front tab of S1.

**Unit tests in `connections`.**
- `plan_attach`: reuse an empty session, open, `Ask` versus `AutoJoin` by role, limit 1, prefer no transaction.
- The projection's aggregate link.
- `dialog/logic.rs`: `sessions_field` enabled and disabled with both hints, the summary "Confirm commits · Manual reconnect · 4 sessions", the diff "Sessions 4 → 2", and the clamp.

### Review rules (orchestrator, with grep)

Each grep below must find nothing outside the stated exceptions.

- **Cancel only on the control lane:**

  ```
  rg "pg_cancel_backend|KILL QUERY|CANCEL SQL|send_break" crates/db/src
  ```

  Allowed only in `control.rs` and the vendored driver.
- **No pools; metadata reads only in the metadata module:**

  ```
  rg "PgPool|MySqlPool|max_connections|meta_query" crates/db/src
  ```

  Allowed only in `meta.rs` and `meta/*`.
- **Never abort a run or a metadata job:**

  ```
  rg "\.abort\(\)" crates/db/src
  ```

  Allowed only for upkeep tasks and the Oracle timeout watchdog's timer.
- **The old run and cancel calls are gone from UI crates:**

  ```
  rg "\.(run_streaming|run_script|run_statement_at|explain)\(|connection\.cancel\(|conn\.cancel\(" crates/{query,app,connections,explorer,scripts,ui}/src
  ```

  Runs use `start_*`; cancel is `RunHandle::cancel`.
- **The readers' own limits are gone:**

  ```
  rg "in_flight|waiting:|EDIT_CHECK_AFTER|STILL_IN_FRONT|meta_waiting|meta_due|COLUMNS_SHARED_FOR|columns_shared" crates/{explorer,query}/src crates/db/src/oracle.rs
  ```

  The exceptions are `InFlight` / `lost_in_flight` from batch A, which are a different thing.
- **No metadata call through `on_tokio`:**

  ```
  rg "on_tokio\(.*(list_columns|list_objects|table_details|list_databases|list_schemas)" crates
  ```
- **Transactions keyed by session:**

  ```
  rg "HashMap<Uuid, (OpenTxn|RunWrites|T::Id)|last_ran: HashMap<Uuid" crates/{query,app}/src
  ```
- **Thin wrappers stay out of UI crates:**

  ```
  rg "\.(snapshot|in_transaction|is_alive|status|latency|auto_rollback_in|server_info|current_schema)\(\)" crates/{query,app,connections,explorer,ui}/src
  ```

  Nothing may hit `jnana_db::Connection`. UI crates read the projection by `SessionKey`.
- **Batch A rules still hold, per session:**
  - one `gate::guard`;
  - one automatic ROLLBACK sender (`session::start_upkeep`);
  - backend `execute` only in `exec`, `session_row` and `run_setup`;
  - every user-text path through `gated_run`.

### Build order (one agent)
1. **Profile.** `max_sessions`, `session_limit()`, serde and clamp, with tests.
2. **Split connect and backends** (`jnana-db`): `Transport`, `SessionBackend`, `MetaBackend`, and the dictionary readers moved to `meta/*`. S1 behaves exactly as today. Run `cargo check`.
3. **Control lane.** `control.rs`, `cancel_path` (pure, with tests), detection at connect, `Capabilities`. The PostgreSQL early-stop cancel and the Oracle watchdog move onto the lane. The vendored break plus reset goes behind `ORACLE_BREAK_VERIFIED = false`.
4. **Metadata scheduler.** The `MetaQueue` pure core with its tests, then the worker. Route every metadata call through it; remove the pools and `columns_shared`; ping through it.
5. **`RunHandle`.** `run_lock`, `RunShared` (pure state, with tests), the `start_*` API, and close with the bounded drain.
6. **`UserSession` and the per-session actors.** Move the session-bound API, add `open_session` / `close_session`, the merged `ConnectionEvents`, per-session upkeep, tokens and epochs, shared id counters, the tunnel-aware reconnect and `reconnect_lost`, and `ActivityEntry.session`.
7. **Live tests written.** Steps 1–6 are `jnana-db` only and compile on their own.
8. **Connections.** The projection by `SessionKey`, capabilities, the new events, `sessions.rs` (`plan_attach` pure, with tests), and the dialog Sessions field (logic first, then render per the mockup).
9. **Query.** `Running` owns the `RunHandle`; cancel through the handle; cancel-unavailable button, tooltip and gutter; `Transactions` by `SessionKey`; strip copy; guards; attach before the first run; per-session `expect_epoch`; the edit-check slot; completion.
10. **Explorer.** The inspector and explorer use the scheduler; the reader limits are removed.
11. **App/UI.** Workspace attach, detach and routing; the status bar segments; the session popover with Leave the group and Share; the tab tags; the connection tab note; the guards per session.
12. **Gated surfaces.** Build these only after approval (below): the join picker (until then, `Ask` → `AutoJoin`), the Share menu (until then the button is hidden), and the C1 copy (until then the strings are marked `TODO(C1)`).
13. **Docs.** HLD and tracker.

### Remaining before build (orchestrator → owner). No other product questions
- **Answered 3 Dec 2026 (project owner):** B1 approved (line 3 = "Ask your DBA for the privilege."); B2 approved (both pickers as a popover-row list with Cancel; drawn on the canvas before build step 12); C1 copy approved as drafted. Pickers drawn as canvas boards 5.1 (join a session) and 5.2 (share with another tab) and approved 3 Dec 2026. Batch A copy (lost/reconnecting lines, "Not run…", Oracle advice placeholders, "Session lost" rename) approved as built.
- **B1. Copy conflict in the approved cancel-unavailable tooltip.** Line 3 says "…or set a statement timeout in Safety", but on Oracle Jnana's statement timeout is enforced through the same cancel path (the watchdog sends `ALTER SYSTEM CANCEL SQL`). Without ALTER SYSTEM, and until the break is verified, a timeout cannot stop the statement either.
  - Proposal: line 3 becomes "Ask your DBA for the privilege."
  - 4.3 builds the first two lines now and line 3 after the answer.
- **B2. Two pickers were approved as behaviour but not drawn.**
  - The "which session to join" picker for a new tab at the limit.
  - What "Share with another tab…" opens.
  - Proposal for both: a small list in the popover's row style (tag, tabs, state), with Cancel.
  - The orchestrator draws them in the existing canvas before build step 12. The fallbacks above keep the build moving.
- **C1. Drafted copy (text only, existing styles; like batch A's D7).**
  - **Cancel unavailable, the other reasons' first line:**
    - `SessionIdUnknown`: "Stopping a statement on this server needs the session’s serial number, and {user} can’t read it (DBMS_DEBUG_JDWP isn’t available)."
    - `ServerTooOld`: "Stopping a statement needs Oracle 18c or later; this server is {version}."
    - `LaneFailed`: "Jnana couldn’t open the extra connection it uses to stop statements. It tries again on the next Cancel." plus the server's message.
  - **Guard title with sessions:** "Transaction open in session {n} of {name}" (only when the limit is above 1).
  - **`LeaveSession` body:** "Commit or roll back before this tab leaves session {n}. Cancel keeps it there."
  - **Leave the group at the limit**, a disabled tooltip: "All {limit} sessions are in use. Close a tab, or raise the limit in Safety."

### As built (batch B)
- Built in a separate cloud session on `phase4/batch-B`: 81bd205 (db), a4c43cd (UI), 918ea89 (headless tests). `cargo check --workspace --all-targets` clean.
- Deviations from the contract: `Plan` carries a `SessionId`, not a `SessionKey`; `SessionOpened` is republished after a session reconnects (new pid in the status bar); `RunHandle::canceller()` → `RunCancel` lets a tab cancel from another task; `LaneFailed` keeps Cancel enabled (retried on next Cancel) while the status bar says "Cancel unavailable".
- Gaps: closed in 0af41c5 (LeaveSession guard on moving a tab, and the four remaining headless tests). No new Oracle reset-handshake work; the live break test decides `ORACLE_BREAK_VERIFIED`.
- PR #61 fix copy approved 4 Dec 2026: the Sessions hint, "Not run: the session was closed.", "The cancel request got no answer within 5 s."
- Drafted copy, approved 4 Dec 2026 (project owner): "Couldn’t open a session" problem; "Running…" in the session list when the statement number is unknown; join picker placement (under the tab strip, right end); Activity lines `-- open session S2 …`, `-- close session S2`, `-- open control lane …`, `-- open metadata session`, `-- cancel (break)`.

## Contract: batch C (steps 6 and 7)

**Today (phase4/batch-B, 633c8b7).**

*Engines (R6)*
- **No engine boundary in `jnana-db`.** Engine knowledge is spread across modules as `match engine` arms:
  - `sql.rs`: lexer, splitting, quoting, `txn_effect`, schema switch (84 matches);
  - `safety.rs`: classification, implicit commits, setup and safety statements (47);
  - `gate.rs`: read-only and autocommit switch patterns (14);
  - `session.rs`: `TxnStep::with`;
  - `sql/table_query.rs`: `literal`, paging syntax;
  - `sql/edits.rs`: `INSERT … DEFAULT VALUES` forms;
  - `plan.rs`, `inspect.rs` (PostgreSQL's composed `CREATE TABLE`), `control.rs` (`cancel_path` and the cancel statements), `connect.rs`.
- **What batch B already split per engine.**
  - `SessionBackend::{Postgres(PgSession), MySql(MySession), Oracle(OraSession)}` in `postgres.rs` / `mysql.rs` / `oracle.rs`, with `execute`, `ping`, `close` and `target`.
  - `meta::MetaBackend::{Postgres(PgMeta), MySql(MyMeta), Oracle(OraMeta)}`, with the dictionary readers in `meta/{postgres,mysql,oracle}.rs` behind the `MetaQueue` scheduler.
  - `control::Capabilities { cancel, session_limit }`, published as `ConnectionEvent::Capabilities`.
- **Engine knowledge in UI crates.**
  - `app/src/workspace.rs::session_label`: pid / thread / SID.
  - `explorer/src/model.rs::preferred_schema`: default schema per engine.
  - `explorer/src/inspector.rs`: `engine == Postgres` decides "composed" DDL.
  - `query/src/logic.rs`: `table_query_sql` (LIMIT vs FETCH FIRST), `extra_keyword_ranges`, `dialect_hint`.
  - `query/src/complete.rs::insert_ident`: the MySQL rule.
  - `query/src/formats.rs`: Oracle writes one INSERT per row.
  - `query/src/statements.rs::classify`: a UI-side verb classifier for the gutter and the Statements dialog. `tab/session_ui.rs::after_run` also uses it (marked `TODO(step 6)`).
  - `connections/src/dialog/logic.rs`: `read_only_summary`, `read_only_enforced_note`, `oracle_read_only_advice`.
  - `Engine::Postgres` used as a fallback in `tab.rs`, `complete.rs`, `file_tab.rs`, `inspector.rs` and `sessions_ui.rs`.

*Generated edits (D6)*
- **The SQL.** `sql::edit_statements` writes every value as a literal (`sql::literal`). The types come from the grid's result `Column.type_name`, which is the driver's type name (for example `INT8`), not the catalog's.
- **How edits are applied.** `UserSession::apply_edits(target, columns, key_columns, changes)` rebuilds the statements. Under `run_lock` and `UNRECORDED` it sends `BEGIN`, then each statement as `Origin::User` / `Source::Generated` through `gated_run`, checks the row counts, and sends `COMMIT`.
  - It does this on every connection, including confirm-commit ones. HLD 9 ("Browsing and editing a table") says the transaction stays pending there; the code commits.
- **The Review dialog.** `table_query.rs::review` builds `sql::edit_script` (literal, `BEGIN; … COMMIT;`) separately from what `apply_edits` later builds. `edit::ReviewPanel` shows it highlighted.
- **No bind path on user sessions.** PostgreSQL and MySQL `execute` use `sqlx::raw_sql`; Oracle calls `session.execute(stmt, &[])`. Only Oracle's dictionary reads bind, and `oracle::traced_sql` logs their values on the first line (`… -- 'APP', 'O''BRIEN'`).
- **MySQL quoting.** `quote_literal` doubles backslashes whatever the session's `sql_mode` is. Under `NO_BACKSLASH_ESCAPES` that writes wrong data; this is R6's correctness risk. The profile already has a `sql_mode` setting.

*Explorer*
- **One fixed tree shape.** schema › object › column, or kind › object › column under Group by › Object type (`model::build_groups`, `group_by_kind` over the closed `ObjectKind` list).
- **Node ids.** `s␟schema`, `o␟schema␟name`, `c␟…`.
- **Who loads the schema.** The explorer loads it and stores it in `Connections` (`explorer/src/schema.rs`). DDL invalidation logic also lives in the explorer: `ddl_action`, `stale`, `lost`, `DDL_RELOAD_DELAY` (300 ms), `link_action`.

*Connections (R6)*
- **One entity holds everything.** `Connections` (`connections/src/model.rs`, 1166 lines) holds:
  - profiles and `Store`, store errors, recent hosts, `hold`, `pending_schema`;
  - live connections, the `Projection` and per-connection bridges;
  - attachments and groups (batch B);
  - the active connection;
  - the schema cache, `session_schemas`;
  - `ActivityLog` and `History`.
- **One event enum.** `ConnectionsEvent` has 11 variants. About 200 call sites use `Connections::global` / `ConnectionsEvent`.
- **Activity is broadcast.** `queue_activity` emits `ActivityChanged` once per 16 ms frame, also checks session schemas, and calls `cx.notify()` on the whole model.
  - Every query tab owns an `ActivityView` (`query/src/tab.rs:429`). Each one clones `log.snapshot()` (up to 5,000 entries) on every broadcast, shown or not.
  - Query depends on `jnana-activity` (`tab.rs:33`, `OutputKind::Activity`).
- **Leftover wrappers.** `Connection::{snapshot, in_transaction, is_alive, status, latency, auto_rollback_in, server_info, current_schema}` still exist, marked `TODO(step 7)` (`crates/db/src/lib.rs:1151–1190`).

*Shell*
- **Size.** `workspace.rs` (2988 lines) plus `workspace/{connection,files,restore_ui,sessions_ui}.rs`.
- **Events it routes.** `ExplorerEvent`, `InspectorEvent`, `ScriptsViewEvent` and `QueryTabEvent`, each with its own match. The palette calls `Workspace` methods directly (`open_table_tab`, `open_script`, `open_connection`).
- **Feature logic it holds:**
  - the session list popover and the pickers (`sessions_ui.rs`);
  - the schema menu (`schema_menu`, `schema_choices`, `objects_label`);
  - `uncommitted_pill`, `close_warning`, `connection_settings`;
  - `session_label(engine)`.

*From batches A and B, kept as they are.* The pure gate and `gated_run` with per-session `TokenBook`s; epochs and `SessionLost` per session; `UserSession` per tab with `SessionKey` projections and attachments; `RunHandle` (cancel on drop, then drain); the control lane; the `MetaQueue` scheduler. Batch C changes none of their behaviour.

**After batch C.**
- **Four parts per engine.** Each engine lives under `crates/db/src/engine/<name>/` as:
  - a **Dialect**: splitting, classification, transaction effects, implicit commits, quoting, literal rendering for display, placeholders;
  - a **Catalog**: dictionary readers plus the tree shape it declares;
  - a **SessionDriver**: execute with or without binds, streaming, cancel strategy, setup.
  - A static **EngineCapabilities** descriptor that the gate and the UI read.
- **Engine knowledge leaves the UI crates.** Adding a fourth engine means a new module, the `Engine` variant, and its profile and transport fields. Nothing changes in query, explorer, app or activity.
- **Generated edits run with bind variables.** Review and the log show the SQL with its placeholders, the bound values, and a literal preview for copying. Reads (table query, filters, paging, COUNT wrap, preview) stay literal.
- **The schema tree.** It is built from the catalog's declared levels and looks exactly as it does today.
- **Connections becomes four models:**
  - `ProfileStore`;
  - `ConnectionRegistry` (the projection, with lifecycle and attachments);
  - `SchemaCatalog` per connection (versioned, invalidated by `DdlExecuted`);
  - `StatementLog`: the db ring, read by sequence number.
- **Activity pulls by cursor.** Query no longer depends on Activity; the shell composes the Activity pane.
- **The shell only composes and navigates.** Features emit one typed `Intent`, the shell handles it in one place, and feature logic moves back to its crates.

---

### `jnana-db` (db-owner: 6.1, 6.2, and the db part of 7.2)

#### 1. Module layout (6.1)

```
crates/db/src/engine/mod.rs              pub mod engine: Dialect, Catalog, SessionDriver, EngineCapabilities, CatalogShape, dispatch
crates/db/src/engine/postgres/{mod,dialect,catalog,driver}.rs
crates/db/src/engine/mysql/{mod,dialect,catalog,driver}.rs
crates/db/src/engine/oracle/{mod,dialect,catalog,driver}.rs
```

- **What moves.**
  - `postgres.rs` / `mysql.rs` / `oracle.rs` → `engine/<e>/driver.rs`.
  - `meta/{postgres,mysql,oracle}.rs` → `engine/<e>/catalog.rs`.
  - The engine arms of `sql.rs`, `safety.rs`, `gate.rs` (switch patterns), `session.rs` (`TxnStep::with`), `sql/table_query.rs` (`literal`, paging), `sql/edits.rs`, `plan.rs` (per-engine plan parsing), `inspect.rs` (PostgreSQL composed DDL) and `control.rs` (cancel statements and `cancel_path` inputs) → `engine/<e>/*`.
- **What stays engine-neutral.**
  - `control.rs`: the lane mechanics.
  - `meta.rs`: `MetaQueue` and the worker.
  - `session.rs`: the core.
  - `gate.rs`: the policy itself.
  - `user.rs`, `run.rs`, `stream.rs`.
- **Public free functions keep their signatures.** Examples: `sql::split_statements(src, engine)`, `sql::quote_ident`, `safety::classify`, `gate::switches_read_only_off`, `jnana_db::preview_sql`. Each becomes a one-line dispatch into the engine module.
  - Their existing unit tests move verbatim and must pass unchanged. They are the parity tests for the move.
- **Trait shape.** The owner chooses between trait objects and enum dispatch, and says which in the report. The contract is the module boundary and the review grep, not the exact trait.
- **Trait outlines.** Async methods return `futures::future::BoxFuture`; no new dependency.

```rust
// crates/db/src/engine/mod.rs
pub trait Dialect: Send + Sync + 'static {
    fn engine(&self) -> Engine;
    // lexing and splitting (from sql.rs)
    fn tokenize(&self, src: &str) -> Vec<sql::Token>;
    fn split(&self, src: &str) -> Vec<Range<usize>>;
    // classification (from safety.rs, gate.rs, session.rs)
    fn classify(&self, stmt: &str) -> StatementClass;
    fn statement_kind(&self, stmt: &str) -> StatementKind;           // Read | Write | Ddl, presentation (replaces query::statements::classify)
    fn txn_step(&self, stmt: &str, autocommit_off: bool) -> session::TxnStep;
    fn implicit_commit(&self, stmt: &str) -> bool;
    fn outside_transaction_verb(&self, stmt: &str) -> Option<String>;
    fn switches_read_only_off(&self, stmt: &str) -> bool;
    fn switches_autocommit_on(&self, stmt: &str) -> bool;
    fn server_rolled_back(&self, message: &str) -> bool;
    fn failed_commit_rolled_back(&self, message: &str) -> bool;
    // writing SQL
    fn quote_ident(&self, ident: &str) -> String;
    fn quote_literal(&self, s: &str, style: LiteralStyle) -> String;
    fn literal(&self, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String;   // display and reads only
    fn placeholder(&self, n: usize, bind: &bind::Bind) -> String;                            // section 2
    fn insert_defaults(&self, table: &str, first_column: &str) -> String;
    fn table_query(&self, target: &sql::TableRef, q: &sql::TableQuery, page: Option<(usize, usize)>) -> String;
    fn preview(&self, schema: &str, name: &str, limit: usize, one_line: bool) -> String;     // replaces query::logic::table_query_sql
    fn schema_switch_sql(&self, schema: &str, search_path: Option<&str>) -> String;
    fn completion_ident(&self, name: &str) -> String;                                         // replaces query::complete::insert_ident
    fn extra_keyword_ranges(&self, sql: &str) -> Vec<Range<usize>>;                           // replaces query::logic::extra_keyword_ranges
}

/// How literals are written for display (preview, export). Default: today's rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiteralStyle { pub mysql_backslash_escapes: bool /* false under NO_BACKSLASH_ESCAPES */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatementKind { Read, Write, Ddl }    // moved from jnana-query, same doc and `note()` / `is_change()`

pub trait Catalog: Send + Sync + 'static {
    fn shape(&self) -> &'static CatalogShape;
    /// The containers a new session lands in, best first (replaces explorer::model::preferred_schema's match).
    fn default_containers(&self, info: &ServerInfo) -> Vec<String>;
    /* the dictionary readers over MetaBackend, moved from meta/*: list_objects, list_columns,
       table_details_part, ddl, list_databases, list_schemas, explain (Oracle) */
}

pub trait SessionDriver: Send + Sync {
    fn execute<'a>(&'a self, stmt: &'a str, binds: &'a [bind::Bind], sink: &'a mut stream::Sink<'_>,
                   early_stop: Option<&'a control::Canceller>) -> BoxFuture<'a, Result<Exec>>;
    fn ping(&self) -> BoxFuture<'_, bool>;
    fn close(&self) -> BoxFuture<'_, ()>;
    fn target(&self) -> control::Target;
}

impl Engine {
    pub fn dialect(self) -> &'static dyn Dialect;
    pub fn capabilities(self) -> &'static EngineCapabilities;
}
```

#### 2. Capabilities and catalog shape (6.1)

```rust
// crates/db/src/engine/mod.rs
#[derive(Debug, PartialEq, Eq)]
pub struct EngineCapabilities {
    pub engine: Engine,
    pub server_read_only: bool,        // PG, MySQL true; Oracle false (dialog summary, Oracle advice, D5)
    pub transactional_ddl: bool,       // PG true; MySQL, Oracle false (ImplicitCommit)
    pub explain_analyze: bool,         // Oracle false (RefuseReason::AnalyzeUnavailable)
    pub begins_explicitly: bool,       // PG, MySQL send BEGIN; Oracle opens implicitly
    pub session_noun: &'static str,    // "pid" | "thread" | "SID" (status bar, session list)
    pub multi_row_insert: bool,        // Oracle false (SQL INSERT export)
    pub ddl_source: DdlSource,         // Composed (PG) | Server
    pub bind_style: BindStyle,         // Dollar ($1) | Question (?) | Colon (:1)
    pub catalog: &'static CatalogShape,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum DdlSource { Composed, Server }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum BindStyle { Dollar, Question, Colon }

#[derive(Debug, PartialEq, Eq)]
pub struct CatalogShape {
    /// Container levels above objects, outermost first. Every engine in this batch declares one.
    pub containers: &'static [ContainerLevel],
    /// Object kinds the engine lists, in tree order (Group by › Object type).
    pub kinds: &'static [ObjectKind],
    pub object_children: ObjectChildren,           // Columns
}
#[derive(Debug, PartialEq, Eq)]
pub struct ContainerLevel {
    pub key: &'static str,      // "schema": node-id prefix and the Group by preference
    pub title: &'static str,    // "Schema": Group by menu item
    pub noun: &'static str,     // "schema": "Refresh schema", "Reloads {name} tables…"
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ObjectChildren { Columns }

// control::Capabilities gains:
pub struct Capabilities { pub engine: &'static EngineCapabilities, pub cancel: CancelPath, pub session_limit: u8 }
```

- **What each engine declares.** PostgreSQL, MySQL and Oracle each declare `containers: [Schema]` with noun "schema" (open item C6), plus their own `kinds`. MySQL has no materialized views. `group_by_kind` already drops empty kinds, so the tree is unchanged.
- **A second container level is out of scope.** A level such as SQL Server's database › schema would add `DbObject::database`; not in this batch. `CatalogShape` debug-asserts `containers.len() == 1`, and the explorer's ids are generic (see `jnana-explorer`).
- **The gate reads capabilities.** It reads `EngineCapabilities` (`explain_analyze`, `transactional_ddl`) instead of matching `Engine`. `gate::evaluate` / `gate::guard` keep their signatures and stay pure. The batch A gate tests pass unchanged.

#### 3. Bound edits (6.2, decided: bind variables)

```rust
// crates/db/src/bind.rs (new, pub mod bind)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub column: String,              // for review, messages and the log
    pub value: Option<String>,       // None = NULL; the text the grid holds
    pub kind: ValueKind,             // from the column type: how the driver sends it and the dialect renders it
    pub bind_type: Option<String>,   // the catalog's base type, when the dialect needs it (PostgreSQL)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundStatement {
    pub sql: String,                 // with the engine's placeholders
    pub binds: Vec<Bind>,            // in placeholder order
}
impl BoundStatement {
    /// Display only: the statement with each value written as a literal (Dialect::literal).
    pub fn literal(&self, engine: Engine, style: LiteralStyle) -> String;
    /// "$1 = 'cancelled', $2 = 10": the values line of the log and Review (copy C3/C4).
    pub fn values_line(&self, engine: Engine, style: LiteralStyle) -> String;
    /// The one-line logged form: first line of `sql`, then "  -- " + values_line (as oracle::traced_sql does today).
    pub fn logged(&self, engine: Engine, style: LiteralStyle) -> String;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindError { NotANumber { column: String, value: String }, /* … owner adds others it finds */ }
```

```rust
// crates/db/src/sql/edits.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditColumn { pub name: String, pub type_name: String, pub bind_type: Option<String> }   // from the catalog when known

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditStep { pub change: usize /* index into the changes given */, pub verb: &'static str, pub statement: BoundStatement }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan { pub engine: Engine, pub target: TableRef, pub steps: Vec<EditStep> }

/// Updates, then deletes, then inserts (today's order); an update that sets nothing is skipped.
pub fn edit_plan(engine: Engine, target: &TableRef, columns: &[EditColumn], key_columns: &[usize],
                 changes: &[RowChange]) -> Result<EditPlan, BindError>;
impl EditPlan {
    pub fn is_empty(&self) -> bool;
    pub fn bound_script(&self) -> String;                          // BEGIN; (unless Oracle) … COMMIT;, placeholders, values lines per C2
    pub fn literal_script(&self, style: LiteralStyle) -> String;   // today's edit_script output, byte for byte
}

// crates/db/src/lib.rs
pub struct ColumnInfo { /* … */ pub bind_type: Option<String> }   // PG: format_type(atttypid, NULL); others None
pub struct AppliedEdits { pub statements: usize }                  // `sql` goes: Review holds the plan

// crates/db/src/user.rs
impl UserSession {
    /// Runs `plan` in one transaction of this session, with binds. Same rules as today: refused while
    /// the session has a transaction; each step must change exactly one row (MySQL update: 0 or 1);
    /// any failure rolls everything back.
    pub async fn apply_edits(&self, plan: &EditPlan) -> Result<AppliedEdits>;
    /// The literal style of this session, for previews (MySQL: from @@session.sql_mode, read at connect).
    pub fn literal_style(&self) -> LiteralStyle;
}
```

- **What you reviewed is what runs.** `apply_edits` takes the plan the Review dialog showed. `edit_statement`, `edit_statements` and `edit_script` stop being public. The literal forms survive only as `EditPlan::literal_script`, which keeps today's tests as its expected output.
- **Placeholders.** `Dialect::placeholder(n, bind)`:
  - **PostgreSQL:** `CAST($n AS <bind_type>)`, values sent as text (`Option<String>`), so the server converts them by the column's type.
    - `bind_type` is the base type without modifiers, `format_type(atttypid, NULL)`.
    - The reason: an explicit cast to `varchar(5)` truncates silently, where today's literal assignment fails with "value too long". The modifier must not be in the cast.
    - With no catalog type, it is a bare `$n`.
  - **MySQL:** `?`, values sent as text. Booleans are normalised to `1` / `0` as `literal` does today.
  - **Oracle:** `:n`.
    - Numbers bind as `Value::Number(OracleNumber::new(v))`, never as text, so `NLS_NUMERIC_CHARACTERS` can't change them. A value that isn't a number is rejected: `BindError::NotANumber`, copy C5.
    - Dates and timestamps are wrapped exactly as `literal`'s `oracle_temporal` does today (`TO_DATE(:n, 'YYYY-MM-DD HH24:MI:SS')`, `TO_TIMESTAMP(…)`, chosen by the value's shape). RAW is wrapped as `HEXTORAW(:n)`.
    - Everything else binds as `Value::String`.
  - A NULL key is still `col IS NULL`, with no bind.
- **The driver.** `SessionDriver::execute(stmt, binds, …)`:
  - With empty `binds`, PostgreSQL and MySQL keep `raw_sql` (the simple protocol), so typed scripts behave exactly as today.
  - With binds, they use `sqlx::query_with(…).persistent(false)`, so no prepared statement stays behind on the server.
  - Oracle passes the values to `session.execute(stmt, &values)`.
- **`exec` takes a statement with binds.** `exec(stmt: Stmt<'_>, …)` with `pub(crate) struct Stmt<'a> { text: &'a str, binds: &'a [Bind] }` and `impl From<&str>`.
  - Binds come only with `Source::Generated` from `apply_edits` (`debug_assert!`). `Source::Typed` never carries binds.
  - The gate sees `text`. `gated_run(Source::Generated, texts, …)` is unchanged.
  - The backend `execute` call sites stay `exec`, `session_row` and `run_setup`.
- **The log (D5).**
  - `ActivityEntry` gains `pub binds: Option<Arc<BoundStatement>>`; its `sql` is the SQL with placeholders.
  - `Tracer::record_bound(origin, &BoundStatement, started, status)` logs it as `Origin::User`, as edits are today.
  - History is unchanged: edits stay `UNRECORDED`.
- **What the session records.** `Input::StatementFinished.statement` for a bound statement is `BoundStatement::logged(..)`. So `TxnInfo.writes`, `LostTxn.writes` and the refusal log show values, not bare `$1`.
- **`LiteralStyle`.**
  - MySQL reads `@@session.sql_mode` once per session, at setup, as Internal, logged (open item C9).
  - `mysql_backslash_escapes = !sql_mode.contains("NO_BACKSLASH_ESCAPES")`.
  - The other engines use the default.
- **Reads stay literal (D6 holds for reads; C8).** `table_query`, `table_query_page`, `table_count_query`, `where_clause`, `preview_sql` and the COUNT wrap are unchanged.
- **The `TODO(step 6)` in `after_run`.** `StreamSummary` and `StatementResult` gain `pub kind: StatementKind`, from the session's own `Dialect::statement_kind` at exec time. The UI reads that instead of classifying.

#### 4. Statement log read by cursor (db part of 7.2)

```rust
// crates/db/src/lib.rs
pub struct LogPage { pub entries: Vec<ActivityEntry>, pub last_seq: u64, pub missed: u64 }
impl ActivityLog {
    /// Entries with seq > `after`, oldest first, at most `max`; `missed` counts entries after `after`
    /// that the ring already dropped (CAP 5_000, drops 500 at a time, as today).
    pub fn read(&self, after: u64, max: usize) -> LogPage;
    /// Last seq, updated on every push and clear; runtime-agnostic (tokio::sync::watch).
    pub fn watch(&self) -> tokio::sync::watch::Receiver<u64>;
    /// Count of entries kept, by origin (O(1), maintained on push and trim).
    pub fn counts(&self) -> (usize /* user */, usize /* all */);
}
```
- **What goes.** `snapshot()` is removed. `since()` becomes `read(after, usize::MAX).entries`.
- **What stays.** `clear()` keeps its rule: the sequence keeps growing.

#### 5. Removed public API
- `Connection::{snapshot, in_transaction, is_alive, status, latency, auto_rollback_in, server_info, current_schema}` (the `TODO(step 7)` wrappers).
- `sql::{edit_statement, edit_statements, edit_script}` (now private), `AppliedEdits::sql`, `ActivityLog::snapshot`.

---

### `jnana-query` (query-owner: 6.1 UI part, 6.2 UI part, 7.2)

- **Engine knowledge out.**
  - `logic::table_query_sql` → `engine.dialect().preview(…, one_line: true)`.
  - `extra_keyword_ranges` and `dialect_hint` → db.
  - `complete::insert_ident` → `Dialect::completion_ident`.
  - `formats.rs` reads `capabilities().multi_row_insert`.
  - `statements::classify` and `StatementKind` are deleted. `Statements::parse` uses `Dialect::statement_kind`, and `jnana_query::StatementKind` re-exports the db type, so the gutter and the dialog keep their copy.
  - `after_run` reads `StreamSummary.kind`, and its `TODO(step 6)` goes.
  - The `Engine::Postgres` fallbacks become `Option<Engine>`: no engine means no dialect-specific behaviour.
- **Review (6.2).** `table_query.rs::review` builds the plan once: `EditColumn`s come from `TableMeta::Ready`'s catalog columns, matched to the grid's columns by name.
  - A grid column with no catalog match keeps the grid's type and `bind_type: None`. Cells stay editable, as today.
  - `edit_plan(…)` → `EditPlan`. On `Err(BindError)`, the Review dialog shows the C5 error instead of SQL.
  - `ReviewPanel::new(plan, style, summary)` renders per the approved C2.
  - Until C2 is approved, it shows `plan.literal_script(style)` in today's box, which is visually identical to today, marked `TODO(C2)`. Apply still runs bound.
  - `apply` calls `session.apply_edits(&plan)`, the plan the panel holds. The panel's error box ("Rolled back. Nothing was changed.") is unchanged.
- **Activity, the crate (`crates/activity`, 7.2).**
  - `ActivityView` keeps a `cursor: u64` and its entries (newest first, at most 5,000). It reads only what it has not seen: `StatementLog::read(cursor, 5_000)`.
  - It reads on `LogEvent::Appended` only if it has been painted since its last read: a flag set in `render`. Otherwise it reads when next rendered, deferred out of render.
  - `missed > 0` follows C7. `LogEvent::Cleared` resets it.
  - The "show internal" preference re-filters locally, without a new read.
  - A bound entry renders per C3. Copy cell and Copy row follow C3, and "Copy as literal SQL" is added only if C3 approves it.
- **Query does not depend on Activity (7.2).**
  - `jnana-activity` leaves `crates/query/Cargo.toml`.
  - `QueryTab` gets its Activity pane from `jnana_ui::panes::activity(window, cx) -> Option<ActivityPane>`, where `ActivityPane { view: AnyView, count: Rc<dyn Fn(&App) -> usize> }`. The app registers the factory (shell, below). `OutputKind::Activity` stays.
  - The tab label count comes from `count`.
- **Readers move to the new models.** `Connections::global` becomes `ConnectionRegistry` / `ProfileStore` / `SchemaCatalog` / `StatementLog`, per call. Completion reads `SchemaCatalog::snapshot(id)`.

### `jnana-explorer` (explorer-owner: 6.3, and adopting 7.1)

- **Tree from the shape (6.3).**
  - `model::build_groups(objects, shape: &CatalogShape, group, sort, preferred)`. Container groups use `shape.containers[0]`; `group_by_kind` iterates `shape.kinds`.
  - The Group by menu items read `ContainerLevel::title` and "Object type". The Refresh tooltip reads `noun`.
  - `preferred_schema` asks `Catalog::default_containers(info)` through `capabilities().catalog` (or `connection.default_containers(..)`), with no `match engine`.
  - Node ids become generic, `container_id(&[&str])`, `object_id(&[&str], name)`, and are **byte-identical** to today's for one level. So expansion, selection, favorites and the goldens are untouched.
  - The inspector's `composed` reads `capabilities().ddl_source == Composed`.
- **The `SchemaCatalog` takes over loading (7.1).** `load_objects`, `stale`, `ddl_action`, `DDL_RELOAD_DELAY` and the lost and reload half of `link_action` move to `SchemaCatalog`.
  - The explorer calls `SchemaCatalog::ensure(id, Soon)` for the active connection and `ensure(id, Later)` on activate.
  - It rebuilds on `CatalogEvent::Changed { connection, version }` when the version differs from the one its groups were built from.
  - It keeps only tree state: groups, expanded, columns cache, filter, favorites.
  - `explorer/src/schema.rs` goes.
- **The palette (`app/src/palette.rs`).** It reads `SchemaCatalog::snapshot(id)` and emits `Intent`s instead of calling `Workspace` (see the shell, 7.3).
- **Explorer and inspector intents (7.3).** `ExplorerEvent` and `InspectorEvent` are replaced by `Intent`. Only `InspectorEvent::Close` stays, as `Intent::HideDetails`.

### `jnana-connections`, `jnana-app`, `jnana-ui` (shell-owner: 6.1 UI part, 7.1, 7.3)

#### 7.1 Split Connections

```rust
// crates/connections/src/profiles.rs
pub struct ProfileStore { /* profiles, Store, store_error, recent hosts, hold, pending_schema */ }
pub enum ProfileEvent { Changed }
impl ProfileStore {
    pub fn global(cx: &App) -> Entity<Self>;
    pub fn profiles(&self) -> &[ConnectionProfile];
    pub fn profile(&self, id: Uuid) -> Option<&ConnectionProfile>;
    pub fn save(&mut self, p: ConnectionProfile, cx: &mut Context<Self>);
    pub fn delete(&mut self, id: Uuid, cx: &mut Context<Self>);
    pub fn store_error(&self) -> Option<&SharedString>;
    pub fn password_storage(&self) -> Option<jnana_db::store::PasswordStorage>;
    pub fn recent_hosts(&self) -> Vec<jnana_db::RecentHost>;
    pub fn note_recent_host(&self, p: &ConnectionProfile);
}

// crates/connections/src/registry.rs: today's Connections minus profiles, schema cache and log
pub struct ConnectionRegistry { /* sessions, projection, bridges, attachments, opening, active, session_schemas, test fakes */ }
pub enum RegistryEvent {
    StatusChanged(Uuid), SessionsChanged(Uuid), ActiveChanged(Option<Uuid>), SessionSchemaChanged(Uuid),
    TxnChanged(SessionKey), TxnEnded(SessionKey, TxnEnding), DdlExecuted(Uuid), SessionNotice(SessionKey, SessionNotice),
}
// Methods move unchanged: connect, disconnect, reconnect, status, is_lost, link, snapshot, txn, any_txn,
// server_info, latency, capabilities, session_limit, sessions, user_session, current_schema,
// schema_switch_sql, set_current_schema, connection, metadata, active, set_active, activate_idle,
// clear_active, attach/join/leave_group/detach/session_of/tabs_of, simulate_*, push_*.

// crates/connections/src/catalog.rs
pub struct SchemaCatalog { /* per connection: CatalogEntry; debounce task per connection */ }
#[derive(Clone)] pub struct CatalogEntry { pub version: u64, pub snapshot: Option<Arc<SchemaSnapshot>>, pub state: CatalogState }
#[derive(Clone, PartialEq)] pub enum CatalogState { Empty, Loading, Ready, Stale, Failed(SharedString) }
pub enum CatalogEvent { Changed { connection: Uuid, version: u64 } }
impl SchemaCatalog {
    pub fn global(cx: &App) -> Entity<Self>;
    pub fn get(&self, id: Uuid) -> Option<&CatalogEntry>;
    pub fn snapshot(&self, id: Uuid) -> Option<Arc<SchemaSnapshot>>;
    /// Loads when Empty, Stale or Failed (one load per connection at a time, list_objects at `priority`).
    pub fn ensure(&mut self, id: Uuid, priority: MetaPriority, cx: &mut Context<Self>);
    /// Refresh: reloads now even when Ready.
    pub fn reload(&mut self, id: Uuid, cx: &mut Context<Self>);
    pub fn schema_names(&self, id: Uuid) -> Vec<(SharedString, usize)>;   // moved from Connections
}
// pure core, unit-tested: CatalogCore::apply(&mut self, CatalogInput) -> Vec<CatalogOutput>

// crates/connections/src/log.rs
pub struct StatementLog { /* ActivityLog, History, watch task, frame flush */ }
pub enum LogEvent { Appended { last_seq: u64 }, Cleared }
impl StatementLog {
    pub fn global(cx: &App) -> Entity<Self>;
    pub fn activity(&self) -> &ActivityLog;          // for jnana-db (Connection::open) and the dialog's test run
    pub fn history(&self) -> Option<Arc<History>>;
    pub fn read(&self, after: u64, max: usize) -> LogPage;
    pub fn counts(&self) -> (usize, usize);
    pub fn clear(&mut self, cx: &mut Context<Self>);
}
```

- **`Connections` and `ConnectionsEvent` are deleted.** No alias is kept (review grep). `init` installs the four globals; `init_for_test` installs them without a store. The `connections` lib re-exports change to match.
- **`SchemaCatalog` rules.**
  - `version` goes up by 1 on every new snapshot and on every invalidation.
  - `RegistryEvent::DdlExecuted(id)` → `Stale`. If the entry was `Ready` or `Loading`, one reload follows 300 ms after the last DDL (the explorer's rule today, moved here; an injected clock lets tests skip the wait).
  - A session that is back after `SessionLost` → `Stale`, keeping the snapshot shown.
  - Disconnect, failure or a fresh connect drops the entry.
  - Loads go through `ConnectionRegistry::metadata(id)` (the scheduler), so the fake metadata of headless tests works unchanged.
- **`StatementLog` rules.**
  - One GPUI task awaits `ActivityLog::watch()` and emits `Appended` at most once per frame. The 16 ms coalescing moves here from `queue_activity`.
  - That covers lane entries too: metadata and control lines announce themselves, which `LogAppended` session events never did.
  - Nothing calls `cx.notify()` on other models for a log append.
- **The session-schema check moves.** `check_session_schemas`, piggybacked on `queue_activity` today, moves to the registry on the session `LogAppended` events, coalesced per frame. `SessionSchemaChanged` is unchanged.
- **Dialog safety descriptors (6.1).** `read_only_summary`, `read_only_enforced_note` and the condition of `oracle_read_only_advice` read `profile.engine.capabilities().server_read_only`. Copy is unchanged; the engine name comes from `engine.label()`.
  - The connect fields that genuinely differ per engine stay in `dialog/**` and `core_api.rs`: TNS, wallet, sections per engine, ports, URL hints.

#### 7.3 Typed intents, thin shell

```rust
// crates/ui/src/intent.rs (new, pub mod intent; ui gains uuid.workspace = true)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    OpenTable { connection: Uuid, schema: SharedString, name: SharedString },
    OpenSql { connection: Uuid, sql: String, run: bool },
    OpenFile { path: PathBuf, connection: Option<Uuid> },
    OpenConnection(Uuid),
    ShowDetails { connection: Uuid, schema: SharedString, name: SharedString },
    HideDetails,
    GoToTab(TabTarget),
    InsertText(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabTarget { LastTableTab, Tab(EntityId) }

// crates/ui/src/panes.rs (new): the shell registers feature panes other features embed
pub struct ActivityPane { pub view: AnyView, pub count: Rc<dyn Fn(&App) -> usize> }
pub fn register_activity(factory: fn(&mut Window, &mut App) -> ActivityPane, cx: &mut App);
pub fn activity(window: &mut Window, cx: &mut App) -> Option<ActivityPane>;
```

- **Who emits intents.** Explorer, Inspector and ScriptsView (only `OpenFile`; `Renamed` and `Trashed` stay `ScriptsViewEvent`) implement `EventEmitter<Intent>`. The palette and the session popover call `Workspace::handle_intent`.
- **One handler.** The workspace has one `fn handle_intent(&mut self, intent: &Intent, window, cx)`. The per-feature matches for navigation go.
  - `QueryTabEvent` stays: it is window bookkeeping (title, running, file and save state, cursor, picker), not navigation.
- **Feature logic leaves `crates/app/src/workspace*`.** Destinations:
  - `sessions_ui.rs` (session list popover, join and share pickers) → `jnana-connections::sessions_ui`. The shell only places it.
  - `schema_menu`, `schema_choices`, `objects_label` → `jnana-connections::schema_menu`, reading `SchemaCatalog` and the registry.
  - `uncommitted_pill` and `close_warning` → `jnana-query::txn` (query-owner; copy unchanged).
  - `connection_settings` → `ConnectionProfile::connect_settings_eq` in `jnana-db::profile`.
  - `session_label(engine)` → `capabilities().session_noun`.
- **What the shell keeps.** Window composition (title bar, connection tabs, query tab strip, panes, status bar layout); navigation (intents, `NavHistory`, tab selection, `ShellCommand`, palette opening); session restore; script file open and save; Preferences.
- **The app registers the Activity pane** at startup: `jnana_ui::panes::register_activity`. `crates/app/Cargo.toml` gains `jnana-activity`.

---

### Docs (orchestrator)
- **First:** 5.4 (#49, still to do): HLD D3, 7 and 8 for batch B.
- **HLD 4 (Components).**
  - The database layer is Engine = Dialect + Catalog + SessionDriver + Capabilities.
  - Connections becomes ProfileStore, ConnectionRegistry, SchemaCatalog and StatementLog.
  - Query no longer uses Activity; the shell composes the Activity pane.
  - The shell routes typed intents.
  - Redraw the component figure.
- **HLD D5.** The statement log is a ring read by sequence number, and views pull by cursor. Bound statements are logged as SQL plus values, with a literal preview on request.
- **HLD D6, rewritten (reverses it).** "Generated edits run with bind variables. Review and the log show the SQL with its bound values, plus a literal preview for copying. Generated reads (table browsing, filters, paging) stay literal and visible."
  - Trade-off: what runs is not the text you copy for edits. Placeholders and casts are per engine.
- **HLD D7 and 9, "Schema browsing".** `SchemaCatalog`: versioned, invalidated by `DdlExecuted`, loaded on demand.
- **HLD 8.** The models table gets the four Connections parts and intents. Remove "activity changed" from the Connections row.
- **HLD 9, "Browsing and editing a table".** The bound plan and review. Fix the two stale sentences:
  - "Once the tab has stayed in front" (gone in batch B);
  - "the transaction stays pending" (the code commits; per C11).
- **HLD 10.** Edits no longer depend on literal quoting.
- **HLD 12, Portability.** A fourth engine is one `engine/<name>` module plus its profile fields.
- **7.4.**
  - Mark `docs/HLD-REVIEW.md` findings R1–R6 as done, each with its batch and PR, and the "Points to settle" as decided.
  - Update the `jnana-connections` and `jnana-query` contracts in `docs/OWNERSHIP.md` (they still describe `Connections` and `notify_activity`).
- **This file.** "As built (batch C)", then the tracker for 6.x and 7.x, plus the QA checklist items below.

---

### Tests to write (nothing is run until the QA phase)

**`jnana-db` unit tests (pure).**
- **Move parity.** Every existing test of `sql`, `safety`, `gate`, `session::TxnStep`, `table_query`, `edits`, `plan` and `inspect` moves with its code, and no expectation is edited. The orchestrator checks this in the diff.
- **`EngineCapabilities`.** A table per engine, every field. `CatalogShape` per engine: one container, "schema"; the kinds lists.
- **`edit_plan`.**
  - Placeholders per engine (`CAST($1 AS integer)`, `?`, `:1`).
  - A NULL key → `IS NULL` with no bind.
  - PostgreSQL cast types come from `bind_type`, with no modifier: `character varying`, never `character varying(40)`.
  - Without a catalog type → `$n`.
  - MySQL booleans → `1` / `0`. Oracle DATE, TIMESTAMP and RAW wrappers. An Oracle non-number → `BindError::NotANumber`.
  - Order: updates, deletes, inserts; `EditStep.change` indexes.
- **Literal preview.** `literal_script` reproduces `the_board_review_sql` and `nulls_composite_keys_and_dialects` byte for byte. Under `NO_BACKSLASH_ESCAPES`, a backslash is not doubled.
- **Injection.** Values such as `x'); DROP TABLE t; --` and `\'` stay one bind each, and the SQL text holds no value.
- **`values_line` and `logged`.** Per engine, NULL, long values per C4.
- **Gate.** `Source::Generated` with placeholders → `Allow`, class `Write`, guard as today.
- **`ActivityLog`.** `read` with a cursor, a `max`, and `missed` after a trim; `watch` changes on push and on clear; `counts` after a trim.
- **`StatementKind`.** It matches the deleted `query::statements::classify` table for every case of that test.

**Live tests** (`crates/db/tests/live.rs`, `JNANA_LIVE_TESTS=1`, local Docker only). Migrate the existing edit test at `live.rs:784` to `apply_edits(&plan)`. Then, on a scratch table per engine:
- **Round trips.** A quote, a backslash, unicode, NULL, numeric, boolean, date and timestamp, plus PostgreSQL uuid, json, an enum and an array.
- **Over-long value.** `varchar(5)` given 6 characters → the server's error, rolled back, never truncated.
- **Activity.** The entry's `sql` has placeholders and `binds` is set.
- **PostgreSQL.** 50 edits leave `pg_prepared_statements` empty.
- **MySQL.** A session with `sql_mode` including `NO_BACKSLASH_ESCAPES`: a backslash value round-trips, and the literal preview matches what the server would store.
- **Oracle.** With `ALTER SESSION SET NLS_NUMERIC_CHARACTERS = ',.'`, 1.5 is stored as 1.5. A DATE round-trips.
- **Row counts.** A row changed by a second session between fetch and Apply → "matched no row", rolled back.

**Headless UI tests** (`crates/app/tests`). The existing hooks; add `FakeSession`'s probe for `apply_edits(plan)` recording the plan.
- **Review.** Shows the C2 layout (or, before approval, the literal script). Apply hands the same plan to `apply_edits`. Copy as literal copies `literal_script`. A `BindError` shows C5 and disables Apply.
- **Activity.**
  - Three appends add three rows, and only these are read (a probe on `read`).
  - A tab whose Activity pane is not shown reads nothing until it is shown.
  - Clear resets the view.
  - `missed` follows C7.
  - A bound entry renders per C3.
- **Intents.**
  - A double-click in the explorer opens the table tab.
  - The inspector's Go to tab and Open in tab.
  - The palette opens a table and a connection.
  - The scripts tree opens a file.
  - Insert column name reaches the front editor.
- **SchemaCatalog.** `DdlExecuted` → `Stale` → one reload after 300 ms for three DDL events in a row (test clock) → the explorer rebuilds. A non-active connection is reloaded only on activate.
- **Tree parity.** For each engine's shape, `build_groups` with node ids and labels equals today's output, for both Group by values.
- **Engine knowledge.** The status bar reads "pid 48213" / "thread 12" / "SID 123,45" from capabilities.

**Unit tests in `connections`.** `CatalogCore` transitions and versions. `ProfileStore` save and delete events. The dialog descriptors read capabilities (same strings as today). The moved `sessions.rs` / `plan_attach` tests unchanged.

**Visual regression.** No golden changes in this batch. `group-sort`, `sidebar-row-menu`, `schema-menu`, `main-results` and `status-row` must match at 0 px.

### Review rules (orchestrator, with grep)

Each grep must find nothing outside the stated exceptions.

- **No engine variants in UI crates:**

  ```
  rg "Engine::(Postgres|MySql|Oracle)" crates/{query,app,explorer,activity,scripts,ui}/src
  ```

  Exceptions: inside `#[cfg(test)]` modules and test files only.
  - In `crates/connections/src`, only `dialog/**` and `core_api.rs`, and only for connect fields and sections, never for safety, transactions or presentation of results.
- **Engine variants in db only in engine modules:**

  ```
  rg "Engine::(Postgres|MySql|Oracle)" crates/db/src -g '!engine/**'
  ```

  Allowed:
  - `profile.rs`, `url.rs`, `parse.rs`, `discover.rs`, `tns.rs`, `store.rs`, `tls.rs` (profile and transport);
  - `lib.rs`'s `impl Engine` (label, ports, `dialect()`, `capabilities()`);
  - tests.
- **No literal edits on the apply path:**

  ```
  rg "edit_statement|edit_script|sql::literal\(|literal_script" crates/db/src/user.rs crates/query/src
  ```

  Allowed: `literal_script` in `edit.rs` / `table_query.rs`, for display and copy only.
- **Binds only from Generated.** `rg "binds" crates/db/src/user.rs`: only `apply_edits` creates them, and `exec` asserts `source == Generated` when they are not empty.
- **Cancel statements, the batch B rule updated:**

  ```
  rg "pg_cancel_backend|KILL QUERY|CANCEL SQL|send_break" crates/db/src
  ```

  Allowed only in `control.rs`, `engine/*/driver.rs` and the vendored driver.
- **Connections is gone:**

  ```
  rg "Connections::global|ConnectionsEvent|ActivityChanged|notify_activity" crates
  ```
- **Query doesn't use Activity:** `rg "jnana[-_]activity" crates/query`.
- **No full log reads:** `rg "\.snapshot\(\)" crates/activity/src` and `rg "ActivityLog::snapshot|log\.snapshot" crates`.
- **Navigation only by intent:**

  ```
  rg "ExplorerEvent|InspectorEvent::(OpenSql|GoToTab|InsertText)|ws\.open_table_tab|ws\.open_script|ws\.open_connection" crates
  ```

  Allowed: `Workspace::handle_intent` itself.
- **Thin shell:**

  ```
  rg "Transactions::|SchemaSnapshot|close_warning|uncommitted_pill|session_label|schema_menu|jnana_db::Engine::" crates/app/src/workspace.rs crates/app/src/workspace
  ```
- **Wrappers gone:** `rg "TODO\(step 7\)|TODO\(step 6\)" crates`.
- **The batch A and B rules still hold:**
  - one `gate::guard`;
  - one automatic ROLLBACK sender;
  - backend `execute` only in `exec`, `session_row` and `run_setup`;
  - every user-text path through `gated_run`;
  - no `.abort()` on runs or metadata jobs;
  - metadata reads only in `meta.rs` and `engine/*/catalog.rs`.

### Build order (one agent, branch `phase4/batch-C`)

Each chunk ends with one check request (`touch .build/queue/<owner>`, then read `.build/out/<crate>.txt`). The build service enforces at most one plain check per 3 minutes. Tests are written with the code and compiled by the `--all-targets` check, but not run until QA.

1. **Engine skeleton and Dialect** (db). Add `engine/`, move the Dialect arms from `sql.rs`, `safety.rs`, `gate.rs`, `session.rs` and `table_query.rs`; the free functions become dispatches and the tests move verbatim. Check `db`.
2. **Catalog, SessionDriver and capabilities** (db). Move `meta/*` to `engine/*/catalog.rs`, the backends to `engine/*/driver.rs`, and the cancel statements; also `plan.rs` and `inspect.rs`. Add `EngineCapabilities`, `CatalogShape` and `Capabilities.engine`. Check `db`.
3. **Binds** (db). `bind.rs`, `Dialect::placeholder`, driver `execute` with binds, `Stmt` in `exec`, `Tracer::record_bound`, `ActivityEntry.binds`, `ColumnInfo.bind_type`, `EditPlan` and `apply_edits(&plan)`, `LiteralStyle` and the MySQL `sql_mode` read, `StreamSummary.kind`, `logged` writes. Unit and live tests written. Check `db`.
4. **Log read by cursor** (db): `ActivityLog::read`, `watch`, `counts`; remove the wrappers and `snapshot`. Check `db`.
5. **Engine knowledge out of the UI** (query, explorer, app, connections dialog descriptors); the `after_run` TODO; Review on the plan (literal fallback, `TODO(C2)`). Check the workspace.
6. **Tree from the shape** (explorer, 6.3), with the parity unit test. Check the workspace.
7. **Connections split** (7.1). The four models, the call-site migration across all crates, the explorer, palette and completion on `SchemaCatalog`, test hooks moved. Check the workspace.
8. **Activity by cursor; Query without Activity** (7.2). `jnana_ui::panes`, app registration, Cargo changes (the orchestrator commits `Cargo.lock`). Check the workspace.
9. **Intents and thin shell** (7.3). `jnana_ui::intent`, emitters, `handle_intent`, and the feature logic moved out of `workspace*`. Check the workspace.
10. **Headless and unit tests written** for 5–9. Check the workspace (`--all-targets`).
11. **Gated surfaces.** Only after approval: C2 (Review), C3 and C4 (log line, copy), C5 (copy), C7 (gap marker, if any). Until then the fallbacks above apply. Check the workspace.
12. **Docs.** HLD (5.4 first, then 6.4 and 7.4), HLD-REVIEW retired, OWNERSHIP contracts, tracker, "As built (batch C)".

**QA checklist additions (carried to the QA phase).** Run every batch C unit, live and headless test, including the PostgreSQL `pg_prepared_statements` check and the MySQL `NO_BACKSLASH_ESCAPES` and Oracle NLS live cases. Visual regression with no golden changes. At 2x, compare the Review dialog (C2) and Activity bound rows (C3) against the approved drafts.

---

### Decisions taken (3 Dec 2026, project owner: "approve all")
- **Batch C, step 6:** "generated edits use bind variables; review and log show SQL, bound values and a literal preview" (PHASE4.md, *Decisions taken*). Step 6 adds: "This reverses D6. Transparency is kept by showing the SQL with its bound values, plus a literal preview for copying." This contract applies it to grid edits (`apply_edits`). C8 confirms the scope.

### Mockups: what is drawn
- **Drawn and unchanged by this batch.** These must look exactly as today:
  - the explorer tree and Group by (Shell scenes `database`, `sort`, goldens `group-sort`, `sidebar-row-menu`);
  - the schema menu (`schema-menu`);
  - the status bar session segment (Shell `p4="sessions"`) and the session popover and pickers (`joinPicker`, `sharePicker`);
  - the Activity table (phase 1 `docs/prototype/Main.dc.html`, `isActivity`);
  - the Review dialog's literal layout (Shell `scene="review"` / `reviewError`).
- **Not drawn.** Review with bound values and a literal preview. Activity rows of a bound statement. Any copy for bind errors or a log gap. None of the `p4` variants (`none`, `lostTxn`, `manualLost`, `unknown`, `notRestored`, `noCancel`, `sessions`, `joinPicker`, `sharePicker`) covers batch C.

### Open items for the project owner (before build chunk 11). Each has a proposed default
- **Answered 4 Dec 2026 (project owner):** C2–C5 to be drawn as proposed (Review with "SQL and values" / "Literal SQL", Activity bound rows, value format, bind error) and approved on the canvas before chunk 11; C8 grid edits only; C9 read sql_mode at setup; C7 no marker; C6/C10 wording unchanged; C11 keep the code (grid edits commit at once, refused while a transaction is open) and fix HLD 9. Mockups approved 4 Dec 2026: canvas row "Batch C: bound values" (6.2 boards ReviewBinds, ReviewLiteral, ReviewCopiedLight, ReviewBindError, ActivityBinds); the bind error uses the engine's column name as written (AMOUNT on Oracle).

- **C2. The Review dialog with binds** (not drawn; Shell `scene="review"` shows the literal form).
  - **Proposal.** Same 640px dialog, title and summary line, with one sentence added: "3 changes to public.orders on orders (Production), in one transaction. Values are sent separately from the SQL."
  - **Above the SQL box,** small standard tabs: "SQL and values" (default; what runs) and "Literal SQL".
    - *SQL and values:* each statement with placeholders, then a muted comment line per statement: `-- $1 status = 'cancelled', $2 id = 10`.
    - *Literal SQL:* today's literal script, with a muted note under the box: "For copying. Jnana runs the SQL with its values bound, not this text."
  - **Copy.** A ghost "Copy" button at the box's top right copies the tab shown, then reads "Copied" for 2 s (the inspector's pattern).
  - **Footer and error box** are unchanged.
- **C3. A bound statement in Activity, and wherever a bound statement is listed** (lost-transaction writes, the strip's first write).
  - **Statement cell.** The first line of the SQL, then `  -- $1 = 'cancelled', $2 = 10`. This is today's Oracle internal-read format (`traced_sql`).
  - **Copy.** Copy cell copies the full SQL with the values comment on its own line. A row menu item, "Copy as literal SQL", appears only on rows with values (new copy).
  - **Tooltip.** None.
- **C4. How values read in C2 and C3.**
  - NULL as `NULL`; strings and dates as their literal; numbers and booleans bare; binary as hex.
  - MySQL `?` placeholders are numbered `1 = …`.
  - Values over 120 characters are cut with "…" in the line; the copy is always full.
  - Column names appear in Review only.
- **C5. New error copy:** a value that can't be bound, found before anything is sent.
  - Draft for Review, in place of the SQL: "{column} needs a number, so these changes weren’t applied. Fix the value in the grid and review again."
  - The grid's own `check_value` catches most of these first. This covers Oracle NUMBER parsing.
- **C6. Explorer wording under declared levels.** Proposal: no visible change. MySQL keeps "Schema" (Group by › Schema, "Refresh schema"), although the server calls it a database. Goldens unchanged.
- **C7. Activity after the ring dropped entries a view hadn't read** (more than 5,000 statements).
  - Proposal: no marker, as today (the oldest entries simply go).
  - Alternative: one muted row "Older statements are no longer kept." (needs a draw).
- **C8 (behaviour). Scope of binds.**
  - Proposal: grid edits only.
  - The table query, filters, paging, COUNT wrap, previews and "Copy as SQL INSERT" export stay literal: what the bar shows is what runs, and D6 holds for reads.
- **C9 (behaviour, visible in Activity).** MySQL sessions read `SELECT @@session.sql_mode` once at setup, so the literal preview matches the server's escaping. This adds one "Jnana" line per MySQL session.
  - Proposal: yes.
- **C10. Copy unchanged by the engine split.** The status bar's "pid / thread / SID" and the dialog's "Read-only, enforced by the server" / "checked by Jnana" and Oracle advice now read capabilities.
  - Proposal: identical strings, so no approval is needed beyond acknowledging no change.
- **C11 (behaviour). Grid edits on confirm-commit connections.**
  - The code commits them at once, in their own transaction, and refuses them while a transaction is open. HLD 9 says the transaction stays pending.
  - Proposal: keep the code's behaviour and fix the HLD. Changing it would be new behaviour, out of scope.

### As built (batch C)
- Built in a separate cloud session on `phase4/batch-C`: 7aec171, de156ac, 8e9708c, 0de33dc, e1551e0. `cargo check --workspace --all-targets` clean; review greps clean.
- Deviations (accepted under the standing instruction): Review and Activity show the SQL that actually runs, so PostgreSQL placeholders read `CAST($1 AS bigint)` rather than the mockup's bare `$1`; `Bind` carries `type_name` for the literal preview; `LiteralStyle::default()` is hand-written (MySQL backslash doubling); `ConnectionRegistry` keeps a read-only profile copy refreshed from `ProfileStore` events, and `hold`/`pending_schema` live in the registry; moved helpers renamed (`txn::closing_question`, `txn::pending_badge`, `SchemaMenu`); a small `workspace/sessions_ui.rs` glue file remains; extra capability fields and `Dialect::check_bind`; `Cargo.lock` changed by the jnana-activity move; SchemaCatalog debounce uses the GPUI test clock; two explorer tests (`ddl_action`, `link_action`) replaced by `CatalogCore` tests.
- Choices under the standing instruction: C10 wording unchanged; C6 MySQL keeps "Schema"; C7 no marker; C3 row menu shows only "Copy as literal SQL" on rows with values, no tooltip; Review values line `-- $1 status = 'cancelled'`, MySQL numbered `1 = …`; C5 copy as drafted.

## Tracker

Each ticket is a GitHub issue labelled `phase-4` and `owner:<name>` (number in brackets); owner subagents are defined in `.claude/agents/`.

| Ticket | Owner | Status | Notes |
|---|---|---|---|
| 0.1 (#26) | query-owner | done | tests pressed Ctrl (Linux-only); now `secondary-*` like every other test. Baseline 3 Dec: workspace 701 passed, 0 failed (keychain tests skipped) |
| 1.1 (#27) | db-owner | done | 0019ccc + aa59615. db tests 116+12 passed; live 12/12 (PostgreSQL, MariaDB, Oracle). Fixed two older Oracle driver bugs (session-state piggyback, rejected logon → ORA-01017) |
| 1.2 (#28) | shell-owner | done | 187ef94, 9d86db3, 39421f4. Connections bridge + projection; no poll; TxnEnded added to the contract (query needs the cause). connections tests 26/26 |
| 1.3 (#29) | query-owner | done | b21c945. Transactions projection; commit/rollback by TxnId. query tests 106/106 |
| 1.4 (#30) | explorer-owner | done | c737614. Reload on DdlExecuted. explorer tests 20/20. Headless DDL-reload tests need an explorer test hook (follow-up) |
| 1.5 (#31) | orchestrator (docs agent) | done | 0160568. HLD 5 (D2, D3), 6, 7, 8 |
| step 1 | orchestrator | done (PR #59, squash 8152a45) | 3 Dec: workspace 746 passed, 0 failed; live 12/12 (PostgreSQL, MariaDB, Oracle). Review rules hold |
| 2.1 (#32) | db-owner (batch A) | built, tests not run | 39e4961. Gate, server-side safety, setup order and post-setup checks, drift re-check. Check clean |
| 2.2 (#33) | query-owner (batch A) | built, tests not run | 210dc4c, 53c7084. UI checks removed; gate-driven dialogs, refusals, set_prefs wiring |
| 2.3 (#34) | shell-owner (batch A) | built, tests not run | 9196af9. Oracle advice + enforced note from the approved mockups |
| 2.4 (#35) | orchestrator | done | HLD D8, 10 (6f1878a) |
| 3.0 (#36) | orchestrator | done | mockups approved 3 Dec |
| 3.1 (#37) | db-owner (batch A) | built, tests not run | 39e4961. Epoch (reuses the u64), SessionLost/Reconnected, Unknown outcomes, replay_settings, ReconnectMode (D9–D11) |
| 3.2 (#38) | shell-owner, query-owner (batch A) | built, tests not run | 9196af9, 210dc4c, 53c7084. Lost strip, outcome unknown, not restored + Replay, manual reconnect, Session lost |
| 3.3 (#39) | orchestrator | done | HLD 7, 8 (6f1878a) |
| batch A | orchestrator | merged (PR #60, squash 8083d69) | 9 of 10 review findings fixed; check clean; tests in QA |
| batch B | orchestrator | merged (PR #61, squash 5f4c289) | review fixes in; check clean; tests in QA |
| 4.0 (#40) | orchestrator | done | decisions + mockups approved 3 Dec |
| 4.1 (#41) | batch B session | merged, tests not run | 81bd205. Control lane, metadata scheduler, RunHandle (cancel on drop, then drain); Oracle break behind ORACLE_BREAK_VERIFIED = false |
| 4.2 (#42) | batch B session | merged, tests not run | a4c43cd. Tabs own RunHandles; readers use the scheduler |
| 4.3 (#43) | batch B session | merged, tests not run | a4c43cd. Cancel unavailable: disabled button + tooltip, busy badge, status bar |
| 4.4 (#44) | orchestrator (docs agent) | done | aed5bbb. HLD D1, D3, 6, 7 |
| 5.0 (#45) | orchestrator | done | decisions + mockups approved 3 Dec; pickers 5.1/5.2 approved |
| 5.1 (#46) | batch B session | merged, tests not run | 81bd205. UserSession per tab up to max_sessions (default 4, 1..=16) |
| 5.2 (#47) | batch B session | merged, tests not run | a4c43cd. Attach before first run; per-session transactions, strip and guard |
| 5.3 (#48) | batch B session | merged, tests not run | a4c43cd, 918ea89. Per-session status, tags, session list, pickers, dialog field |
| 5.4 (#49) | orchestrator | to do | |
| 6.0 (#50) | orchestrator | done | bind variables for generated edits (reverses D6) |
| 6.1 (#51) | batch C session | built, tests not run | 7aec171, de156ac. Engines under `crates/db/src/engine/<name>/` (dialect, catalog, driver, plan) |
| 6.2 (#52) | batch C session | built, tests not run | 7aec171. `edit_plan` → `EditPlan`; `apply_edits(&plan)` runs what Review showed, bound |
| 6.3 (#53) | batch C session | built, tests not run | de156ac. Tree from `CatalogShape`; node ids unchanged |
| 6.4 (#54) | orchestrator (docs agent) | done | 4cf1fa6. HLD 4, D6, 9, 12 |
| 7.1 (#55) | batch C session | built, tests not run | 8e9708c. ProfileStore, ConnectionRegistry, SchemaCatalog, StatementLog |
| 7.2 (#56) | batch C session | built, tests not run | 7aec171, 8e9708c. ActivityView reads by cursor; Query no longer depends on Activity |
| 7.3 (#57) | batch C session | built, tests not run | 0de33dc. `Intent` + `Workspace::handle_intent` |
| 7.4 (#58) | orchestrator (docs agent) | done | 41ef1c4. HLD final; R1–R6 retired; "Open after phase 4" in §14 |
