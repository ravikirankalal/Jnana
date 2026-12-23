//! Phase 31's benchmark: what holding thousands of results costs, in memory
//! and in time (docs/PHASE31.md). Every case is ignored; run them one at a
//! time, by name, with no build running:
//!
//! cargo test -p jnana-query --features test-support --profile release-local \
//!   --test result_memory -- --ignored --nocapture --test-threads=1 [filter]
//!
//! `handwritten_<load>` cases come first in judging: hand-written SQL as
//! published (4 % of runs repeat a text exactly). `dashboards_<load>` repeats
//! 80 %. Between them, `typical_<load>`, `typical_less_<load>` and
//! `typical_more_<load>`: a few tables queried again and again, proportions
//! guessed (`data.rs`). Every run and result is generated here, in a fresh
//! temporary config folder: nothing of the user's is read, and no query log.
//! The others are `<shape>_<mix>_<load>`:
//! shapes `small`, `rows500`, `wide`, `long`; mixes `distinct`, `tenth`,
//! `same`; and `big_distinct_100k`, `big_same_100k`. Loads are `1k`, `5k`,
//! `10k`. Half a load's results are query tabs' (100 a tab: 80 runs and one
//! script of 20, so 20 result tabs), half are Terminal blocks (100 a tab).
//!
//! `JNANA_BENCH_RUNS` (3) is the runs a case; `JNANA_BENCH_MAX_GB` (10) skips
//! a case whose estimated heap is larger. Activity keeps the rows of every
//! result, its limit lifted; `JNANA_BENCH_SHIPPED_LIMIT=1` leaves the shipped
//! limit of 50 a tab.
//!
//! Columns: held_MB the heap the load added (held16_MB with each allocation
//! rounded to 16 bytes), allocs_k its live allocations, rss_MB the process's
//! resident size; arrive_ms rows to first draw with nothing else held,
//! add_q_ms / add_t_ms one more result in a query tab / Terminal with the load
//! held, open_ms a new query tab, activity_ms the first look at a held tab's
//! Activity, scrl_*_ms a wheel step, sort_ms and find_ms on the shown result,
//! close_ms and freed_tab_MB closing a full query tab, left_MB what stays
//! after every tab is closed.
//!
//! Not here: the app under test (`bench.rs`), the data (`data.rs`), the
//! counting allocator (`counting.rs`), the table (`report.rs`).

mod bench;
mod counting;
mod data;
mod report;

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use gpui_kit::TestAppContext;

use bench::{Bench, timed};
use counting::{heap, resident_mb};
use data::{DASHBOARD_REPEATS, HANDWRITTEN_REPEATS, HOT_SHARE, HOT_SHARE_LESS, HOT_SHARE_MORE, Load, Mix, Run, Shape, Source, typical_shown};
use report::{Col, Report};

#[global_allocator]
static ALLOCATOR: counting::Counting = counting::Counting;

/// Results a tab holds.
const PER_TAB: usize = 100;
/// Results whose rows Activity keeps a tab, as shipped (`KEPT_RESULTS` in
/// `tab/log.rs`; the check after each tab's load catches a change).
const SHIPPED_KEPT_RESULTS: usize = 50;
/// Copies of a result the app makes, for the estimate.
const COPIES: usize = 4;
const MB: f64 = 1024. * 1024.;

struct Case {
    name: &'static str,
    load: Load,
    query_results: usize,
    terminal_results: usize,
}

fn from_env(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn shipped_limit() -> bool {
    from_env("JNANA_BENCH_SHIPPED_LIMIT", 0) != 0
}

fn run(case: Case, cx: &mut TestAppContext) {
    // One case at a time: the heap counters are the process's.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);

    let total = case.query_results + case.terminal_results;
    let budget = from_env("JNANA_BENCH_MAX_GB", 10);
    let estimate = (case.load.bytes_of_one() * total * COPIES) as f64 / (MB * 1024.);
    if estimate > budget as f64 {
        println!("\nBENCH {} SKIPPED: about {estimate:.1} GB, over the budget of {budget} GB (JNANA_BENCH_MAX_GB)", case.name);
        return;
    }
    let runs = from_env("JNANA_BENCH_RUNS", 3).max(1);
    let mut bench = Bench::new(cx, (!shipped_limit()).then_some(total.max(PER_TAB) * 2));
    let mut report = Report::default();
    for n in 0..runs {
        one_run(&case, n, &mut bench, &mut report);
    }
    report.print(case.name, runs);
}

/// Fills the load, takes every number once, closes everything.
fn one_run(case: &Case, n: usize, bench: &mut Bench, report: &mut Report) {
    let &Case { load, query_results, terminal_results, .. } = case;
    let samples = if matches!(load, Load::Uniform(Shape::Big, _)) { 3 } else { 5 };
    // A typical run's shape varies: more samples where one run is one sample.
    let varied = !matches!(load, Load::Uniform(..));
    let one_offs = if varied { 20 } else { samples };
    let mut source = Source::new(load, query_results + terminal_results);

    // Rows to first draw, nothing else held.
    bench.show(None);
    for _ in 0..one_offs {
        let tab = bench.query_tab();
        bench.show(Some(tab.clone().into()));
        let prepared = bench.prepare(&tab, &[source.probe()]);
        report.add(
            Col::Arrive,
            n,
            timed(|| {
                bench.play(&tab, prepared);
                bench.draw();
            }),
        );
        bench.show(None);
        bench.draw();
        bench.close(tab);
    }
    // A Terminal's first grid loads its fonts: not part of the load.
    {
        let terminal = bench.terminal();
        bench.show(Some(terminal.tab.clone().into()));
        let sql = bench.prepare_block(&terminal, &source.probe());
        bench.submit(&terminal, &sql);
        bench.settle();
        bench.show(None);
        bench.draw();
        bench.close(terminal);
    }

    // The load.
    let mut contents = HashSet::new();
    let mut next = |source: &mut Source| {
        let run = source.next();
        contents.insert((run.id, run.version));
        run
    };
    let before = heap();
    let mut queries = Vec::new();
    let mut left = query_results;
    while left > 0 {
        let here = left.min(PER_TAB);
        left -= here;
        let tab = bench.query_tab();
        let script = here / 5;
        // Each result's rows as Activity keeps them, oldest first.
        let mut kept_rows = Vec::new();
        for _ in 0..here - script {
            let one = next(&mut source);
            kept_rows.push(one.shape.rows().min(500));
            let prepared = bench.prepare(&tab, &[one]);
            bench.play(&tab, prepared);
        }
        if script > 0 {
            let runs: Vec<Run> = (0..script).map(|_| next(&mut source)).collect();
            kept_rows.extend(runs.iter().map(|r| r.shape.rows().min(500)));
            let prepared = bench.prepare(&tab, &runs);
            bench.play(&tab, prepared);
        }
        let results = if shipped_limit() { here.min(SHIPPED_KEPT_RESULTS) } else { here };
        let rows: usize = kept_rows[here - results..].iter().sum();
        assert_eq!(bench.kept(&tab), (results, rows), "Activity keeps the newest results' first rows");
        queries.push(tab);
    }
    let mut terminals = Vec::new();
    let mut left = terminal_results;
    while left > 0 {
        let here = left.min(PER_TAB);
        left -= here;
        let terminal = bench.terminal();
        for _ in 0..here {
            let one = next(&mut source);
            let sql = bench.prepare_block(&terminal, &one);
            bench.submit(&terminal, &sql);
        }
        assert_eq!(bench.tables(&terminal), here, "every block holds its result");
        terminals.push(terminal);
    }
    if n == 0 {
        println!("\nMIX {}: {} results, {} different contents", case.name, query_results + terminal_results, contents.len());
    }

    // The user looks at each: Activity's grids and the blocks' grids exist.
    for (ix, tab) in queries.iter().enumerate() {
        bench.show(Some(tab.clone().into()));
        let took = timed(|| bench.open_activity(tab));
        if ix < samples {
            report.add(Col::Activity, n, took);
        }
        bench.settle();
        bench.show_results(tab);
    }
    for terminal in &terminals {
        bench.show(Some(terminal.tab.clone().into()));
        bench.settle();
    }
    bench.show(None);
    bench.draw();
    let held = heap();
    report.add(Col::Held, n, (held.bytes - before.bytes) / MB);
    report.add(Col::Rounded, n, (held.rounded - before.rounded) / MB);
    report.add(Col::Allocs, n, (held.count - before.count) / 1000.);
    report.add(Col::Resident, n, resident_mb());

    // A new tab.
    for _ in 0..samples {
        let mut opened = None;
        let took = timed(|| {
            let tab = bench.query_tab();
            bench.show(Some(tab.clone().into()));
            opened = Some(tab);
        });
        report.add(Col::Open, n, took);
        bench.show(None);
        bench.draw();
        bench.close(opened);
    }

    // Scroll, sort and find on the last tabs.
    let tab = queries.last().expect("a query tab").clone();
    bench.show(Some(tab.clone().into()));
    if varied {
        // The same 500 rows every time, whatever ran last.
        let prepared = bench.prepare(&tab, &[typical_shown()]);
        bench.play(&tab, prepared);
    }
    bench.show_results(&tab);
    bench.settle();
    let at = bench.grid_centre();
    for took in bench.wheel(at, -1.) {
        report.add(Col::ScrollGrid, n, took);
    }
    for _ in 0..samples {
        // Ascending, descending, the server's order.
        for _ in 0..3 {
            report.add(Col::Sort, n, timed(|| bench.sort(&tab)));
        }
        report.add(Col::Find, n, timed(|| bench.find(&tab, Some("qz"))));
        bench.find(&tab, None);
    }
    drop(tab);
    let terminal = terminals.last().expect("a terminal");
    bench.show(Some(terminal.tab.clone().into()));
    bench.settle();
    let at = bench.window_centre();
    for took in bench.wheel(at, 1.) {
        report.add(Col::ScrollTerminal, n, took);
    }

    // One more result, thousands held. The first run in this tab replaces
    // its script's twenty result tabs: not timed.
    let tab = queries[0].clone();
    bench.show(Some(tab.clone().into()));
    let prepared = bench.prepare(&tab, &[source.probe()]);
    bench.play(&tab, prepared);
    bench.draw();
    for _ in 0..one_offs {
        let prepared = bench.prepare(&tab, &[source.next()]);
        report.add(
            Col::AddQuery,
            n,
            timed(|| {
                bench.play(&tab, prepared);
                bench.draw();
            }),
        );
    }
    drop(tab);
    let terminal = &terminals[0];
    bench.show(Some(terminal.tab.clone().into()));
    bench.settle();
    for _ in 0..one_offs {
        let sql = bench.prepare_block(terminal, &source.next());
        report.add(
            Col::AddTerminal,
            n,
            timed(|| {
                bench.submit(terminal, &sql);
                bench.draw();
            }),
        );
    }

    // Close.
    bench.show(None);
    bench.draw();
    let mut closed = 0;
    while let Some(tab) = queries.pop() {
        let held = heap();
        let took = bench.close(tab);
        if closed < samples {
            report.add(Col::Close, n, took);
            report.add(Col::Freed, n, (held.bytes - heap().bytes) / MB);
        }
        closed += 1;
    }
    for terminal in terminals {
        bench.close(terminal);
    }
    bench.draw();
    report.add(Col::Left, n, (heap().bytes - before.bytes) / MB);
}

macro_rules! cases {
    ($($name:ident: $load:expr, $query:expr, $terminal:expr;)*) => {$(
        #[gpui_kit::test]
        #[ignore = "a benchmark: run by name, in release-local"]
        fn $name(cx: &mut TestAppContext) {
            let case = Case { name: stringify!($name), load: $load, query_results: $query, terminal_results: $terminal };
            run(case, cx);
        }
    )*};
}

use Load::{Repeats, Typical, Uniform};
use Mix::{Distinct, Same, Tenth};
use Shape::{Big, Long, Rows500, Small, Wide};

cases! {
    handwritten_1k: Repeats(HANDWRITTEN_REPEATS), 500, 500;
    handwritten_5k: Repeats(HANDWRITTEN_REPEATS), 2_500, 2_500;
    handwritten_10k: Repeats(HANDWRITTEN_REPEATS), 5_000, 5_000;
    dashboards_1k: Repeats(DASHBOARD_REPEATS), 500, 500;
    dashboards_5k: Repeats(DASHBOARD_REPEATS), 2_500, 2_500;
    dashboards_10k: Repeats(DASHBOARD_REPEATS), 5_000, 5_000;

    typical_1k: Typical(HOT_SHARE), 500, 500;
    typical_5k: Typical(HOT_SHARE), 2_500, 2_500;
    typical_10k: Typical(HOT_SHARE), 5_000, 5_000;
    typical_less_1k: Typical(HOT_SHARE_LESS), 500, 500;
    typical_less_5k: Typical(HOT_SHARE_LESS), 2_500, 2_500;
    typical_less_10k: Typical(HOT_SHARE_LESS), 5_000, 5_000;
    typical_more_1k: Typical(HOT_SHARE_MORE), 500, 500;
    typical_more_5k: Typical(HOT_SHARE_MORE), 2_500, 2_500;
    typical_more_10k: Typical(HOT_SHARE_MORE), 5_000, 5_000;

    small_distinct_1k: Uniform(Small, Distinct), 500, 500;
    small_distinct_5k: Uniform(Small, Distinct), 2_500, 2_500;
    small_distinct_10k: Uniform(Small, Distinct), 5_000, 5_000;
    small_tenth_1k: Uniform(Small, Tenth), 500, 500;
    small_tenth_5k: Uniform(Small, Tenth), 2_500, 2_500;
    small_tenth_10k: Uniform(Small, Tenth), 5_000, 5_000;
    small_same_1k: Uniform(Small, Same), 500, 500;
    small_same_5k: Uniform(Small, Same), 2_500, 2_500;
    small_same_10k: Uniform(Small, Same), 5_000, 5_000;

    rows500_distinct_1k: Uniform(Rows500, Distinct), 500, 500;
    rows500_distinct_5k: Uniform(Rows500, Distinct), 2_500, 2_500;
    rows500_distinct_10k: Uniform(Rows500, Distinct), 5_000, 5_000;
    rows500_tenth_1k: Uniform(Rows500, Tenth), 500, 500;
    rows500_tenth_5k: Uniform(Rows500, Tenth), 2_500, 2_500;
    rows500_tenth_10k: Uniform(Rows500, Tenth), 5_000, 5_000;
    rows500_same_1k: Uniform(Rows500, Same), 500, 500;
    rows500_same_5k: Uniform(Rows500, Same), 2_500, 2_500;
    rows500_same_10k: Uniform(Rows500, Same), 5_000, 5_000;

    wide_distinct_1k: Uniform(Wide, Distinct), 500, 500;
    wide_distinct_5k: Uniform(Wide, Distinct), 2_500, 2_500;
    wide_distinct_10k: Uniform(Wide, Distinct), 5_000, 5_000;
    wide_tenth_1k: Uniform(Wide, Tenth), 500, 500;
    wide_tenth_5k: Uniform(Wide, Tenth), 2_500, 2_500;
    wide_tenth_10k: Uniform(Wide, Tenth), 5_000, 5_000;
    wide_same_1k: Uniform(Wide, Same), 500, 500;
    wide_same_5k: Uniform(Wide, Same), 2_500, 2_500;
    wide_same_10k: Uniform(Wide, Same), 5_000, 5_000;

    long_distinct_1k: Uniform(Long, Distinct), 500, 500;
    long_distinct_5k: Uniform(Long, Distinct), 2_500, 2_500;
    long_distinct_10k: Uniform(Long, Distinct), 5_000, 5_000;
    long_tenth_1k: Uniform(Long, Tenth), 500, 500;
    long_tenth_5k: Uniform(Long, Tenth), 2_500, 2_500;
    long_tenth_10k: Uniform(Long, Tenth), 5_000, 5_000;
    long_same_1k: Uniform(Long, Same), 500, 500;
    long_same_5k: Uniform(Long, Same), 2_500, 2_500;
    long_same_10k: Uniform(Long, Same), 5_000, 5_000;

    big_distinct_100k: Uniform(Big, Distinct), 1, 1;
    big_same_100k: Uniform(Big, Same), 1, 1;
}
