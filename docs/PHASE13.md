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
