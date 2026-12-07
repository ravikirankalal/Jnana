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
