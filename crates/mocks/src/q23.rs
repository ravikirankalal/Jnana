//! Phase 23: the query tab's results, made the same as the table tab's.
//! Messages goes; the tab's own Activity docks under the grid and opens
//! from the bottom line's right end; what the server said sits under each
//! run. Plus the Scripts panel's Move to… picker.
//!
//! Scaffolding: the grid itself is unchanged and is not drawn. Its place
//! holds an inline EmptyState whose words are openly about the board ("The
//! grid (unchanged): …"), never product copy. Each board's real decisions
//! are stated in its note.
//!
//! The docked panel is drawn at its default height (172 px, the table
//! tab's): every board shows what a first-run user sees.

use gpui_kit::component::v_flex;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, rems,
};
use jnana_ui::system::{ActivityRunRow, AgentStrip, BottomLine, DockedPanel, EmptyState, FolderPicker, FolderRow, IconButton, docked_split};
use jnana_ui::{AgentChip, AgentTone, AppIcon, QueryMark, QueryRow};

use crate::{Board, EntryPoint};

/// The registered name of the agent on these boards (never a name derived
/// from a real person's).
const AGENT: &str = "LedgerBot";

/// Where a run of the query tab is started (existing places).
const RUNS: &[EntryPoint] = &[
    EntryPoint { place: "⌘↵ / ⌘⇧↵ in the query tab", opens: "runs the statement / the whole file; the run lands in this tab's Activity", new: false },
    EntryPoint { place: "the editor gutter's run mark", opens: "runs that statement; its row lands in this tab's Activity", new: false },
    EntryPoint { place: "the bottom line's Activity toggle (right end)", opens: "this tab's Activity, docked under the grid", new: true },
    EntryPoint { place: "Esc with focus in the docked panel; its ×", opens: "closes the panel, focus back on the toggle", new: false },
    EntryPoint { place: "⌘J", opens: "the global Activity (every tab; unchanged)", new: false },
];

/// The height decision, the same words on every board with the panel open.
macro_rules! height_note {
    () => {
        " Height: the panel opens at the table tab's default, 172 px, which holds the header and one run with its server words folded to three lines (the fold is sized for exactly this); older runs scroll. The user drags it taller and the height is remembered, one height for table and query tabs."
    };
}

pub const RESULTS_CLOSED: Board = Board {
    id: "q23-results-closed",
    phase: "23",
    title: "Query tab: results with Activity closed",
    note: "The query tab's lower pane, now the table tab's: no Results / Messages / Activity tabs above the grid; the grid runs to the bottom line, and the bottom line's right end holds the Activity toggle with this tab's run count (3). \
           Scaffold: the grid is unchanged and not drawn; the bar above the grid and the editor are not drawn either. \
           Decision for approval: the query tab's bottom line is the table tab's (same component, same 28 px line), counting the grid's rows.",
    entry_points: RUNS,
    size: (1180., 360.),
    root: "q23-results-closed",
    render: results_closed,
};

pub const ACTIVITY_OPEN: Board = Board {
    id: "q23-activity-open",
    phase: "23",
    title: "Query tab: this tab's Activity, docked",
    note: concat!(
        "The docked Activity holds this tab's runs only (\"this tab · orders.sql\"), newest first, and under each run what the server said, as it said it, in mono: the newest run's NOTICE lines, three shown and the rest folded (\"2 more · select the row to see them\"), then \"UPDATE 41\" and \"SELECT 128\" on the older runs as the panel scrolls. \
         This is what replaces Messages: every run keeps its own server words, so nothing is lost when the next run starts. \
         Scaffold: the grid is unchanged and not drawn.",
        height_note!()
    ),
    entry_points: RUNS,
    size: (1180., 460.),
    root: "q23-activity-open",
    render: activity_open,
};

pub const RUN_FAILED: Board = Board {
    id: "q23-run-failed",
    phase: "23",
    title: "Query tab: a run failed",
    note: concat!(
        "Where an error lives now: the failed run's row in this tab's Activity, the server's error under it (ERROR, LINE, HINT as sent). The panel opens on a failure (today a failure switches to Messages, tab.rs:1979). \
         Two decisions, approved pending the user: \
         (1) The grid keeps the last good rows; it does not clear. Rejected alternative: clearing. It throws away what the user was reading for an error that already has its own place, and a failed block never erases earlier output in the terminal or the table tab. \
         (2) Kept rows never pass for fresh ones: the bottom line says \"128 rows from 15:18 · this run failed\". The panel does not repeat it: its failed row and the server's error already say the run failed, and a third copy would nag. \
         A connect failure is a row the same way; its Retry / Reconnect move to the row's ⋯ menu (a decision too). \
         Scaffold: the grid is unchanged and not drawn, and the gutter ✗ beside the failing statement is not drawn.",
        height_note!()
    ),
    entry_points: &[
        EntryPoint { place: "⌘↵ / ⌘⇧↵ / the gutter run mark", opens: "the run; on failure this tab's Activity opens on its row", new: false },
        EntryPoint { place: "the bottom line's Activity toggle", opens: "this tab's Activity", new: true },
        EntryPoint { place: "a failed row's ⋯: Run again, Retry, Reconnect", opens: "the existing actions, in their new place", new: true },
        EntryPoint { place: "⌘J", opens: "the global Activity (unchanged)", new: false },
    ],
    size: (1180., 460.),
    root: "q23-run-failed",
    render: run_failed,
};

pub const AGENT_IN_FILE: Board = Board {
    id: "q23-agent-in-file",
    phase: "23",
    title: "Query tab: an agent works in the file",
    note: concat!(
        "The AgentStrip (registered name, its sentence, \"Working · step 7\", Step 7) over the results, and the agent's runs in this tab's Activity, tagged \"by LedgerBot\", newest first: the statement after the stop listed as \"Not run\" (no time, no read/write mark: it never reached the server); the update the user stopped with Esc, whose outcome reads \"Stopped by you\" and is never a failure (not red; its tooltip says \"You pressed Esc at 15:19; the server cancelled the statement.\"; the server's own cancel line stays under it); then its read, which scrolls. \
         Decision for approval: the outcome words \"Stopped by you\" (they fit the outcome column; the longer \"Stopped · you pressed Esc\" was cut off). \
         Not drawn: the editor between the strip and the results, and the grid (unchanged). An agent code run's row (RunHead) is left out: this board is statement runs in a file. After a release, see q23-agent-released.",
        height_note!()
    ),
    entry_points: &[
        EntryPoint { place: "agent: open_file / edit_file", opens: "the file in a query tab with the AgentStrip", new: false },
        EntryPoint { place: "agent: run_file", opens: "its runs in this tab's Activity, tagged with its name", new: false },
        EntryPoint { place: "the strip's Step 7", opens: "the step on the Agent page", new: false },
        EntryPoint { place: "Esc during the agent's run", opens: "stops it; the row says Stopped by you, the rest Not run", new: false },
        EntryPoint { place: "the bottom line's Activity toggle", opens: "this tab's Activity", new: true },
    ],
    size: (1180., 460.),
    root: "q23-agent-in-file",
    render: agent_in_file,
};

pub const AGENT_RELEASED: Board = Board {
    id: "q23-agent-released",
    phase: "23",
    title: "Query tab: the file after the agent's release",
    note: "After the agent releases the file (or the user releases it), its strip gives way to \"Yours · LedgerBot released this file at 15:20. Its edits stay; undo them with ⌘Z.\", with nothing to click. The strip only; the editor and results under it are as on q23-agent-in-file.",
    entry_points: &[
        EntryPoint { place: "agent: release_file", opens: "this line on the strip", new: false },
        EntryPoint { place: "the strip's ⋯: Release connection…", opens: "this line on the strip", new: false },
    ],
    size: (1180., 64.),
    root: "q23-agent-released",
    render: agent_released,
};

pub const MOVE_TO: Board = Board {
    id: "q23-move-to",
    phase: "23",
    title: "Scripts: Move to…",
    note: "The body of the Move to… dialog: the connection's Jnana folder and its folders, indented; the file's current folder (reports) says \"current\" and can't be picked; month-end is picked; \"New folder…\" at the foot. \
           Drawn by the kit's dialog, not on this board: the title \"Move “orders.sql” to…\", and Cancel / Move (Move off until a folder is picked). \
           Decision: \"Move to…\" is a new item in the Scripts ⋯ and right-click menu, after Rename and before Move to Trash; no shortcut. Drag a file onto a folder in the tree does the same (not drawn). \
           Gap for agent parity: there is no move_file or rename_file agent tool yet.",
    entry_points: &[
        EntryPoint { place: "Scripts ⋯ / right-click: Move to… (after Rename, before Move to Trash)", opens: "this picker in the kit's dialog", new: true },
        EntryPoint { place: "drag a file onto a folder in the Scripts tree", opens: "the same move, without the picker", new: true },
        EntryPoint { place: "the picker's New folder…", opens: "the name prompt Scripts' New folder uses", new: false },
    ],
    size: (400., 300.),
    root: "q23-move-to",
    render: move_to,
};

/// The grid's place: unchanged, not drawn.
fn grid(id: &'static str, description: &'static str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(EmptyState::new(id, AppIcon::Table, "The grid (unchanged)").description(description).inline())
        .into_any_element()
}

/// The bottom line's Activity toggle, as the table tab's.
fn toggle(id: &'static str, runs: usize, open: bool) -> AnyElement {
    IconButton::in_bar(id, AppIcon::Activity, "Activity")
        .tooltip(format!("Activity for this tab · {runs} runs"))
        .count(runs)
        .pressed(open)
        .expanded(open)
        .into_any_element()
}

/// The lower pane: the grid (and the panel), then the bottom line.
fn pane(split: &'static str, grid: AnyElement, panel: Option<DockedPanel>, line: BottomLine) -> AnyElement {
    v_flex()
        .size_full()
        .min_h_0()
        .child(div().flex_1().min_h_0().child(docked_split(split, grid).panel(panel)))
        .child(line)
        .into_any_element()
}

/// The tab's Activity: its runs in a list that scrolls inside the panel,
/// as the real Activity view does.
fn panel(id: &'static str, rows: Vec<ActivityRunRow>) -> DockedPanel {
    DockedPanel::new(id, "Activity")
        .context("this tab · orders.sql")
        .child(div().id(SharedString::from(format!("{id}-list"))).size_full().overflow_y_scroll().child(v_flex().w_full().children(rows)))
}

fn lines(lines: &[&str]) -> Vec<SharedString> {
    lines.iter().map(|l| SharedString::from(*l)).collect()
}

fn results_closed(_: &mut Window, _: &mut App) -> AnyElement {
    v_flex()
        .id(RESULTS_CLOSED.root)
        .size_full()
        .child(pane(
            "q23-closed-grid",
            grid("q23-closed-grid-scaffold", "The run's rows show here as today."),
            None,
            BottomLine::new().count(Some("128 rows".into())).end(Some(toggle("q23-closed-toggle", 3, false))),
        ))
        .test_support()
        .into_any_element()
}

fn activity_open(_: &mut Window, _: &mut App) -> AnyElement {
    let rows = vec![
        ActivityRunRow::new(
            0,
            QueryRow::new(("q23-open-run", 3usize), "select * from close_month('2026-11')")
                .mark(Some(QueryMark::Write))
                .meta(vec!["3 rows".into()])
                .time(Some("15:21".into()))
                .columns(true),
        )
        .server(lines(&[
            "NOTICE:  closing 2026-11",
            "NOTICE:  412 orders settled",
            "NOTICE:  3 orders held: payment pending",
            "NOTICE:  ledger balanced",
            "SELECT 3",
        ])),
        ActivityRunRow::new(
            1,
            QueryRow::new(("q23-open-run", 2usize), "update orders set status = 'shipped' where shipped_at is not null")
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Write))
                .meta(vec!["41 updated".into()])
                .time(Some("15:20".into()))
                .columns(true),
        )
        .server(lines(&["UPDATE 41"])),
        ActivityRunRow::new(
            2,
            QueryRow::new(("q23-open-run", 1usize), "select * from orders where status = 'open'")
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Read))
                .meta(vec!["128 rows".into()])
                .time(Some("15:18".into()))
                .columns(true),
        )
        .server(lines(&["SELECT 128"])),
    ];
    v_flex()
        .id(ACTIVITY_OPEN.root)
        .size_full()
        .child(pane(
            "q23-open-grid",
            grid("q23-open-grid-scaffold", "The run's rows show here as today."),
            Some(panel("q23-open-activity", rows)),
            BottomLine::new().count(Some("3 rows".into())).end(Some(toggle("q23-open-toggle", 3, true))),
        ))
        .test_support()
        .into_any_element()
}

fn run_failed(_: &mut Window, _: &mut App) -> AnyElement {
    let rows = vec![
        ActivityRunRow::new(
            0,
            QueryRow::new(("q23-failed-run", 2usize), "select o.totl from orders o where o.status = 'open'")
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Read))
                .meta(vec!["column o.totl does not exist".into()])
                .time(Some("15:22".into()))
                .failed(true)
                .columns(true),
        )
        .server(lines(&[
            "ERROR:  column o.totl does not exist",
            "LINE 1: select o.totl from orders o where o.status = 'open'",
            "HINT:  Perhaps you meant to reference the column \"o.total\".",
        ])),
        ActivityRunRow::new(
            1,
            QueryRow::new(("q23-failed-run", 1usize), "select * from orders where status = 'open'")
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Read))
                .meta(vec!["128 rows".into()])
                .time(Some("15:18".into()))
                .columns(true),
        )
        .server(lines(&["SELECT 128"])),
    ];
    v_flex()
        .id(RUN_FAILED.root)
        .size_full()
        .child(pane(
            "q23-failed-grid",
            grid("q23-failed-grid-scaffold", "The last good rows stay here after a failed run."),
            Some(panel("q23-failed-activity", rows)),
            BottomLine::new().count(Some("128 rows from 15:18".into())).hint(Some("this run failed".into())).end(Some(toggle("q23-failed-toggle", 2, true))),
        ))
        .test_support()
        .into_any_element()
}

fn agent_in_file(_: &mut Window, _: &mut App) -> AnyElement {
    let tag = || Some(SharedString::from(format!("by {AGENT}")));
    let rows = vec![
        ActivityRunRow::new(
            0,
            QueryRow::new(("q23-agent-run", 3usize), "delete from order_lines where order_id not in (select id from orders)")
                .tag(tag())
                .place(Some("order_lines".into()))
                .meta(vec!["Not run".into()])
                .columns(true),
        ),
        ActivityRunRow::new(
            1,
            QueryRow::new(("q23-agent-run", 2usize), "update orders set status = 'archived' where created_at < '2025-01-01'")
                .tag(tag())
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Write))
                .meta(vec!["Stopped by you".into()])
                .meta_tooltip(Some("You pressed Esc at 15:19; the server cancelled the statement.".into()))
                .time(Some("15:19".into()))
                .columns(true),
        )
        .server(lines(&["ERROR:  canceling statement due to user request"])),
        ActivityRunRow::new(
            2,
            QueryRow::new(("q23-agent-run", 1usize), "select count(*) from orders where status = 'open'")
                .tag(tag())
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Read))
                .meta(vec!["1 row".into()])
                .time(Some("15:18".into()))
                .columns(true),
        )
        .server(lines(&["SELECT 1"])),
    ];
    let strip = AgentStrip::new("q23-agent", AGENT, "is working in this file with you. Its edits are undone with ⌘Z.")
        .chip(Some(AgentChip { tone: AgentTone::Working, text: "Working · step 7".into() }))
        .step("Step 7", |_, _, _| {});
    v_flex()
        .id(AGENT_IN_FILE.root)
        .size_full()
        .child(strip)
        .child(div().flex_1().min_h_0().child(pane(
            "q23-agent-grid",
            grid("q23-agent-grid-scaffold", "The run's rows show here as today."),
            Some(panel("q23-agent-activity", rows)),
            BottomLine::new().count(Some("1 row".into())).end(Some(toggle("q23-agent-toggle", 3, true))),
        )))
        .test_support()
        .into_any_element()
}

fn agent_released(_: &mut Window, _: &mut App) -> AnyElement {
    v_flex().id(AGENT_RELEASED.root).size_full().child(AgentStrip::released("q23-agent-after", AGENT, "15:20")).test_support().into_any_element()
}

fn move_to(_: &mut Window, _: &mut App) -> AnyElement {
    let folder = |name: &str, depth: usize, current: bool| FolderRow { name: SharedString::from(name.to_string()), depth, current };
    v_flex()
        .id(MOVE_TO.root)
        .size_full()
        .p(rems(1.))
        .child(
            FolderPicker::new(vec![
                folder("Jnana", 0, false),
                folder("reports", 1, true),
                folder("daily", 2, false),
                folder("month-end", 2, false),
                folder("scratch", 1, false),
            ])
            .picked(Some(3))
            .on_pick(|_, _, _| {})
            .on_new_folder(|_, _, _| {}),
        )
        .test_support()
        .into_any_element()
}
