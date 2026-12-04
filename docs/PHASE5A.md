# Phase 5a: connection pool

Phase 5 replaces phase 4's "a session per tab" (step 5) with a pool of query connections that the app assigns on its own. The user never chooses a connection but can always see what each one is doing.

Phase 5b (the ⌘K palette, `docs/PHASE5B.md`) runs in parallel.

## Decisions (project owner, 4 Dec 2026)

- **UI connection.** Each connection has exactly one UI connection, used only by the app for its own reads: schema tree, tables, columns, completion and the inspector. This is phase 4's metadata lane, renamed. It is not counted in the limit. The cancel-only control connection stays as it is and is also outside the limit.
- **Pool.** Query work runs on a pool of up to *N* connections per profile (default 4, range 1–16). It applies to every connection, not only Confirm-commits ones. Connections open on demand. Idle ones close after **5 minutes**, and one always stays open.
- **Automatic assignment.** A tab borrows a connection for each run and returns it when the run ends. It gets the connection it used last if that one is idle. The phase 4 share/join pickers and tab groups are removed.
- **Pinning.** A tab keeps its connection while it has any of:
  - an open transaction (until Commit or Rollback);
  - a result that is still streaming;
  - session state that exists only on that connection: `SET`, `USE`, `ALTER SESSION`, temporary tables, `LOCK`, user variables. This pins the tab until it closes. Replaying the state on another connection was rejected because it cannot cover temporary tables or locks.
- **Pool full.** Runs wait in first-in, first-out order. The tab shows "Waiting for a connection (4 of 4 busy)" with Cancel.
- **Loss.** If a pinned connection drops, its tab shows phase 4's lost notice. If an idle connection drops, it is replaced without a notice.
- **Visibility.**
  - The status bar shows open and idle counts, plus the UI connection.
  - A popover lists each connection: process id, state (running, in transaction, pinned and why, idle and for how long) and the tab using it. The UI and control connections are listed separately.
  - A pinned tab shows a pin with the reason.
  - Activity tags every statement with the connection that ran it.

## Steps

1. **Mockups (orchestrator).** Status bar segment, pool popover, pinned tab, waiting state, profile setting and Activity tag. Built after the project owner approves them.
2. **Pool (db-owner).**
   - Pool of Session actors, with borrow and return per run.
   - Pin rules, classified from the statement.
   - Affinity, a FIFO wait queue with cancel, and idle reaping.
   - Pool events: per-connection state, plus open and idle counts.
   - Rename the metadata lane to the UI connection.
   - Every pooled connection runs the profile's session setup on connect.
3. **Tabs (query-owner).**
   - Runs borrow from the pool.
   - Transactions follow the pinned connection.
   - Pin badge and waiting state.
   - Activity connection tag.
4. **Shell (shell-owner).**
   - Status bar segment and popover.
   - Profile setting ("Query connections: up to N"), which now applies to all modes.
   - Remove the share/join pickers and tab groups. Saved groups migrate to nothing.
5. **QA phase.** Unit, headless, live (pool limits, pinning, queueing and reaping on all three engines) and visual regression at 2x against the approved mockups.

## Build notes (4 Dec 2026)

New files:
- `crates/db/src/pool.rs`;
- `crates/connections/src/pool_ui.rs`;
- `crates/query/src/tab/waiting.rs`;
- `crates/app/src/workspace/pool_ui.rs`.

Both `sessions_ui.rs` files were removed. `EditSection::Connections` is new in `crates/app/src/dialogs.rs`.

Deviations from the plan:
- A connection pinned by session state is **closed, not reused**, when its tab lets it go, so its state can't leak into another tab.
- There is no separate "streaming" pin: a connection stays busy for the whole life of a run, which has the same effect.
- Activity doesn't show the mockup's "done · pinned to <tab>" text.
- The Advanced summary shows "Up to N connections" only when N isn't the default.
- "Choose a database" at connect switches the schema on the first connection and doesn't pin it.
- The waiting hint says "Statement 1" for runs that aren't from a file.
- The pid is blank on a connection's first lines, before its id is known.
- If the connection that lost a tab's settings is busy, Replay settings refuses with "Every connection is busy".
- The idle reaper checks every 15 s.
- The explorer reads the current schema from the first open connection.

## Tracker

| Step | State |
|---|---|
| 1 Mockups | Approved 4 Dec (https://claude.ai/artifact/F2wzuQdYzenTyK1weijfS9) |
| 2 Pool | Built (2b6553c), check clean |
| 3 Tabs | Built (2f6d1a9, 3b1960c) |
| 4 Shell | Built (ea19bfa, 9551db4) |
| 5 QA | Done 4 Dec: unit db 237, connections 52, query 116, explorer 19, activity 3; app 159; live 24 (new `live_pool`); 2x check. Fixes 54b9a77, 482e6ec (stale phase 4 live tests updated; close guard; popover Esc and focus; sidebar header overlap from phase 3) |
