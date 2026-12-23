# Phase 30: the macOS menu bar

The native menu bar: **Jnana, File, Edit, View, Window, Help**, every item doing
something real. Board `menu-bar` (`crates/mocks/src/menu_bar.rs`), approved;
built.

## Decided (the user)

- Jnana saves everything, so quitting is never to be feared: the close button,
  ⌘Q, Quit and Close Window behave the same and quit without asking, except
  when something would be lost.
- No Query menu (later, out of scope). The word stays "Preferences".

## Quitting

Saved: the session file (connections, tabs, front tab), script and scratch
files, untitled text (drafts, also with "Reopen a connection's tabs" off),
terminals (blocks, recall, folder, settings, and the prompt's unrun text unless
it may hold a password).

Asked about, because it can't be kept: a running statement or agent code, grid
edits not applied, a file or draft that could not be written, and an open
transaction with writes (its own Commit / Roll back / Cancel question).

Not kept: what is typed in an open dialog or filter panel; a crash loses
untitled text not yet written as a draft; a quit from the Dock menu,
AppleScript or logout saves but cannot ask.

## Before this phase

- No `set_menus` anywhere: on macOS only the default app name shows, so there is
  no ⌘H, ⌘M, About or menu Quit.
- Actions are in `crates/ui/src/actions.rs`; the palette
  (`crates/app/src/palette/commands.rs`) runs more through `ShellCommand`, which
  has no GPUI action.
- The red close button removes the window without `flush_before_leaving` (only
  ⌘⇧W and ⌘Q run it). GPUI's default on macOS keeps the app running with no
  window, and there is no `on_reopen`, so the Dock icon brings nothing back.
- A dialog is drawn outside the workspace, so ⌘Q with one focused reaches the
  global handler in `lib.rs` and quits without the guards.

## What GPUI and macOS give

- `cx.set_menus(Vec<Menu>)`: action items, separators, submenus, checkmarks, and
  the Services submenu (`SystemMenuType::Services`).
- Shortcuts shown come from the key bindings. The Mac menu shows the **first**
  binding of an action; in-app menus show the last.
- Enabled or grey is decided by macOS as the menu opens: is there a handler for
  the action where the focus is? `MenuItem::disabled` is not a reliable way to
  grey an item. So an item is greyed by not registering its handler.
- `OsAction` Cut, Copy, Paste, Select All also reach native fields (the file
  panels). Undo and Redo are ordinary actions.
- A menu named `Window` becomes the app's Windows menu: macOS adds the window
  list.
- macOS adds by itself (check on a Mac): the search field in Help, Start
  Dictation and Emoji & Symbols in Edit. It also added its own Enter Full
  Screen to View (it does not know ours toggles full screen) and renamed
  "Preferences…" to "Settings…". Both are switched off by two defaults
  registered at launch (`menus::keep_menu_as_written`:
  `NSFullScreenMenuItemEverywhere`, `NSMenuShouldUpdateSettingsTitle`), so ours
  is the only one and its title follows the window.
- Hide, Hide Others, Show All, Minimize, Zoom and Full Screen are **not**
  automatic: each needs an action that calls `cx.hide()`,
  `cx.hide_other_apps()`, `cx.unhide_other_apps()`, `window.minimize_window()`,
  `window.zoom_window()`, `window.toggle_fullscreen()`.

## The menus

"New" in the Action column means a GPUI action to add. All items are also greyed
while a dialog or the palette has the focus, except where noted. New actions for
things with no action today (updates, report) are `no_register`, so nothing can
build them by name.

### Jnana

| Item | Shortcut | Action | Greyed when |
|---|---|---|---|
| About Jnana | | new `ShowAbout` → Preferences › About | |
| Check for Updates… | | new `CheckForUpdates` → `ShellCommand::CheckForUpdates` | |
| — | | | |
| Preferences… | ⌘, (⌘; still works) | `OpenPreferences` | |
| — | | | |
| Services ▸ | | macOS | |
| — | | | |
| Hide Jnana | ⌘H | new `HideApp` | never |
| Hide Others | ⌥⌘H | new `HideOthers` | never |
| Show All | | new `ShowAll` | never |
| — | | | |
| Quit Jnana | ⌘Q | `Quit` (guards first) | never |

### File

| Item | Shortcut | Action | Greyed when |
|---|---|---|---|
| New Query Tab | ⌘T | `NewTab` | no connection open |
| Open Table or View… | ⌥⌘T | `NewTableTab` | no connection open |
| New Terminal | ⌃` | `jnana_terminal::OpenTerminal` | no connection open |
| New Connection… | ⌘N | `NewConnection` | |
| — | | | |
| Open Script… | ⌘O | `OpenScriptFile` | no connection open |
| Add Scripts Folder… | | new `AddFolder` | no connection open |
| — | | | |
| Save | ⌘S | `SaveScript` | no query tab in front |
| Save As… | ⇧⌘S | `SaveScriptAs` | no query tab, or the scratch tab |
| Save All | ⌥⌘S | `SaveAll` | no connection open |
| — | | | |
| Close Tab | ⌘W | `CloseTab` | no tab (on the scratch tab it stays on and says why, as today) |
| Reopen Closed Tab | ⇧⌘T | `ReopenClosedTab` | no connection open (with nothing closed it says so) |
| Close Connection… | | new `CloseConnection` | no connection open |
| Close Window | ⇧⌘W | `CloseWindow` (guards first) | |

Import from DBeaver is left out: it is only a fallback, offered by the palette
when the scan could not read DBeaver.

### Edit

| Item | Shortcut | Action | Greyed when |
|---|---|---|---|
| Undo | ⌘Z | kit `input::Undo` | focus not in a text field |
| Redo | ⇧⌘Z | kit `input::Redo` | as Undo |
| — | | | |
| Cut | ⌘X | kit `input::Cut` | as Undo |
| Copy | ⌘C | kit `input::Copy` | nothing copyable has the focus (new: grid, Activity, terminal blocks and trees answer it too) |
| Paste | ⌘V | kit `input::Paste` | as Undo |
| Select All | ⌘A | kit `input::SelectAll` | as Undo |
| Copy Results | ⇧⌘C | `CopyResults` | no query or table tab focused |
| — | | | |
| Find in SQL… | ⌘F | new `FindInSql` (every text field takes the kit's `input::Search`, so it cannot grey) | no query tab focused |
| Find in Results… | ⌘F | `FindInResults` | no grid focused (table tab: always on) |
| Filter Panel… | ⌘F | `FocusPanelFilter` | no left panel focused |
| — | | | |
| Format SQL | ⇧⌘F | `FormatSql` | no editor |
| Show Suggestions | ⌥Esc | `ShowSuggestions` | no editor or terminal prompt |
| Rename Tab… | F2 | `RenameTab` | no query tab, or the scratch tab |

### View

| Item | Shortcut | Action | Greyed when |
|---|---|---|---|
| Command Palette… | ⌘K | `OpenPalette` | |
| Queries | ⌘Y | `ShowHistory` | |
| — | | | |
| Toggle Sidebar | ⌘B | `ToggleSidebar` | |
| Connections | ⇧⌘O | `ShowConnectionsView` | |
| Database | ⇧⌘D | `ShowDatabaseView` | never (with no connection it says how to get one) |
| Scripts | ⇧⌘E | `ShowScriptsView` | never (as Database) |
| Agent Activity | ⇧⌘A | `ShowAgentActivity` | no agent connected or worked here |
| Refresh | ⌘R (F5 still works) | `RefreshSidebar` | no connection open |
| — | | | |
| Show Activity | ⌘J | `ToggleActivity` (Phase 29: to the Activity tab and back) | no query or table tab |
| Toggle Results Panel | ⇧⌘J | `ToggleOutput` | no query tab |
| Maximize Results Panel | ⇧⌘M | `MaximizeOutput` | no query tab |
| Dock Results Right or Bottom | ⇧⌘\ | `DockOutput` | no query tab |
| Raw Results | ⇧⌘R | `ToggleRawResults` | no results |
| Toggle Table Details | ⌘I | `ToggleDetails` | no connection open |
| Toggle Word Wrap | | new `ToggleWordWrap` (exists, unhandled: add the handler) | no editor |
| — | | | |
| Clear Terminal | ⌘L | `jnana_terminal::ClearBlocks` | no terminal focused |
| — | | | |
| Appearance ▸ System, Light, Dark (checked) | | new `SetAppearance(mode)` | never |
| Enter Full Screen | ⌃⌘F | new `ToggleFullScreen` | |

### Window

| Item | Shortcut | Action | Greyed when |
|---|---|---|---|
| Minimize | ⌘M | new `Minimize` | |
| Zoom | | new `Zoom` | |
| — | | | |
| Back | ⌘[ | `NavigateBack` | nowhere to go back |
| Forward | ⌘] | `NavigateForward` | nowhere to go forward |
| — | | | |
| Show Previous Tab | ⇧⌘[ | `PrevQueryTab` | fewer than 2 tabs |
| Show Next Tab | ⇧⌘] | `NextQueryTab` | fewer than 2 tabs |
| Move Tab Left | ⌥⌘← | `MoveTabLeft` | first place or scratch tab |
| Move Tab Right | ⌥⌘→ | `MoveTabRight` | last place or scratch tab |
| — | | | |
| Switch Connection… | | `OpenSwitcher` | never (it lists saved connections) |
| Previous Connection | ⌃⌘[ | `PrevConnectionTab` | fewer than 2 connections |
| Next Connection | ⌃⌘] | `NextConnectionTab` | fewer than 2 connections |
| — | | | |
| (window list) | | macOS | |

### Help

| Item | Shortcut | Action | Greyed when |
|---|---|---|---|
| (search field) | | macOS | |
| Keyboard Shortcuts | | new `ShowShortcuts` → Preferences › Keyboard shortcuts | |
| Release Notes | | new `OpenReleaseNotes` → this version's GitHub release page | |
| — | | | |
| Report a Problem… | | new `ReportProblem` → the existing dialog | |

## Shortcuts

- New, macOS only: ⌘H, ⌥⌘H, ⌘M, ⌃⌘F. None is bound today, in Jnana or in the
  kit's inputs.
- No other shortcut is new or changes.
- Because the Mac menu shows the first binding, add early duplicates (no change
  in the app) so it shows ⌘, not ⌘;, ⌘R not F5, ⇧⌘\ not ⌘|, ⇧⌘[ ⇧⌘] not ⌘{ ⌘}.
- ⌘F is on three items; only the one whose place has the focus is on.

## Linux and Windows

No menu bar. GPUI stores the menus there but draws nothing, and Jnana's one
title bar has no room. `set_menus` and the new mac-only bindings are compiled
for macOS only; the palette, shortcuts and in-app buttons stay as they are.
(The kit has an in-window `AppMenuBar` if this is ever wanted.)

## Agents

The native menu is the user's alone: agents and the automation tools cannot open
it. Unlike in-app menus, Jnana cannot tell when a native menu is open, so agent
work is not held while it is. A menu asks for no decision, so this is accepted.

## Later

A Query menu; Show/Hide wording for the sidebar items; text zoom.

## Tickets

- T1 `ui/actions.rs`: the new actions, the mac-only bindings, the early
  duplicates, `shortcut_reference`.
- T2 `app/src/menus.rs` (new): a public function building the menus; set on
  macOS at the end of `init` (after every `bind_keys`), again when the
  appearance changes. Headless tests: the six menus, every item's action has a
  handler, the shortcut each shows.
- T3 Handlers: app-wide (hide, show all, minimize, zoom, full screen, appearance,
  help), and the workspace registers each handler only while it can do something.
- T4 Copy in the grid, Activity, terminal blocks and trees answers
  `input::Copy` (after Phases 28 and 29 land).
- T5 Window close and Quit: guards on the red button, on ⌘Q with a dialog open,
  and quit when the window closes (question 1).
- T6 `docs/HLD.html`, CLAUDE.md's shortcut list, QA on a Mac (the items macOS
  adds, greyed states, shortcuts shown).
