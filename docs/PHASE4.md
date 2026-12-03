# Phase 4: architecture rework

Phase 4 implements the architecture review in `docs/HLD-REVIEW.md` (findings R1–R6), one step at a time. When the phase ends, the HLD (`docs/HLD.html`) describes the target architecture, and the code matches it.

**The ownership rule this phase establishes:** the database layer owns every fact about a server or a session and publishes it. The UI owns only presentation and user intent. Nothing is polled except a countdown display.

## How the phase runs

- **Steps.** Each step is one branch (`phase4/step-N`) and one pull request. Steps run in order, because each one builds on the last. Within a step, owners work in parallel where their tickets don't depend on each other.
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

## Definition of done for a step

- Every ticket in the step is done and reviewed.
- `nice cargo test --workspace --all-targets --offline -j 4` passes. The step-0 baseline is green, and stays green.
- Live tests pass against local PostgreSQL, MariaDB and Oracle where the step touches engine behaviour.
- The HLD sections the step changes are updated, and this tracker is current.
- One PR per step, squash-merged.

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

*Written by the orchestrator before step 1 starts.*

## Tracker

| Ticket | Owner | Status | Notes |
|---|---|---|---|
| 0.1 | query-owner | to do | |
| 1.1 | db-owner | to do | |
| 1.2 | shell-owner | to do | after 1.1's contract |
| 1.3 | query-owner | to do | after 1.1's contract |
| 1.4 | explorer-owner | to do | after 1.1's contract |
| 1.5 | orchestrator | to do | |
| 2.1 | db-owner | to do | |
| 2.2 | query-owner | to do | |
| 2.3 | shell-owner | to do | mockup first |
| 2.4 | orchestrator | to do | |
| 3.0 | orchestrator | to do | mockups |
| 3.1 | db-owner | to do | |
| 3.2 | shell-owner, query-owner | to do | |
| 3.3 | orchestrator | to do | |
| 4.0 | orchestrator | to do | decision + mockup |
| 4.1 | db-owner | to do | |
| 4.2 | query-owner, explorer-owner | to do | |
| 4.3 | shell-owner | to do | |
| 4.4 | orchestrator | to do | |
| 5.0 | orchestrator | to do | decision + mockups |
| 5.1 | db-owner | to do | |
| 5.2 | query-owner | to do | |
| 5.3 | shell-owner | to do | |
| 5.4 | orchestrator | to do | |
| 6.0 | orchestrator | to do | decision |
| 6.1 | db-owner | to do | |
| 6.2 | db-owner, query-owner | to do | |
| 6.3 | explorer-owner | to do | |
| 6.4 | orchestrator | to do | |
| 7.1 | shell-owner | to do | |
| 7.2 | query-owner | to do | |
| 7.3 | shell-owner | to do | |
| 7.4 | orchestrator | to do | |
