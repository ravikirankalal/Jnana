//! StateMark: a statement's state as one small mark, the same in the
//! terminal's margin, its prompt, its tab, the status bar and the Agent
//! panel (canvases "Jnana phase 18: terminal form" ER5/ER6 and "Jnana
//! phase 20: agent activity" ST17–ST22). The one place that maps a state
//! to its shape and colour: callers say which state, never how it looks.
//!
//! - Running: a 10 px ring, a faint track and a steel-blue quarter arc, one
//!   turn per 800 ms, ease-in-out (the kit Spinner's speed and easing). It
//!   holds still under Reduce motion; the ticking time beside it says it
//!   is live.
//! - Waiting for you: two still ochre bars (paused, for you), never a ring,
//!   so it never reads as Uncommitted's ○ or the spinner.
//! - Uncommitted and In transaction: the ochre ○.
//! - Committed and Autocommitted: the ✓✓ pair, two drawn ticks (paths, not
//!   the character). Autocommitted both green, light; Committed green then
//!   a heavier primary-blue tick (shape and weight differ, not colour alone).
//! - Completed (a code run's own end, a connection made): a green dot, never
//!   a lone tick, which read as half of ✓✓. Alone in the Agent
//!   panel (its word opens on hover); `.with_word()` in the terminal's
//!   margin, overlapping tighter so the word starts on the margin's line.
//! - A statement that ran with nothing to report (the run head's strip): a
//!   small muted dot.
//! - The rest: the margin's character in its colour.

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::Accent;

/// Tabular figures, for a clock that ticks (its width never jitters).
pub fn tabular_figures() -> gpui_kit::FontFeatures {
    gpui_kit::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// The faint track and the quarter arc, one drawing: the spinner turns it.
const RUNNING_ARC: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.8" fill="none" stroke="currentColor" stroke-opacity="0.25" stroke-width="2.4"/><path d="M8 1.2a6.8 6.8 0 0 1 6.8 6.8" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"/></svg>"#;

/// One tick, drawn as a path (not the ✓ character, so it never depends on
/// the font having it): the commits are two of these, overlapped.
const TICK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.5 8.6 6.2 12.2 13.5 4.2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
/// The heavier tick: Committed's second one.
const TICK_HEAVY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.5 8.6 6.2 12.2 13.5 4.2" fill="none" stroke="currentColor" stroke-width="2.9" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;

/// ⊘ as a drawing (a ring with a slash), so its size is ours and not the
/// font's: it stands as tall as the other marks.
const SLASHED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M3.8 12.2 12.2 3.8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg>"#;

/// Which state a mark draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Running,
    Waiting,
    Uncommitted,
    InTransaction,
    Committed,
    Autocommitted,
    /// ✓ green: a code run's own end.
    Completed,
    Failed,
    /// ⊘ muted: not run, cancelled, stopped, ended.
    NotRun,
    /// ⊘ ochre.
    Refused,
    /// ↺ rose.
    RolledBack,
    /// A statement that ran with nothing to report: a small muted dot.
    Ran,
}

/// How a mark is drawn (for tests: what shape, in what ink).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkShape {
    Spinner(Hsla),
    Bars(Hsla),
    Ring(Hsla),
    Ticks { first: Hsla, second: Hsla, heavy: bool },
    Dot(Hsla),
    /// ⊘, drawn: not run, refused.
    Slashed(Hsla),
    Glyph(&'static str, Hsla),
}

impl MarkKind {
    /// Its shape and colour in the current theme.
    pub fn shape(self, cx: &App) -> MarkShape {
        let theme = cx.theme();
        match self {
            MarkKind::Running => MarkShape::Spinner(Accent::RunTime.color(cx)),
            MarkKind::Waiting => MarkShape::Bars(theme.warning),
            MarkKind::Uncommitted | MarkKind::InTransaction => MarkShape::Ring(theme.warning),
            MarkKind::Committed => MarkShape::Ticks { first: theme.success, second: theme.primary, heavy: true },
            MarkKind::Autocommitted => MarkShape::Ticks { first: theme.success, second: theme.success, heavy: false },
            // A green dot, not a tick: a single ✓ read as half of ✓✓.
            MarkKind::Completed => MarkShape::Dot(theme.success),
            MarkKind::Failed => MarkShape::Glyph("×", theme.danger),
            MarkKind::NotRun => MarkShape::Slashed(theme.muted_foreground),
            MarkKind::Refused => MarkShape::Slashed(theme.warning),
            MarkKind::RolledBack => MarkShape::Glyph("↺", Accent::RolledBack.color(cx)),
            MarkKind::Ran => MarkShape::Dot(theme.muted_foreground),
        }
    }

    /// Its test id: `state-mark-running`, `state-mark-waiting`, …
    pub fn test_id(self) -> &'static str {
        match self {
            MarkKind::Running => "state-mark-running",
            MarkKind::Waiting => "state-mark-waiting",
            MarkKind::Uncommitted => "state-mark-uncommitted",
            MarkKind::InTransaction => "state-mark-in-transaction",
            MarkKind::Committed => "state-mark-committed",
            MarkKind::Autocommitted => "state-mark-autocommitted",
            MarkKind::Completed => "state-mark-completed",
            MarkKind::Failed => "state-mark-failed",
            MarkKind::NotRun => "state-mark-not-run",
            MarkKind::Refused => "state-mark-refused",
            MarkKind::RolledBack => "state-mark-rolled-back",
            MarkKind::Ran => "state-mark-ran",
        }
    }
}

/// A state's mark, in the margin's icon column (a fixed 1 rem cell, so the
/// words after it start on one line), or tight (`.tight()`: the strip's
/// icons, the tab's mark).
#[derive(IntoElement)]
pub struct StateMark {
    kind: MarkKind,
    tight: bool,
    quiet: bool,
    word: Option<(SharedString, Hsla)>,
}

impl StateMark {
    pub fn new(kind: MarkKind) -> Self {
        Self { kind, tight: false, quiet: false, word: None }
    }

    /// The mark and its word after it, always shown (a surface that names
    /// its states, as the terminal's margin does; the Agent panel's rows
    /// keep the commits icon-only and open the word on hover instead). The
    /// word's ink is the surface's: one map draws the mark either way.
    pub fn with_word(mut self, word: impl Into<SharedString>, ink: Hsla) -> Self {
        self.word = Some((word.into(), ink));
        self
    }

    /// Only as wide as it draws (no icon column).
    pub fn tight(mut self) -> Self {
        self.tight = true;
        self
    }

    /// The spinner in muted ink (a tab's mark, where it isn't the news).
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// What it draws.
    pub fn look(&self, cx: &App) -> MarkShape {
        match self.kind.shape(cx) {
            MarkShape::Spinner(_) if self.quiet => MarkShape::Spinner(cx.theme().muted_foreground),
            s => s,
        }
    }
}

impl RenderOnce for StateMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shape = self.look(cx);
        // With its word (the terminal's margin, phase 18 ER5/ER6): the pair
        // overlaps tighter and fills the icon cell, so its word starts on
        // the margin's one word line; Committed's blue tick sits half a
        // pixel further out (in the panel, 2 px: there it stands alone).
        let worded = self.word.is_some();
        let mark = match shape {
            MarkShape::Spinner(color) => {
                // 10 px on the 16 px base.
                let size = rems(0.625).to_pixels(window.rem_size());
                div().flex_none().child(Spinner::new().icon(Icon::empty().data(RUNNING_ARC)).color(color).with_size(Size::Size(size))).into_any_element()
            }
            MarkShape::Bars(color) => {
                let bar = || div().w(rems(0.156)).h(rems(0.5625)).bg(color);
                div().flex_none().flex().gap(rems(0.1875)).child(bar()).child(bar()).into_any_element()
            }
            MarkShape::Ring(color) => div().flex_none().size(rems(0.4667)).rounded_full().border_1().border_color(color).into_any_element(),
            MarkShape::Ticks { first, second, heavy } => {
                // Two drawn ticks, the second 0.4 rem to the right of the
                // first's start; the heavier one is Committed's.
                let tick = |data: &'static [u8], color: Hsla| Icon::empty().data(data).size(rems(0.8125)).text_color(color);
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .when(!worded, |d| d.px(rems(0.125)))
                    .child(tick(TICK, first))
                    .child(div().ml(rems(-0.4)).child(tick(if heavy { TICK_HEAVY } else { TICK }, second)))
                    .into_any_element()
            }
            MarkShape::Dot(color) => div().flex_none().mx(rems(0.25)).size(rems(0.25)).rounded_full().bg(color).into_any_element(),
            MarkShape::Slashed(color) => div().flex_none().child(Icon::empty().data(SLASHED).size(rems(0.75)).text_color(color)).into_any_element(),
            MarkShape::Glyph(ch, color) => div().flex_none().text_color(color).font_weight(FontWeight::SEMIBOLD).child(ch).into_any_element(),
        };
        let ticks = matches!(shape, MarkShape::Ticks { .. });
        let cell = div().id(self.kind.test_id()).test_support().flex_none().flex().items_center();
        let cell = if self.tight || (ticks && !worded) {
            cell
        } else if ticks {
            // The pair fills the icon cell from its start.
            cell.w(rems(1.0))
        } else {
            cell.w(rems(1.0)).justify_center()
        };
        let cell = cell.child(mark);
        match self.word {
            None => cell.into_any_element(),
            Some((word, ink)) => div()
                .flex_none()
                .flex()
                .items_center()
                .gap(rems(0.4))
                .child(cell)
                .child(div().id("state-mark-word").test_support().flex_none().text_color(ink).when(ticks, |d| d.font_weight(FontWeight::MEDIUM)).aria_label(word.clone()).child(word))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    /// ST22 / ER5: one spinner, steel blue; Waiting is two bars, never a
    /// ring; Uncommitted keeps its ○; the commits are the ✓✓ pair.
    #[gpui_kit::test]
    fn each_state_has_its_one_shape(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let theme = cx.theme().clone();
            assert_eq!(StateMark::new(MarkKind::Running).look(cx), MarkShape::Spinner(Accent::RunTime.color(cx)));
            assert_eq!(StateMark::new(MarkKind::Running).quiet().look(cx), MarkShape::Spinner(theme.muted_foreground));
            assert_eq!(StateMark::new(MarkKind::Waiting).look(cx), MarkShape::Bars(theme.warning));
            assert_eq!(StateMark::new(MarkKind::Uncommitted).look(cx), MarkShape::Ring(theme.warning));
            assert_eq!(StateMark::new(MarkKind::Committed).look(cx), MarkShape::Ticks { first: theme.success, second: theme.primary, heavy: true });
            assert_eq!(StateMark::new(MarkKind::Autocommitted).look(cx), MarkShape::Ticks { first: theme.success, second: theme.success, heavy: false });
            assert_eq!(StateMark::new(MarkKind::Failed).look(cx), MarkShape::Glyph("×", theme.danger));
        });
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(StateMark::new(MarkKind::Running))
                .child(StateMark::new(MarkKind::Waiting))
                .child(StateMark::new(MarkKind::Committed).tight())
                .child(StateMark::new(MarkKind::Ran).tight())
                .into_any_element()
        });
        harness::look(cx, window, |_, _| {});
    }

    /// ST22: under Reduce motion the arc holds still (no frame is asked
    /// for); with motion it turns.
    #[gpui_kit::test]
    fn the_spinner_holds_still_under_reduce_motion(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| gpui_kit::div().child(StateMark::new(MarkKind::Running)).into_any_element());
        cx.update(|cx| cx.set_reduce_motion(true));
        harness::look(cx, window, |_, _| {});
        let frames = cx.update(|cx| window.update(cx, |_, window, cx| window.simulate_next_frame(cx))).expect("open");
        assert_eq!(frames, 0, "still: no frames");
        cx.update(|cx| cx.set_reduce_motion(false));
        harness::look(cx, window, |_, _| {});
        let frames = cx.update(|cx| window.update(cx, |_, window, cx| window.simulate_next_frame(cx))).expect("open");
        assert!(frames > 0, "it turns");
        cx.update(|cx| cx.set_reduce_motion(true));
    }
}
