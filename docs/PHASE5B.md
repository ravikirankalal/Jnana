# Phase 5b: command palette

Phase 5b runs in parallel with phase 5a (`docs/PHASE5A.md`). It redesigns ⌘K so one box finds everything:

- every action;
- recent queries;
- files;
- tables and other objects from every open connection;
- connection tabs and query tabs to switch to;
- saved connections to open.

## Today

`crates/app/src/palette.rs` (explorer-owner) has five groups: Tables, Scripts, Panes, Commands and Connections. It matches plain substrings and has no recent queries, query tabs, preview or scopes.

## Direction (project owner, 4 Dec 2026)

- One ranked list, grouped by kind.
- Borrow from how other apps do this: JetBrains/DataGrip Search Everywhere, the VS Code Quick Open prefixes, Raycast and Linear ⌘K, Zed, Sublime Goto Anything, TablePlus Open anything. The mockups record which idea came from which app.
- Proposed, to be confirmed with the mockups:
  - fuzzy matching with highlights, ranked by match quality and how recently and often an item was used;
  - scope prefixes, with a help listing;
  - a Recent view when the box is empty;
  - a preview pane: SQL for queries and files, columns for tables;
  - a default action plus secondary actions, with key hints in a footer.

## Steps

1. **Mockups (orchestrator).** Built after the project owner approves them.
2. **Sources (explorer-owner).** One searchable index:
   - actions;
   - recent queries, from history;
   - files;
   - catalog objects from every open connection's UI connection;
   - open connection and query tabs;
   - saved connections.
   It also records recency and frequency.
3. **Palette UI (explorer-owner).** Fuzzy matching, scopes, preview, actions and the footer.
4. **QA,** together with phase 5a.

## Build notes (4 Dec 2026)

- **Code:** `crates/app/src/palette.rs` plus `crates/app/src/palette/`, split into these modules:
  - actions;
  - commands;
  - index;
  - matcher (written in-house, no new dependency);
  - memory (pick frecency, saved to `palette.txt`);
  - preview;
  - sources;
  - view.
  Small additions to `nav.rs`, `history.rs` and `workspace.rs`.
- **Not shown, because nothing records it:**
  - functions (the catalog has only tables and views);
  - the tab a recent query ran in;
  - a file's last run;
  - the server version;
  - tab visit times.
- **Run in current tab** adds the SQL after the editor's text and runs it. If the front tab is on another connection, it opens a new tab on the query's own connection instead.
- **Action panels for kinds the canvas didn't draw:**
  - table: open, query here, copy name, details;
  - file: open, copy path;
  - tabs and connections: switch or open, copy.

## Tracker

| Step | State |
|---|---|
| 1 Mockups | Approved 4 Dec (https://claude.ai/artifact/MX5hSsrx9YRgQXsmqg3pVH) |
| 2 Sources | Built (be70a41, 4cc0304) |
| 3 Palette UI | Built (2fd22b6, ba87f8a) |
| 4 QA | Done 4 Dec: app tests pass; 2x check of all 6 states matches the canvas; fix 314606a (double ≈) |
