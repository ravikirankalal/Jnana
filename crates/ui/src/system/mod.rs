//! Jnana's design system in code (canvas "Jnana: shared components",
//! approved 11 Dec 2026): one Rust component per canvas component, with the
//! same name and props.
//!
//! The rules every component here keeps:
//! - its look comes only from `cx.theme()` and [`Tone`]; it owns all of it;
//! - its public API takes meaning and content (tone, label, value, icon,
//!   actions, handlers), never a colour, size, padding or style;
//! - it does not implement `Styled`, so a call site cannot restyle it
//!   (checked by `tests/no_style_overrides.rs`);
//! - it has a headless test.
//!
//! Change a component here and every screen that uses it changes with it.
//!
//! Text is drawn with the kit's `Label`, so every word is in the
//! accessibility tree (and in UI tests' queries).

mod activity_run_row;
mod agent_details;
mod agent_line;
mod agent_mark;
mod agent_run;
mod agent_strip;
mod allow_chip;
mod answer_facts;
mod bottom_line;
mod confirm_popover;
mod count_badge;
mod disclosure;
mod divider;
mod docked_panel;
mod empty_state;
mod event_row;
mod fact_list;
mod folder_picker;
mod header_marks;
mod hold_line;
mod icon_button;
mod kind_mark;
mod legend;
mod line_diff;
mod link_button;
mod number_setting;
mod panel_bar;
mod pointer_row;
mod rail_head;
mod reveal_label;
mod run_head;
mod run_mark;
mod section_header;
mod setting_row;
mod stamp;
mod state_mark;
mod status_dot;
mod status_header;
mod step_rail;
mod tone;
mod value_row;
mod view_row;

use std::rc::Rc;

use gpui_kit::{App, ClickEvent, SharedString, Window};

pub use activity_run_row::{ActivityRunRow, NOT_RUN, NOT_SENT, NoteTone, SERVER_FOLDED, TxnEnding};
pub use agent_details::{AgentDetails, AgentTrigger, NAME_RULE};
pub use agent_line::{AgentLine, LineWho, RailPart, RailTone};
pub use agent_run::AgentRun;
pub use agent_strip::{AgentStrip, released_text};
pub use kind_mark::{EntryKind, KindFamily, KindLegend, KindMark};
pub use bottom_line::{BottomLine, Paging};
pub use folder_picker::{FolderPicker, FolderRow, open_folder_picker};
pub use agent_mark::{AgentMark, YouMark};
pub use allow_chip::AllowChip;
pub use answer_facts::{AnswerFacts, AnswerText, Fact, FactLook};
pub use confirm_popover::ConfirmPopover;
pub use disclosure::Disclosure;
pub use hold_line::HoldLine;
pub use legend::Legend;
pub use line_diff::{DiffLine, DiffSign, LineDiff};
pub use number_setting::NumberSetting;
pub use panel_bar::{PANEL_FILTER_CONTEXT, PanelBar, PanelFilter, PanelFilterField, panel_filter_button};
pub use run_head::RunHead;
pub use run_mark::RunMark;
pub use step_rail::{RAIL_SLOTS, RunBand, SLOT_SECS, StepRail};
pub use divider::divider;
pub use docked_panel::{DOCKED_CONTEXT, DOCKED_DEFAULT, DOCKED_MIN, DockedPanel, DockedSplit, docked_split};
pub use empty_state::EmptyState;
pub use event_row::{EventRow, RunPart};
pub use fact_list::FactList;
pub use count_badge::CountBadge;
pub use header_marks::{ColumnHeader, MarkWords, SortMark, mark_words};
pub use icon_button::{IconButton, REVEAL_INTENT};
pub use reveal_label::{REVEAL_IN, REVEAL_OUT, RevealLabel};
pub use link_button::LinkButton;
pub use pointer_row::PointerRow;
pub use rail_head::RailHead;
pub use section_header::SectionHeader;
pub use setting_row::{InfoMark, SettingGroup, SettingRow};
pub use stamp::Stamp;
pub use state_mark::{MarkKind, MarkShape, StateMark, tabular_figures};
pub use status_dot::StatusDot;
pub use status_header::StatusHeader;
pub use tone::Tone;
pub use value_row::{ValueFooter, ValueRow, ValueState};
pub use view_row::{NO_OTHER_VIEWS, ViewRow, ViewsFooter, ViewsHeading};

/// A click handler as the components keep it.
pub(crate) type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Words, as every component draws them: the kit's Label (accessible,
/// and queryable in tests). Its id is the caller's line, so labels built
/// in a loop need `.id(..)` of their own.
#[track_caller]
pub(crate) fn words(text: impl Into<SharedString>) -> gpui_kit::component::label::Label {
    gpui_kit::component::label::Label::new(text)
}

/// A headless window to mount components in, for their tests.
#[cfg(test)]
pub(crate) mod harness {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window,
        WindowBounds, WindowOptions, div, px, size,
    };

    struct Host(Box<dyn Fn(&mut Window, &mut App) -> AnyElement>);

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child((self.0)(window, cx))
        }
    }

    struct Ready;
    impl gpui_kit::Global for Ready {}

    /// Initialises the kit and Jnana once per test app.
    pub(crate) fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            if cx.has_global::<Ready>() {
                return;
            }
            cx.set_global(Ready);
            gpui_kit::init(cx);
            crate::init(cx);
            // Never the developer's own settings or remembered layout: a
            // docked panel they left at 314 px is not the component's
            // default (test-ui, phase 23).
            crate::prefs::init_isolated(cx);
            crate::layout::init_isolated(cx);
            cx.set_reduce_motion(true);
        });
    }

    /// Opens a window drawing `content` every frame.
    pub(crate) fn mount(cx: &mut TestAppContext, content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> AnyWindowHandle {
        mount_sized(cx, 370., 600., content)
    }

    /// [`mount`] in a window `width` × `height` px: for what lives in a
    /// wide place (a tab's docked Activity spans the results).
    pub(crate) fn mount_sized(cx: &mut TestAppContext, width: f32, height: f32, content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> AnyWindowHandle {
        setup(cx);
        let (handle, _) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(width), px(height))))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host(Box::new(content)))).expect("open the test window")
        });
        cx.run_until_parked();
        handle.into()
    }

    /// Draws a frame, then looks.
    pub(crate) fn look<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("the test window is open")
    }

    /// Acts in the window, then lets everything settle.
    pub(crate) fn act(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(window, |_, window, cx| f(window, cx)).expect("the test window is open");
        cx.run_until_parked();
    }

    /// Every Label's words drawn in the window's last frame, in order.
    pub(crate) fn labels(window: &Window) -> Vec<String> {
        use gpui_kit::test::TestQueryExt as _;
        window.find_all_by_role(gpui_kit::Role::Label).iter().filter_map(|e| e.value().map(str::to_string)).collect()
    }

    /// Whether the element `id` is drawn left of the words `text`, on the
    /// same line (labels are listed by their top edge, so a smaller one
    /// centred beside bigger words comes after them).
    pub(crate) fn left_of(window: &Window, id: &str, text: &str) -> bool {
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let words = window.find_all_by_role(gpui_kit::Role::Label).into_iter().find(|e| e.value() == Some(text)).unwrap_or_else(|| panic!("no words {text}")).bounds();
        let it = window.find(gpui_kit::SharedString::from(id.to_string())).bounds();
        it.origin.x < words.origin.x && it.origin.y < words.origin.y + words.size.height && words.origin.y < it.origin.y + it.size.height
    }
}
