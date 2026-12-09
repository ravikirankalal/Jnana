# Phase 13: autocomplete

Every place you write SQL suggests in two ways at once:
- **Grey text** after the cursor: Jnana's one best next step, with the keys that take it drawn at the points where they stop.
- **One list** of the alternatives, in two groups:
  - **Words:** keywords, tables, columns.
  - **From your history:** the rest of the line or clause, then whole recent queries.

Design: the canvas "Jnana phase 13: autocomplete" (https://claude.ai/artifact/MoDUt4eEouuhbnbq1QiXac), approved by the project owner on 6 Dec 2026, including key-hint variant C and shortening. The boards and their source are in `docs/prototype/phase13/project/`. The boards are normative for layout and copy; this document is the contract between owners.

## Decisions (project owner, 6 Dec)

1. **The list holds words and history.** Option B (history only) is rejected.
2. **→ at the end of a line, or ⌘→ (Ctrl+→ on Windows and Linux), takes all the grey text.** This applies only while grey text shows; otherwise these keys work as today.
3. **History comes from this connection only.**
4. **The table query bar stays read-only and has no suggestions.** Edit-cell and pill value inputs get none either.
5. **Ctrl+Space opens the list on demand.** ⌥Esc is the macOS fallback.
6. **Key hints are variant C, "keys at their stops".** Shortening is on.
   - Each keycap sits where its key would leave the caret:
     ```
     where │status [Tab] = 'paid' and placed_at >= … now()) [⌘→]
     ```
   - After ten uses of a key, its keycap becomes a hairline mark at the same stop.
   - Preferences › Editor › "Show keys next to suggestions" (on by default) turns hints and marks off.

## Rules (boards Main, Segment, Strong, Fuzzy, Keys, Dismiss, HintEdges)

- **Grey text.** There is always at most one.
  - Usually it is the next word: the rest of a half-typed word, or the next keyword, table or column after a space.
  - When a history continuation is strong, it is the rest of the clause or line, and its first word is a step darker.
  - The top row of the list is always the grey text.
- **The list** shows the alternatives in two groups split by one hairline, with no headings or icons.
  - **Words:** at most 4 one-line rows, each with a quiet kind word. Tables from History's often used tables (phase 11d) keep "table · often used" and rank first.
  - **From your history:**
    - **Continuations** first, one line each. The typed part is dimmed and the inserted part is in full ink.
    - **Whole recent queries** next, as the phase 12 query row (name above the SQL), matched fuzzily with the same scorer as ⌘Y Queries. Choosing one strikes through the statement it would replace, and Enter replaces it.
  - **Order follows context:**
    - Mid-word, Words lead.
    - At a statement's start or after a finished clause, history leads.
  - No row is chosen until ↓ is pressed.
  - With no history, the list shows Words only. When there are no Words either, no list shows; the list is never empty.
- **Keys**

  | Key | Nothing chosen | A row chosen |
  |---|---|---|
  | Tab | Takes one word of the grey text; with no grey text, indents as today | Inserts the row |
  | → at line end, ⌘→ / Ctrl+→ | Takes all the grey text | Moves the caret; the list closes |
  | Enter | Inserts a new line | Inserts the row; a whole query replaces the statement |
  | ↓ ↑ | ↓ chooses the first row | Moves between rows; ↑ from the first row gives the caret back |
  | Esc | Hides the list, then clears the grey text | Unchooses the row first |
  | Ctrl+Space (⌥Esc on macOS) | Opens the list | Nothing |
  | ⌘↵ | Runs what is typed, never a suggestion | Same |

- **Typing through.** A typed letter that matches the grey text keeps the suggestion and narrows the list. A letter that doesn't fit hides both until the next pause.
- **Hints (variant C)**

  | Situation | Hints |
  |---|---|
  | One word | `[Tab]` at the word's end |
  | A clause or line | `[Tab]` after the first word; `[⌘→]` at the end |
  | A row chosen | The grey text becomes that row: `[Tab] [↵] insert` |
  | A whole query chosen | `[↵] replaces` |
  | Terminal | Never Enter. `[Tab]`, or `[Tab] insert` with a row chosen |
  | Line too long | The end keycap drops; only `[Tab]` stays |

  - Hints are Inter 11 in a hairline keycap with no fill, in the line-number grey. They are quieter than the grey text's darker first word.
  - Keycaps follow the platform: ⌘ on macOS, Ctrl elsewhere.
- **The list's footer** names its source, e.g. "History from shop-pg", and its own keys.
- **Places.** Query and scratch editors, .sql file tabs, the terminal prompt, and every editor that uses `crates/query`'s editor.
  - **Terminal:** the list opens above the prompt. Enter still runs, so a chosen row goes in with Tab. ⌃R is unchanged. File paths and client commands keep today's completion.

## Parts and owners

| Part | Owner | What |
|---|---|---|
| 13a | db-owner | `jnana_db::fuzzy` (the palette's matcher, moved); `jnana_db::suggest` (history continuations and recent queries, no UI); usage counts for hint shortening in the store |
| 13b | query-owner | The editor: grey text with hints, the two-group list, keys, replacing a statement, Words from `complete.rs`. Starts with the feasibility spike below |
| 13c | terminal-owner | The terminal prompt: the same grey text and list (opening upward), Tab and never Enter, file paths and client commands kept |
| 13d | shell-owner | `jnana_ui` parts: `Keycap`/hint marks, the suggestion list rows and group rule; Preferences › Editor switches; the Ctrl+Space and ⌥Esc bindings; the entry points |
| 13e | explorer-owner | The palette uses `jnana_db::fuzzy`; remove `crates/app/src/palette/matcher.rs` once it does |

## 13a contract: `jnana_db`

```rust
// jnana_db::fuzzy: moved unchanged from crates/app/src/palette/matcher.rs (its tests too)
pub struct Match { pub score: i32, pub hits: Vec<usize> }
pub fn fuzzy(query: &str, text: &str) -> Option<Match>;

// jnana_db::suggest
pub struct Continuation {
    pub insert: String,            // text after the caret, to the end of the clause or line
    pub first_word: Range<usize>,  // within `insert`: what Tab takes
    pub score: i32,
    pub strong: bool,              // good enough to be the grey text
    pub run_count: u32,
    pub last_run: DateTime<Utc>,
}
pub struct RecentQuery {
    pub sql: String,
    pub name: Option<String>,
    pub named_by: Option<NamedBy>,
    pub score: i32,
    pub hits: Vec<usize>,
    pub last_run: DateTime<Utc>,
    pub run_count: u32,
}

impl History {
    /// History rows of this connection whose normalised SQL starts with the
    /// statement typed so far (same normalisation as "the same query"), each cut
    /// to the end of the current clause, or the line when the clause doesn't end.
    /// Deduplicated, ranked by recency and runs. Never blocks the UI thread.
    pub fn continuations(&self, connection: Uuid, typed: &str, engine: Engine, limit: usize) -> Result<Vec<Continuation>>;
    /// Whole queries of this connection fuzzily matching `typed`, as ⌘Y Queries ranks them.
    pub fn recent_matching(&self, connection: Uuid, typed: &str, limit: usize) -> Result<Vec<RecentQuery>>;
}
```

- `strong`: at least 2 runs, or 1 run in the last 7 days, and the typed part is at least 6 characters or a whole clause keyword.
- **Clause ends** follow `jnana_db::sql` tokens: WHERE, GROUP BY, ORDER BY, HAVING, LIMIT, FETCH, JOIN … ON, SET, VALUES, RETURNING, and so on, for each engine.
- **Hint usage:**
  - `Preferences.suggestions: SuggestPrefs { grey: bool, words: bool, history: bool, key_hints: bool, terminal: bool }`, all on by default, `serde(default)`, exported as `jnana_db::SuggestPrefs`. These are the Prefs board's five switches under Editor › Suggestions: "Show the top suggestion in grey", "List tables, columns and keywords", "List lines and queries from your history", "Show keys next to suggestions" and "Suggest at the terminal prompt". Query honours grey, words, history and key_hints; the terminal honours `terminal` plus the others.
  - Usage counts `hint_uses: { tab: u32, take_all: u32 }` in the store.
  - Old preference files load with the defaults.

## 13b: feasibility spike first

gpui-kit 0.11's inline completion (`CompletionProvider::inline_completion`, drawn in `gpui-base/src/input/base/element.rs::layout_inline_completion`) draws the whole suggestion in one colour, and Tab accepts all of it.

The design needs:
- two tones: the first word darker;
- keycaps and hairline marks at the stops, between and after the ghost runs;
- Tab taking the first word only;
- → and ⌘→ taking all of it;
- the list in register with the line.

Before building, query-owner reports which of these is cleanest, without changing `gpui-kit` or adding `gpui`:
- **(a)** An overlay element drawn at the caret's bounds (the editor's cursor and line positions), with Jnana's own grey runs and keycaps. Our own key handling runs before the input's.
- **(b)** The kit's inline completion for the text, plus an overlay for the keycaps only. Tab is intercepted to take one word.
- **(c)** Something else found in the kit's source.

The spike is small: a throwaway scene showing two-tone ghost text and one keycap at a stop in the query editor. Report a screenshot and the chosen approach. The terminal (13c) follows the same approach.

## Entry points (board EntryPoints)

- **New:** Ctrl+Space (⌥Esc on macOS); → / ⌘→ / Ctrl+→ at the end of a line while grey text shows; Tab taking one grey word.
- **Unchanged:** ⌘Y / Ctrl+H Queries, ⌃R in the terminal, Tab in the palette and in ⌃R search, F2, ⌘E.
- **Today's completion:**
  - The keyword and table dropdown becomes the Words group.
  - The terminal's Tab (common prefix, then a list) becomes "take a grey word", and names move into the list.

## Tests

Unit and headless tests are written with the code. They run together in the QA phase.
- db: fixtures per engine for clause ends and continuations.
- query/terminal: headless key tables (Tab, →, Enter, Esc, ↓↑, typing through).

## Status

Parts 13a to 13e are done and built. The spike chose option (a), an overlay.

| Part | Files |
|---|---|
| 13a | `crates/db/src/suggest.rs` (continuations, `Continuation.share`, `DOMINANT_SHARE`); `crates/db/src/history/columns.rs` and `History::often_used_columns`; `jnana_db::fuzzy`; `SuggestPrefs` and the `hint-uses.json` store in `crates/db/src/store.rs` |
| 13b | `crates/query/src/spot.rs` (where the caret is in its statement); `suggest.rs` (plan, model, keys); `complete.rs` (Words); `tab/ghost.rs` (grey text, keycaps, list, keys); `suggest_eval.rs` (the eval) |
| 13c | `crates/terminal/src/suggest.rs`; `tab/suggest_ui.rs`, `tab/suggest_view.rs` |
| 13d | `crates/ui/src/suggest.rs` (keycaps, list rows, group rule); `crates/app/src/preferences/suggestions.rs` (Preferences switches) |
| 13e | The palette uses `jnana_db::fuzzy`; the old matcher is removed |

## What was decided while building

The owner was away, so these were decided in the work. They are open to change.

- **Grey text only at a line's end.** Text after the caret on the same line would sit under the grey text, so there it does not show. The list still does.
- **Oracle upper-case names follow the case you type.** Typing `cust` suggests `customers`, not `CUSTOMERS`; typing `CUST` gives upper case.
- **The terminal list opens below the prompt when there's no room above.** Near the top of the window it flips down.
- **No grey text right after `alias.`.** The next word is a column and there is nothing certain to show; the list opens instead.
- **Words lead when History has no continuation.** The order rule is unchanged otherwise.
- **Grey text after a space comes from Words only when near certain.** Examples: SET after `update t`, a join condition after ON. Otherwise only History can give it.
- **History grey text after a bare clause keyword needs a share of at least 0.6.** `select ` or `from ` alone is too open. `DOMINANT_SHARE` is the share of all runs that continue here whose next word is this one.
- **`often_used_columns` ranks columns.** Columns this connection's queries name for a table (select list, WHERE, HAVING, SET, GROUP BY, ORDER BY) come first. A bare column counts only when the statement names one table.

## Autocomplete scorecard

The eval is `crates/query/src/suggest_eval.rs`. It types 47 realistic statements keystroke by keystroke through the editor's own pipeline (plan, Words, History from a real `History` in a temporary folder, then `Suggest::build`). It runs against the shop schema in PostgreSQL, MariaDB and Oracle, each with a fixture History. At every keystroke it compares what comes next with the grey text and the list. The card goes to `target/suggest-eval.txt`, the misses to `target/suggest-eval-misses.txt`.

Metrics:
- **Top-1:** at keystrokes whose next token is a word (not inside a string), the share where the grey text's first word is exactly the rest of that word, ignoring case.
- **Top-3:** at the same positions, the share where one of the first three rows gives the word, or is the whole statement.
- **Saved:** the share of keystrokes saved by a user who presses → or Tab whenever the grey text is right.
- **Wrong:** of the keystrokes that show grey text, the share the user types over.
- **p95:** one full suggest call, 95th percentile.

Targets: top-1 70, top-3 90, wrong at most 10, p95 under 30 ms (no target for saved). The floors in the test fail on a regression.

| Round | Top-1 % | Top-3 % | Saved % | Wrong % | p95 |
|---|---|---|---|---|---|
| Baseline | 49.6 | 61.2 | 38.6 | 36.7 | 2.1 ms |
| R1 | 67.6 | 72.0 | 51.3 | 15.4 | |
| R2 | 71.0 | 76.0 | 52.9 | 12.9 | |
| R3 | 71.3 | 82.8 | 53.8 | 10.7 | |
| R4 | 72.4 | 84.4 | 54.7 | 9.3 | |
| R5 | 75.2 | 91.4 | 55.5 | 8.8 | 2.56 ms |
| R6: often-used columns, share gate | 75.5 | 91.5 | 56.4 | 6.6 | |
| R7: pending alias, join keys | 76.9 | 93.1 | 57.0 | 6.4 | 2.99 ms |
| Review (PR #104): crash and range fixes, eval exact inside quotes | 76.5 | 93.1 | 56.0 | 6.7 | 2.8 ms |

R5 also stopped counting positions inside strings, so its numbers are on a different set of positions.

After R7, by kind (top-1 / top-3 / wrong): select list 74.2 / 97.8 / 4.1; from/join 68.3 / 87.1 / 10.3; where/and 78.2 / 96.0 / 6.4; group/order 73.7 / 86.5 / 7.5; DML 83.9 / 98.3 / 3.7; Oracle upper case 76.0 / 96.0 / 9.2; typo 94.3 / 94.3 / 7.9; cold start 72.0 / 91.2 / 5.3; repeat from history 90.7 / 100 / 3.4. The floors are now top-1 ≥ 76, top-3 ≥ 92.5, wrong ≤ 7.0, p95 < 30 ms.

After the PR #104 review fixes (same measure as R1–R7), by engine (top-1 / wrong): PostgreSQL 76.8 / 6.4, MariaDB 76.6 / 6.2, Oracle 76.0 / 7.4; from/join 66.4 / 11.7. Two review suggestions touched the scorer. Exact matching inside quotes was taken, since it only makes scoring stricter. Counting a grey insert that fits but runs past the next word as wrong was not taken: it would change the measure between rounds (it moved wrong from 6.7 to 8.4 with no change in what is suggested), so every round stays comparable.

Also fixed while measuring: column fetches for several tables shared one latest-wins slot, so only one table's columns arrived; cold-start guesses now prefer tables over views, biggest first.

Screenshots of these rounds in the app: `docs/archive/screenshots/phase13/Smart-*.png` (archived: history only).

## Test status

| Suite | Result | Date |
|---|---|---|
| db (suggest, columns, fuzzy, history) | 490 passed, 1 ignored | 6 Dec 2026 |
| query (spot, suggest, complete, ghost, eval floors) | 211 passed | 6 Dec 2026 |
| terminal (suggest, tab) | 92 passed | 6 Dec 2026 |
| ui | 41 passed | 6 Dec 2026 |
| app (preferences, palette, terminal app tests) | 307 passed | 6 Dec 2026 |
| explorer | 39 passed | 6 Dec 2026 |
| connections | 70 passed, 1 ignored | 6 Dec 2026 |
| history | 45 passed | 6 Dec 2026 |
| scripts | 38 passed | 6 Dec 2026 |
| activity | 13 passed | 6 Dec 2026 |
| live (PostgreSQL, MariaDB, Oracle) | 30 passed | 6 Dec 2026 |

Visual QA: two passes against the boards (light and dark; PostgreSQL, MariaDB, Oracle). Pass 1 found 8 defects, pass 2 found 4 more and a palette crash (release blocker R2). All are fixed. Not verified by hand: the hairline mark after ten uses in dark, → taking all the grey text, ↑ from the first row, terminal file-path completion.

## Backlog

- **From and join is weakest:** 68.3% top-1 and 10.3% wrong. Aliases nobody has used yet, a whole alias just typed (`orders o|`), and `from o|` where two tables fit. Continuations that tolerate a different alias would help.
- **Column choice with no context.** Right after SELECT the model has little to go on.
- **No column values on a cold start.** Without History there is nothing to offer after `status =`.
- **No grey text after a whole name followed by an uncertain keyword.**
- **The eval does not cover** CTEs, subqueries or multi-statement scripts.
- **Continuations that match across different aliases.** `o.status` and `ord.status` count as different.
- **The app test can't see whether the list opens on its own after the pause.** It sees it only when asked.
- **The terminal mirrors the editor's ordering rules** instead of sharing them (the terminal crate doesn't depend on query). Moving the ordering into `jnana_db::suggest` would let both share one copy.
- **Often used tables still count failed runs;** suggestions don't.
