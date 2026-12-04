# Architecture review of the HLD

- **Reviewed:** `docs/HLD.html` (version of 3 Dec 2026), read as a design proposal. The reviewer read only the document, not the code.
- **Reviewer:** architect agent, at the request of the project owner.
- **Outcome:** approved in direction. The session and transaction core needs rework before more features are built on it.
- **Follow-up:** Phase 4 implements every item below, in the order given at the end. See `docs/PHASE4.md`.
- **Status (4 Dec 2026): all findings retired.** Phase 4 built every item; `docs/HLD.html` section 14 lists where each is addressed and what stays open. This document is kept as the record of the review and is no longer updated.

| Finding | Status | Addressed in (HLD) |
|---|---|---|
| R1 | Retired (later redone: phase 5a replaced per-tab sessions and groups with a connection pool) | D3, section 7 |
| R2 | Retired | D2, sections 6 and 8 |
| R3 | Retired | D8, section 10 |
| R4 | Retired | D2, section 7 |
| R5 | Retired; Oracle protocol break open | D1, D3, D7, section 6 |
| R6 | Retired | Section 4, D5, D6, section 8, section 12 |

## Verdict

The skeleton is sound. The weak part is the core of a SQL client that people point at production: who owns session and transaction state, and what happens to it. The proposal spreads that state across three places:

- UI-thread models;
- an upkeep loop in the database layer;
- the server itself.

It keeps them in step with timers and by reading the statement log after the fact. Every safety promise in the safety model depends on those copies agreeing, and the design gives no way to make them agree.

## Approved as is

- **D1, UI thread kept apart from I/O.** GPUI forces it, and the bridge is simple.
- **D4, streaming with backpressure.** A small first batch is the right default.
- **D5, one tracer for everything sent.** A single choke point is the best idea in the document. Use the same pattern for safety (R3).
- **D7, demand-driven reads.** Restored Production connections staying Idle shows good production judgement.
- **D9, local files written atomically, secrets in the keychain.** Fine for a single-user desktop app.
- **Layering.** A database layer with no UI, and dependencies that only point downward.
- **No automatic re-run.** A statement is never re-run after a reconnect.

## Findings

### R1. The connection is the unit of session, transaction and queueing (D3)

**Cause.** All tabs of a connection share one user session, one transaction and one serial queue.

**Effects.**
- A 20-minute report in tab A silently blocks a one-row SELECT in tab B. Table browsing, paging and "load more" queue behind it too, so the "Responsive" goal fails in practice even though the window never freezes.
- On production, suppose tab A has pending grid edits and tab B runs COMMIT, or a DDL that commits implicitly on MySQL or Oracle. Tab B has just committed tab A's writes. Confirm-commit assumes one author per transaction, and this design does not give it one.

**Instead.** Make the Session a first-class object between the Connection and the tabs:

```
Connection (profile, tunnel/TLS, control lane, metadata lane)
   ├── Session S1  ← Tab A
   ├── Session S2  ← Tab B, Tab C   (explicit shared group)
```

- A tab attaches to a session.
- By default, each tab gets its own session on confirm-commit connections.
- A shared session stays available as a tab group the user opts into.

**Cost.** More server sessions, and session variables become per tab. Make the session count a per-profile setting.

### R2. Session and transaction state lives in two places, kept in step by polling

**Cause.**
- Status and pending-commit state are held by the UI models (Connections, Transactions).
- The upkeep loop in the database layer runs the automatic rollback.
- Liveness reaches the UI by a periodic refresh.
- DDL is detected from the statement log after a run.

**Effects.**
- The UI can show "pending, 8 s left" after the database layer has already rolled back.
- Commit can then act on nothing, or on a transaction that the next write has just opened.
- The status bar lags behind a lost connection.
- Schema invalidation depends on parsing log text.
- None of this can be tested without the UI and a timer.

**Instead.**
- Each Session is an actor in the database layer.
- It owns its state machine: Idle, InTxn{id, deadline}, Running{run_id}, Lost.
- It owns the auto-rollback timer, with an injected clock so tests can drive time.
- It is the only thing that changes that state.
- It publishes typed events:
  - `SessionStateChanged{epoch}`
  - `TxnOpened` / `TxnCommitted` / `TxnRolledBack{txn_id, cause}`
  - `DdlExecuted{objects}`, emitted when the statement runs, from its classification
  - `LogAppended{seq}`
- One bridge carries these events to the UI thread. The UI models become read-only projections of them.
- Every status poll goes. The only timer left draws the countdown.
- Commands name what they act on. `Commit{txn_id}` fails with a clear reason if that transaction is gone.

### R3. Safety is split across layers and depends on a lexical classifier (D8)

**Cause.**
- Read-only is enforced in the database layer, but the confirmations (no WHERE, implicit commit, pending commit) live in the UI.
- Confirm-before-commit opens a transaction before "your first write", so the classifier decides when a transaction starts.

**Effects.**
- Every future feature (import, run file, an assistant, bulk edit) must remember to call the confirmations. That is exactly the failure D5 was designed to rule out for logging.
- Engine knowledge, such as which statements commit implicitly, leaks into the UI.
- Worst case: a write the classifier misses runs in autocommit on Production and is committed at once. Examples:
  - `SELECT f()` where f writes;
  - a PostgreSQL CTE containing DELETE;
  - `CALL proc`;
  - an Oracle PL/SQL block.

**Instead.**
- **A policy gate inside the session's execute.** It is a pure function from (profile mode, dialect classification, session state) to one of:
  - `Allow`;
  - `NeedsConfirmation{reasons, token}`;
  - `Refuse`.

  The UI shows the reasons and resubmits with the token. No feature can skip the gate.
- **Autocommit off from the start on confirm-commit sessions.** Safety then does not depend on the classifier; classification only drives warnings.
- **The server's read-only mode is the primary control, the lexical check is secondary.** On Oracle, where the session cannot be made read-only, recommend a read-only database user in the profile.

### R4. Reconnect hides that the session changed (D2)

**Cause.** A stable handle over a replaceable backend, which reconnects silently on next use.

**Effects.**
- A new session has no transaction, no user `SET`s, no temp tables and no Oracle package state, yet the handle looks the same.
- On confirm-commit, the pending writes are gone (the server rolled them back) while the user may still believe they are pending.
- A statement that relied on `search_path` or `SET ROLE` now runs with a different meaning.
- A statement that was running when the link dropped has an unknown outcome, not a failed one.

**Instead.**
- Keep the stable handle for the connection, but give each session an **epoch**. A reconnect creates a new epoch.
- Commands that depend on session state (Commit, Rollback, continuing a transaction) are refused across epochs.
- Loss produces an explicit, visible event, for example "Session lost; transaction 7 (3 writes) was rolled back by the server."
- In-flight runs end as `OutcomeUnknown`.
- Replay only the setup Jnana owns (read-only mode, timeouts). Show the user's own `SET`s as not restored, with an action to replay them.
- Optionally, production reconnects only when the user asks.

### R5. Cancel shares a lane with best-effort work, and in-flight work has no owner

**Cause.**
- Cancel goes on the metadata channel. On Oracle that channel is a single session that also serves slow dictionary queries.
- Dropping the UI side of a task does not stop it, so components limit how many tasks they start.

**Effects.**
- Heavy schema browsing on Oracle delays Cancel, the one action that must never wait.
- Closing a tab leaves its query running, and under D3 that blocks every other tab.
- Every new feature reinvents throttling, as the details panel and the edit check already do.

**Instead.**
- **A control lane per connection, reserved for cancel.** Use a protocol-level break where the driver supports one.
- **A metadata scheduler** with priorities, de-duplication and latest-wins replacement.
- **Owned work.** Every run returns a `RunHandle` owned by its tab. Dropping the handle sends cancel, then drains.

**Cost.** One more server session, or an Oracle privilege the user may not have. Detect that at connect time and show it as a capability ("cancel unavailable").

### R6. The engine abstraction won't survive a fourth engine, and Connections is a god object

**Cause.**
- The two-channel pattern is hard-coded per engine.
- Literal SQL generation (D6) needs quoting rules for each engine.
- Knowledge of implicit commits sits in the UI.
- The explorer assumes one shape of schema tree.
- One Connections model holds profiles, the active connection, status, the schema cache, the statement log and history, and broadcasts "activity changed" on every statement.

**Effects.**
- A fourth engine edits the UI and the policy. SQLite has no server and no separate cancel connection. SQL Server uses batches split by `GO`, attention-based cancel, and a database › schema hierarchy.
- D6 is a correctness risk on production: a quoting bug in a grid edit writes wrong data or injects SQL. For example, MySQL escaping depends on the session's `sql_mode`.

**Instead.**
- **Split each engine into four parts:**
  - **Dialect:** splitting, classification, implicit-commit rules, literal rendering for display.
  - **Catalog:** introspection into a generic tree whose hierarchy the engine declares.
  - **SessionDriver:** execute, stream, and the cancel strategy.
  - **Capabilities:** a descriptor read by the policy gate and the UI.
- **Run generated edits with bind variables.** Show and log the SQL together with its bound values, plus a literal preview for copying.
- **Split Connections:**
  - ProfileStore;
  - ConnectionRegistry (a projection);
  - SchemaCatalog per connection, versioned and invalidated by `DdlExecuted`;
  - StatementLog, a ring buffer read by sequence number. Activity pulls by cursor instead of every view receiving a broadcast.
- **The Shell only composes and navigates,** using typed intents. Remove Query's dependency on Activity.

## Over-engineered

- A metadata **pool** for PostgreSQL and MySQL adds little. One metadata session plus the control lane is enough.
- "Every component must tolerate a replaced backend" spreads reconnect handling across every feature. Handle it once, in the Session.

## Target architecture

```
Database layer (no UI)
  Engine            = Dialect + Catalog + SessionDriver + Capabilities
  Connection        tunnel/TLS, state machine + epoch, control lane (cancel only),
                    metadata lane + scheduler, spawns Sessions
  Session (actor)   command queue, txn state machine, auto-rollback (injected clock),
                    RunHandles, owns all session truth
  Policy gate       pure fn → Allow | NeedsConfirmation(token) | Refuse; inside execute
  Tracer/Log        one choke point (unchanged), sequence-numbered ring
  Event stream      SessionState, Txn*, DdlExecuted, LogAppended → one bridge

UI (main thread)
  Bridge pump       DB events → model updates; commands → sessions
  Projections       ConnectionRegistry, SessionView/Transactions, SchemaCatalog,
                    ProfileStore, Prefs
  Features          Explorer, Query, Activity, Scripts: send intents, render confirmations
  Shell             composition, navigation intents, restore
```

**Ownership rule:** the database layer owns every fact about a server or a session and publishes it. The UI owns only presentation and user intent. Nothing is polled except the countdown display.

## Adoption order

| Step | Change | Findings |
|---|---|---|
| 1 | Session actor and event stream; UI models become projections; polling removed | R2 |
| 2 | Policy gate in execute; autocommit off on confirm-commit sessions; server read-only as the primary control | R3 |
| 3 | Session epochs; explicit loss and unknown-outcome semantics | R4 |
| 4 | Control lane for cancel; `RunHandle` ownership; metadata scheduler | R5 |
| 5 | Session per tab by default on confirm-commit connections; shared groups as an option | R1 |
| 6 | Engine split (Dialect, Catalog, SessionDriver, Capabilities); bind variables for generated edits | R6 |
| 7 | Split Connections; Shell reduced to composition and navigation | R6 |

## Points to settle when their step starts

These change product behaviour. The owner of the step raises them with the project owner before building.

- **Step 4: cancel on drop.** Cancelling a run when its handle is dropped is right for the user session. On Oracle's single metadata session, aborting a call midway can desync the protocol stream, so metadata work drains rather than aborts.
- **Step 5: one session per tab.** Database admins with tight `max_connections` limits will notice the extra sessions. The default and the per-profile limit need a deliberate choice.
- **Step 6: bind variables for edits.** This reverses D6 (literal SQL, exactly what runs). The review keeps transparency by showing bound values and a literal preview; confirm that this is enough.
