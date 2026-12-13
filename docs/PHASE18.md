# Phase 18: terminal form

Form only: Phase 18 redraws the terminal and changes no functionality. Every block, card, strip, control, shortcut and agent answer stays as it is, with one exception: how the transcript scrolls and where the prompt sits now behave like a real terminal.

Approved canvas: "Jnana phase 18: terminal form", https://claude.ai/artifact/Nt9tfswtY1iYywgfT8GU7d (source in `docs/prototype/phase18-terminal/`). Branch `phase18/terminal-form`.

## The user's brief
- The terminal is cluttered. Everything about the agent (mark, name, title, step chip, italic reason, strip) outweighs the query and its result.
- Sections run together: a result touches the next block's header.
- It is far too blue, and syntax highlighting is barely visible.
- Every line uses the same mono, size and line height, so query and result can look alike.
- Wanted: a clean, purpose-built console for querying, with an agent assisting. Crisp, not cluttered. It works first as an excellent SQL console for one person.
- It behaves like a terminal: a new terminal starts at the top, and the prompt follows the last block instead of sticking to the bottom.
- An agent's statement types in, very fast, instead of appearing at once.

## Decisions (user, 12 Dec)
| # | Decision |
|---|---|
| 1 | Results table style **A**: psql rules on a quiet surface. B (zebra) and C (header band) are not built. |
| 2 | The new syntax palette lives in the theme (`highlight.syntax` in `crates/ui/src/themes/jnana.json`). It changes **both** the terminal and the SQL editor in query tabs. |
| 3 | `ask_to_run` keeps today's behaviour: it replaces the prompt, and ↑ brings the user's text back. The canvas's "wait for an empty prompt" proposal is dropped. |

## Build contract
Each item names its owner. Tokens come from `cx.theme()` only, and there are no new shortcuts. Each item is checked against its canvas board.

**terminal-owner** (`crates/terminal/**`):
1. **Header:** the same content, quieter: Inter 12 on `title_bar`, with the status dot and word, the Agent mode switch, the Production tag and Settings.
2. **Strip:** one 32 px line on the chrome, with no tint.
   - It holds the agent mark (the only blue), the name, the run state, the access, Stop code run / Stop statement, and ⋯.
   - The run state reads "Running code · step N", "Waiting for your OK · code run cN", "completed" or "stopped by you".
   - Every function the strip has today stays.
3. **Block layout:**
   - A 132 px margin: who ran it (shown only once an agent has worked in the tab), `cN · step N` as a quiet dotted-underline button running the same ShowStep, the clock, and the status glyph with the duration.
   - The body: the title · reason line, the query, then the result surface.
   - One hairline between blocks; padding 10/12/16.
   - Remove the kinds rail (`border_l_2`), the step chip and the per-line pills.
   - Under 90 columns the margin folds into one meta line above the block.
4. **Title · reason:** one line. The title is Inter 13 semibold, the reason muted and regular, with an ellipsis when it overflows. No italic second line.
5. **Type:**
   - Query: mono 14/22, with a faint ❯ on the first line only; continuation lines are indented two characters.
   - Result: mono 13/20 with tabular figures.
   - Meta: Inter 12/18. Prose: Inter 13/20. Tags: Inter 11 at weight 500.
6. **Result surface (style A):**
   - `title_bar` surface, hairline border, radius 6.
   - Semibold header with a hairline under it; column (│) and psql (─) rules in the line-number grey; numbers right-aligned.
   - The row count, "Show more" and "Time:" sit inside the surface.
   - A wide result fades at the right edge and gets a horizontal scrollbar.
   - Several result sets are spaced inside one surface.
   - Tones:
     - Error: danger-tinted, with the server's text kept mono so the position caret lines up.
     - Refused: ochre.
     - Cancelled and dry run: dashed border.
   - Values: NULL in `editor_line_number` grey; binary muted. Agent-highlighted rows get an ochre wash at 0.14 with ink semibold text. (Phase 19 replaces this with the agent's blue: see `PHASE19.md` F.)
7. **Status glyphs:**

   | Status | Glyph |
   |---|---|
   | Done | ✓ green |
   | Failed | × red |
   | Running | spinner in ink |
   | Waits on you | ochre ring |
   | Cancelled, not run | ⊘ |
   | Refused | ⊘ in ochre |

8. **Cards** (approval, ask, delete, Commit bar, failed-transaction bar, Run anyway):
   - One look: a popover surface with a tone hairline border. Ochre means it waits on you, red is danger or Production, blue is the agent, and a dry run is dashed.
   - Labels sit in a 92 px hanging column, with a hairline above the footer buttons.
   - Rows, copy and buttons are unchanged.
9. **Prompt:**
   - The engine and user@db pills become two muted lines in the margin, with the txn, prod and aborted tags under them.
   - ❯ is in ink, or red after a failure, and the last status sits on the right.
   - Offline: the margin shows the state word with Enter password… / Try again.
10. **Agent text:**
    - The agent's prompt line has a blue ❯ and "from history" on the right.
    - The ask_to_run card has a blue hairline, with Don't run / Run ↵.
    - Annotate notes sit in a faint agent-tint box (no left border), with the mark and name.
11. **Selection, links and welcome text:**
    - Selection is a neutral muted wash; the selection bar is unchanged.
    - File links are ink with a dotted underline.
    - The welcome prose wraps, and keys show as keycaps.
12. **Suggestions popup:** restyle only, with placement unchanged.
    - Kind words in Inter 12, rows in mono 13.
    - A hairline between the Words and History groups.
    - The kit's list selection and the footer keys.
13. **Scrolling:**
    - One `follow()` replaces every `scroll_to_bottom` call: `tab.rs` (about lines 457, 525, 1644 and 1873), `code_run.rs:136`, `collab.rs:187` and `:284`, and `approval.rs:297`.
    - `follow()` scrolls only when the view was within one line of the bottom. The user's own ↵, typing and ⌘↓ always scroll.
    - The transcript is laid out from the top, so a new terminal starts with the prompt at the top, and the prompt follows the last block.
14. **Agent typing:**
    - Every agent statement types into its agent line over 2 seconds, spread evenly across its characters, whatever its length (the user's decision, 12 Dec; it replaces 3 ms per character capped at 280 ms). The title · reason line shows at once.
    - It runs only once typed. The text is final and never altered, and highlighting fills in as it types. The terminal repaints every frame while typing.
    - It appears instantly only under reduced motion, or under an approval card, where the full statement must be readable for the decision. Statements in a code run each type over their own 2 seconds.
    - It never types into the user's prompt; ask_to_run keeps decision 3.

**shell-owner** (`crates/ui/src/themes/jnana.json`):

15. **Syntax palette** under `highlight.syntax`, for both themes (Phase 19 replaces these colours: sky keywords, lime-olive table names, ink functions, sand literals; see `PHASE19.md` A):

    | Token | Dark | Light |
    |---|---|---|
    | Keyword (weight 500) | #BFA5F2 | #6A44B5 |
    | Function, psql / SQL*Plus variable | #E79BB8 | #A1366A |
    | String | #B5C97A | #5E7A12 |
    | Number | #67C6CF | #0F7680 |
    | Comment (italic) | #7A808C | #7C818A |
    | Operator | #9AA0AB | #5B616C |
    | Type after `::` | keyword colour | keyword colour |

    Quoted identifiers stay in ink. The query-tab SQL editor picks up the palette through the theme (decision 2).

**query-owner:** nothing to build. Check that the SQL editor in query and file tabs reads well with the new palette in both themes, and report any token the editor maps differently.

## Not in this phase
- The result grids in query and table tabs.
- New features. These ideas are parked:
  - a "↓ New output" pill when scrolled up;
  - column type hints on hover;
  - Copy as INSERT;
  - `\` command rows with their help in suggestions.

## QA
- Screenshots of every canvas board's state in the app, in both themes at 2x, compared board by board.
- Dense sessions: long queries, wide results, many small blocks, and the user's and the agent's statements mixed.
- The typing motion, and the scrolling rules: a new terminal starts at the top, and follow happens only at the bottom.
- `script/regress.sh`: the terminal scenarios change by design. The goldens are re-recorded once, after the user approves.
