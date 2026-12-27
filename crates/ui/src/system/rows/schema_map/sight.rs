//! What of the endless plane is in sight: the point in the middle of the pane
//! and the zoom, and how both change. Numbers only.
//!
//! Lengths are in design pixels (`plan`) unless they are said to be on screen;
//! `base` is what one design pixel is on screen at 100 %.
//!
//! Not here: where tables stand (`plan`), what the pointer, the wheel and the
//! keys mean (`place`).

/// As far out and as near as it goes.
pub(super) const LEAST: f32 = 0.35;
pub(super) const MOST: f32 = 2.5;
/// Below this the columns can't be read: only the tables' names are drawn, at
/// a size that can.
pub(super) const WORDS: f32 = 0.65;
/// The first sight of a table is never smaller.
const READABLE: f32 = 0.75;
/// What the buttons and keys go through.
const STEPS: [f32; 9] = [LEAST, 0.5, 0.65, 0.8, 1., 1.25, 1.5, 2., MOST];
/// How far beyond the outermost table one can go.
const BEYOND: f32 = 4000.;
/// On screen, kept clear at the bottom for the buttons and the words there.
const FOOT: f32 = 40.;
/// On screen, kept clear around what is brought into sight.
const AIR: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sight {
    /// The point in the middle of the pane, from the middle table's.
    pub at: (f32, f32),
    pub zoom: f32,
}

/// The pane on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pane {
    pub wide: f32,
    pub tall: f32,
    pub base: f32,
}

/// What the user wants to see.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Wanted {
    /// Nothing yet: the middle table in the middle, and as much around it as
    /// is readable. Follows a new size and new tables.
    First,
    /// Everything, however small. Follows them too.
    All,
    /// This, wherever the user went.
    This(Sight),
}

/// A box in design pixels: left, top, right, bottom.
pub(super) type Frame = (f32, f32, f32, f32);

impl Wanted {
    /// What to show of a map reaching `half` its size to each side.
    pub fn sight(self, half: (f32, f32), pane: Pane) -> Sight {
        let (wide, tall) = (pane.wide / (2. * half.0 * pane.base), (pane.tall - FOOT) / (2. * half.1 * pane.base));
        let all = wide.min(tall).clamp(LEAST, 1.);
        match self {
            Wanted::First => Sight { at: (0., 0.), zoom: all.max(READABLE) },
            Wanted::All => Sight { at: (0., 0.), zoom: all },
            Wanted::This(sight) => sight,
        }
    }
}

impl Sight {
    /// Moved by so much on screen, as what is seen moves.
    pub fn moved(self, (x, y): (f32, f32), half: (f32, f32), base: f32) -> Self {
        let scale = self.zoom * base;
        let within = |v: f32, half: f32| v.clamp(-half - BEYOND, half + BEYOND);
        Self { at: (within(self.at.0 - x / scale, half.0), within(self.at.1 - y / scale, half.1)), ..self }
    }

    /// At another zoom, the point `toward` on screen from the pane's middle
    /// staying where it is.
    pub fn zoomed(self, zoom: f32, toward: (f32, f32), half: (f32, f32), base: f32) -> Self {
        let zoom = zoom.clamp(LEAST, MOST);
        // What was there, less where it would be now.
        let shift = |v: f32| v * (zoom / self.zoom - 1.);
        Self { zoom, ..self }.moved((-shift(toward.0), -shift(toward.1)), half, base)
    }

    /// The next step in (or out).
    pub fn step(self, nearer: bool) -> f32 {
        if nearer {
            STEPS.into_iter().find(|step| *step > self.zoom * 1.01).unwrap_or(MOST)
        } else {
            STEPS.into_iter().rev().find(|step| *step < self.zoom * 0.99).unwrap_or(LEAST)
        }
    }

    /// What of the plane the pane shows.
    pub fn frame(self, pane: Pane) -> Frame {
        let scale = self.zoom * pane.base;
        let (x, y) = (pane.wide / 2. / scale, pane.tall / 2. / scale);
        (self.at.0 - x, self.at.1 - y, self.at.0 + x, self.at.1 + y)
    }

    /// Moved no more than it takes to bring `shown` into sight; its middle
    /// where it is larger than the pane.
    pub fn revealing(self, shown: Frame, pane: Pane) -> Self {
        let scale = self.zoom * pane.base;
        let sight = self.frame(pane);
        let shift = |(from, to): (f32, f32), (start, end): (f32, f32), foot: f32| {
            let (start, end) = (start + AIR / scale, end - (AIR + foot) / scale);
            if to - from > end - start {
                (from + to - start - end) / 2.
            } else if from < start {
                from - start
            } else {
                (to - end).max(0.)
            }
        };
        let across = shift((shown.0, shown.2), (sight.0, sight.2), 0.);
        let down = shift((shown.1, shown.3), (sight.1, sight.3), FOOT);
        Self { at: (self.at.0 + across, self.at.1 + down), ..self }
    }

    /// Whether any of `frame` is in the pane.
    pub fn sees(self, frame: Frame, pane: Pane) -> bool {
        let (l, t, r, b) = self.frame(pane);
        frame.2 > l && frame.0 < r && frame.3 > t && frame.1 < b
    }
}
