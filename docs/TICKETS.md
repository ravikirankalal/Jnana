# Tickets

Small, single-deliverable work items. One ticket per agent at a time; the
orchestrator hands out the next one when the report comes in.

Ticket rules: one deliverable, ~5–10 minutes, one build request
(`touch .build/queue/<owner>`), report in ≤ 10 lines (done / verified / blocker).

| # | Owner | Ticket | Status |
|---|---|---|---|
| S1 | shell | Host real `QueryTab`, `ActivityView`, `Explorer` in the shell (replace stubs); re-export `jnana_db::SchemaSnapshot` | done (re-export in progress) |
| S2 | shell | Full binary + first run against Postgres under Xvfb, 1 screenshot | next (binary queued) |
| S3 | explorer | ⌘K palette lists tables from `Connections::schema` + commands (`crates/app/src/palette.rs` moved to explorer-owner) | in progress |
| S4 | shell | Preferences (⌘; ⌘,) persists via `jnana_db::Store` | queued |
| S5 | shell | Status bar: version, db, user, pid, transaction state, Ln/Col | queued |
| D1 | db | `SchemaSnapshot` type | done |
| D2 | db | Oracle break-marker cancel (live test green) | in progress |
| D3 | db | `run_streaming` with `StreamEvent` chunks | queued |
| D4 | db | `is_alive()` | queued |
| D5 | db | 100k-row timing example per engine | queued |
| D6 | db | `Preferences`: `show_internal_activity: bool = true`, `confirm_unbounded_writes: bool = true` (serde default) | queued |
| Q1 | query | Export… CSV | done (compiled) |
| Q2 | query | Export… JSON + SQL INSERT; snapshot copy off the UI thread | in progress |
| Q3 | query | SQL completions from schema + keywords | queued |
| Q4 | query | Streaming: append chunks, live receipt (after D3) | queued |
| Q5 | query | Highlight executed statement; selectable Messages | queued |
| E1 | explorer | `init(cx)` + key bindings moved there | done |
| E2 | explorer | Double-click previews without toggling; Enter toggles schema | done (compiled) |
| E3 | explorer | Use `jnana_db::SchemaSnapshot` (blocked on S1 re-export) | blocked |
