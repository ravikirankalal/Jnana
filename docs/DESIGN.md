# Jnana — design plan

Jnana (ज्ञान, "knowledge") is a desktop SQL client for PostgreSQL, MySQL and
Oracle. This plan follows GPUI Kit's normative Design Guides
(`.claude/skills/gpui-kit-design-guides`); where this file and the guides
disagree, the guides win.

## The task

| Question | Answer |
|---|---|
| Primary task | Write SQL against a live connection and read what came back |
| Objects | Connections → schemas → tables/views → columns; query tabs; result sets; activity |
| Always-available actions | Run (statement at cursor / selection / script), Cancel, switch connection, new tab |
| Information needed to decide | Which server and session you are on, transaction state, what exactly ran, how long it took, how many rows, whether rows were cut off |
| States | No connections (first run) · connecting · connected · connection failed · running · cancelled · error · empty result · truncated result · offline (server closed the session) |
| Keyboard path | `Ctrl/⌘+Enter` run at cursor · `Ctrl/⌘+Shift+Enter` run script · `Esc` while running cancels · `Ctrl/⌘+T` new tab · `Ctrl/⌘+W` close tab · `Ctrl/⌘+N` new connection · `Ctrl/⌘+P` jump to table · `Ctrl/⌘+B` toggle sidebar · `Ctrl/⌘+J` toggle Activity |

## Transparency is the product

Legacy clients hide what they do. Jnana shows it, quietly:

1. **Activity log**: every statement sent to a server, by you *or by Jnana*
   (schema browsing, session probes, cancel requests), with origin, duration,
   row count or error. Nothing runs off the record.
2. **Result header**: the exact statement that produced the grid, the server
   time, the row count, and an explicit note when the row limit stopped the
   fetch ("Stopped at 10,000 rows — server told to cancel the rest").
3. **Column headers carry the server's type name** (`int8`, `VARCHAR2`,
   `DECIMAL(12,2)`), so you never guess how a value was typed.
4. **NULL is visibly different from an empty string.**
5. **Estimates are labelled as estimates** (`≈ 50k rows` from planner stats).
6. **Status bar names the session**: server version, database, user, backend
   pid / SID, and transaction state.
7. **Errors are shown verbatim** with SQLSTATE / ORA code, detail and hint.

## Tokens

The palette borrows from manuscript pigments — the materials knowledge was
written in — instead of a generic SaaS blue. Each pigment has a job.

| Token | Light | Dark | Role |
|---|---|---|---|
| Paper (background) | `#F7F7F4` | `#17191E` | main surface |
| Ink (foreground) | `#1E222B` | `#E4E2DC` | body text |
| Lapis (primary) | `#2D56C8` | `#7D9BF0` | default commit, selection, focus ring |
| Verdigris | `#2E8070` | `#6CC3A9` | strings · success |
| Ochre | `#A86A12` | `#E0AE5C` | numbers · warning · open transaction |
| Madder | `#B3362F` | `#F07C72` | danger · errors |
| Lamp-black wash (muted) | `#ECECE7` | `#21242B` | sidebar, gutters, secondary surfaces |

Syntax highlighting uses the same pigments: keywords lapis, strings
verdigris, numbers ochre, comments muted ink italic, functions ink
semibold. Engine identity uses a neutral badge; status uses icon + text, never
color alone.

**Type**: the platform UI font for chrome; the theme's monospace font for
SQL, result cells, identifiers and timings (tabular figures). Scale from the
kit (`text_xs`…`text_lg`); no ad-hoc sizes.

**Geometry**: theme radius tiers only, medium density for chrome, compact
(`small`) for the result grid, schema tree and activity table. Spacing from the
kit's rem scale. No raw `px()` except documented hairlines.

## Layout

Sidebar workspace + document tabs (a "document workspace" shell).

```
┌ TitleBar ─────────────────────────────────────────────────────────────────┐
│ Jnana   [● shop — PostgreSQL ▾]                           [Run] [Cancel]  │
├ Sidebar ───────┬ TabBar: Query 1 │ orders │ +                             ┤
│ Connections  + │ ┌ Editor (SQL, line numbers) ──────────────────────────┐ │
│ ● shop (PG)    │ │ SELECT * FROM orders WHERE status = 'paid'           │ │
│ ○ legacy (MY)  │ └──────────────────────────────────────────────────────┘ │
│ ○ hr (Oracle)  │ ═════════════ resize handle ═════════════════════════════│
│ ───────────    │ Results │ Messages │ Activity       1,000 rows  12.4 ms   │
│ Filter tables  │ ┌ DataTable (virtualised, typed headers) ───────────────┐ │
│ ▾ public       │ │ id int8 │ status text │ total numeric │ placed_at ... │ │
│   customers    │ │ ...                                                   │ │
│   orders       │ └───────────────────────────────────────────────────────┘ │
├────────────────┴───────────────────────────────────────────────────────────┤
│ StatusBar: PostgreSQL 16.4 │ shop │ postgres │ pid 4123 │ Auto-commit      │
└────────────────────────────────────────────────────────────────────────────┘
```

* Sidebar: min 200, default 260, max 420; collapsible (`Ctrl/⌘+B`).
* Editor / results split: vertical resizable, editor default 40%.
* Everything aligns to one leading spine per region; numbers right-aligned.
* Only the grid and tree scroll; the window never scrolls.

## Principles

1. **One focal point per surface** — the editor while writing, the grid after
   running. Chrome stays neutral.
2. **Say what happened, exactly** — timings in ms, real counts, server
   messages verbatim. No "Success!" toasts; the grid itself is the success.
3. **Fast is a feature** — rows stream in, the UI thread never waits on the
   network, only visible rows render, a cut-off fetch tells the server to stop.
4. **Keyboard first, pointer friendly** — every command is an Action with a
   binding, shown in menus/tooltips.
5. **Native, not web** — default cursor on buttons, real menus, resizable
   panes, no hover-only actions.

## Review against generic defaults

* First draft used a near-black background with a single electric-blue
  accent — the stock "dev tool" look. Replaced with pigment tokens whose
  hues each carry a meaning (lapis = commit/selection, ochre = numbers and
  open transactions, madder = errors).
* Dropped a planned dashboard-style "connection cards" home screen: the task
  is writing SQL, so the empty state is an editor plus a single "Add
  connection…" call to action.
* Dropped middle-dot meta strings in the status bar in favour of separate,
  divided segments.
