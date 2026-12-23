//! Phase 31's benchmark: what holding thousands of results costs, in memory
//! and in time (docs/PHASE31.md). Every case is ignored; run them one at a
//! time, by name, with no build running:
//!
//! cargo test -p jnana-query --features test-support --profile release-local \
//!   --test result_memory -- --ignored --nocapture --test-threads=1 [filter]
//!
//! A case is `<shape>_<mix>_<load>`: shapes `small`, `rows500`, `wide`,
//! `long`; mixes `distinct`, `tenth`, `same`; loads `1k`, `5k`, `10k`; and
//! `big_distinct_100k`, `big_same_100k`. Half a load's results are query tabs'
//! (100 a tab: 80 runs and one script of 20, so 20 result tabs; Activity
//! keeps all of them, its limit lifted), half are Terminal blocks (100 a tab).
//!
//! `JNANA_BENCH_RUNS` (3) is the runs a case; `JNANA_BENCH_MAX_GB` (10) skips
//! a case whose estimated heap is larger.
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

use std::sync::{Mutex, PoisonError};

use gpui_kit::TestAppContext;

use bench::{Bench, timed};
use counting::{heap, resident_mb};
use data::{Mix, Shape};
use report::{Col, Report};

#[global_allocator]
static ALLOCATOR: counting::Counting = counting::Counting;

/// Results a tab holds.
const PER_TAB: usize = 100;
/// Copies of a result the app makes, for the estimate.
const COPIES: usize = 4;
const MB: f64 = 1024. * 1024.;

struct Case {
    name: &'static str,
    shape: Shape,
    mix: Mix,
    query_results: usize,
    terminal_results: usize,
}

fn from_env(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn run(case: Case, cx: &mut TestAppContext) {
    // One case at a time: the heap counters are the process's.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);

    let total = case.query_results + case.terminal_results;
    let budget = from_env("JNANA_BENCH_MAX_GB", 10);
    let estimate = (case.shape.bytes_of_one() * total * COPIES) as f64 / (MB * 1024.);
    if estimate > budget as f64 {
        println!("\nBENCH {} SKIPPED: about {estimate:.1} GB, over the budget of {budget} GB (JNANA_BENCH_MAX_GB)", case.name);
        return;
    }
    let runs = from_env("JNANA_BENCH_RUNS", 3).max(1);
    let mut bench = Bench::new(cx, total.max(PER_TAB) * 2);
    let mut report = Report::default();
    for n in 0..runs {
        one_run(&case, n, &mut bench, &mut report);
    }
    report.print(case.name, runs);
}

/// Fills the load, takes every number once, closes everything.
fn one_run(case: &Case, n: usize, bench: &mut Bench, report: &mut Report) {
    let &Case { shape, mix, query_results, terminal_results, .. } = case;
    let samples = if shape == Shape::Big { 3 } else { 5 };
    let mut next = 0usize;
    let mut id = || {
        next += 1;
        mix.id(next - 1)
    };

    // Rows to first draw, nothing else held.
    bench.show(None);
    for _ in 0..samples {
        let tab = bench.query_tab();
        bench.show(Some(tab.clone().into()));
        let prepared = bench.prepare(&tab, shape, &[1]);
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
        let sql = bench.prepare_block(&terminal, shape, 1);
        bench.submit(&terminal, &sql);
        bench.settle();
        bench.show(None);
        bench.draw();
        bench.close(terminal);
    }

    // The load.
    let before = heap();
    let mut queries = Vec::new();
    let mut left = query_results;
    while left > 0 {
        let here = left.min(PER_TAB);
        left -= here;
        let tab = bench.query_tab();
        let script = here / 5;
        for _ in 0..here - script {
            let ids = [id()];
            let prepared = bench.prepare(&tab, shape, &ids);
            bench.play(&tab, prepared);
        }
        if script > 0 {
            let ids: Vec<u64> = (0..script).map(|_| id()).collect();
            let prepared = bench.prepare(&tab, shape, &ids);
            bench.play(&tab, prepared);
        }
        assert_eq!(bench.kept(&tab), (here, here * shape.rows().min(500)), "Activity keeps every result's first rows");
        queries.push(tab);
    }
    let mut terminals = Vec::new();
    let mut left = terminal_results;
    while left > 0 {
        let here = left.min(PER_TAB);
        left -= here;
        let terminal = bench.terminal();
        for _ in 0..here {
            let sql = bench.prepare_block(&terminal, shape, id());
            bench.submit(&terminal, &sql);
        }
        assert_eq!(bench.tables(&terminal), here, "every block holds its result");
        terminals.push(terminal);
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
    let prepared = bench.prepare(&tab, shape, &[1]);
    bench.play(&tab, prepared);
    bench.draw();
    for _ in 0..samples {
        let ids = [id()];
        let prepared = bench.prepare(&tab, shape, &ids);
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
    for _ in 0..samples {
        let sql = bench.prepare_block(terminal, shape, id());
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
    ($($name:ident: $shape:ident, $mix:ident, $query:expr, $terminal:expr;)*) => {$(
        #[gpui_kit::test]
        #[ignore = "a benchmark: run by name, in release-local"]
        fn $name(cx: &mut TestAppContext) {
            let case = Case { name: stringify!($name), shape: Shape::$shape, mix: Mix::$mix, query_results: $query, terminal_results: $terminal };
            run(case, cx);
        }
    )*};
}

cases! {
    small_distinct_1k: Small, Distinct, 500, 500;
    small_distinct_5k: Small, Distinct, 2_500, 2_500;
    small_distinct_10k: Small, Distinct, 5_000, 5_000;
    small_tenth_1k: Small, Tenth, 500, 500;
    small_tenth_5k: Small, Tenth, 2_500, 2_500;
    small_tenth_10k: Small, Tenth, 5_000, 5_000;
    small_same_1k: Small, Same, 500, 500;
    small_same_5k: Small, Same, 2_500, 2_500;
    small_same_10k: Small, Same, 5_000, 5_000;

    rows500_distinct_1k: Rows500, Distinct, 500, 500;
    rows500_distinct_5k: Rows500, Distinct, 2_500, 2_500;
    rows500_distinct_10k: Rows500, Distinct, 5_000, 5_000;
    rows500_tenth_1k: Rows500, Tenth, 500, 500;
    rows500_tenth_5k: Rows500, Tenth, 2_500, 2_500;
    rows500_tenth_10k: Rows500, Tenth, 5_000, 5_000;
    rows500_same_1k: Rows500, Same, 500, 500;
    rows500_same_5k: Rows500, Same, 2_500, 2_500;
    rows500_same_10k: Rows500, Same, 5_000, 5_000;

    wide_distinct_1k: Wide, Distinct, 500, 500;
    wide_distinct_5k: Wide, Distinct, 2_500, 2_500;
    wide_distinct_10k: Wide, Distinct, 5_000, 5_000;
    wide_tenth_1k: Wide, Tenth, 500, 500;
    wide_tenth_5k: Wide, Tenth, 2_500, 2_500;
    wide_tenth_10k: Wide, Tenth, 5_000, 5_000;
    wide_same_1k: Wide, Same, 500, 500;
    wide_same_5k: Wide, Same, 2_500, 2_500;
    wide_same_10k: Wide, Same, 5_000, 5_000;

    long_distinct_1k: Long, Distinct, 500, 500;
    long_distinct_5k: Long, Distinct, 2_500, 2_500;
    long_distinct_10k: Long, Distinct, 5_000, 5_000;
    long_tenth_1k: Long, Tenth, 500, 500;
    long_tenth_5k: Long, Tenth, 2_500, 2_500;
    long_tenth_10k: Long, Tenth, 5_000, 5_000;
    long_same_1k: Long, Same, 500, 500;
    long_same_5k: Long, Same, 2_500, 2_500;
    long_same_10k: Long, Same, 5_000, 5_000;

    big_distinct_100k: Big, Distinct, 1, 1;
    big_same_100k: Big, Same, 1, 1;
}
