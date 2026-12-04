# Phase 6: SQL terminal tab

Phase 6 adds a fourth kind of tab, alongside query/file tabs, table tabs and the scratch tab: the terminal tab. It is a SQL console that behaves like the official client for its engine (psql, the mysql/mariadb client, SQL*Plus/SQLcl). It has the comforts of a modern shell setup: oh-my-zsh prompts in iTerm, plus pgcli/mycli-style completion.

## Direction (project owner, 4 Dec 2026)

- **SQL only.**
  - It never opens a system shell.
  - Shell escapes are refused, each with a clear message:
    - psql `\!`;
    - mysql `system` and `\!`;
    - SQL*Plus `HOST`, `!` and `$`.
  - The same goes for anything else that reaches the operating system.
- **Engine-aware.**
  - Each engine gets its own client's console behaviour: meta-commands, the statement terminator, the output format and the prompt.
  - Examples:
    - psql: `\d`, `\dt`, `\x`, `\timing`.
    - mysql: `\G`, `use`.
    - SQL*Plus: `DESCRIBE`, `/` to run the buffer, `SET SERVEROUTPUT ON`.
- **Transaction-aware.**
  - The prompt shows the transaction state, the way psql's `=*>` does.
  - Pending writes, commit and rollback all show in the prompt.
  - The Production gate still applies.
- **Completion and history.**
  - It completes from the catalog and from keywords, as you type.
  - It searches recent queries (Ctrl+R style) and shares history with the rest of the app.
- **SQL files.**
  - It runs `.sql` files the way each official client does: psql `\i`/`\ir`, mysql `source`/`\.`, SQL*Plus `@`/`@@`.
  - Completion covers file paths.
- **Dedicated connection.**
  - Each terminal tab has its own connection, outside the shared query pool.
- **Easy copying.**
  - One action copies a statement, a result, or both. A result can be copied as text, TSV, CSV or Markdown.
- **Connection information on the tab:** status, engine, server, database or schema, user, transaction state, and Production marking.

## References

The canvas records which idea comes from which app.

| Source | What to borrow |
|---|---|
| psql | Prompt with transaction marker (`=#`, `=*#`, `=!#`), meta-commands, `\x` expanded display, `\timing` |
| mysql/mariadb client | `\G` vertical output, `source`, `use`, `warnings` |
| SQL*Plus / SQLcl | Buffer and `/`, `@`/`@@` scripts, `DESCRIBE`, `SET` options, DBMS_OUTPUT; SQLcl's history and completion |
| pgcli / mycli / litecli | Completion as you type, syntax highlighting, bottom toolbar, multi-line editing |
| oh-my-zsh + powerlevel10k | Segmented prompt with status, right prompt with timing, transient prompt |
| iTerm2 | Marks per command, jump between commands, copy mode |
| Warp | Each command and its output as one block you can select and copy |

## Decisions to confirm with the mockups

1. **Where it lives.** A terminal tab sits in its connection's tab strip, like a query tab. A connection can have several. Proposed shortcut: ⌃` to open a terminal on the front connection.
2. **The dedicated connection.**
   - It's held for the tab's whole life and isn't counted in the pool limit.
   - It's shown in the pool strip as "Terminal" with its pid.
   - It's closed when the tab closes; closing with an open transaction asks first.
3. **Output.**
   - Results render as text, the way the engine's client prints them: aligned columns, row count, timing.
   - Results aren't put in a grid. One action, "Open in grid", opens a result in a query tab.
   - Long results are paged inside their block.
4. **Blocks.**
   - Each statement and its output form one block, with a gutter mark (ok, error, cancelled).
   - ⌘↑ and ⌘↓ move between blocks.
   - ⌘C on a selected block offers statement, result, or both.
5. **Running statements.**
   - Enter runs once the statement is complete: terminator, `\g`, or `/` on Oracle. Otherwise Enter adds a new line.
   - Esc or ⌃C cancels a running statement.
6. **The scratch file.** It is unaffected; terminals don't write to files.

## Steps

1. **Plan and mockups (orchestrator and the design agent).** A new canvas, built only after the project owner approves it.
2. **Engine console layer** (db-owner, `crates/db`):
   - a meta-command parser and dispatcher per engine;
   - statement completeness per engine;
   - text result formatting per engine;
   - shell-escape refusal.
3. **Terminal tab** (new `crates/terminal`; owner to be chosen):
   - prompt, input editor, completion, history search;
   - blocks, copy actions, the status header;
   - file references.
4. **Shell integration** (shell-owner): the tab kind, the shortcut, palette actions, the pool strip entry.
5. **QA:** live tests on all three engines, visual check at 2x, app tests.

## Open questions

- Should terminal tabs stay inside their connection's tab strip, or be a separate bottom panel like an IDE terminal? Proposed: in the strip.
- Should a terminal tab persist across restarts? Proposed: its blocks persist and the connection reconnects on focus; a held Production connection waits for Connect.
- Oracle with no SQL*Plus installed: emulate the common SQL*Plus commands and refuse the rest by name. Is that acceptable?

## Tracker

| Step | State |
|---|---|
| 1 Plan and mockups | Plan drafted 4 Dec; canvas in progress |
| 2 Console layer | — |
| 3 Terminal tab | — |
| 4 Shell integration | — |
| 5 QA | — |
