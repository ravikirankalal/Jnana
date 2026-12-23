//! A read Jnana ran read-only, as one entry in Activity (board
//! `activity-read-only`): with Autocommit off a typed read on PostgreSQL or
//! MySQL goes between Jnana's `BEGIN READ ONLY` and `ROLLBACK`, and those are
//! folded into the query's own block instead of blocks of their own.
//!
//! Design: no new colour or type. The one idea is that the note saying how it
//! ran is the way to what was sent: a quiet "Ran read-only" under the head,
//! opening in place. A refusal says why in a line that needs no opening.
//!
//! Not here: the block and its fold (`jnana_ui::system`), the grid (the query
//! crate's), the Terminal tab (unchanged).

use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, rems};
use jnana_ui::system::{LogActor, LogBlock, MarkKind, ResultItem, ResultStrip, SectionHeader};

use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const ACTIVITY_READ_ONLY: Board = Board {
    id: "activity-read-only",
    phase: "29",
    title: "Activity: one entry for a read that ran read-only",
    note: "Today a typed read with Autocommit off shows three things: a folded Jnana block for BEGIN READ ONLY, the query, and another for ROLLBACK. Here it is one block, the query's, with \"Ran read-only\" under its head. It opens to everything sent, in order, with when each went and how long it took; the query is in the list too, so the list is the whole exchange. Nothing is hidden, and the block's time and outcome stay the query's own. \
           A statement with no wrapper has no such line. A read the server refused because it would have written says so in a line that is always there, above the server's own words. A wrapper statement that fails or is cancelled is never folded: it keeps its own Jnana block (headed \"Jnana ended the read-only run\", where today it says \"Jnana set up the session\"), and the query's list still shows it was sent. \
           The same line serves MySQL (START TRANSACTION READ ONLY). The Terminal tab is not changed.",
    entry_points: &[
        EntryPoint { place: "\"Ran read-only\" under a query's head in Activity", opens: "everything sent for it, in order, with times; again closes it", new: true },
        EntryPoint { place: "⌘↵ / ⌘⇧↵ / the gutter run mark, Autocommit off, a read on PostgreSQL or MySQL", opens: "one Activity block with the line (your statements, and an agent's)", new: false },
        EntryPoint { place: "⌘J, the Activity tab, the palette's \"Show activity\"", opens: "Activity, as before", new: false },
    ],
    size: (900., 1600.),
    root: "activity-read-only",
    render,
};

const SQL: &str = "SELECT id, status, total FROM orders WHERE status = 'held';";
const COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")];
const ROWS: &[&[&str]] = &[&["5001", "held", "88.00"], &["5004", "held", "12.00"], &["5009", "held", "140.50"]];
const SENT: [(&str, &str); 3] = [("18:41:02 · 1 ms", "BEGIN READ ONLY"), ("18:41:02 · 9 ms", SQL), ("18:41:02 · 1 ms", "ROLLBACK")];

/// The held orders, read, with "Ran read-only" closed or open.
fn held(id: &'static str, grid_id: &'static str, open: bool, window: &mut Window, cx: &mut App) -> LogBlock {
    let (height, table) = grid(grid_id, COLUMNS, ROWS, window, cx);
    LogBlock::new(id, SQL)
        .name("Held orders")
        .finished("18:41:02")
        .took("9 ms")
        .outcome(MarkKind::Read, "Read")
        .sent("Ran read-only", open, SENT, |_, _, _| {})
        .rows(ROWS.len(), false, |_, _, _| {})
        .grid("Result grid, 3 rows", height, table)
}

fn refused() -> LogBlock {
    const CALL: &str = "SELECT refresh_order_totals();";
    LogBlock::new("aro-refused", CALL)
        .name("Refresh totals")
        .finished("18:43:10")
        .took("4 ms")
        .outcome(MarkKind::Failed, "Failed")
        .note("Refused because Jnana ran it read-only, and it tried to write.")
        .sent("Ran read-only", false, [("18:43:10 · 1 ms", "BEGIN READ ONLY"), ("18:43:10 · 4 ms", CALL), ("18:43:10 · 1 ms", "ROLLBACK")], |_, _, _| {})
        .error_line("ERROR:  cannot execute UPDATE in a read-only transaction")
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let closed = held("aro-closed", "aro-grid-closed", false, window, cx);
    let opened = held("aro-open", "aro-grid-open", true, window, cx);
    let plain = LogBlock::new("aro-plain", "UPDATE orders SET status = 'held' WHERE id = 5012;")
        .name("Hold order 5012")
        .finished("18:42:31")
        .took("6 ms")
        .outcome(MarkKind::InTransaction, "In transaction")
        .line("UPDATE 1");
    let cut = LogBlock::new("aro-cut", "SELECT count(*) FROM orders;")
        .name("Count orders")
        .finished("18:44:02")
        .took("12 ms")
        .outcome(MarkKind::Read, "Read")
        .sent("Ran read-only", false, [("18:44:02 · 1 ms", "BEGIN READ ONLY"), ("18:44:02 · 12 ms", "SELECT count(*) FROM orders;"), ("18:44:32 · failed", "ROLLBACK")], |_, _, _| {})
        .line("count: 812");
    let rollback = LogBlock::new("aro-rollback", "ROLLBACK")
        .by(LogActor::Jnana)
        .name("Jnana ended the read-only run")
        .finished("18:44:02")
        .took("30.0 s")
        .outcome(MarkKind::Failed, "Failed")
        .error_line("ERROR:  canceling statement due to statement timeout");
    v_flex()
        .id(ACTIVITY_READ_ONLY.root)
        .w_full()
        .pb(rems(1.))
        .child(ResultStrip::named("aro-tabs", 0, |_, _, _| {}).statements(5).item(ResultItem::new(1, "Held orders").rows(ROWS.len())))
        .child(SectionHeader::new("aro-s1", "A read, run read-only").meta("closed"))
        .child(closed)
        .child(SectionHeader::new("aro-s2", "The same, opened").meta("everything sent, in order"))
        .child(opened)
        .child(SectionHeader::new("aro-s3", "No wrapper").meta("no line"))
        .child(plain)
        .child(SectionHeader::new("aro-s4", "Refused: it would have written").meta("the reason shows without opening"))
        .child(refused())
        .child(SectionHeader::new("aro-s5", "The ROLLBACK failed").meta("not folded: its own block"))
        .child(cut)
        .child(rollback)
        .test_support()
        .into_any_element()
}
