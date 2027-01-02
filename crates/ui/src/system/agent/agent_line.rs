//! AgentLine: one entry of the Agent panel's list (board "agent-kinds").
//! Two lines at most. The first: the kind's glyph in the 1 rem column, what
//! happened, who did it (a bare mark), the time taken (no clock), the outcome as
//! an icon alone (its word opens on hover). The second, indented under the
//! words, only when there is more to say: the diffstat, the counts, how it
//! ended, and last the agent's reason for the call, in its own words and so in
//! quotes, muted and cut to the line (whole on hover). A call with none says
//! "No reason given". The selected (opened) row alone wraps the reason whole,
//! under the second line.
//!
//! The left edge says what the entry is about (KindMark); the right edge says
//! who and how long; the second line says how it ended. Nothing is said twice,
//! and a column of one icon (the agent's own, on every row of a panel that is
//! all about one agent) is no longer what the eye meets first.
//!
//! The live Agent panel draws its rows with this same component (the click,
//! hover and Stop handling wrap it in the workspace; `.trailing(..)` gives
//! Stop its place on the second line), so the board and the screen are one
//! code.
//!
//! Not here: what a click does, the selection and the remembered state (the
//! panel), the run's head (`AgentRun`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::system::{EntryKind, KindMark, MarkKind, StateMark, YouMark, tabular_figures};
use crate::{Accent, AppIcon};

/// Where a row sits in its transaction's line, read down the list (newest
/// first, so the top row is where the transaction ended).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailPart {
    /// The span's top row: its end dot (none while it is open) and the line
    /// running down.
    Top,
    /// A row in the middle: the line runs through.
    Middle,
    /// The span's bottom row: the line comes in and stops at its start dot
    /// (a ring while the transaction is open).
    Bottom,
    /// Where a list that reads oldest first (a code run's steps) opens the
    /// span: the start dot (a ring while open) and the line running down.
    Begin,
    /// Where such a list closes it: the line comes in and stops at the end
    /// dot (none while the transaction is open).
    Finish,
}

/// How the transaction ended, which is the line's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailTone {
    /// Still open, or committed (`Saved`): the write ochre.
    Open,
    Saved,
    RolledBack,
    Failed,
}

/// Where the line's centre sits: the centre of the kind marks' column (the
/// row's padding, 0.75 rem, plus half the 1 rem column). RAIL_MID is the
/// first line's centre from the row's top, RAIL_GAP the line's gap to a mark.
const RAIL_CENTRE: f32 = 1.25;
const RAIL_MID: f32 = 1.0;
const RAIL_GAP: f32 = 0.55;

/// Who did it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineWho {
    /// A registered agent, by name.
    Agent(SharedString),
    /// The user.
    You,
    /// Jnana itself (a presence line, a rollback it made).
    Jnana,
}

#[derive(IntoElement)]
pub struct AgentLine {
    id: SharedString,
    kind: EntryKind,
    what: SharedString,
    who: LineWho,
    time: SharedString,
    quiet: bool,
    run_time: Option<SharedString>,
    state: Option<(MarkKind, SharedString)>,
    also: Option<SharedString>,
    /// `Some("")`: a call that gave no reason.
    reason: Option<SharedString>,
    selected: bool,
    hairline: bool,
    write: bool,
    step: Option<u32>,
    diff: Option<(u32, u32)>,
    counts: Option<(u32, u32)>,
    failed: Option<u32>,
    deletes: bool,
    rail: Option<(RailPart, RailTone)>,
    trailing: Option<gpui_kit::AnyElement>,
}

impl AgentLine {
    pub fn new(id: impl Into<SharedString>, kind: EntryKind, what: impl Into<SharedString>, who: LineWho, time: impl Into<SharedString>) -> Self {
        Self { id: id.into(), kind, what: what.into(), who, time: time.into(), quiet: false, run_time: None, state: None, also: None, reason: None, selected: false, hairline: false, write: false, step: None, diff: None, counts: None, failed: None, deletes: false, rail: None, trailing: None }
    }

    /// A control for the right end of the second line (the live panel's
    /// Stop on a statement that runs long). It is the caller's content: the
    /// line only gives it a place, and a second line to stand on.
    pub fn trailing(mut self, control: impl IntoElement) -> Self {
        self.trailing = Some(control.into_any_element());
        self
    }

    /// This row's piece of its transaction's line, in the left gutter, as
    /// the terminal and the live panel draw it: the steps of one transaction
    /// share one line, thick on writes and thin on reads, a dot where it
    /// began and where it ended, a ring while it is open. Only for a span
    /// that joins several entries: a single autocommitted statement has none.
    pub fn rail(mut self, part: RailPart, tone: RailTone) -> Self {
        self.rail = Some((part, tone));
        self
    }

    /// The statement deletes rows: its run glyph turns red (see `KindMark`).
    pub fn deletes(mut self) -> Self {
        self.deletes = true;
        self
    }

    /// What a file run holds: "3 reads, 2 writes", the reads in the news
    /// tone and the writes in the write yellow, as the kind glyph is.
    pub fn counts(mut self, reads: u32, writes: u32) -> Self {
        self.counts = Some((reads, writes));
        self
    }

    /// How many of a file run's statements failed, appended to the counts
    /// in red: "3 reads, 2 writes, 1 failed". Only the number: the error
    /// itself belongs to the detail, not to this compact line.
    pub fn failed(mut self, n: u32) -> Self {
        self.failed = Some(n);
        self
    }

    /// What an edit changed, as a diffstat: "+2 −1", the added lines in
    /// green and the removed in red, as a code review shows it. Its words
    /// for assistive tech are "2 added, 1 removed".
    pub fn diff(mut self, added: u32, removed: u32) -> Self {
        self.diff = Some((added, removed));
        self
    }

    /// A step of a code run: no who mark is drawn (the run's head already
    /// says who) and no number either; the step keeps the row's own columns,
    /// so it lines up with the run's head, and its number is only announced.
    pub fn step(mut self, n: u32) -> Self {
        self.step = Some(n);
        self
    }

    /// It changes the database or a file: its kind glyph in the write ochre.
    pub fn writes(mut self) -> Self {
        self.write = true;
        self
    }

    /// A hairline above it: every entry but the first of a list.
    pub fn hairline(mut self) -> Self {
        self.hairline = true;
        self
    }

    /// A presence or a read: muted words, regular weight.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// "◷ 7 ms".
    pub fn run_time(mut self, run_time: impl Into<SharedString>) -> Self {
        self.run_time = Some(run_time.into());
        self
    }

    /// How it ended: the mark and its word.
    pub fn state(mut self, kind: MarkKind, word: impl Into<SharedString>) -> Self {
        self.state = Some((kind, word.into()));
        self
    }

    /// Why, after the outcome ("you chose Deny", "3 lines").
    pub fn also(mut self, also: impl Into<SharedString>) -> Self {
        self.also = Some(also.into());
        self
    }

    /// The reason the agent gave for this call; empty (or blank) says "No
    /// reason given", so its absence is seen. Not for the user's or Jnana's
    /// own rows, nor for a code run's step that shares the run's reason.
    pub fn reason(mut self, reason: impl Into<SharedString>) -> Self {
        let reason: SharedString = reason.into();
        self.reason = Some(if reason.trim().is_empty() { SharedString::default() } else { reason });
        self
    }

    pub fn selected(mut self) -> Self {
        self.selected = true;
        self
    }

}

impl RenderOnce for AgentLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id;
        let who: Option<gpui_kit::AnyElement> = match (&self.who, self.step) {
            (_, Some(_)) => None,
            // The agent is implied: its rows carry no mark, only the user's
            // (and Jnana's own) are marked.
            (LineWho::Agent(_), None) => None,
            // Small (0.875 rem): the size of every other mark on the line.
            (LineWho::You, None) => Some(YouMark::new(format!("{id}-who")).small().into_any_element()),
            (LineWho::Jnana, None) => Some(
                div()
                    .id(format!("{id}-who"))
                    .test_support()
                    .role(Role::Image)
                    .aria_label("Jnana")
                    .flex_none()
                    .child(Icon::new(AppIcon::Agent).small().text_color(theme.muted_foreground))
                    .into_any_element(),
            ),
        };
        let ink = if self.quiet { theme.muted_foreground } else { theme.foreground };
        let line1 = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .child({
                let mark = self.state.as_ref().map(|(mark, _)| *mark);
                let not_run = matches!(mark, Some(MarkKind::NotRun | MarkKind::Refused));
                // A COMMIT of a failed transaction rolls it back: it ran, and
                // committed nothing.
                let not_done = matches!(mark, Some(MarkKind::Failed | MarkKind::Waiting | MarkKind::Running)) || (self.kind == EntryKind::Commit && mark == Some(MarkKind::RolledBack));
                KindMark::new(format!("{id}-kind"), self.kind).write(self.write).deletes(self.deletes).not_run(not_run).not_done(not_done)
            })
            .child(
                div()
                    .id(format!("{id}-what"))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(ink)
                    .when(!self.quiet, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(self.what.clone()),
            )
            // Everything at the right edge is packed to the right, with no
            // reserved slots: whatever a row has (time taken, the user's
            // mark, the outcome) ends on the one right edge, so the last of
            // them stands on a single vertical line down the whole list.
            // The clock is not drawn (the list's order says when); the time
            // taken stands in its place, and the clock is still announced.
            .children(self.run_time.as_ref().map(|ms| {
                div().id(format!("{id}-ms")).test_support().role(Role::Label).aria_label(format!("took {ms}")).flex_none().text_xs().font_features(tabular_figures()).text_color(Accent::RunTime.color(cx)).child(ms.clone())
            }))
            .children(who)
            // The outcome's mark, icon only, last; its word
            // opens on hover (and is what is announced).
            .children(self.state.as_ref().map(|(kind, word)| {
                let tip = word.clone();
                div()
                    .id(format!("{id}-outcome"))
                    .test_support()
                    .role(Role::Image)
                    .aria_label(word.clone())
                    .flex_none()
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .child(StateMark::new(*kind).tight())
            }))
            // No outcome: a muted ◷ fills the place (drawn, never announced),
            // so the last column always holds an icon of the same size and
            // the right edge never ends on the letters "ms".
            .children(self.state.is_none().then(|| StateMark::new(MarkKind::Filler).tight()));
        let line1 = h_flex().id(format!("{id}-line")).test_support().role(Role::Group).aria_label(match self.step {
            Some(n) => format!("Step {n}, at {}", self.time),
            None => format!("at {}", self.time),
        }).w_full().min_w_0().child(line1);
        let trailing = self.trailing;
        // The selected row is the opened one: its reason wraps under the
        // second line instead of being cut on it.
        let opened = self.selected && self.reason.as_ref().is_some_and(|r| !r.is_empty());
        let has_reason = self.reason.is_some() && !opened;
        let reason = self.reason.map(|reason| {
            let line = div().id(format!("{id}-reason")).test_support().role(Role::Label).min_w_0().text_xs().text_color(theme.muted_foreground);
            if reason.is_empty() {
                return line.aria_label("No reason given").flex_1().truncate().child("No reason given").into_any_element();
            }
            let quoted: SharedString = format!("“{reason}”").into();
            let line = line.aria_label(format!("Reason: {reason}")).child(quoted);
            if opened {
                return line.w_full().pl(rems(1.25)).whitespace_normal().into_any_element();
            }
            line.flex_1()
                .truncate()
                .tooltip(move |window, cx| {
                    let whole = reason.clone();
                    gpui_kit::component::tooltip::Tooltip::element(move |_, _| div().max_w(rems(20.)).child(whole.clone())).build(window, cx)
                })
                .into_any_element()
        });
        let (mut on_line, under) = if opened { (None, reason) } else { (reason, None) };
        let line2 = (self.also.is_some() || self.diff.is_some() || self.counts.is_some() || has_reason || trailing.is_some()).then(|| {
            let indent = 1.25;
            let mut l = h_flex().id(format!("{id}-state")).test_support().w_full().min_w_0().pl(rems(indent)).items_center().gap_1().text_xs();
            if let Some((reads, writes)) = self.counts {
                let noun = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
                let (r, w) = (noun(reads, "read", "reads"), noun(writes, "write", "writes"));
                let failed = self.failed.filter(|n| *n > 0).map(|n| format!("{n} failed"));
                let label = match &failed {
                    Some(f) => format!("{r}, {w}, {f}"),
                    None => format!("{r}, {w}"),
                };
                let comma = || div().text_color(theme.muted_foreground).child(",");
                l = l.child(
                    h_flex()
                        .id(format!("{id}-counts"))
                        .test_support()
                        .role(Role::Label)
                        .aria_label(label)
                        .flex_none()
                        .font_features(tabular_figures())
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().text_color(theme.info).child(r))
                        .child(comma())
                        .child(div().w_1())
                        .child(div().text_color(theme.warning).child(w))
                        .children(failed.map(|f| {
                            h_flex()
                                .child(comma())
                                .child(div().w_1())
                                .child(div().text_color(theme.danger).child(f))
                        })),
                );
            }
            if let Some((added, removed)) = self.diff {
                l = l.child(
                    h_flex()
                        .id(format!("{id}-diff"))
                        .test_support()
                        .role(Role::Label)
                        .aria_label(format!("{added} added, {removed} removed"))
                        .flex_none()
                        .gap_1()
                        .font_features(tabular_figures())
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().text_color(theme.success).child(format!("+{added}")))
                        .child(div().text_color(theme.danger).child(format!("−{removed}"))),
                );
            }
            if let Some(also) = &self.also {
                // What happened keeps its words; the reason is cut first.
                let words = div().id(format!("{id}-also")).test_support().role(Role::Label).aria_label(also.clone());
                l = l.child(words.min_w_0().truncate().when(has_reason, |d| d.flex_none().max_w(rems(10.))).text_color(theme.muted_foreground).child(format!("· {also}")));
            }
            l = l.children(on_line.take());
            l.children(trailing.map(|t| div().when(has_reason, |d| d.flex_none()).when(!has_reason, |d| d.flex_1()).flex().justify_end().child(t)))
        });
        let rail = self.rail.map(|(part, tone)| {
            let full = match tone {
                RailTone::Open | RailTone::Saved => theme.warning,
                RailTone::Failed => theme.danger,
                RailTone::RolledBack => Accent::RolledBack.color(cx).opacity(0.7),
            };
            let (width, ink) = if self.write { (0.2, full) } else { (0.1, full.opacity(0.55)) };
            let open = tone == RailTone::Open;
            let word = match tone {
                RailTone::Open => "Transaction, open",
                RailTone::Saved => "Transaction, committed",
                RailTone::RolledBack => "Transaction, rolled back",
                RailTone::Failed => "Transaction, failed",
            };
            // The line runs down the kind marks' own column, behind them,
            // and stops short of each mark: the kind mark is the node, so
            // there are no dots and no gutter of its own. A line that
            // leaves the span at the top or bottom edge means it goes on
            // (the transaction is still open there).
            let above = || div().absolute().left(rems(0.3 - width / 2.0)).w(rems(width)).bg(ink).top_0().h(rems(RAIL_MID - RAIL_GAP));
            let below = || div().absolute().left(rems(0.3 - width / 2.0)).w(rems(width)).bg(ink).top(rems(RAIL_MID + RAIL_GAP)).bottom_0();
            let r = div()
                .id(format!("{id}-rail"))
                .test_support()
                .role(Role::Image)
                .aria_label(word)
                .absolute()
                .top_0()
                .left(rems(RAIL_CENTRE - 0.3))
                .bottom_0()
                .w(rems(0.6));
            match part {
                // The newest row: it ends the span (closed) or the line carries on up (open).
                RailPart::Top if open => r.child(above()).child(below()),
                RailPart::Top => r.child(below()),
                RailPart::Middle => r.child(above()).child(below()),
                RailPart::Bottom => r.child(above()),
                RailPart::Begin => r.child(below()),
                RailPart::Finish if open => r.child(above()).child(below()),
                RailPart::Finish => r.child(above()),
            }
        });
        div()
            .id(id.clone())
            .test_support()
            // Words in an element with no role are in no accessibility
            // tree: the row is a group named by what happened (said there
            // alone), and every part under it that says something has a role.
            .role(Role::Group)
            .aria_label(self.what.clone())
            .aria_selected(self.selected)
            .relative()
            .children(rail)
            .w_full()
            .px_3()
            .py_2()
            .when(self.hairline, |d| d.border_t_1().border_color(theme.border))
            .when(self.selected, |d| d.bg(theme.muted))
            .when(!self.selected, |d| {
                let hover = theme.muted.opacity(0.5);
                d.hover(move |s| s.bg(hover))
            })
            .child(v_flex().w_full().min_w_0().gap_0p5().child(line1).children(line2).children(under))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Role, TestAppContext};

    use super::*;
    use crate::system::harness;

    fn column() -> gpui_kit::AnyElement {
        v_flex()
            .child(AgentLine::new("a", EntryKind::RunFile, "Ran late_refunds.sql", LineWho::Agent("LedgerBot".into()), "15:18:02").state(MarkKind::Failed, "Failed").also("column does not exist"))
            .child(AgentLine::new("d", EntryKind::Commit, "Committed", LineWho::You, "15:18:05").state(MarkKind::Committed, "Committed"))
            .child(AgentLine::new("b", EntryKind::Run, "Find late refunds", LineWho::You, "15:18:09").run_time("12 ms"))
            .child(AgentLine::new("c", EntryKind::Read, "Read Terminal 2", LineWho::Jnana, "15:18:11").quiet())
            .into_any_element()
    }

    /// The kind sits left of the words, who and the time taken right of them,
    /// on one line; no clock is drawn.
    #[gpui_kit::test]
    fn kind_leads_and_who_and_the_time_taken_follow(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| column());
        harness::look(cx, window, |window, _| {
            let words = window.find("a-what").bounds();
            let kind = window.find("a-kind").bounds();
            let ms = window.find("b-ms").bounds();
            let b_who = window.find("b-who").bounds();
            let b_words = window.find("b-what").bounds();
            assert!(kind.right() <= words.left(), "the kind leads");
            assert!(b_words.right() <= b_who.left(), "the user's mark follows the words");
            assert!(ms.right() <= b_who.left(), "the time taken, where the clock was, then the user's mark");
            assert!(window.try_find("a-at").is_none() && window.try_find("b-at").is_none(), "no clock is drawn");
            assert_eq!(window.find("a-kind").label(), Some("Ran a file"));
            assert!(window.try_find("a-who").is_none(), "the agent is implied: no mark on its rows");
            assert_eq!(window.find("b-who").label(), Some("You"));
            assert_eq!(window.find("b-who").role(), Some(Role::Image));
            // Packed right, no reserved slots: the last thing on each row ends
            // on one right edge. A row with no outcome ends on the muted filler
            // mark (added in #148 so the edge never ends on "ms"), which follows
            // the user's mark, so the mark ends one filler before the edge.
            let (a_out, d_out) = (window.find("a-outcome").bounds(), window.find("d-outcome").bounds());
            assert_eq!(d_out.right(), window.find("b-line").bounds().right(), "an outcome and a no-outcome row's filler end on the same edge");
            assert!(b_who.right() < d_out.right(), "the user's mark of a row with no outcome is followed by the filler");
            assert_eq!(d_out.right(), a_out.right(), "outcomes end on the same edge");
            assert!(window.find("d-who").bounds().right() <= d_out.left(), "the user's mark sits just before the outcome");
            let rem = window.rem_size();
            assert!((b_who.size.width - rem * 0.875).abs() < gpui_kit::px(1.), "the user's mark is 0.875 rem wide, like the other marks");
        });
    }

    /// The reason is the second line, after how it ended; cut to one line,
    /// whole on the selected row; a call with none says so; a row that never
    /// had one to give (yours) draws nothing.
    #[gpui_kit::test]
    fn the_reason_is_the_second_line_and_its_absence_is_said(cx: &mut TestAppContext) {
        const LONG: &str = "The refunds total on the finance dashboard is off by the two orders that shipped on Friday, so compare them";
        let window = harness::mount(cx, |_, _| {
            let bot = || LineWho::Agent("RaviBot".into());
            v_flex()
                .child(AgentLine::new("short", EntryKind::Run, "Count refunds", bot(), "15:00:00").reason("To size the report"))
                .child(AgentLine::new("cut", EntryKind::Run, "Check totals", bot(), "15:00:01").reason(LONG))
                .child(AgentLine::new("open", EntryKind::Run, "Check totals", bot(), "15:00:02").reason(LONG).selected())
                .child(AgentLine::new("none", EntryKind::Catalog, "Looked up columns", bot(), "15:00:03").reason("  "))
                .child(AgentLine::new("no", EntryKind::Run, "Update refunds", bot(), "15:00:04").state(MarkKind::Refused, "Refused").also("read only").reason("To close them"))
                .child(AgentLine::new("you", EntryKind::Commit, "Committed", LineWho::You, "15:00:05"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (short, cut, open) = (window.find("short-reason"), window.find("cut-reason"), window.find("open-reason"));
            assert_eq!(short.label(), Some("Reason: To size the report"));
            assert_eq!(cut.label(), Some(format!("Reason: {LONG}").as_str()), "cut on screen, whole to assistive tech");
            assert!(short.bounds().top() >= window.find("short-what").bounds().bottom(), "what first, why under it");
            assert_eq!(cut.bounds().size.height, short.bounds().size.height, "cut to one line");
            assert!(open.bounds().size.height > short.bounds().size.height, "the selected row wraps it whole");
            assert_eq!(window.find("none-reason").label(), Some("No reason given"));
            let (why, line) = (window.find("no-reason").bounds(), window.find("no-state").bounds());
            assert!(why.top() >= line.top() && why.bottom() <= line.bottom() && why.left() > line.left(), "with how it ended, on one second line");
            assert!(window.try_find("you-reason").is_none() && window.try_find("you-state").is_none());
        });
    }

    /// A trailing control stands on the second line's right end, which it
    /// opens when there is nothing else to say.
    #[gpui_kit::test]
    fn a_trailing_control_opens_the_second_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            AgentLine::new("r", EntryKind::Run, "Slow", LineWho::You, "15:00:00").state(MarkKind::Running, "Running").trailing(div().id("r-stop").test_support().child("Stop")).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.find("r-stop").bounds().top() >= window.find("r-what").bounds().bottom(), "on the second line");
            assert!(window.find("r-stop").bounds().right() <= window.find("r").bounds().right());
        });
    }

    /// What assistive tech is given of a row: the labels of its elements that
    /// have a role (one without is in no accessibility tree). What happened,
    /// who did it, how it ended and why, each once.
    #[gpui_kit::test]
    fn every_part_of_a_row_is_in_the_accessibility_tree_once(cx: &mut TestAppContext) {
        const WHAT: &str = "Renamed the terminal “Terminal” to “Stuck orders”";
        let window = harness::mount(cx, |_, _| {
            AgentLine::new("r", EntryKind::Run, WHAT, LineWho::Jnana, "15:00:00")
                .state(MarkKind::Refused, "Refused")
                .also("read only")
                .reason("Say what it watches")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let mut nodes = vec![window.find("r")];
            nodes.extend(window.within("r").elements());
            let said: Vec<String> = nodes.iter().filter(|e| e.role().is_some()).filter_map(|e| e.label().map(str::to_string)).collect();
            for part in [WHAT, "Jnana", "Refused", "read only", "Reason: Say what it watches", "at 15:00:00"] {
                assert_eq!(said.iter().filter(|l| *l == part).count(), 1, "{part}: {said:?}");
            }
        });
    }

    /// An edit's subline is a diffstat: added in green, removed in red.
    #[gpui_kit::test]
    fn an_edit_shows_a_green_and_red_diffstat(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| AgentLine::new("e", EntryKind::EditFile, "Edited late_refunds.sql", LineWho::You, "15:00:00").diff(2, 1).writes().into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("e-diff").label(), Some("2 added, 1 removed"));
            assert!(window.try_find("e-state").is_some(), "the diffstat sits on the second line");
        });
    }

    /// The transaction's line runs down the kind marks' column and has no
    /// dots of its own: the marks are its nodes.
    #[gpui_kit::test]
    fn a_transaction_line_runs_through_the_kind_column_without_dots(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(AgentLine::new("t", EntryKind::Commit, "Committed", LineWho::You, "15:00:03").writes().rail(RailPart::Top, RailTone::Saved))
                .child(AgentLine::new("m", EntryKind::Run, "Fix", LineWho::You, "15:00:02").writes().rail(RailPart::Middle, RailTone::Saved))
                .child(AgentLine::new("b", EntryKind::Run, "Check", LineWho::You, "15:00:01").rail(RailPart::Bottom, RailTone::Saved))
                .child(AgentLine::new("o", EntryKind::Run, "Open", LineWho::You, "15:00:00").writes().rail(RailPart::Begin, RailTone::Open))
                .child(AgentLine::new("n", EntryKind::Run, "Autocommitted write", LineWho::You, "15:00:00").writes())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("t-rail").label(), Some("Transaction, committed"));
            for id in ["t-rail-end", "b-rail-start", "o-rail-start", "m-rail-start", "m-rail-end"] {
                assert!(window.try_find(id).is_none(), "no dot: {id}");
            }
            let kind = window.find("m-kind").bounds();
            let rail = window.find("m-rail").bounds();
            let centre = |b: gpui_kit::Bounds<gpui_kit::Pixels>| (b.left() + b.right()) / 2.0;
            assert!((centre(rail) - centre(kind)).abs() < gpui_kit::px(1.), "the line is on the kind marks' centre");
            // A single statement with its own autocommit has no line: a span
            // is only drawn where it joins several entries.
            assert!(window.try_find("n-rail").is_none());
        });
    }

    /// A file run says how many reads and writes it holds, on its subline.
    #[gpui_kit::test]
    fn a_file_run_counts_its_reads_and_writes(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(AgentLine::new("f", EntryKind::RunFile, "Ran late_refunds.sql", LineWho::You, "15:00:00").state(MarkKind::Failed, "Failed").counts(3, 2).failed(1))
                .child(AgentLine::new("g", EntryKind::RunFile, "Ran one.sql", LineWho::You, "15:00:01").counts(1, 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("f-counts").label(), Some("3 reads, 2 writes, 1 failed"));
            assert_eq!(window.find("g-counts").label(), Some("1 read, 1 write"), "singular at one");
            // The failed count says "failed" in words; the outcome is icon-only.
            assert_eq!(window.find("f-outcome").label(), Some("Failed"));
        });
    }

    /// The outcome is an icon at the end of the first line, after who and the
    /// time taken; its word is announced and opens on hover, never drawn.
    /// The reason goes on a second line; a plain read has none.
    #[gpui_kit::test]
    fn the_outcome_is_an_icon_ending_the_first_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| column());
        harness::look(cx, window, |window, _| {
            let words = window.find("a-what").bounds();
            let outcome = window.find("a-outcome").bounds();
            assert!(outcome.left() >= words.right() && outcome.top() < words.bottom(), "on the first line, after the words");
            assert!(window.try_find("b-outcome").is_none(), "no outcome, no icon");
            assert_eq!(window.find("a-outcome").label(), Some("Failed"));
            assert_eq!(window.find("d-outcome").label(), Some("Committed"), "named for assistive tech");
            assert!(window.try_find("state-mark-word").is_none(), "no state word is drawn");
            assert!(window.find("a-state").bounds().top() >= words.bottom(), "the reason is on the second line");
            assert!(window.try_find("d-state").is_none() && window.try_find("c-state").is_none(), "nothing to say, no second line");
        });
    }
}
