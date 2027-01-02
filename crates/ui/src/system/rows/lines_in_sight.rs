//! Which runs of a very long statement's lines are in sight, so that a frame
//! builds those and holds the others' places at the height each had.
//!
//! Not here: how the lines are drawn (`log_parts`), nor which whole blocks of
//! a log are out of view (`long_log`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{AnyElement, App, ElementId, EntityId, IntoElement as _, ParentElement as _, Pixels, ScrollHandle, SharedString, Styled as _, div};

use crate::system::{spacer, sql_type};

/// Lines are kept or skipped this many together.
const RUN: usize = 50;
/// A statement shorter than this is built whole.
const LONG: usize = 4 * RUN;

/// One statement's runs, kept by the screen from frame to frame.
#[derive(Clone, Default)]
pub struct LinesInSight {
    places: Rc<RefCell<Places>>,
    /// Found on screen as a spacer last frame.
    seen: Rc<RefCell<HashSet<usize>>>,
}

#[derive(Default)]
struct Places {
    /// What the heights were measured with: another wraps or spaces anew.
    measured: Option<Measure>,
    /// Each run's top, before the scroll offset, and height.
    runs: HashMap<usize, (Pixels, Pixels)>,
}

/// The width, and the code face with its size and line height.
#[derive(PartialEq)]
struct Measure(Pixels, SharedString, Pixels, Pixels);

/// One frame's answer: the runs it need not build.
pub struct Sight {
    of: LinesInSight,
    name: u64,
    scroll: ScrollHandle,
    view: EntityId,
    /// Whole runs within the statement's own lines.
    runs: usize,
    away: HashMap<usize, Pixels>,
}

impl LinesInSight {
    /// This frame of the statement `name`, `lines` long, at `width`, in the
    /// log `scroll` of the view `view`. `None` for a short one. A run is away
    /// when it was wholly more than a viewport out of view last frame; one
    /// never built is not.
    pub fn frame(&self, name: u64, lines: usize, width: Pixels, scroll: &ScrollHandle, view: EntityId, cx: &App) -> Option<Sight> {
        if lines < LONG {
            return None;
        }
        let (size, height) = sql_type(cx);
        let measure = Measure(width, cx.theme().mono_font_family.clone(), size, height);
        let mut places = self.places.borrow_mut();
        if places.measured.as_ref() != Some(&measure) {
            *places = Places { measured: Some(measure), runs: HashMap::new() };
        }
        let shown = scroll.bounds();
        let (top, bottom) = (shown.top() - shown.size.height, shown.bottom() + shown.size.height);
        let shift = scroll.offset().y;
        let seen = std::mem::take(&mut *self.seen.borrow_mut());
        let away = places
            .runs
            .iter()
            .filter(|(run, (at, height))| !seen.contains(run) && (*at + *height + shift < top || *at + shift > bottom))
            .map(|(run, (_, height))| (*run, *height))
            .collect();
        Some(Sight { of: self.clone(), name, scroll: scroll.clone(), view, runs: lines / RUN, away })
    }
}

impl Sight {
    /// Whether nothing need be built for the statement's line `line`.
    pub fn skips(&self, line: usize) -> bool {
        self.away.contains_key(&(line / RUN))
    }

    /// The run that holds `line`, when it is a whole one, and whether `line`
    /// ends it.
    pub(crate) fn run_of(&self, line: usize) -> Option<(usize, bool)> {
        let run = line / RUN;
        (run < self.runs).then(|| (run, line % RUN == RUN - 1))
    }

    /// Run `run` with its drawn `lines`, or its place while it is away.
    pub(crate) fn place(&self, run: usize, lines: Vec<AnyElement>) -> AnyElement {
        let inner = match self.away.get(&run) {
            Some(height) => {
                let id = ElementId::Name(format!("statement-run-{}-{run}", self.name).into());
                spacer(id, run, *height, &self.scroll, &self.of.seen, self.view, |_| {})
            }
            None => v_flex().w_full().children(lines).into_any_element(),
        };
        let (places, scroll) = (self.of.places.clone(), self.scroll.clone());
        div()
            .w_full()
            .flex_none()
            .on_prepaint(move |bounds, _, _| {
                places.borrow_mut().runs.insert(run, (bounds.top() - scroll.offset().y, bounds.size.height));
            })
            .child(inner)
            .into_any_element()
    }
}
