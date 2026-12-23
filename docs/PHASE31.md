# Phase 31: one copy of a result in memory

Started, in parallel with the alpha.20 release, on its own branch
(`claude/phase-31-results`); it merges after that release. First batch: the
benchmark, on unchanged storage, the typical load included. No step is applied
yet; step 1 is measured next.

## Decided (the user, 23 Dec 2026)

- Not in alpha.20: the phase after it.
- Measure, change, measure again. A change is applied only if it improves the
  performance.
- Checked with thousands of results at least.
- The goal is to keep the "lightning fast" promise, wherever the speed comes
  from, and the fewer changes it takes, the better. So:
  - Every step is judged by speed the user feels: rows to first draw, adding a
    result with thousands held, opening and closing a tab, scroll, sort, find.
    Memory saved counts only where it makes one of those faster or avoids a
    real memory problem at `handwritten`. A smaller number alone does not
    justify a step.
  - Step 1 is the smallest change that works, and work stops there: no code for
    steps 2, 3 or 4 until the baseline and step 1 are measured. If the
    baseline shows these actions are already fast with 5,000 results held, the
    right outcome may be step 1 alone, or nothing, and this file says so.
  - After that, the slow number in the baseline with the smallest fix is taken
    next, even if it is none of the four steps.
  - Each step reports the lines and files it changed next to its gain.

## What is kept today

A result's rows are held more than once: the result tab's grid, Activity's kept
copy (the first 500 rows, 50 results a tab), the grid Activity draws from it,
and the Terminal's block and its grid. Each cell is its own allocation.

## How a database is used (the user, 23 Dec 2026)

"Out of the thousands of tables that are in the connection or the database that
the user is connected to, there will be only a subset of it the user is
interested in and which are always queried. Rest are rarely queried, others
are never queried."

### What is published

| Figure | Source |
|---|---|
| Hand-written SQL: 25,052 queries, 24,096 different texts (96 %), so about **4 % exact repeats** | SQLShare: Jain et al., SIGMOD 2016, <https://faculty.washington.edu/billhowe/publications/pdfs/jain2016sqlshare.pdf> |
| Its 3,891 tables by number of queries: once 1,351, twice 407, 3 times 358, 4 times 186, 5 or more 1,589; the most used 766; 12 a table on average | the same |
| Sessions average 23.65 queries, widely spread | SQLShare, arXiv 1907.05618 |
| SDSS SkyServer: 7M queries, 200K different texts (3 %), many from a web form, applications and bots | the SIGMOD 2016 paper |
| SDSS median answer: 1 row | arXiv 2002.09091 |
| Amazon Redshift, all sources, dashboards and pipelines included: in half of the clusters **80 % of queries are exact repeats**; the result cache still hits only about 20 %; 86.6 % of tables had no inserts or deletes | "Why TPC Is Not Enough", VLDB 2024, <https://www.vldb.org/pvldb/vol17/p3694-saxena.pdf> |
| Other vendors: 58 to 75 % repeats | Marcus, CIDR 2026 |

So the user is right about tables: of SQLShare's, about a third were queried
once and about 40 % five times or more. But people rarely run the same text by
hand. Jnana's users mostly type or click, so the loads are judged in this
order:

1. **`handwritten`**, first: 4 % exact repeats, tables drawn to fit SQLShare's
   buckets, so most runs are new texts on tables already used.
2. `typical`, `typical_less`, `typical_more` (below), the middle.
3. **`dashboards`**: 80 % exact repeats.

No study says how often a SQL client's user opens the same table by clicking,
which repeats a text exactly far more than typing does. That is why the middle
loads stay.

**Why Redshift's cache hits so little** (section 4.6 of the paper): about 20 %
of all queries miss because they are first runs. About 60 % of the repeating
queries miss because the previous run's result was never cached, for these
reasons, as shares of that group: a concurrent transaction updated a table it
read (30 %), its own transaction was read/write (24 %), non-immutable functions
such as `CURRENT_DATE` (24 %), system tables (14 %), external tables (4 %), a
result too large (2 %), another query being cached at the time (2 %). Our
arithmetic, not the paper's: 20 % hits over 80 % repeats is about 25 % of
repeats; with that 60 %, roughly 15 % of repeats miss for other reasons,
changed tables or eviction among them. So the paper does not measure how often
a repeat returns changed rows; nothing in it contradicts 1 in 5, which stays a
guess.

**Still guesses** in `handwritten` and `dashboards`: the share of repeats whose
rows changed (1 in 5); the shapes of results (as below; SDSS's median of 1 row suggests real
results are smaller than these); which earlier run a repeat repeats (any,
evenly); how many queries a table of "5 or more" gets (5 to 49, evenly, which
gives the published 12 on average); and that runs come in no order, not in
sessions. No query log is downloaded or copied: only these proportions are
used.

### The guessed middle: `typical`

Its proportions are **assumptions, not measurements**, constants at the top of
`data.rs`, seeded:

- 3,000 tables; 20 hot tables get 80 % of runs; a tail of 200 gets the rest;
  the others none.
- A hot table has 3 statements that are run again and again, a tail table 2.
- A repeat returns the same rows, except 1 in 5, where 3 rows differ (one cell
  each, at the same length) and the result must not match. The changed rows
  stay changed in later repeats.
- A statement's result has one shape: 60 % small, 20 % 500 rows, 10 % wide,
  10 % long text.

Because these are guesses, `typical` is measured at three settings: 50 % of
runs on the hot tables (`typical_less`), 80 % (`typical`) and 95 %
(`typical_more`). A choice must hold across all three, not fit one guess.

The data is all generated. The user's rule: "Don't use my activity as reference
data." The benchmark reads no `history.db`, saved session, script or
connection of anyone's, not even counts: it runs in a fresh temporary config
folder with the keychain, database discovery and session restore off.

`distinct` (every result different) stays as the guard: no step may make it
worse.

## The steps, each judged on its own

1. One shared copy per result. First slice: Activity's kept rows are the result
   grid's cells when the result has 500 rows or fewer. The grid Activity draws
   still copies the rows it shows (five until "Show all"), and table tabs'
   other copies and the Terminal are not in this slice.
2. Compact storage: one block of text per result with offsets, not an
   allocation per cell.
3. Identical results of the same statement share one copy, on an exact match of
   columns, types and cells.
4. A Terminal block's printed text is built from its table when needed, not
   kept beside it.

Whatever is shared, nothing the user sees changes: every run still goes to the
database and keeps its own entry, time and row count; an edit, sort, filter or
Load more in one place never shows in another. Nothing is loaded or kept ahead
for a table the user has not queried. Sharing saves memory, never a run.

## Step 3, design (no code until step 1 is measured)

**Its likely gain has dropped.** By hand, about 4 % of runs repeat a text, and
only a repeat with unchanged rows can share. Steps 2 and 4 make every result
smaller, repeated or not. So step 3 must cost nothing measurable at
`handwritten`, and is kept only if it clearly gains at `typical` or
`dashboards`.

**When matching starts.** One constant, `SHARE_AFTER`: how many results of the
same statement on the same connection must be held before Jnana looks for
matches. Below it, no result is hashed or compared: all that is kept per
statement is a list of weak references to the held results, whose live length
is the count. So the count follows what is held now and goes down as tabs
close, with nothing to remember to decrement. At `SHARE_AFTER`, the results held
so far and each new one are compared, and equal ones share one copy. It is not
a setting in the app.

**Finding a match.** Only among earlier results of the same statement (its text
as sent) on the same connection, the newest few first (4), by size (columns,
rows, bytes), then a hash kept beside the rows, then an exact comparison. The
lookup does not grow with the thousands of results held, and a rarely queried
table costs one list entry.

**What is lost.** Equal results of different statements are kept twice: the
same rows asked with another `ORDER BY`, limit, column list, literal or even
comment; a table tab and a typed `SELECT` over the same rows; and the same
statement on two connections.

**When it runs.** After a run's rows have arrived, so the peak while they
arrive is unchanged. The catch-up comparison at `SHARE_AFTER` is timed by
itself, worst case, on 500-row and on 100,000-row results. Over 1 ms, it runs
off the UI thread (the rows are behind an `Arc` and can be read there), or one
result at a time; the swap happens only if the rows are still the same ones
(`Arc::ptr_eq`). An append to rows that only the registry also knows moves them
(`Arc::make_mut` with weak references), copies nothing and drops them from the
count, which is right: they are no longer what the statement returned.

**Picking the number.** For the benchmark only, `JNANA_BENCH_SHARE_AFTER` sets
it through a test-support hook (0: off), so one build measures off, 2, 3, 5
and 10 on `handwritten`, `typical_less`, `typical`, `typical_more`,
`dashboards`, `same` and `distinct`. `handwritten` is read first. Among the
values that cost nothing measurable there, the lowest cost overall wins, and it
must hold across all three `typical` settings, not fit one guess; within the
spread of the runs, 2, the simplest, wins. The numbers and the reason are
written here.

**A size limit, measured the same way.** Sharing a 10-row result may save less
than it costs to track, and a second copy of a large one may be worth sharing
at once: "after N copies, or at once above S bytes"
(`JNANA_BENCH_SHARE_ABOVE`). Kept only if it measures better than N alone.

**A repeat with a few rows changed: an option to measure, not assumed.** With
step 2's storage cut into blocks of rows (say 64), each shared by its own match,
a changed repeat would keep only the blocks that differ. It saves nothing for a
result of one block, little when the changed rows are spread out, and nothing
after a row inserted near the top (every later block shifts). It costs a hash
per block and an indirection on every cell read.

**Depends on.** The Terminal's table (`Vec<Vec<Option<String>>>`) and the grid's
cells (`Vec<Option<Box<str>>>`) cannot share until they have one form.

## Step 4, design: the Terminal's printed text

A block whose result is a table keeps both the table and `Block::lines`, the
same rows as the client prints them.

Who reads those lines of a table's result, and what would change:

| Reader | Today | Built when needed |
|---|---|---|
| Raw view, Show all, Show more (`tab/view.rs`, `Block::visible`) | draws the first `shown` lines; the Grid view reads none | built when a block turns to Raw, and cached while it is Raw |
| Agent's highlighted rows (`Block::data_rows`) | finds the data rows among the lines, only when printed | from the built lines; or from the recipe's line offsets |
| Copy as Text, `output_text`, Show as Table (`shown_result`) | joins the lines | builds, joins, drops |
| Agents' `read_terminal` (`Block::agent_output`, `block_json`) | clips the lines, keeping the footer | builds, clips, drops; the output must be byte for byte the same |
| `outcome_word` (the Agent page), margin facts | looks for the footer or the first line | the footer is stored as its own line |
| `\o`, `SPOOL`, `tee` (`outcome.rs`) | written once as the run ends | written from the lines before they are dropped |
| Automation `blocks` (debug builds) | serialises the lines | builds |
| Saved transcripts (`store.rs`, serde, 300 blocks) | lines and table are both written | keep writing `lines` (built at save), or write a recipe and read old files as they are: the first costs time on every save, the second is a new file format |
| Find | none: there is no text find over a Terminal's lines | nothing |

Only the result's own section is rebuilt. "Ran as", notes, warnings,
`DBMS_OUTPUT` and the error lines stay stored. Failed and unsent blocks have no
table and do not change.

**The risk.** The text depends on the console's settings at the time of the run
(expanded, null text, borders, format, timing), the elapsed time, the column
kinds and whether the result was truncated; `Table` keeps none of these but the
type names. The block would keep that snapshot, and a test would have to prove
the rebuilt text equals the printed one for every engine and setting. A later
`\pset` must not change an old block.

**First.** Measure how much of a block's memory is its lines. A cheaper way to
the same memory may be step 2 applied to lines (one text with offsets), with no
rebuilding and no risk of a different text: measure both.

## Measuring

The benchmark comes first, on the unchanged code, and is the same before and
after each step: the same machine, `release-local`, no build running, several
runs, median and worst.

- **Load:** at least 5,000 results held at once across tabs, Activity and
  terminals, and again at 1,000 and 10,000 to see how it grows. The limits on
  kept results are lifted for the benchmark only.
- **Mixes:** `handwritten` (above), judged first, then `typical` and
  `dashboards`; then all different, one in ten identical, and nearly all
  identical, on small results (10 rows), 500 rows, wide rows, long text, and a
  single result of 100,000 rows.
- **Numbers:** memory held; time from the rows' arrival to their first draw;
  time to add one more result when thousands are held; opening a tab; a scroll
  step; sort and find; closing a tab with many results.

## Running the benchmark

It is `crates/query/tests/result_memory/`: a test binary of its own, with a
counting allocator, every case ignored. On the Mac, with no build running:

```sh
cargo test -p jnana-query --features test-support --profile release-local \
  --test result_memory -- --ignored --nocapture --test-threads=1 rows500_distinct_1k
```

The last word filters by name. `handwritten_<load>`, `dashboards_<load>`, and
`typical_<load>`, `typical_less_<load>` and `typical_more_<load>` (`typical_`
runs all nine) each also print a `MIX` line with how many different contents
their results held. The other cases are `<shape>_<mix>_<load>`:

- shapes: `small` (10 rows), `rows500`, `wide` (50 rows of 60 columns),
  `long` (10 rows, two 2,000-character columns);
- mixes: `distinct`, `tenth` (one in ten identical), `same` (49 in 50);
- loads: `1k`, `5k`, `10k`;
- and `big_distinct_100k`, `big_same_100k`.

So `_1k` runs every 1,000 load, `rows500_` every 500-row case. Without a
filter every case runs. `JNANA_BENCH_RUNS` (default 3) sets the runs a case,
`JNANA_BENCH_MAX_GB` (default 10) the estimated heap above which a case is
skipped with a line saying so. `JNANA_BENCH_SHIPPED_LIMIT=1` leaves Activity's
shipped limit of 50 kept results a tab in place: check a step that is kept with
it too.

Each case prints one line starting `BENCH` (`| grep BENCH` keeps the table):
each cell is median/worst over every sample, and ±the range of the runs'
medians. The columns are explained at the top of `main.rs`. Keep the output of
the unchanged code to compare each step with.

What it does not see:

- Real text shaping, the GPU and frame pacing: the test platform fakes them,
  so compare its times with each other, never quote them.
- The server, the stream's channel and tokio's thread: rows are handed to the
  tab (`replay_run`) and the Terminal (`submit`) as the run would.
- The workspace around the tabs (tab strip, Activity panel, restore, closed
  tabs): one tab at a time shows in a bare window.
- Table tabs (their rows are held by the same grid as a query tab's).
- Activity as shipped: the benchmark lifts its limit of 50 kept results a tab,
  so its gains for Activity are larger than users will see
  (`JNANA_BENCH_SHIPPED_LIMIT=1` measures the shipped limit).
- The allocator's own waste and fragmentation: `held_MB` counts bytes asked
  for, `held16_MB` rounds each to 16; `rss_MB` is the whole process and does
  not come down reliably between runs.
- The counting itself costs a little time on every allocation, so a step that
  removes allocations looks slightly faster than it will be.

## Keep or drop

A step is applied if memory or one of the times is clearly better, beyond the
spread between runs, and no time is clearly worse in any mix, "all different"
above all: looking for a match must cost next to nothing when there is none. A
step that fails this is dropped, and its numbers are written here.

### Step 1: dropped (23 Dec 2026)

`adde04da` against the unchanged `114da909`, run in turn, three runs each, in a
Linux cloud container (4 cores), `release-local`. Held memory, median:
`handwritten` 10k 939 to 913 MB, `dashboards` 10k 716 to 697 MB (2 to 3 %). First
draw, adding a result, opening and closing a tab: no difference beyond the one
between two runs of the unchanged code. No action got faster, so it is not
merged, and by the rule above no further sharing is built.

What the baseline does show as slow: adding a result to a Terminal took about
80 to 100 ms at every load, against about 10 ms in a query tab. That is the
next number to look at, on code that has the scrolling work of phase 29.
