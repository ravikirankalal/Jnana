//! Board `agent-reasons`: the reason an agent gives with each call, shown
//! where the user reads what it did (the Agent panel's steps) and where the
//! user decides (a table tab with the agent's edits waiting).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The reason is muted ink: it is commentary, not state.
//! - Type: the panel's 12 px second line. The agent's words stand in quotes;
//!   Jnana's ("No reason given", "you chose Deny") do not.
//! - Layout: what was done stays on the first line; why is last on the second.
//! - One idea: the quotes. They tell whose words these are without a label,
//!   an icon or a colour, on every row.
//!
//! Reviewed against the defaults it could fall into: a "Reason:" label on
//! every row is a column of the same word; an info button hides the thing the
//! agent was made to say; italics for a quotation is a second signal nobody
//! needs.
//!
//! Not here: the row and the run (`jnana_ui::system`), the strip, grid and
//! diff table of edit mode (`edit_flow`).

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::Tone;
use jnana_ui::system::{AgentLine, AgentRun, Band, EntryKind, LineWho, MarkKind, SectionHeader};

use crate::edit_flow::{self, DIFF, State, TABLE, WAITING};
use crate::{Board, EntryPoint};

pub const AGENT_REASONS: Board = Board {
    id: "agent-reasons",
    phase: "31",
    title: "Why the agent did it",
    note: "Every step says the reason the agent gave, quoted, under what it did; a call with none says so. A code run says it once, at its head. In a table tab each waiting edit of the agent's keeps its reason, above the grid where you commit or discard.",
    entry_points: &[
        EntryPoint { place: "⌘⇧A; Palette: Show agent activity; the status bar's agent words", opens: "the Agent panel, each step with its reason", new: false },
        EntryPoint { place: "hover on a cut reason", opens: "the whole reason", new: true },
        EntryPoint { place: "a step (click or ↑/↓)", opens: "the selected step wraps its reason whole", new: true },
        EntryPoint { place: "⌘F with focus in the panel", opens: "the filter, which already matches reasons: what it matches can now be seen", new: false },
        EntryPoint { place: "an agent's table_edit or table_mark", opens: "in the table tab, a line per call above the grid, with its reason", new: true },
        EntryPoint { place: "a call's line in the table tab (click)", opens: "the Agent panel with that step selected", new: true },
        EntryPoint { place: "an agent's table_review", opens: "the diff table, the strip and band saying who asks, the reason whole", new: false },
    ],
    size: (940., 2400.),
    root: "agent-reasons",
    render,
};

const LONG: &str = "The refunds total on the finance dashboard is off by the two orders that shipped on Friday, so I am comparing both before changing anything";

fn bot() -> LineWho {
    LineWho::Agent("RaviBot".into())
}

/// A step: id, kind and what was done.
fn step(id: &'static str, kind: EntryKind, what: &'static str) -> AgentLine {
    AgentLine::new(id, kind, what, bot(), "15:22:05").hairline()
}

/// The panel at its width: the steps oldest first.
fn panel(cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().sidebar)
        .child(step("ar-connect", EntryKind::Connect, "Connected to shop").state(MarkKind::Completed, "Connected").reason("To look into the refunds report you asked about"))
        .child(step("ar-catalog", EntryKind::Catalog, "Looked up the orders columns").run_time("4 ms").reason(""))
        .child(step("ar-long", EntryKind::Run, "Find Friday's shipments").run_time("12 ms").state(MarkKind::Read, "Read").reason(LONG))
        .child(step("ar-open", EntryKind::Run, "Compare refund totals").run_time("9 ms").state(MarkKind::Read, "Read").selected().reason(LONG))
        .child(step("ar-file", EntryKind::EditFile, "Edited late_refunds.sql").diff(2, 1).writes().reason("Count refunds by the day they shipped"))
        .child(step("ar-refused", EntryKind::Run, "Close old refunds").state(MarkKind::Refused, "Refused").also("read only").writes().reason("They are older than the 90 days you allow"))
        .child(step("ar-denied", EntryKind::DeleteFile, "Wanted to delete old.sql").state(MarkKind::NotRun, "Not run").also("you chose Deny").reason(""))
        .child(step("ar-stopped", EntryKind::Run, "Recount all orders").run_time("31 s").state(MarkKind::NotRun, "Cancelled").also("you stopped it").reason("To check the total against the ledger"))
        .child(AgentLine::new("ar-you", EntryKind::Commit, "Committed “Fix refunds”", LineWho::You, "15:24:31").state(MarkKind::Committed, "Committed").writes().hairline())
        .into_any_element()
}

/// Code runs: the run's reason once, and only a step's own under it.
fn runs(cx: &App) -> AnyElement {
    let part = |id: &'static str, what: &'static str, n: u32| step(id, EntryKind::Run, what).step(n).run_time("7 ms").state(MarkKind::Read, "Read");
    v_flex()
        .w_full()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().sidebar)
        .child(
            AgentRun::new("ar-run", "c85", LONG, "15:30:00")
                .strip([MarkKind::Read, MarkKind::Read, MarkKind::Uncommitted])
                .steps([
                    part("ar-r1", "Find Friday's shipments", 1),
                    part("ar-r2", "Check refund totals", 2),
                    step("ar-r3", EntryKind::Run, "Mark two orders shipped").step(3).writes().state(MarkKind::Waiting, "Waiting for you").reason("The carrier confirmed both on Friday"),
                ]),
        )
        .child(AgentRun::new("ar-bare", "c86", "", "15:31:10").hairline().strip([MarkKind::Read]).steps([part("ar-b1", "Count open refunds", 1)]))
        .into_any_element()
}

/// The agent's calls whose work still waits, above the grid: a row each,
/// with its reason, as in the panel.
fn calls(cx: &App, lines: Vec<AgentLine>) -> AnyElement {
    v_flex().w_full().bg(Tone::Agent.faint(cx)).border_b_1().border_color(cx.theme().border).children(lines).into_any_element()
}

fn edit_call(id: &'static str, what: &'static str, reason: &'static str) -> AgentLine {
    AgentLine::new(id, EntryKind::Run, what, bot(), "15:22:05").writes().state(MarkKind::Uncommitted, "Not committed").reason(reason)
}

fn waiting_calls(ids: [&'static str; 2], cx: &App) -> AnyElement {
    calls(
        cx,
        vec![
            edit_call(ids[0], "RaviBot edited 4 cells", "The two paid orders shipped on Friday"),
            edit_call(ids[1], "RaviBot edited 2 cells", "").hairline(),
        ],
    )
}

/// The ask: the reason is what the user decides on, so it is never cut.
fn ask(id: &'static str, reason: &'static str) -> AnyElement {
    let why = if reason.is_empty() { "No reason given".to_string() } else { format!("“{reason}”") };
    Band::sub_header(id)
        .tone(Tone::Agent)
        .child(v_flex().w_full().px_1().py_1().text_xs().child(div().font_weight(FontWeight::MEDIUM).child("RaviBot asks you to commit 6 changes")).child(div().child(why)))
        .into_any_element()
}

fn frame(id: &'static str, title: &'static str, width: f32, parts: Vec<AnyElement>, cx: &App) -> AnyElement {
    let body = v_flex().w_full().border_1().border_color(cx.theme().border).children(parts);
    v_flex().w(px(width)).child(SectionHeader::new(id, title)).child(body).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let column = |title_id: &'static str, title: &'static str, body: AnyElement| v_flex().flex_none().w(px(370.)).child(SectionHeader::new(title_id, title)).child(body);
    let narrow = 30. * f32::from(cx.theme().font_size);
    let tables = v_flex()
        .flex_none()
        .gap_3()
        .child(frame(
            "ar-t1",
            "Edited by an agent, not asked yet",
            900.,
            vec![edit_flow::strip("ar-wait", State::Waiting, TABLE, false, cx), waiting_calls(["ar-w1", "ar-w2"], cx), edit_flow::rows("ar-wait", WAITING, None, cx)],
            cx,
        ))
        .child(frame(
            "ar-t2",
            "It asks for the commit",
            900.,
            vec![
                edit_flow::strip("ar-asked", State::Asked, DIFF, false, cx),
                ask("ar-ask", "The two paid orders shipped on Friday, and the carrier's file has them at these totals"),
                waiting_calls(["ar-a1", "ar-a2"], cx),
                edit_flow::diff("ar-diff", false),
            ],
            cx,
        ))
        .child(frame(
            "ar-t3",
            "Rows marked, and many calls",
            900.,
            vec![
                calls(
                    cx,
                    vec![
                        AgentLine::new("ar-mark", EntryKind::Run, "RaviBot marked 2 rows", bot(), "15:33:00").reason("Their totals differ from the carrier's file"),
                        edit_call("ar-more", "RaviBot edited 12 cells", LONG).hairline(),
                        AgentLine::new("ar-earlier", EntryKind::Run, "3 earlier calls by RaviBot", bot(), "15:20:00").quiet().hairline(),
                    ],
                ),
            ],
            cx,
        ))
        .child(frame("ar-t4", "Narrow window", narrow, vec![waiting_calls(["ar-n1", "ar-n2"], cx)], cx))
        .child(frame("ar-t5", "It asks and gives no reason", 900., vec![ask("ar-ask-bare", "")], cx));
    // Top to bottom: the panel (and its code runs beside it), then the tab.
    v_flex()
        .id(AGENT_REASONS.root)
        .w_full()
        .p_3()
        .gap(rems(1.0667))
        .child(h_flex().w_full().gap_4().items_start().child(column("ar-p", "Agent panel", panel(cx))).child(column("ar-c", "Code runs", runs(cx))))
        .child(tables)
        .test_support()
        .into_any_element()
}
