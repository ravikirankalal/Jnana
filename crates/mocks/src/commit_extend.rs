//! The Commit bar once every edit waits for COMMIT (board `commit-extend`):
//! the automatic rollback stays, and the bar gets one control that starts its
//! countdown again.
//!
//! Design: no new colour or type. The one idea is that time and its control
//! sit together, apart from Commit and Roll back, so reaching for more time
//! never lands on the button that drops the edits.
//!
//! Not here: the bar (`jnana_ui::system::CommitBar`), the countdown and what
//! restarts it (`jnana-db`'s session), the Activity row's look
//! (`ActivityRunRow`).

use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{ActivityRunRow, Caption, CommitBar, RollbackClock, SectionHeader, TxnEnding};

use crate::{Board, EntryPoint};

pub const COMMIT_EXTEND: Board = Board {
    id: "commit-extend",
    phase: "29",
    title: "Commit bar: keep the transaction open a while longer",
    note: "Every edit now waits for COMMIT, so the bar shows on every connection. Jnana still rolls back a transaction left idle. \"Keep open 5 min\" starts that countdown again at the connection's full Auto-rollback time, as running a statement does: any number of times, never adding up. It sits beside the time, away from Roll back, which no longer carries the time in its label. \
           The words give the whole time from the press, not \"5 more\". In the last minute the time turns rose; the control looks the same throughout. The terminal's margin shows both the whole time a transaction is open. Commit stays the one filled button. A failed transaction has no such control. With Auto-rollback off there is no time and no control. A press that comes after the rollback does nothing, and the rollback's own record shows. Only you can press it: agents have no tool for it.",
    entry_points: &[
        EntryPoint { place: "\"Keep open 5 min\" on the query tab's Commit strip", opens: "the countdown starts again at 5:00", new: true },
        EntryPoint { place: "the same on the terminal's Commit card, while an agent waits on your transaction", opens: "the countdown starts again at 5:00", new: true },
        EntryPoint { place: "the same under the terminal margin's countdown, the whole time a transaction is open", opens: "the countdown starts again at 5:00", new: true },
        EntryPoint { place: "running any statement in the transaction (yours or an agent's)", opens: "the same restart, as today", new: false },
        EntryPoint { place: "palette, shortcuts", opens: "nothing: none for Commit or Roll back today, so none for this", new: false },
    ],
    size: (900., 1200.),
    root: "commit-extend",
    render,
};

const FIVE: Duration = Duration::from_secs(5 * 60);
const BODY: &str = "UPDATE changed 42 rows in shop.";

/// The query tab's strip with `secs` left.
fn strip(id: &'static str, secs: Option<u64>) -> CommitBar {
    CommitBar::new(id, "Not committed yet: only you can see this.", BODY)
        .left(secs.map(Duration::from_secs))
        .keeps(FIVE, |_, _, _| {})
        .on_roll_back(|_, _, _| {})
        .on_commit(|_, _, _| {})
}

/// The terminal's card while an agent's write waits on your transaction.
fn card(id: &'static str, secs: u64) -> CommitBar {
    CommitBar::new(id, "Open transaction · 1 write · 42 rows · uncommitted in shop", "Its write is asked once this transaction ends (or just runs, if you always allow it).")
        .prompt()
        .waiting("Claude", "Claude is waiting for your Commit or Roll back · Hold late orders")
        .left(Some(Duration::from_secs(secs)))
        .keeps(FIVE, |_, _, _| {})
        .on_roll_back(|_, _, _| {})
        .on_commit(|_, _, _| {})
}

/// The terminal margin of a transaction with no card: yours, or an agent's own.
fn margin(id: &'static str, secs: u64) -> impl IntoElement {
    v_flex()
        .w(rems(11.))
        .items_end()
        .child(Caption::new(format!("{id}-count"), "1 write · 42 rows"))
        .child(RollbackClock::new(id, Duration::from_secs(secs)).margin().if_left_open().keeps(FIVE, |_, _, _| {}))
}

fn inset(child: impl IntoElement) -> impl IntoElement {
    div().w_full().px_4().py_2().child(child)
}

fn render(_: &mut Window, _: &mut App) -> AnyElement {
    let ended = ActivityRunRow::transaction(0, TxnEnding::RolledBack, "Rolled back: left open too long. Nothing was committed.")
        .sentence("Its write (42 rows) is undone.")
        .time("18:47");
    v_flex()
        .id(COMMIT_EXTEND.root)
        .w_full()
        .pb(rems(1.))
        .child(SectionHeader::new("ce-s1", "Plenty of time"))
        .child(strip("ce-plenty", Some(252)))
        .child(SectionHeader::new("ce-s2", "Last minute"))
        .child(strip("ce-last", Some(42)))
        .child(SectionHeader::new("ce-s3", "Just extended"))
        .child(strip("ce-kept", Some(300)))
        .child(SectionHeader::new("ce-s4", "Rolled back automatically").meta("the bar is gone; Activity"))
        .child(ended)
        .child(SectionHeader::new("ce-s5", "Rolled back automatically").meta("the terminal's line"))
        .child(inset(Caption::new("ce-term-ended", "Rolled back automatically · left open 5 minutes · 1 row change undone · 18:47")))
        .child(SectionHeader::new("ce-s6", "An agent waits on your transaction").meta("query tab"))
        .child(
            CommitBar::new("ce-agent-strip", "Claude is waiting for your Commit or Roll back · Hold late orders", "")
                .left(Some(Duration::from_secs(252)))
                .keeps(FIVE, |_, _, _| {})
                .on_roll_back(|_, _, _| {})
                .on_commit(|_, _, _| {}),
        )
        .child(SectionHeader::new("ce-s7", "An agent waits on your transaction").meta("terminal, last minute"))
        .child(inset(card("ce-card", 42)))
        .child(SectionHeader::new("ce-s8", "No card: your own, or an agent's own").meta("terminal margin, last minute"))
        .child(inset(margin("ce-margin", 42)))
        .child(SectionHeader::new("ce-s9", "Just extended").meta("the margin's countdown starts again"))
        .child(inset(margin("ce-margin-kept", 300)))
        .child(SectionHeader::new("ce-s10", "Narrow pane"))
        .child(h_flex().items_start().gap_4().px_4().child(div().w(rems(22.)).child(strip("ce-narrow", Some(252)).narrow(true))).child(div().w(rems(26.)).child(card("ce-narrow-card", 252).narrow(true))))
        .child(SectionHeader::new("ce-s11", "Auto-rollback off").meta("no time, nothing to keep"))
        .child(strip("ce-off", None))
        .test_support()
        .into_any_element()
}
