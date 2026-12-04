# Module sweep (5 Dec 2026, after 0.1.0-alpha.9)

The project owner asked to test the app module by module and fill the gaps. Branch `qa/module-sweep`.

## How it runs

1. **Coverage audit and gap fill, per owner, in parallel.** Each owner maps its crate's features (the PHASE docs, DESIGN.md, the code) to the tests that cover them, writes the missing tests for the behaviour that matters most, and fixes the real bugs those tests find. It runs `test-<crate>` through the build service at the end.
2. **Automation, slice 2** (terminal-owner): MCP tools for query tabs, the results grid, the explorer, the palette, Preferences, Result history, Activity and window screenshots, so the running app can be driven module by module on macOS.
3. **App QA, module by module**, on Postgres, MariaDB and Oracle, through the automation tools. Defects go to their owners.

## Results

| Module | Owner | Before (tests) | Gaps found | Tests added | Bugs fixed | State |
|---|---|---|---|---|---|---|
| db | db-owner | 310 + live | | | | running |
| query, activity, history | query-owner | 112 / 3 / 31 | | | | running |
| explorer, palette | explorer-owner | 19 + palette | | | | running |
| terminal | terminal-owner | 38 | | | | after slice 2 |
| ui, connections, app, scripts | shell-owner | 18 / 34 / 110 / 22 | | | | running |
| App QA (all engines) | qa | | | | | after slice 2 |
