# Phase 4: architecture rework

Phase 4 implements the architecture review in `docs/HLD-REVIEW.md` (findings R1–R6), one step at a time. When the phase ends, the HLD (`docs/HLD.html`) describes the target architecture, and the code matches it.

**The ownership rule this phase establishes:** the database layer owns every fact about a server or a session and publishes it. The UI owns only presentation and user intent. Nothing is polled except a countdown display.

## How the phase runs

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
- The `regression` workflow is disabled (owner, 3 Dec) until phase 4 is complete: re-enable it (`gh api -X PUT repos/ravikirankalal/Jnana/actions/workflows/regression.yml/enable`) and update the goldens in the QA phase.
- Step 1 review fixes (PR #59): run jnana-db `session::tests` and `sql::tests`, the oracle-rs piggyback test (`cargo test --manifest-path crates/db/vendor/oracle-rs/Cargo.toml`), app `tests/connections.rs::the_guards_answer_never_covers_a_transaction_opened_since`, and `live`.
- By hand (no automated test): a late failure of an old reconnect never marks the new session Failed; moving a tab during "Reconnect and run again" doesn't replay on the other database; runs are refused while a tab waits for reconnect.
- Headless explorer DDL-reload tests (need an explorer test hook).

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
| 2.4 (#35) | orchestrator | to do | |
| 3.0 (#36) | orchestrator | to do | mockups |
| 3.1 (#37) | db-owner (batch A) | built, tests not run | 39e4961. Epoch (reuses the u64), SessionLost/Reconnected, Unknown outcomes, replay_settings, ReconnectMode (D9–D11) |
| 3.2 (#38) | shell-owner, query-owner (batch A) | built, tests not run | 9196af9, 210dc4c, 53c7084. Lost strip, outcome unknown, not restored + Replay, manual reconnect, Session lost |
| 3.3 (#39) | orchestrator | to do | |
| 4.0 (#40) | orchestrator | to do | decision + mockup |
| 4.1 (#41) | db-owner | to do | |
| 4.2 (#42) | query-owner, explorer-owner | to do | |
| 4.3 (#43) | shell-owner | to do | |
| 4.4 (#44) | orchestrator | to do | |
| 5.0 (#45) | orchestrator | to do | decision + mockups |
| 5.1 (#46) | db-owner | to do | |
| 5.2 (#47) | query-owner | to do | |
| 5.3 (#48) | shell-owner | to do | |
| 5.4 (#49) | orchestrator | to do | |
| 6.0 (#50) | orchestrator | to do | decision |
| 6.1 (#51) | db-owner | to do | |
| 6.2 (#52) | db-owner, query-owner | to do | |
| 6.3 (#53) | explorer-owner | to do | |
| 6.4 (#54) | orchestrator | to do | |
| 7.1 (#55) | shell-owner | to do | |
| 7.2 (#56) | query-owner | to do | |
| 7.3 (#57) | shell-owner | to do | |
| 7.4 (#58) | orchestrator | to do | |
