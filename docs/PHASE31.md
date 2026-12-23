# Phase 31: one copy of a result in memory

Started, in parallel with the alpha.20 release, on its own branch
(`claude/phase-31-results`); it merges after that release. First batch: the
benchmark, on unchanged storage. No step is applied yet.

## Decided (the user, 23 Dec 2026)

- Not in alpha.20: the phase after it.
- Measure, change, measure again. A change is applied only if it improves the
  performance.
- Checked with thousands of results at least.

## What is kept today

A result's rows are held more than once: the result tab's grid, Activity's kept
copy (the first 500 rows, 50 results a tab), the grid Activity draws from it,
and the Terminal's block and its grid. Each cell is its own allocation.

## The steps, each judged on its own

1. One shared copy per result: the result tab, Activity, table tabs and the
   Terminal point at the same rows.
2. Compact storage: one block of text per result with offsets, not an
   allocation per cell.
3. Identical results of different runs share one copy, on an exact match of
   columns, types and cells.

Whatever is shared, nothing the user sees changes: every run still goes to the
database and keeps its own entry, time and row count; an edit, sort, filter or
Load more in one place never shows in another.

## Measuring

The benchmark comes first, on the unchanged code, and is the same before and
after each step: the same machine, `release-local`, no build running, several
runs, median and worst.

- **Load:** at least 5,000 results held at once across tabs, Activity and
  terminals, and again at 1,000 and 10,000 to see how it grows. The limits on
  kept results are lifted for the benchmark only.
- **Mixes:** all different; one in ten identical; nearly all identical. Small
  results (10 rows), 500 rows, wide rows, long text, and a single result of
  100,000 rows.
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

The last word filters by name. A case is `<shape>_<mix>_<load>`:

- shapes: `small` (10 rows), `rows500`, `wide` (50 rows of 60 columns),
  `long` (10 rows, two 2,000-character columns);
- mixes: `distinct`, `tenth` (one in ten identical), `same` (49 in 50);
- loads: `1k`, `5k`, `10k`;
- and `big_distinct_100k`, `big_same_100k`.

So `_1k` runs every 1,000 load, `rows500_` every 500-row case. Without a
filter every case runs. `JNANA_BENCH_RUNS` (default 3) sets the runs a case,
`JNANA_BENCH_MAX_GB` (default 10) the estimated heap above which a case is
skipped with a line saying so.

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
