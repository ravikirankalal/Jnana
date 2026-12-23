# Phase 31: one copy of a result in memory

Planned, not started. It starts after alpha.20 is released.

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

## Keep or drop

A step is applied if memory or one of the times is clearly better, beyond the
spread between runs, and no time is clearly worse in any mix, "all different"
above all: looking for a match must cost next to nothing when there is none. A
step that fails this is dropped, and its numbers are written here.
