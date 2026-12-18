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
use jnana_ui::system::{
    ActivityRunRow, AgentStrip, BottomLine, DockedPanel, EmptyState, FolderPicker, FolderRow, IconButton, NoteTone, TxnEnding, docked_split,
};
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

/// The not-sent rows' shared decisions, on both boards that show them.
macro_rules! not_sent_note {
    () => {
        " The shape: what never reached a server is Jnana's own row in the same newest-first list, never a run. Its mark column holds the tone's icon instead of the read/write dot; it leads with a title in sans, not SQL; the statement that wasn't sent follows in muted mono; Jnana's sentence in muted sans (never the mono voice of the server's words, which the component refuses on such a row); the outcome column says \"Not sent\" (or \"Not run\" for a statement waiting its turn); no time, no row count, no run strip. These rows live only in this tab's panel, never in ⌘J's Activity, which lists only what was sent to a server."
    };
}

pub const NOT_SENT: Board = Board {
    id: "q23-not-sent",
    phase: "23",
    title: "Query tab: a run that was never sent",
    note: concat!(
        "What Messages carried that never reached a server now has its own rows in this tab's Activity. Newest first: \"Couldn't connect to shop-dev\" with Retry in sight, directly above a successful \"SELECT 128\" run (the test: a not-sent row next to a run must still read as not a run); then \"Nothing to run\", which scrolls.",
        not_sent_note!(),
        " Decision: a connect failure quotes its error as \"The driver said: …\" in sans. The error reaches the tab as plain text, so the server's words and the operating system's can't be told apart; \"the driver said\" is true whichever produced it, and the server's mono voice waits until the error is typed (a follow-up outside this phase). \
         Retry opens the connection again; it does not run the statement (the user runs it once connected). While it retries the same row reads \"Reconnecting to shop-dev…\", then \"Reconnected at 15:24\"; it is never a second row. \
         Lost sessions split by what was sent: the statement in flight stays a run row (\"Outcome unknown\", or \"Rolled back with transaction 7\") with Jnana's explanation as a note under it; a lost commit (\"Not committed. Transaction 7 was lost with shop-dev's session.\") is transaction news, never \"Not sent\" (see q23-transaction-news); drift and \"Ran as:\" are notes under their run. None of those is drawn here. \
         Scaffold: the grid is unchanged and not drawn.",
        height_note!()
    ),
    entry_points: &[
        EntryPoint { place: "⌘↵ / ⌘⇧↵ while the connection can't be opened", opens: "the Couldn't connect row, its Retry", new: false },
        EntryPoint { place: "⌘↵ with no statement at the cursor", opens: "the Nothing to run row", new: false },
        EntryPoint { place: "a not-sent row's Retry", opens: "connects again (the existing Retry, in its new place)", new: true },
        EntryPoint { place: "the bottom line's Activity toggle", opens: "this tab's Activity", new: true },
    ],
    size: (1180., 460.),
    root: "q23-not-sent",
    render: not_sent,
};

pub const STOPPED_AT_CONFIRMATION: Board = Board {
    id: "q23-stopped-at-confirmation",
    phase: "23",
    title: "Query tab: a file run stopped at a confirmation",
    note: concat!(
        "A file run reached statement 4, which needs a confirmation; the user cancelled it. Newest first: \"Statement 4 wasn't run\" (its sentence: \"Its confirmation was cancelled, so the run stopped there: it and the 3 statements after it weren't run.\"), then one \"Not run\" row per statement after it (5, 6, 7), so what didn't run is listed, not just counted; the later ones scroll. \
         A gate refusal is the same shape with the refusal's own reason as its title and \"Nothing in this run was sent.\" as its sentence (not drawn). \
         Kept apart from q23-not-sent so both can be judged at the panel's real height.",
        not_sent_note!(),
        " Consistency for approval: q23-agent-in-file's \"Not run\" row was drawn as a run row with the outcome \"Not run\"; with this shape it becomes a not-sent row like these (icon, title, the statement in mono).",
        height_note!()
    ),
    entry_points: &[
        EntryPoint { place: "⌘⇧↵ on a file with a statement that needs a confirmation", opens: "the confirmation; Cancel or Esc gives these rows", new: false },
        EntryPoint { place: "agent: run_file stopped at a confirmation", opens: "the same rows, tagged in the agent's terms", new: false },
        EntryPoint { place: "a run the gate refuses", opens: "a refusal row of this shape", new: false },
        EntryPoint { place: "the bottom line's Activity toggle", opens: "this tab's Activity", new: true },
    ],
    size: (1180., 460.),
    root: "q23-stopped-at-confirmation",
    render: stopped_at_confirmation,
};

/// The transaction rows' shared decisions, on both boards that show them.
macro_rules! txn_note {
    () => {
        " The shape: what happened to a transaction (not to a statement) is a row of its own in this tab's Activity, never \"Not sent\" or \"Not run\". Its mark is the ending's icon (✓ Committed in Success; ↺ Rolled back, Muted when the user rolled back, Danger when they didn't ask for it); its title in sans says what happened in one line; the sentence and action run full width under it; the outcome column says the ending in the terminal's words; it has a time, because the ending really happened. Only a rollback the user didn't ask for is tinted: lost work is loud, the rest quiet (Committed and the user's own Roll back are plain rows). \
          Every write row the transaction held carries its ending after its facts (\"41 updated · rolled back\"), as the terminal's margins do, so no row goes on claiming what the server undid; each keeps the time it really ran, so the span of lost work reads from true times (no \"since\" or \"first seen\" time is drawn: Jnana doesn't know when a transaction opened). \
          The bottom line says the grid's rows were read in the rolled-back transaction (they may show writes that are now undone). The panel opens on a rollback the user didn't ask for, as Messages did. None of these enter ⌘J's Activity: no statement was sent. \
          Where today's messages go: \"Committed\" and an agent's commit line: a ✓ Committed row. The user's Roll back: a quiet ↺ row. \"Rolled back: left open too long. Nothing was committed.\": a loud row with that title. \"The open transaction was rolled back by the server.\": a loud row, titled as drawn here. A lost commit (\"Not committed. Transaction 7 was lost with shop-dev's session.\"): a loud row. \"This transaction already ended.\" after Commit or Roll back: a not-sent row \"Commit wasn't sent\", since that Commit truly wasn't sent."
    };
}

/// The transaction boards' entry points.
const TXN: &[EntryPoint] = &[
    EntryPoint { place: "the server rolls back an open transaction (idle timeout, a server-side abort, a lost session)", opens: "this tab's Activity, opened on the loud row", new: false },
    EntryPoint { place: "the commit strip's Commit / Roll back", opens: "a quiet Committed or Rolled back row (the panel stays as it was)", new: false },
    EntryPoint { place: "agent: its own COMMIT", opens: "a Committed row naming the agent", new: false },
    EntryPoint { place: "the loud row's Copy action", opens: "the transaction's statements on the clipboard, to run again", new: true },
    EntryPoint { place: "the bottom line's Activity toggle", opens: "this tab's Activity", new: true },
];

pub const TRANSACTION_NEWS: Board = Board {
    id: "q23-transaction-news",
    phase: "23",
    title: "Query tab: the server rolled back the open transaction",
    note: concat!(
        "The worst case: the user committed nothing, and the server rolled back an hour of writes. Newest first: the tinted row, ↺ in Danger, 15:07, \"The server rolled back your open transaction. Nothing in it was committed.\", then \"Its 3 writes (54 rows) are undone; LedgerBot's writes in it were not committed.\" with \"Copy its 3 writes\"; under it the writes it held, each \"· rolled back\" (15:01, then 14:40 by LedgerBot and 14:12, which scroll).",
        txn_note!(),
        " When Jnana couldn't count the writes, see q23-transaction-news-uncounted. Scaffold: the grid is unchanged and not drawn.",
        height_note!()
    ),
    entry_points: TXN,
    size: (1180., 460.),
    root: "q23-transaction-news",
    render: transaction_news,
};

pub const TRANSACTION_NEWS_UNCOUNTED: Board = Board {
    id: "q23-transaction-news-uncounted",
    phase: "23",
    title: "Query tab: a rollback whose writes Jnana couldn't count",
    note: concat!(
        "The same rollback on a connection where Jnana couldn't count the writes (the server says it wrote; Jnana can't tell how much). The title doesn't change: what happened is certain, only its size isn't. The sentence claims no number, never \"0 writes\" or \"0 rows\": \"Its writes are undone. Jnana couldn't count them; check the data before you run anything again. LedgerBot's writes in it were not committed.\" (after the commit strip's \"writes not counted\"). Decision for approval: the action is \"Copy the writes Jnana saw\". Uncounted means Jnana's own list of the transaction's writes is incomplete (dynamic SQL, a function behind a SELECT), and nothing knows how many are missing; the partial set is still a better start than nothing, and the button's own words say it is partial, so nobody who never hovers can take it for the whole transaction. Rejected: \"Copy its statements\", which would put a knowingly short set on the clipboard as if it were complete, to be pasted and believed to restore the work; and no action at all, which throws away what Jnana did see. The counted row keeps \"Copy its 3 writes\": there the list is complete. No number is shown here, and the type enforces it: the held writes are None when uncounted, so no caller can print \"0 writes\". The runs under it still carry \"· rolled back\" (those Jnana saw).",
        txn_note!(),
        " Scaffold: the grid is unchanged and not drawn.",
        height_note!()
    ),
    entry_points: TXN,
    size: (1180., 460.),
    root: "q23-transaction-news-uncounted",
    render: transaction_news_uncounted,
};

pub const TRANSACTION_UNKNOWN: Board = Board {
    id: "q23-transaction-unknown",
    phase: "23",
    title: "Query tab: the connection dropped while COMMIT ran",
    note: "The worst case to design for: the user reads this row, assumes the writes were lost, runs them again, and applies a transaction that did commit twice. Newest first: a plain (untinted) row, ⚠ in Warning, 15:07, \"The connection dropped while your COMMIT ran.\", then \"It may or may not have committed. Check the data before you run any of it again: if it did commit, running it again applies it twice. Its writes include LedgerBot's.\"; outcome \"Outcome unknown\"; under it the writes it held, each \"· outcome unknown\" in Warning. \
           Decisions for approval: \
           (1) The title is the event, as on the rollback row, and the outcome column carries the word: rejected \"Outcome unknown\" as the title too, which would say the same two words twice and leave out what happened. \
           (2) The sentence names the danger (running it again applies it twice), the one thing that turns this row into a mistake; it echoes the single-statement \"Outcome unknown\" words the user already knows. No count of writes: a number beside an unknown outcome reads as writes lost (the component refuses one). \
           (3) No action. Rejected: \"Copy its writes\", as the rollback row has, because on this row a copy is an invitation to the double apply. Checking the data is the user's next step, and the row says so. \
           (4) The write rows carry a quiet \"· outcome unknown\". Rejected: saying nothing, because a bare \"41 updated\" under a transaction that ended reads as done, and on the rollback board the same rows carry their ending, so silence here would read as \"committed\". Never \"· rolled back\" or \"· committed\". \
           (5) The bottom line: \"128 rows · read in a transaction whose COMMIT may not have landed\": the rows are true if it committed and false if it didn't. \
           At a glance: ⚠ Warning, not ↺ Danger on a tint (rollback) and not ✓ Success (commit); \"Outcome unknown\" in the outcome column where they say \"Rolled back\" or \"Committed\". A not-sent Warning row also has ⚠, but says \"Not sent\" and has no time. Not tinted: nothing is known to be lost. The panel opens on it, as on a rollback the user didn't ask for. \
           Scaffold: the grid is unchanged and not drawn. Height: the panel opens at the table tab's default, 172 px; the writes under the row scroll; the user's dragged height is remembered.",
    entry_points: &[
        EntryPoint { place: "the session is lost or closed while COMMIT is on the wire (the commit strip's Commit, or an agent's COMMIT)", opens: "this tab's Activity, opened on this row", new: false },
        EntryPoint { place: "the bottom line's Activity toggle", opens: "this tab's Activity", new: true },
        EntryPoint { place: "agent: its COMMIT when the session drops under it", opens: "the same row; the agent is told the outcome is unknown", new: false },
    ],
    size: (1180., 460.),
    root: "q23-transaction-unknown",
    render: transaction_unknown,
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

fn not_sent(_: &mut Window, _: &mut App) -> AnyElement {
    let rows = vec![
        ActivityRunRow::not_sent(0, NoteTone::Error, "Couldn't connect to shop-dev")
            .statement("update orders set status = 'shipped' where shipped_at is not null")
            .sentence("The driver said: could not connect to server: Connection refused. Nothing was sent.")
            .action("q23-not-sent-retry", AppIcon::Reconnect, "Retry", |_, _, _| {}),
        ActivityRunRow::new(
            1,
            QueryRow::new(("q23-not-sent-run", 1usize), "select * from orders where status = 'open'")
                .place(Some("orders".into()))
                .mark(Some(QueryMark::Read))
                .meta(vec!["128 rows".into()])
                .time(Some("15:18".into()))
                .columns(true),
        )
        .server(lines(&["SELECT 128"])),
        ActivityRunRow::not_sent(2, NoteTone::Info, "Nothing to run").sentence("The editor holds no statement at the cursor."),
    ];
    v_flex()
        .id(NOT_SENT.root)
        .size_full()
        .child(pane(
            "q23-not-sent-grid",
            grid("q23-not-sent-grid-scaffold", "The last good rows stay here; nothing new was sent."),
            Some(panel("q23-not-sent-activity", rows)),
            BottomLine::new().count(Some("128 rows".into())).end(Some(toggle("q23-not-sent-toggle", 3, true))),
        ))
        .test_support()
        .into_any_element()
}

fn stopped_at_confirmation(_: &mut Window, _: &mut App) -> AnyElement {
    let not_run = |ix: usize, n: usize, sql: &'static str| {
        ActivityRunRow::not_sent(ix, NoteTone::Info, format!("Statement {n}")).statement(sql).not_run()
    };
    let rows = vec![
        ActivityRunRow::not_sent(0, NoteTone::Info, "Statement 4 wasn't run")
            .statement("delete from orders where status = 'cancelled'")
            .sentence("Its confirmation was cancelled, so the run stopped there: it and the 3 statements after it weren't run.")
            .not_run(),
        not_run(1, 5, "delete from order_lines where order_id not in (select id from orders)"),
        not_run(2, 6, "update stock set reserved = 0 where reserved < 0"),
        not_run(3, 7, "select count(*) from orders"),
    ];
    v_flex()
        .id(STOPPED_AT_CONFIRMATION.root)
        .size_full()
        .child(pane(
            "q23-confirm-grid",
            grid("q23-confirm-grid-scaffold", "The last good rows stay here; nothing new was sent."),
            Some(panel("q23-confirm-activity", rows)),
            BottomLine::new().count(Some("128 rows".into())).end(Some(toggle("q23-confirm-toggle", 4, true))),
        ))
        .test_support()
        .into_any_element()
}

/// The writes the ended transaction held, newest first, from `ix`, each
/// carrying `ending`.
fn held_writes(prefix: &'static str, ix: usize, ending: TxnEnding) -> Vec<ActivityRunRow> {
    let write = |n: usize, sql: &'static str, place: &'static str, facts: &'static str, at: &'static str, agent: bool| {
        ActivityRunRow::new(
            ix + n,
            QueryRow::new((prefix, n), sql)
                .tag(agent.then(|| SharedString::from(format!("by {AGENT}"))))
                .place(Some(place.into()))
                .mark(Some(QueryMark::Write))
                .meta(vec![facts.into()])
                .time(Some(at.into()))
                .columns(true),
        )
        .ended(ending)
    };
    vec![
        write(0, "delete from holds where released_at is not null", "holds", "1 deleted", "15:01", false).server(lines(&["DELETE 1"])),
        write(1, "insert into ledger (order_id, amount) select id, total from orders where status = 'shipped'", "ledger", "12 inserted", "14:40", true)
            .server(lines(&["INSERT 0 12"])),
        write(2, "update orders set status = 'shipped' where shipped_at is not null", "orders", "41 updated", "14:12", false).server(lines(&["UPDATE 41"])),
    ]
}

/// The ids of one rolled-back board's parts.
struct Ids {
    run: &'static str,
    split: &'static str,
    grid: &'static str,
    panel: &'static str,
    toggle: &'static str,
}

fn rolled_back_pane(ids: Ids, top: ActivityRunRow) -> AnyElement {
    ended_pane(
        ids,
        top,
        TxnEnding::RolledBack,
        "The last rows read stay here; the bottom line says they came from the rolled-back transaction.",
        "read in a transaction that was rolled back",
    )
}

/// The lower pane after a transaction ended: its row, the writes it held,
/// and the bottom line saying what the grid's rows were read in.
fn ended_pane(ids: Ids, top: ActivityRunRow, ending: TxnEnding, scaffold: &'static str, hint: &'static str) -> AnyElement {
    let mut rows = vec![top];
    rows.extend(held_writes(ids.run, 1, ending));
    pane(
        ids.split,
        grid(ids.grid, scaffold),
        Some(panel(ids.panel, rows)),
        BottomLine::new().count(Some("128 rows".into())).hint(Some(hint.into())).end(Some(toggle(ids.toggle, 4, true))),
    )
}

fn transaction_unknown(_: &mut Window, _: &mut App) -> AnyElement {
    let top = ActivityRunRow::transaction(0, TxnEnding::Unknown, "The connection dropped while your COMMIT ran.")
        .sentence(format!(
            "It may or may not have committed. Check the data before you run any of it again: if it did commit, running it again applies it twice. Its writes include {AGENT}'s."
        ))
        .time("15:07");
    v_flex()
        .id(TRANSACTION_UNKNOWN.root)
        .size_full()
        .child(ended_pane(
            Ids {
                run: "q23-txn-unknown-run",
                split: "q23-txn-unknown-grid",
                grid: "q23-txn-unknown-grid-scaffold",
                panel: "q23-txn-unknown-activity",
                toggle: "q23-txn-unknown-toggle",
            },
            top,
            TxnEnding::Unknown,
            "The last rows read stay here; the bottom line says their transaction's outcome is unknown.",
            "read in a transaction whose COMMIT may not have landed",
        ))
        .test_support()
        .into_any_element()
}

const SERVER_ROLLED_BACK: &str = "The server rolled back your open transaction. Nothing in it was committed.";

fn transaction_news(_: &mut Window, _: &mut App) -> AnyElement {
    let top = ActivityRunRow::transaction(0, TxnEnding::RolledBack, SERVER_ROLLED_BACK)
        .sentence(format!("Its 3 writes (54 rows) are undone; {AGENT}'s writes in it were not committed."))
        .action("q23-txn-copy", AppIcon::Copy, "Copy its 3 writes", |_, _, _| {})
        .time("15:07");
    v_flex()
        .id(TRANSACTION_NEWS.root)
        .size_full()
        .child(rolled_back_pane(
            Ids { run: "q23-txn-run", split: "q23-txn-grid", grid: "q23-txn-grid-scaffold", panel: "q23-txn-activity", toggle: "q23-txn-toggle" },
            top,
        ))
        .test_support()
        .into_any_element()
}

fn transaction_news_uncounted(_: &mut Window, _: &mut App) -> AnyElement {
    let top = ActivityRunRow::transaction(0, TxnEnding::RolledBack, SERVER_ROLLED_BACK)
        .sentence(format!(
            "Its writes are undone. Jnana couldn't count them; check the data before you run anything again. {AGENT}'s writes in it were not committed."
        ))
        .action("q23-txn-uncounted-copy", AppIcon::Copy, "Copy the writes Jnana saw", |_, _, _| {})
        .time("15:07");
    v_flex()
        .id(TRANSACTION_NEWS_UNCOUNTED.root)
        .size_full()
        .child(rolled_back_pane(
            Ids {
                run: "q23-txn-uncounted-run",
                split: "q23-txn-uncounted-grid",
                grid: "q23-txn-uncounted-grid-scaffold",
                panel: "q23-txn-uncounted-activity",
                toggle: "q23-txn-uncounted-toggle",
            },
            top,
        ))
        .test_support()
        .into_any_element()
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
