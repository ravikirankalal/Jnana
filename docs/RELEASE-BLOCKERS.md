# Release blockers

Bugs that must be fixed before the next release. Remove an entry once its fix is merged to main.

## R1. macOS menu bar does nothing

- **Reported:** 6 Dec 2026 by the project owner, on v0.1.0-alpha.10 (Apple Silicon).
- **Symptom:** None of the native menu bar items work: the Apple menu, the Jnana menu, File, View, Help and the rest.
- **Likely cause:** Jnana never sets an application menu. `crates/app/src/main.rs` calls `cx.activate(true)` but has no `cx.set_menus(…)`, and no menu items are bound to actions. So macOS shows only an empty default menu.
- **Fix (owner: shell-owner, `crates/app`):**
  - Set menus at startup: Jnana (About, Preferences ⌘, , Hide, Quit ⌘Q), File, Edit (OS undo, cut, copy, paste, select all), View and Help.
  - Bind each item to an existing action so its shortcut shows in the menu.
  - Check that Quit and Hide work when no window has focus.
- **Before building:** the menu contents get an entry-points board for the owner to approve, as for any UI change.
- **Verify:** on a Mac, every menu opens and every item runs its action. On Linux, the build is unchanged.

## R2. Connections palette: Down onto a group header crashes debug builds

- **Found:** 6 Dec 2026 by Phase 13 QA, pass 2. The code is also on main (alpha.10).
- **Steps:** open the connections palette with the "+" tab, press Down twice, then Enter.
- **Cause:** `place_in_group` in `crates/app/src/palette/index.rs` computes `row - header - 1` when the selected row is the group header itself.
  - Debug builds panic ("attempt to subtract with overflow").
  - Release builds wrap instead, so they likely give a wrong place rather than a crash.
- **Fix (owner: explorer-owner):** a header row has no place in its group: return `None`, and never let Enter act on a header. The fix ships on the Phase 13 branch.
