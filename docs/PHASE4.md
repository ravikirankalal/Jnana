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
6. `RollbackCause::Server` is emitted only for a MySQL deadlock.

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
| step 1 | orchestrator | done | 3 Dec: workspace 746 passed, 0 failed; live 12/12 (PostgreSQL, MariaDB, Oracle). Review rules hold |
| 2.1 (#32) | db-owner | to do | |
| 2.2 (#33) | query-owner | to do | |
| 2.3 (#34) | shell-owner | to do | mockup first |
| 2.4 (#35) | orchestrator | to do | |
| 3.0 (#36) | orchestrator | to do | mockups |
| 3.1 (#37) | db-owner | to do | |
| 3.2 (#38) | shell-owner, query-owner | to do | |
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
