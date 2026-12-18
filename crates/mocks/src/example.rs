//! The template board. Copy this module for a feature's boards.
//!
//! The pattern:
//! - One `pub const` [`Board`] per state worth approving, listed in
//!   [`crate::boards`]. Its `render` is a plain `fn`: no captures, no state.
//! - The board is built only from `jnana_ui::system` components (here
//!   [`SectionHeader`], [`FactList`], [`EmptyState`], with [`Tone`]) plus
//!   layout (`v_flex`, `div`, padding in `rems`). Never a colour, a raw
//!   size or a style on a component: its look is the component's and the
//!   theme's. Something no component draws is a new component in
//!   `jnana_ui::system` first, with its test, not a one-off here.
//! - Every value is fixed and written out as the screen will show it
//!   ("since 16:39", "2 min ago"): the board is the spec of the words.
//! - The outermost element carries the board's `root` id and
//!   `.test_support()`; the screen's root carries the same id, for the
//!   later board test.
//! - `entry_points` lists every place the feature opens from, what each
//!   opens, and which are new.
//!
//! This one is an example, not a design: a sidebar section listing the
//! sessions of three connections, one lost, and nothing from an agent yet.

use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{EmptyState, FactList, SectionHeader, Tone};

use crate::{Board, EntryPoint};

/// The example: a panel section in one state.
pub const SESSIONS: Board = Board {
    id: "example-sessions",
    phase: "template",
    title: "Example: a panel section",
    note: "The template board: three connections' sessions, one lost, and an inline empty state. Copy its module for a feature's boards.",
    entry_points: &[
        EntryPoint { place: "Palette: Show mocks (debug builds)", opens: "the Mocks window on this board", new: true },
    ],
    size: (370., 260.),
    root: ROOT,
    render: sessions,
};

/// The board's root id (and the screen's).
pub const ROOT: &str = "example-sessions";

/// The section's inset, the same as [`SectionHeader`]'s.
const INSET: f32 = 0.875;

fn sessions(_: &mut Window, _: &mut App) -> AnyElement {
    v_flex()
        .id(ROOT)
        .w_full()
        .gap_2()
        .child(SectionHeader::new("example-sessions-header", "Sessions").meta("3 open · since 16:39"))
        .child(
            div().px(rems(INSET)).child(
                FactList::new("example-sessions-list")
                    .fact_tone("Shop", "Connected", Tone::Success)
                    .fact_tone("Billing", "Session lost · 2 min ago", Tone::Danger)
                    .fact("Warehouse", "Not connected"),
            ),
        )
        .child(
            div().px(rems(INSET)).child(
                EmptyState::new("example-sessions-agent", AppIcon::Agent, "No agent here")
                    .description("What an agent does on these connections shows here.")
                    .inline(),
            ),
        )
        .test_support()
        .into_any_element()
}
