# Phase 39: saved connections that couldn't be read or saved

Board `unread-connections` (`crates/mocks/src/start_view/unread.rs`), approved ("Looks right") and built. The store says which case it is (`jnana_db::store::ConnectionsTrouble`); this is what the user is shown.

## What and where

- **The first page:** a note between the title and the list, on the rows' mark line (`ErrorNote`, announced to a screen reader), for as long as it is true. Also over open tabs ("New connection…").
- **Buttons:** Try again (not where the old file was kept aside), the system's words for showing the file (Reveal in Finder, Show in Explorer, Open containing folder), Hide (where every connection is kept: some unread, or kept aside).
- **Nothing read:** the note, the field for a connection string and New connection…. No word of nothing found, and no scan by itself (a first launch with a damaged or unreadable file would save its finds where the connections were). Scan again stays the user's.
- **The Connections panel's count:** "3 shown, 1 not read", "not read", "3, not saved". Kept aside: the usual count.
- **The status bar, with tabs open and the page out of sight:** a few words; a press shows the page over the tabs. A failed save of a file stands before them; they stand before the quiet hints (Statements, Saved, the cursor, Limit).

## Words

Names of connections only, never anything else of the file. All of the note's words are in `crates/connections/src/start_view/trouble.rs`.

| Case | Title | Tone | Status bar |
|---|---|---|---|
| One unread | "Billing couldn’t be read" (no name: "A saved connection couldn’t be read") | warning | "1 connection couldn’t be read" |
| Several | "3 saved connections couldn’t be read", then up to 6 names and how many more | warning | "3 connections couldn’t be read" |
| Damaged | "Your saved connections couldn’t be read" | warning | "Saved connections couldn’t be read" |
| Unreadable | the same | danger | the same |
| Kept aside | "Your earlier connections couldn’t be read" | warning | "Earlier connections couldn’t be read" |
| Not saved | "Your connections couldn’t be saved" | danger | "Connections couldn’t be saved" |

## Decisions

- While the panel is filtered, its count is of what is shown, said the same way.
- "Your system doesn’t let Jnana…" where the system is neither macOS nor Windows.
- `ErrorNote`: with no fix button, the first quiet button's words stand on the title's edge.
