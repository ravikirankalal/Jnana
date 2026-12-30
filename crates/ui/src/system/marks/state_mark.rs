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
//! - Committed, Autocommitted and Read: one drawn tick (a path, not the
//!   character; the ✓✓ pair is gone). Yellow for a write (Committed's
//!   heavier, Autocommitted's light), muted for a read: the colour says what
//!   the statement was, the shape that it ended.
//! - Completed (a code run's own end, a connection made): the success icon
//!   (a tick in a circle), so success is never told by colour alone, and its
//!   circle keeps it from reading as half of ✓✓. Alone in the Agent
//!   panel (its word opens on hover); `.with_word()` in the terminal's
//!   margin, overlapping tighter so the word starts on the margin's line.
//! - A statement that ran with nothing to report (the run head's strip): a
//!   small muted dot.
//! - The rest: the margin's character in its colour.

use crate::system::{Spinner, Tone};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::{Accent, AppIcon};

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

/// The small drawings, one 16-unit box each, so every state mark stands at
/// the same size (see MARK): a ring, a dot, a cross, a turn back.
const RING: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5" fill="none" stroke="currentColor" stroke-width="1.8"/></svg>"#;
const DOT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="3" fill="currentColor"/></svg>"#;
const CROSS: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M4 4 12 12M12 4 4 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#;
const UNDO: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 3v4h4" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/><path d="M3.6 7A5 5 0 1 1 5 11.4" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/></svg>"#;

const CLOCK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.6" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M8 4.8V8l2.2 1.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;

/// Every state mark is drawn in a box this tall and wide: the size of the
/// kind marks' small icon beside it, so no mark looks bigger than another
/// whatever its state or kind.
const MARK: f32 = 0.875;

/// Which state a mark draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Running,
    Waiting,
    Uncommitted,
    InTransaction,
    Committed,
    Autocommitted,
    /// A read that ended: the same ✓✓ in muted ink (a write's is yellow).
    Read,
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
    /// No state to show: a muted ◷ stands in the mark's place so the last
    /// column of a list always holds an icon.
    Filler,
}

/// How a mark is drawn (for tests: what shape, in what ink).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkShape {
    Spinner(Hsla),
    Bars(Hsla),
    Ring(Hsla),
    Tick { color: Hsla, heavy: bool },
    Dot(Hsla),
    /// The success icon ([`AppIcon::Success`]): completed.
    Success(Hsla),
    /// ⊘, drawn: not run, refused.
    Slashed(Hsla),
    /// ◷, drawn: the filler of a row with no state.
    Clock(Hsla),
    /// ×, drawn: failed.
    Cross(Hsla),
    /// ↺, drawn: rolled back.
    Undo(Hsla),
}

impl MarkKind {
    /// Its shape and colour in the current theme.
    pub fn shape(self, cx: &App) -> MarkShape {
        let theme = cx.theme();
        match self {
            MarkKind::Running => MarkShape::Spinner(Accent::RunTime.color(cx)),
            MarkKind::Waiting => MarkShape::Bars(theme.warning),
            MarkKind::Uncommitted | MarkKind::InTransaction => MarkShape::Ring(theme.warning),
            // The same ✓✓ for every statement that ended, its colour saying
            // what it was: yellow for a write (the counts' own yellow), muted
            // for a read; Committed's second tick is the heavier one.
            MarkKind::Committed => MarkShape::Tick { color: theme.warning, heavy: true },
            MarkKind::Autocommitted => MarkShape::Tick { color: theme.warning, heavy: false },
            MarkKind::Read => MarkShape::Tick { color: theme.info, heavy: false },
            // The circled tick, not the bare one, which read as half of ✓✓.
            MarkKind::Completed => MarkShape::Success(theme.success),
            MarkKind::Failed => MarkShape::Cross(theme.danger),
            MarkKind::NotRun => MarkShape::Slashed(theme.muted_foreground),
            MarkKind::Refused => MarkShape::Slashed(theme.warning),
            MarkKind::RolledBack => MarkShape::Undo(Accent::RolledBack.color(cx)),
            MarkKind::Ran => MarkShape::Dot(theme.muted_foreground),
            MarkKind::Filler => MarkShape::Clock(theme.muted_foreground.opacity(0.6)),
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
            MarkKind::Read => "state-mark-read",
            MarkKind::Completed => "state-mark-completed",
            MarkKind::Failed => "state-mark-failed",
            MarkKind::NotRun => "state-mark-not-run",
            MarkKind::Refused => "state-mark-refused",
            MarkKind::RolledBack => "state-mark-rolled-back",
            MarkKind::Ran => "state-mark-ran",
            MarkKind::Filler => "state-mark-filler",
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
        // Every shape is drawn in one MARK-sized box, centred: the same
        // size for every state, and as tall as the kind marks beside it.
        let boxed = |inner: gpui_kit::AnyElement| div().flex_none().size(rems(MARK)).flex().items_center().justify_center().child(inner).into_any_element();
        let drawn = |data: &'static [u8], color: Hsla| Icon::empty().data(data).size(rems(MARK)).text_color(color).into_any_element();
        let mark = match shape {
            MarkShape::Spinner(_) => {
                let size = rems(MARK).to_pixels(window.rem_size());
                let spinner = Spinner::new().icon(RUNNING_ARC).with_size(Size::Size(size));
                let spinner = if self.quiet { spinner.tone(Tone::Muted) } else { spinner.accent(Accent::RunTime) };
                boxed(spinner.into_any_element())
            }
            MarkShape::Bars(color) => {
                let bar = || div().w(rems(0.156)).h(rems(0.5625)).bg(color);
                boxed(div().flex().gap(rems(0.1875)).child(bar()).child(bar()).into_any_element())
            }
            MarkShape::Ring(color) => boxed(drawn(RING, color)),
            // One drawn tick; the heavier one is Committed's.
            MarkShape::Tick { color, heavy } => boxed(drawn(if heavy { TICK_HEAVY } else { TICK }, color)),
            MarkShape::Dot(color) => boxed(drawn(DOT, color)),
            MarkShape::Success(color) => boxed(Icon::new(AppIcon::Success).size(rems(MARK)).text_color(color).into_any_element()),
            MarkShape::Slashed(color) => boxed(drawn(SLASHED, color)),
            MarkShape::Clock(color) => boxed(drawn(CLOCK, color)),
            MarkShape::Cross(color) => boxed(drawn(CROSS, color)),
            MarkShape::Undo(color) => boxed(drawn(UNDO, color)),
        };
        let ticks = matches!(shape, MarkShape::Tick { .. });
        let cell = div().id(self.kind.test_id()).test_support().flex_none().flex().items_center();
        let cell = if self.tight {
            cell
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
            assert_eq!(StateMark::new(MarkKind::Committed).look(cx), MarkShape::Tick { color: theme.warning, heavy: true });
            assert_eq!(StateMark::new(MarkKind::Autocommitted).look(cx), MarkShape::Tick { color: theme.warning, heavy: false });
            assert_eq!(StateMark::new(MarkKind::Read).look(cx), MarkShape::Tick { color: theme.info, heavy: false });
            assert_eq!(StateMark::new(MarkKind::Failed).look(cx), MarkShape::Cross(theme.danger));
            // Success is never a bare dot of colour; a plain run is.
            assert_eq!(StateMark::new(MarkKind::Completed).look(cx), MarkShape::Success(theme.success));
            assert_eq!(StateMark::new(MarkKind::Ran).look(cx), MarkShape::Dot(theme.muted_foreground));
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

    /// ST22: under Reduce motion the arc holds still (nothing is drawn again
    /// as time goes by); with motion it turns.
    #[gpui_kit::test]
    fn the_spinner_holds_still_under_reduce_motion(cx: &mut TestAppContext) {
        let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = drawn.clone();
        let window = harness::mount(cx, move |_, _| {
            count.set(count.get() + 1);
            gpui_kit::div().child(StateMark::new(MarkKind::Running)).into_any_element()
        });
        let drawn_again = |cx: &mut TestAppContext| {
            harness::look(cx, window, |_, _| {});
            // A frame asked for before the setting changed is over.
            cx.executor().advance_clock(std::time::Duration::from_millis(200));
            cx.run_until_parked();
            let before = drawn.get();
            cx.executor().advance_clock(std::time::Duration::from_millis(200));
            cx.run_until_parked();
            drawn.get() - before
        };
        cx.update(|cx| cx.set_reduce_motion(true));
        assert_eq!(drawn_again(cx), 0, "still");
        cx.update(|cx| cx.set_reduce_motion(false));
        assert!(drawn_again(cx) > 0, "it turns");
        cx.update(|cx| cx.set_reduce_motion(true));
    }
}
