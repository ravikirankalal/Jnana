//! DockedPanel: what belongs to a grid, docked at its bottom edge above the
//! line under the rows: a table tab's own Activity (phase 22, DS22 part 5,
//! TT11), the selected cell's whole value (board "whole-value").
//!
//! [`DockedSplit`] lays the grid and the panel out as the kit's vertical
//! split (decision 1: the grid ends at the panel's top edge, so no row or
//! scrollbar hides behind it). The panel is a hairline edge, a 6 px grip
//! row (the drag target, and a focus stop: ↑ ↓ resize by 8 px, ⇧ by 32,
//! Home and End to the largest and smallest), a 28 px header (title, its
//! context, its commands, "Esc closes", ×) and the body the caller gives it.
//!
//! Esc closes it only when focus is inside it ([`DOCKED_CONTEXT`]); the
//! caller's `on_close` returns focus to the toggle. Its height is
//! [`PaneLayout::docked_height`], the same in every table tab.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::resizable::{ResizableState, resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};

use crate::system::{IconButton, words};
use crate::AppIcon;
use crate::actions::CloseDockedPanel;
use crate::layout::PaneLayout;

/// The key context inside a docked panel: Esc closes it from here.
pub const DOCKED_CONTEXT: &str = "DockedPanel";

/// The panel's height when none is remembered.
pub const DOCKED_DEFAULT: Pixels = px(172.);
/// The least height: the header and two rows.
pub const DOCKED_MIN: Pixels = px(94.);
/// What the grid always keeps above the panel: its header and three rows.
const GRID_KEEPS: Pixels = px(136.);
/// One ↑ or ↓ on the grip, and with ⇧.
const STEP: Pixels = px(8.);
const STEP_BIG: Pixels = px(32.);

type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// The panel itself: what [`DockedSplit::panel`] docks under the grid.
pub struct DockedPanel {
    id: SharedString,
    title: SharedString,
    context: Option<SharedString>,
    actions: Vec<IconButton>,
    hint: Option<SharedString>,
    focus: Option<FocusHandle>,
    on_close: Option<OnClose>,
    body: Option<AnyElement>,
}

impl DockedPanel {
    /// `title` is what the panel holds ("Activity").
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), context: None, actions: Vec::new(), hint: None, focus: None, on_close: None, body: None }
    }

    /// A command on what it holds, in the header ("Copy value").
    pub fn action(mut self, button: IconButton) -> Self {
        self.actions.push(button);
        self
    }

    /// How it closes from where the keyboard is now, in place of "Esc
    /// closes", which is so only from inside; empty says nothing.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Whose it is, after the title in muted ("this tab · lab.cart_lines").
    pub fn context(mut self, context: impl Into<SharedString>) -> Self {
        self.context = Some(context.into());
        self
    }

    /// The panel's own focus (the caller's, so it can tell focus is inside).
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// × or Esc from inside: close it and return focus to the toggle.
    pub fn on_close(mut self, on_close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }

    /// What it shows (the tab's Activity pane).
    pub fn child(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }
}

/// The grid with the panel docked under it, or the grid alone.
#[derive(IntoElement)]
pub struct DockedSplit {
    id: SharedString,
    grid: AnyElement,
    panel: Option<DockedPanel>,
}

/// The grid, and under it `panel` while it is open.
pub fn docked_split(id: impl Into<SharedString>, grid: impl IntoElement) -> DockedSplit {
    DockedSplit { id: id.into(), grid: grid.into_any_element(), panel: None }
}

impl DockedSplit {
    /// The docked panel, while it is open (`None`: the grid runs to the
    /// paging line).
    pub fn panel(mut self, panel: Option<DockedPanel>) -> Self {
        self.panel = panel;
        self
    }
}

/// The height the grip's keys give: ↑ grows the panel, ↓ shrinks it; Home
/// and End go to the largest and smallest.
fn keyed_height(key: &str, shift: bool, now: Pixels, most: Pixels) -> Option<Pixels> {
    let step = if shift { STEP_BIG } else { STEP };
    let next = match key {
        "up" => now + step,
        "down" => now - step,
        "home" => most,
        "end" => DOCKED_MIN,
        _ => return None,
    };
    Some(next.clamp(DOCKED_MIN, most.max(DOCKED_MIN)))
}

impl RenderOnce for DockedSplit {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(panel) = self.panel else {
            return div().size_full().min_h_0().child(self.grid).into_any_element();
        };
        let state: Entity<ResizableState> =
            window.use_keyed_state(gpui_kit::ElementId::Name(format!("{}-split", self.id).into()), cx, |_, _| ResizableState::default());
        let height = PaneLayout::global(cx).docked_height().unwrap_or(DOCKED_DEFAULT).max(DOCKED_MIN);
        let body = render_panel(panel, &state, window, cx);
        v_resizable(SharedString::from(format!("{}-split-group", self.id)))
            .with_state(&state)
            .on_resize(|state, _, cx| {
                if let Some(height) = state.read(cx).sizes().get(1).copied() {
                    PaneLayout::update(cx, |layout| layout.set_docked_height(height));
                }
            })
            .child(resizable_panel().size_range(GRID_KEEPS..Pixels::MAX).child(self.grid))
            .child(resizable_panel().size(height).size_range(DOCKED_MIN..Pixels::MAX).fixed().child(body))
            .into_any_element()
    }
}

fn render_panel(panel: DockedPanel, state: &Entity<ResizableState>, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    let id = panel.id.clone();
    let grip_focus = window.use_keyed_state(gpui_kit::ElementId::Name(format!("{id}-grip-focus").into()), cx, |_, cx| cx.focus_handle()).read(cx).clone();
    let grip_focused = grip_focus.is_focused(window);
    let (resizing, now, total) = {
        let s = state.read(cx);
        (s.is_resizing(), s.sizes().get(1).copied().unwrap_or(DOCKED_DEFAULT), s.container_size())
    };
    let most = if total > px(0.) { total - GRID_KEEPS } else { Pixels::MAX };
    // The hint at the header's end: the height while dragging, the keys
    // while the grip has focus, else how to close it.
    let hint: SharedString = if resizing {
        format!("{} px", f32::from(now).round() as i32).into()
    } else if grip_focused {
        "↑ ↓ resize".into()
    } else {
        panel.hint.unwrap_or_else(|| "Esc closes".into())
    };
    let engaged = resizing || grip_focused;
    let on_key = {
        let state = state.clone();
        move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let key = event.keystroke.key.as_str();
            let Some(next) = keyed_height(key, event.keystroke.modifiers.shift, now, most) else { return };
            cx.stop_propagation();
            state.update(cx, |s, cx| s.resize_panel(1, next, window, cx));
            PaneLayout::update(cx, |layout| layout.set_docked_height(next));
            window.refresh();
        }
    };
    let close = panel.on_close.clone();
    let close_key = panel.on_close.clone();
    let grip = div()
        .id(SharedString::from(format!("{id}-grip")))
        .test_support()
        .h(px(6.))
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_row_resize()
        .track_focus(&grip_focus)
        .tab_stop(true)
        .aria_label(SharedString::from(format!("Resize {}", panel.title)))
        .on_key_down(on_key)
        .child(
            div()
                .w(rems(32. / 15.))
                .h(px(2.))
                .rounded_full()
                .bg(if engaged { theme.ring } else { theme.border })
                // Focused from the keyboard: a ring round the bar.
                .when(grip_focused, |bar| bar.h(px(4.)).border_1().border_color(theme.ring)),
        );
    let header = h_flex()
        .h(rems(28. / 15.))
        .flex_none()
        .gap(rems(8. / 15.))
        .pl(rems(14. / 15.))
        .pr(rems(10. / 15.))
        .child(words(panel.title.clone()).id(SharedString::from(format!("{id}-title"))).text_size(rems(13. / 15.)).font_weight(FontWeight::SEMIBOLD))
        .when_some(panel.context.clone(), |row, context| {
            row.child(div().min_w_0().child(words(context).id(SharedString::from(format!("{id}-context"))).text_size(rems(13. / 15.)).text_color(theme.muted_foreground).truncate()))
        })
        .child(div().flex_1())
        .when(!hint.is_empty(), |row| {
            row.child(div().flex_none().child(words(hint).id(SharedString::from(format!("{id}-hint"))).text_size(rems(12. / 15.)).text_color(theme.muted_foreground)))
        })
        .children(panel.actions)
        .child(IconButton::in_bar(format!("{id}-close"), AppIcon::Close, format!("Close {}", panel.title)).on_click(move |_, window, cx| {
            if let Some(close) = &close {
                close(window, cx);
            }
        }));
    v_flex()
        .id(SharedString::from(id.clone()))
        .test_support()
        .key_context(DOCKED_CONTEXT)
        .size_full()
        .min_h_0()
        .bg(theme.background)
        .border_t_1()
        .border_color(if resizing { theme.ring } else { theme.border })
        .when_some(panel.focus.as_ref(), |d, focus| d.track_focus(focus))
        .on_action(move |_: &CloseDockedPanel, window, cx| {
            if let Some(close) = &close_key {
                close(window, cx);
            }
            // Esc here closes the panel and does nothing else: never also
            // the tab's Cancel of a running statement (QA run 24). Said
            // outright, not left to the default.
            cx.stop_propagation();
        })
        .child(grip)
        .child(header)
        // The body is clipped to the panel: a body that does not scroll on
        // its own is cut at the panel's edge, never drawn over the paging
        // line or the grid. A body that scrolls (the Activity list) gets the
        // same bounded height and scrolls inside it as before.
        .child(div().id(SharedString::from(format!("{id}-body"))).flex_1().min_h_0().overflow_hidden().children(panel.body))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[test]
    fn the_grip_keys_step_and_stay_in_range() {
        let most = px(300.);
        assert_eq!(keyed_height("up", false, px(172.), most), Some(px(180.)));
        assert_eq!(keyed_height("down", true, px(172.), most), Some(px(140.)));
        assert_eq!(keyed_height("home", false, px(172.), most), Some(most));
        assert_eq!(keyed_height("end", false, px(172.), most), Some(DOCKED_MIN));
        assert_eq!(keyed_height("down", true, px(100.), most), Some(DOCKED_MIN), "never under two rows");
        assert_eq!(keyed_height("up", true, px(290.), most), Some(most), "the grid keeps its header and three rows");
        assert_eq!(keyed_height("left", false, px(172.), most), None);
    }

    /// Open, the grid ends at the panel's top edge; the header names it
    /// and says how to close it; × closes it.
    #[gpui_kit::test]
    fn the_panel_docks_under_the_grid_and_closes(cx: &mut TestAppContext) {
        let closed = Rc::new(Cell::new(0));
        let seen = closed.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            div()
                .h(px(500.))
                .child(
                    docked_split("t", div().id("grid").test_support().size_full()).panel(Some(
                        DockedPanel::new("activity", "Activity")
                            .context("this tab · lab.cart_lines")
                            .on_close(move |_, _| seen.set(seen.get() + 1))
                            .child(div().id("rows").size_full()),
                    )),
                )
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (grid, panel) = (window.find("grid").bounds(), window.find("activity").bounds());
            assert!(grid.bottom() <= panel.top() + px(1.), "the grid ends at the panel's edge");
            assert_eq!(panel.size.height, DOCKED_DEFAULT);
            let words = harness::labels(window);
            assert!(words.iter().any(|w| w == "Activity"));
            assert!(words.iter().any(|w| w == "Esc closes"));
            assert_eq!(window.find("activity-close").label(), Some("Close Activity"));
        });
        harness::act(cx, window, |window, cx| window.click("activity-close", cx));
        assert_eq!(closed.get(), 1);
    }

    /// Its own commands stand before the ×, and the hint says what closes it
    /// from where the keyboard is.
    #[gpui_kit::test]
    fn its_commands_and_its_own_hint_stand_in_the_header(cx: &mut TestAppContext) {
        let copied = Rc::new(Cell::new(0));
        let seen = copied.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            let copy = IconButton::in_bar("copy", AppIcon::Copy, "Copy value").on_click(move |_, _, _| seen.set(seen.get() + 1));
            div()
                .h(px(500.))
                .child(docked_split("t", div().size_full()).panel(Some(DockedPanel::new("value", "note").hint("⇧↵ closes").action(copy).child(div()))))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            assert!(words.iter().any(|w| w == "⇧↵ closes") && !words.iter().any(|w| w == "Esc closes"), "{words:?}");
            assert!(window.find("copy").bounds().right() <= window.find("value-close").bounds().left());
            assert_eq!(window.find("value-grip").label(), Some("Resize note"));
        });
        harness::act(cx, window, |window, cx| window.click("copy", cx));
        assert_eq!(copied.get(), 1);
    }

    /// Esc with focus in the panel closes it and does nothing else: the
    /// tab's Cancel (a running statement) is not reached. Back in the tab,
    /// the next Esc is the tab's Cancel. One press must never close the
    /// panel and lose a long statement (QA run 24).
    #[gpui_kit::test]
    fn esc_in_the_panel_closes_it_and_never_cancels_the_run(cx: &mut TestAppContext) {
        use crate::actions::{CancelRun, QUERY_CONTEXT};
        harness::setup(cx);
        cx.update(crate::actions::bind_keys);
        let (in_panel, in_tab) = cx.update(|cx| (cx.focus_handle(), cx.focus_handle()));
        let open = Rc::new(Cell::new(true));
        let cancelled = Rc::new(Cell::new(0));
        let window = {
            let (open, cancelled, in_panel, in_tab) = (open.clone(), cancelled.clone(), in_panel.clone(), in_tab.clone());
            harness::mount(cx, move |_, _| {
                let (shut, cancel) = (open.clone(), cancelled.clone());
                // The tab: its context and its Cancel, as a query tab has.
                div()
                    .id("tab")
                    .key_context(QUERY_CONTEXT)
                    .track_focus(&in_tab)
                    .on_action(move |_: &CancelRun, _, _| cancel.set(cancel.get() + 1))
                    .h(px(500.))
                    .child(
                        docked_split("t", div().id("grid").size_full()).panel(open.get().then(|| {
                            DockedPanel::new("activity", "Activity").focus(&in_panel).on_close(move |_, _| shut.set(false)).child(div().id("rows").size_full())
                        })),
                    )
                    .into_any_element()
            })
        };
        let esc = |cx: &mut TestAppContext| {
            harness::act(cx, window, |window, cx| {
                window.dispatch_keystroke(gpui_kit::Keystroke::parse("escape").expect("a keystroke"), cx);
            })
        };
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            in_panel.focus(window, cx);
        });
        esc(cx);
        assert!(!open.get(), "Esc in the panel closes it");
        assert_eq!(cancelled.get(), 0, "and never reaches the tab's Cancel: the run goes on");
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            in_tab.focus(window, cx);
        });
        esc(cx);
        assert_eq!(cancelled.get(), 1, "back in the tab, Esc is the tab's Cancel");
    }

    /// A body taller than the panel that does not scroll on its own is
    /// cut at the panel's edge: none of it shows over what lies below.
    #[gpui_kit::test]
    fn a_tall_body_stays_inside_the_panel(cx: &mut TestAppContext) {
        const ROWS: usize = 30;
        let window = harness::mount(cx, |_, _| {
            let rows = (0..ROWS).map(|i| div().id(SharedString::from(format!("row-{i}"))).test_support().flex_none().h(px(24.)).w_full());
            v_flex()
                .size_full()
                .child(
                    div().h(px(360.)).flex_none().child(
                        docked_split("t", div().id("grid").test_support().size_full())
                            .panel(Some(DockedPanel::new("activity", "Activity").child(v_flex().children(rows)))),
                    ),
                )
                .child(div().id("below").test_support().flex_1())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let panel = window.find("activity").bounds();
            assert!(window.find("below").bounds().top() >= panel.bottom() - px(1.), "the line below starts at the panel's edge");
            assert!(window.find("row-0").visible(), "the body's first row shows");
            let mut cut = 0;
            for i in 0..ROWS {
                let row = window.find(SharedString::from(format!("row-{i}")));
                if row.visible() {
                    assert!(row.bounds().top() < panel.bottom(), "row {i} shows below the panel's bottom edge");
                } else {
                    cut += 1;
                }
            }
            assert!(cut > 0, "the body is taller than the panel, so some rows are cut");
        });
    }
}
