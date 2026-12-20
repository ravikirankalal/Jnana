//! AgentLine: one entry of the Agent panel's list (board "agent-kinds").
//! Two lines at most. The first: the kind's glyph in the 1 rem column, what
//! happened, who did it (a bare mark), the time taken (no clock). The second,
//! indented under the words: the outcome's mark and word, and why.
//!
//! The left edge says what the entry is about (KindMark); the right edge says
//! who and how long; the second line says how it ended. Nothing is said twice,
//! and a column of one icon (the agent's own, on every row of a panel that is
//! all about one agent) is no longer what the eye meets first.
//!
//! The live panel draws its rows in the workspace, with the transaction line
//! and the hover and click handlers; this is the same look, static, for the
//! board.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::system::{AgentMark, EntryKind, KindMark, MarkKind, MarkShape, StateMark, YouMark, tabular_figures};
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
    /// Still open, or saved (committed): the write ochre.
    Open,
    Saved,
    RolledBack,
    Failed,
}

/// Where the line's centre sits in the row's left gutter, and the start
/// dot's centre from the row's top (level with the first line).
const RAIL_CENTRE: f32 = 0.2667;
const RAIL_MID: f32 = 1.0;
const RAIL_DOT: f32 = 0.4;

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
    selected: bool,
    hairline: bool,
    write: bool,
    step: Option<u32>,
    diff: Option<(u32, u32)>,
    counts: Option<(u32, u32)>,
    failed: Option<u32>,
    deletes: bool,
    rail: Option<(RailPart, RailTone)>,
}

impl AgentLine {
    pub fn new(id: impl Into<SharedString>, kind: EntryKind, what: impl Into<SharedString>, who: LineWho, time: impl Into<SharedString>) -> Self {
        Self { id: id.into(), kind, what: what.into(), who, time: time.into(), quiet: false, run_time: None, state: None, also: None, selected: false, hairline: false, write: false, step: None, diff: None, counts: None, failed: None, deletes: false, rail: None }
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

    /// What a file run holds: "3 reads, 2 writes", the reads in the read
    /// blue and the writes in the write yellow, as the kind glyph is.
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

    /// A step of a code run: its number leads the row and no who mark is
    /// drawn (the run's head already says who), as the panel's steps are
    /// numbered from their run today.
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

    pub fn selected(mut self) -> Self {
        self.selected = true;
        self
    }

    /// The word's ink: the mark's own (a transaction still open is quiet).
    fn word_ink(kind: MarkKind, cx: &App) -> gpui_kit::Hsla {
        if kind == MarkKind::InTransaction {
            return cx.theme().muted_foreground;
        }
        match kind.shape(cx) {
            MarkShape::Spinner(c) | MarkShape::Bars(c) | MarkShape::Ring(c) | MarkShape::Dot(c) | MarkShape::Glyph(_, c) => c,
            MarkShape::Ticks { first, .. } => first,
        }
    }
}

impl RenderOnce for AgentLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id;
        let who: Option<gpui_kit::AnyElement> = match (&self.who, self.step) {
            (_, Some(_)) => None,
            (LineWho::Agent(name), None) => Some(AgentMark::new(format!("{id}-who"), name.clone()).xsmall().into_any_element()),
            (LineWho::You, None) => Some(YouMark::new(format!("{id}-who")).xsmall().into_any_element()),
            (LineWho::Jnana, None) => Some(Icon::new(AppIcon::Agent).xsmall().text_color(theme.muted_foreground).into_any_element()),
        };
        let number = self.step.map(|n| div().id(format!("{id}-n")).test_support().aria_label(format!("Step {n}")).flex_none().w(rems(1.0)).text_xs().text_color(theme.muted_foreground).child(n.to_string()));
        let ink = if self.quiet { theme.muted_foreground } else { theme.foreground };
        let line1 = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .children(number)
            .child(KindMark::new(format!("{id}-kind"), self.kind).write(self.write).deletes(self.deletes).not_run(matches!(self.state, Some((MarkKind::NotRun | MarkKind::Refused, _)))))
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
            .children(who)
            // The clock is not drawn (the list's order says when); the time
            // taken stands in its place, and the clock is still announced.
            .children(self.run_time.as_ref().map(|ms| {
                div().id(format!("{id}-ms")).test_support().aria_label(format!("took {ms}")).flex_none().text_xs().font_features(tabular_figures()).text_color(Accent::RunTime.color(cx)).child(format!("◷ {ms}"))
            }));
        let line1 = h_flex().id(format!("{id}-line")).test_support().aria_label(format!("at {}", self.time)).w_full().min_w_0().child(line1);
        let line2 = (self.state.is_some() || self.also.is_some() || self.diff.is_some() || self.counts.is_some()).then(|| {
            let indent = if self.step.is_some() { 2.5 } else { 1.25 };
            let mut l = h_flex().id(format!("{id}-state")).test_support().w_full().min_w_0().pl(rems(indent)).items_center().gap_1().text_xs();
            // "1 failed" in the counts says it already: a run that counts its
            // failures does not say "Failed" a second time.
            let counted_failure = self.counts.is_some() && self.failed.is_some_and(|n| n > 0);
            if let Some((kind, word)) = self.state.as_ref().filter(|(k, _)| !(counted_failure && *k == MarkKind::Failed)) {
                // The commits alone are icon-only (✓✓; the word opens on hover
                // in the live panel), as the panel draws them today.
                let mark = if matches!(kind, MarkKind::Committed | MarkKind::Autocommitted) {
                    StateMark::new(*kind)
                } else {
                    StateMark::new(*kind).with_word(word.clone(), Self::word_ink(*kind, cx))
                };
                l = l.child(div().id(format!("{id}-outcome")).test_support().aria_label(word.clone()).flex_none().child(mark));
            }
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
                l = l.child(div().min_w_0().truncate().text_color(theme.muted_foreground).child(format!("· {also}")));
            }
            l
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
                RailTone::Saved => "Transaction, saved",
                RailTone::RolledBack => "Transaction, rolled back",
                RailTone::Failed => "Transaction, failed",
            };
            let line = |top: Option<f32>, bottom: Option<f32>| {
                let mut d = div().absolute().left(rems(RAIL_CENTRE - width / 2.0)).w(rems(width)).bg(ink);
                d = match top {
                    Some(t) => d.top(rems(t)),
                    None => d.top_0(),
                };
                match bottom {
                    Some(b) => d.bottom(rems(b)),
                    None => d.bottom_0(),
                }
            };
            let dot = |name: &str, at: f32, ring: bool| {
                let d = div().id(format!("{id}-rail-{name}")).test_support().absolute().left(rems(RAIL_CENTRE - RAIL_DOT / 2.0)).top(rems(at - RAIL_DOT / 2.0)).size(rems(RAIL_DOT)).rounded_full();
                if ring { d.border_2().border_color(full) } else { d.bg(full) }
            };
            let mut r = div().id(format!("{id}-rail")).test_support().aria_label(word).absolute().top_0().left_0().bottom_0().w(rems(0.6));
            match part {
                RailPart::Top => {
                    r = r.child(line(Some(if open { 0.0 } else { RAIL_MID }), None));
                    if !open {
                        r = r.child(dot("end", RAIL_MID, false));
                    }
                }
                RailPart::Middle => r = r.child(line(None, None)),
                RailPart::Bottom => r = r.child(line(None, None).h(rems(RAIL_MID))).child(dot("start", RAIL_MID, open)),
                RailPart::Begin => r = r.child(line(Some(RAIL_MID), None)).child(dot("start", RAIL_MID, open)),
                RailPart::Finish => {
                    r = r.child(line(None, None).h(rems(RAIL_MID)));
                    if !open {
                        r = r.child(dot("end", RAIL_MID, false));
                    }
                }
            }
            r
        });
        div()
            .id(id.clone())
            .test_support()
            .aria_label(self.what.clone())
            .aria_selected(self.selected)
            .relative()
            .children(rail)
            .w_full()
            .px_3()
            .py_2()
            .when(self.hairline, |d| d.border_t_1().border_color(theme.border))
            .when(self.selected, |d| d.bg(theme.muted))
            .child(v_flex().w_full().min_w_0().gap_0p5().child(line1).children(line2))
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
            let who = window.find("a-who").bounds();
            let ms = window.find("b-ms").bounds();
            let b_who = window.find("b-who").bounds();
            assert!(kind.right() <= words.left(), "the kind leads");
            assert!(words.right() <= who.left(), "who after the words");
            assert!(b_who.right() <= ms.left(), "the time taken follows who, where the clock was");
            assert!(window.try_find("a-at").is_none() && window.try_find("b-at").is_none(), "no clock is drawn");
            assert_eq!(window.find("a-kind").label(), Some("Ran a file"));
            assert_eq!(window.find("a-who").label(), Some("LedgerBot"));
            assert_eq!(window.find("b-who").label(), Some("You"));
            assert_eq!(window.find("a-who").role(), Some(Role::Image));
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

    /// The transaction's line is drawn in the left gutter: a span has its
    /// end dot on top and its start dot at the bottom (a ring while open),
    /// and a write that is its own has both.
    #[gpui_kit::test]
    fn a_transaction_line_has_its_dots(cx: &mut TestAppContext) {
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
            assert_eq!(window.find("t-rail").label(), Some("Transaction, saved"));
            for id in ["t-rail-end", "b-rail-start", "o-rail-start"] {
                assert!(window.try_find(id).is_some(), "{id}");
            }
            assert!(window.try_find("m-rail-start").is_none() && window.try_find("m-rail-end").is_none());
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
            // The failed count says "failed"; the outcome mark does not repeat it.
            assert!(window.try_find("f-outcome").is_none());
        });
    }

    /// The outcome and the run time are on their own line under the words,
    /// indented to where the words start; a plain read has no second line.
    #[gpui_kit::test]
    fn the_outcome_sits_under_the_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| column());
        harness::look(cx, window, |window, _| {
            let words = window.find("a-what").bounds();
            let state = window.find("a-state").bounds();
            assert!(state.top() >= words.bottom(), "second line");
            assert!(state.left() <= words.left(), "its row starts at the column; its content is indented by the kind's column");
            assert_eq!(window.find("a-outcome").label(), Some("Failed"));
            assert_eq!(window.find("d-outcome").label(), Some("Committed"), "a commit is its ✓✓ alone, named for assistive tech");
            assert!(window.try_find("state-mark-word").is_some(), "the failure draws its word; a commit does not (one word in this list)");
            assert!(window.try_find("c-state").is_none(), "no outcome, no second line");
        });
    }
}
