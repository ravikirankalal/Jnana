//! Board `shared-transaction` (#282): in a terminal you and agents work in one
//! transaction, so whoever ends it ends the other's part too.
//!
//! An agent's COMMIT or ROLLBACK there is a write like any other (the user,
//! 2 Jan 2027): it asks on the terminal's own write card, or not at all with
//! Always allow. So the board shows no card of its own: the bar, and what is
//! said under the blocks afterwards.
//!
//! Not here: the write card (`jnana-terminal`), the bar (`CommitBar`), and
//! whose a change is (docs/CASES.md).

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems,
};
use jnana_ui::system::{AgentMark, BlockFrame, BlockHead, BlockOutcome, BlockTime, CommitBar, MarkKind, OutputSurface, StatusWord, Tone, WhoMark, YouMark};

use crate::connection_form::part;
use crate::terminal_long_query::statement;
use crate::{Board, EntryPoint};

pub const SHARED_TRANSACTION: Board = Board {
    id: "shared-transaction",
    phase: "46",
    title: "You and agents in one transaction: who ends whose changes",
    note: "An agent's COMMIT and ROLLBACK are writes like any other: without Always allow the ordinary write card asks, with it they run. Afterwards the block says whose changes went. The bar stands while the transaction holds both of you, so a failed query of the agent's needs no words of its own.",
    entry_points: &[
        EntryPoint { place: "an agent's COMMIT or ROLLBACK with changes of yours open", opens: "the ordinary write card; with Always allow writes and commits it runs at once and its block says whose it ended", new: true },
        EntryPoint { place: "an agent's statement in your open transaction", opens: "the bar under its last block: today only while an agent waits for you", new: true },
        EntryPoint { place: "Commit and Roll back in the bar; COMMIT; or ROLLBACK; typed by you", opens: "end it for both, without a question, as today", new: false },
    ],
    size: (1560., 900.),
    root: "shared-transaction",
    render,
};

/// A terminal's pane, in rem.
const PANE: f32 = 49.;
/// The characters in a row of it, for a statement's fold.
const ROOM: usize = 90;

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// A block's head and statement; `by`: an agent, else you.
fn block(id: &'static str, by: Option<&'static str>, name: &'static str, reason: Option<&'static str>, ended: (MarkKind, &'static str), at: Option<&'static str>, sql: &'static str, cx: &App) -> BlockFrame {
    let who = match by {
        Some(agent) => WhoMark::new(key(id, "who"), agent, AgentMark::new(key(id, "mark"), agent).small()),
        None => WhoMark::new(key(id, "who"), "You", YouMark::new(key(id, "mark")).small()),
    };
    let head = BlockHead::new(key(id, "head")).who(who).name(key(id, "name"), name);
    let head = match reason {
        Some(reason) => head.reason(Some(key(id, "reason").into()), reason),
        None => head,
    };
    let head = match at {
        Some(at) => head.time(BlockTime::finished(key(id, "at"), at)),
        None => head,
    };
    let (kind, word) = ended;
    BlockFrame::new(key(id, "block")).head(head.outcome(BlockOutcome::new(key(id, "state"), kind, word, word))).content(statement(id, sql, ROOM, None, false, cx))
}

/// The open transaction's bar, under its last block.
fn bar(id: &'static str, head: &'static str, body: &'static str) -> AnyElement {
    let bar = CommitBar::new(key(id, "bar"), head, body)
        .prompt()
        .left(Some(Duration::from_secs(252)))
        .keeps(Duration::from_secs(300), |_, _, _| {})
        .on_roll_back(|_, _, _| {})
        .on_commit(|_, _, _| {});
    div().w_full().px_4().pb_3().child(bar).into_any_element()
}

fn insert(id: &'static str, cx: &App) -> AnyElement {
    let sql = "INSERT INTO shipments (order_id, carrier) VALUES (5047, 'PostNL');";
    block(id, Some("RaviBot"), "Book the shipment", Some("Order 5047 left the warehouse"), (MarkKind::Uncommitted, "Not committed"), Some("14:31:52"), sql, cx).into_any_element()
}

/// One state in its pane.
fn state(heading: &'static str, title: &'static str, drawn: Vec<AnyElement>, cx: &App) -> AnyElement {
    let pane = v_flex().w(rems(PANE)).bg(cx.theme().background).border_1().border_color(cx.theme().border).children(drawn);
    part(heading, title, pane.into_any_element())
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let both = "3 changes not committed on Shop: 2 yours, 1 RaviBot’s";
    let ends = "Commit saves them all, Roll back undoes them all.";
    let failed = block("st-failed", Some("RaviBot"), "Shipments of the order", Some("To check the booking"), (MarkKind::Failed, "Failed"), Some("14:31:20"), "SELECT * FROM shipment WHERE order_id = 5047;", cx)
        .content(
            OutputSurface::new("st-failed-output", "st-failed-x", "st-failed-x-bar", "st-failed-group", &ScrollHandle::new())
                .lines(["ERROR:  relation \"shipment\" does not exist"].map(|line| div().whitespace_nowrap().child(line).into_any_element()))
                .said_as(Some(Tone::Danger)),
        )
        .into_any_element();
    let committed = (MarkKind::Committed, "Committed");
    let after = |id: &'static str, by, name, ended, at, sql, allowed: bool| {
        let block = block(id, by, name, None, ended, Some(at), sql, cx);
        match allowed {
            true => block.content(h_flex().pl(rems(1.25)).text_xs().child(StatusWord::new(key(id, "allowed"), "Allowed by you", Tone::Muted))),
            false => block,
        }
        .into_any_element()
    };
    let column = || v_flex().flex_none().gap(rems(1.));
    h_flex()
        .id(SHARED_TRANSACTION.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(px(24.))
        .child(column().child(state("st-h-after", "Afterwards", vec![
            after("st-after-commit", Some("RaviBot"), "Commit", committed, "14:32:10", "COMMIT;  -- RaviBot · 2 changes of yours, 1 of its own", true),
            after("st-after-back", Some("RaviBot"), "Roll back", (MarkKind::RolledBack, "Rolled back"), "14:35:41", "ROLLBACK;  -- RaviBot · 2 changes of yours, 1 of its own", true),
            after("st-after-you", None, "Commit", committed, "14:38:02", "COMMIT;  -- You · 2 changes of yours, 1 of RaviBot’s", false),
        ], cx)))
        .child(
            column()
                .child(state("st-h-bar", "Open, with changes of both", vec![insert("st-bar", cx), bar("st-bar", both, ends)], cx))
                .child(state("st-h-more", "Open, with something that can’t be counted", vec![
                    insert("st-more", cx),
                    bar("st-more", "Not committed on Shop: 2 changes of yours, 1 of RaviBot’s", "Whether it holds more isn’t known. Commit saves it all, Roll back undoes it all."),
                ], cx))
                .child(state("st-h-failed", "A query of the agent’s failed", vec![failed, bar("st-failed", "2 changes not committed on Shop, both yours", "Commit saves them, Roll back undoes them.")], cx)),
        )
        .test_support()
        .into_any_element()
}
