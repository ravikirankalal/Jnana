//! Board `shared-transaction` (#282): in a terminal you and agents work in one
//! transaction, so whoever ends it ends the other's part too.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Amber where changes would be saved, red where they
//!   would be lost, the person's green and the agent's violet on their marks.
//! - Type: none new; each statement on one line in the code face.
//! - Layout: today's card and today's bar in their places.
//! - One idea: one list, yours first, in every card that could end your part.
//!   The title says how many are yours before the list does.
//!
//! Reviewed against the defaults it could fall into: a second question "are
//! you sure?" after Allow; your name for the danger in capitals; a switch "let
//! agents end my transactions" for what is asked a few times a day.
//!
//! Not here: the card (`jnana_ui::system::WriteCard`), the list (`TxnParts`),
//! the bar (`CommitBar`), and whose a change is (docs/CASES.md).

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems,
};
use jnana_ui::system::{
    AgentMark, BlockFrame, BlockHead, BlockOutcome, BlockTime, CommitBar, MarkKind, OutputSurface, StatusWord, Tone, TxnChange, TxnParts, WhoMark, WriteCard, YouMark,
};

use crate::connection_form::part;
use crate::terminal_long_query::statement;
use crate::{Board, EntryPoint};

pub const SHARED_TRANSACTION: Board = Board {
    id: "shared-transaction",
    phase: "46",
    title: "You and agents in one transaction: who ends whose changes",
    note: "An agent's COMMIT over your changes asks unless it has Always allow; its ROLLBACK always asks, and Deny is the filled button there. Both list whose each change is, yours first. The bar stands while the transaction holds both of you, so a failed query of the agent's needs no words of its own.",
    entry_points: &[
        EntryPoint { place: "an agent's COMMIT, alone or last in what it runs, with changes of yours open", opens: "the commit card; with Always allow writes it runs at once and its block says whose it saved", new: true },
        EntryPoint { place: "an agent's ROLLBACK with changes of yours open", opens: "the rollback card, always", new: true },
        EntryPoint { place: "an agent's statement that commits by itself (CREATE TABLE on MySQL or Oracle)", opens: "the commit card, saying why", new: true },
        EntryPoint { place: "↵ and Esc, once the keyboard is on the card", opens: "commit card: Allow and Deny, as on every card; rollback card: both Deny, so Allow is a click or Tab and Space", new: true },
        EntryPoint { place: "an agent's statement in your open transaction", opens: "the bar under its last block: today only while an agent waits for you", new: true },
        EntryPoint { place: "Commit and Roll back in the bar; COMMIT; or ROLLBACK; typed by you", opens: "end it for both, without a question, as today", new: false },
        EntryPoint { place: "the Agent panel's line for a waiting card", opens: "the card in its terminal, as today", new: false },
    ],
    size: (1560., 1480.),
    root: "shared-transaction",
    render,
};

/// A terminal's pane, and a narrow one, in rem.
const PANE: f32 = 49.;
const NARROW: f32 = 26.;
/// The characters in a row of either, for a statement's fold.
const ROOM: usize = 90;

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// What the transaction holds.
fn parts(id: &str) -> TxnParts {
    TxnParts::new(key(id, "parts"))
        .yours([TxnChange::new("UPDATE orders SET status = 'shipped' WHERE id = 5047", 1), TxnChange::new("DELETE FROM refunds WHERE order_id = 5047", 2)])
        .agents("RaviBot", [TxnChange::new("INSERT INTO shipments (order_id, carrier) VALUES (5047, 'PostNL')", 1)])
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

const WAITS: (MarkKind, &str) = (MarkKind::Waiting, "Waiting for you");

/// The agent's statement and, under it, the card it waits for.
fn asked(id: &'static str, name: &'static str, sql: &'static str, card: WriteCard, cx: &App) -> Vec<AnyElement> {
    let line = block(id, Some("RaviBot"), name, None, WAITS, None, sql, cx);
    vec![line.into_any_element(), div().w_full().px_4().pb_3().child(card.on_answer(|_, _, _| {})).into_any_element()]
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

/// One state in its pane, `width` rem wide.
fn state(heading: &'static str, title: &'static str, width: f32, drawn: Vec<AnyElement>, cx: &App) -> AnyElement {
    let pane = v_flex().w(rems(width)).bg(cx.theme().background).border_1().border_color(cx.theme().border).children(drawn);
    part(heading, title, pane.into_any_element())
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let saves = "Allow saves them all for good. A commit can’t be undone.";
    let commit = WriteCard::new("st-commit-card", "RaviBot wants to commit 3 changes on Shop, 2 of them yours")
        .commits(saves, parts("st-commit"))
        .reason("Order 5047 is booked and can be saved");
    let unknown = WriteCard::new("st-unknown-card", "RaviBot wants to commit the open transaction on Shop, your changes in it")
        .commits("Allow saves all of it for good. A commit can’t be undone.", parts("st-unknown").unknown("Whether it holds more isn’t known: CALL close_month() doesn’t say what it changed."))
        .reason("The month is closed");
    let itself = WriteCard::new("st-itself-card", "RaviBot wants to run CREATE TABLE, which commits 3 changes on Shop, 2 of them yours")
        .commits("On MySQL, CREATE TABLE first commits whatever is open. Allow saves these changes for good, then creates the table. Neither can be rolled back.", parts("st-itself"))
        .reason("A place for last year’s refunds");
    let loses = "Allow undoes them all, and nothing brings them back. Deny keeps them.";
    let back = |id: &'static str, card: &'static str| {
        WriteCard::new(card, "RaviBot wants to roll back 3 changes on Shop, 2 of them yours").rolls_back(loses, parts(id)).reason("The carrier was wrong, so I start again")
    };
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
        .child(
            column()
                .child(state("st-h-commit", "An agent’s COMMIT over your changes", PANE, asked("st-commit", "Commit", "COMMIT;", commit, cx), cx))
                .child(state("st-h-unknown", "With something that can’t be counted", PANE, asked("st-unknown", "Commit", "COMMIT;", unknown, cx), cx))
                .child(state(
                    "st-h-itself",
                    "A statement that commits by itself",
                    PANE,
                    asked("st-itself", "Archive table", "CREATE TABLE refunds_2026 LIKE refunds;", itself, cx),
                    cx,
                ))
                .child(state("st-h-after", "Afterwards", PANE, vec![
                    after("st-after-commit", Some("RaviBot"), "Commit", committed, "14:32:10", "COMMIT;  -- RaviBot · 2 changes of yours, 1 of its own", true),
                    after("st-after-back", Some("RaviBot"), "Roll back", (MarkKind::RolledBack, "Rolled back"), "14:35:41", "ROLLBACK;  -- RaviBot · 2 changes of yours, 1 of its own", true),
                    after("st-after-you", None, "Commit", committed, "14:38:02", "COMMIT;  -- You · 2 changes of yours, 1 of RaviBot’s", false),
                ], cx)),
        )
        .child(
            column()
                .child(state("st-h-back", "An agent’s ROLLBACK over your changes", PANE, asked("st-back", "Roll back", "ROLLBACK;", back("st-back", "st-back-card"), cx), cx))
                .child(state("st-h-bar", "Open, with changes of both", PANE, vec![insert("st-bar", cx), bar("st-bar", both, ends)], cx))
                .child(state("st-h-more", "Open, with something that can’t be counted", PANE, vec![
                    insert("st-more", cx),
                    bar("st-more", "Not committed on Shop: 2 changes of yours, 1 of RaviBot’s", "Whether it holds more isn’t known: CALL close_month() doesn’t say what it changed. Commit saves it all, Roll back undoes it all."),
                ], cx))
                .child(state("st-h-failed", "A query of the agent’s failed", PANE, vec![failed, bar("st-failed", "2 changes not committed on Shop, both yours", "Commit saves them, Roll back undoes them.")], cx))
                .child(state("st-h-narrow", "A narrow terminal", NARROW, asked("st-narrow", "Roll back", "ROLLBACK;", back("st-narrow", "st-narrow-card"), cx), cx)),
        )
        .test_support()
        .into_any_element()
}
