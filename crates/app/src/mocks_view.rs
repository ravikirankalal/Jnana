//! The Mocks window: every board of `jnana_mocks`, in its own window (a dev
//! tool, debug builds only; palette: Show mocks). The list on the left
//! (phase, title), the selected board on the right with its note and entry
//! points, and a Dark/Light switch. The switch changes the app's theme
//! while the window is open; closing it puts the user's own back. There is one
//! such window, and the board chosen in it is kept while the app runs.
//!
//! Not here: the boards themselves (`crates/mocks`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use jnana_mocks::{Board, boards, frame};
use jnana_ui::AppPrefs;

/// The Mocks window, when one was opened, and the id of the board last chosen.
#[derive(Default)]
struct Mocks {
    window: Option<AnyWindowHandle>,
    board: Option<&'static str>,
}

impl Global for Mocks {}

/// Brings the Mocks window forward, or opens it: on the board last chosen,
/// else the first.
pub fn open(cx: &mut App) {
    // The update fails once the window is closed, and then a new one opens.
    if let Some(window) = cx.default_global::<Mocks>().window
        && window.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    // As big as the screen allows, beside the menu bar and the Dock.
    let bounds = cx.primary_display().map_or_else(|| Bounds::centered(None, size(px(1100.), px(760.)), cx), |d| d.visible_bounds());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    match gpui_kit::open_window(options, cx, |_, cx| cx.new(MocksView::new)) {
        Ok((window, _)) => cx.default_global::<Mocks>().window = Some(window),
        Err(e) => log::warn!("mocks: couldn't open the window: {e:#}"),
    }
}

pub struct MocksView {
    dark: bool,
    /// Where the board is scrolled to; another board starts at its top.
    scroll: ScrollHandle,
}

impl MocksView {
    fn new(cx: &mut Context<Self>) -> Self {
        // The user's own theme back when the window goes.
        cx.on_release(|_, cx| jnana_ui::apply_theme_mode(AppPrefs::global(cx).prefs().theme, None, cx)).detach();
        Self { dark: cx.theme().is_dark(), scroll: ScrollHandle::new() }
    }

    fn set_dark(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = dark;
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        cx.notify();
    }
}

/// Words with an id of their own: a Label takes its id from the line that
/// built it, so one helper called many times would give every label the same
/// id and the accessibility tree would hold duplicates (a panic in debug).
fn plain(id: impl Into<SharedString>, text: impl Into<SharedString>) -> gpui_kit::component::label::Label {
    gpui_kit::component::label::Label::new(text).id(id.into())
}

impl Render for MocksView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let all = boards();
        // By id, not by place in the list: the choice outlives this view.
        let chosen = cx.try_global::<Mocks>().and_then(|m| m.board);
        let selected = all.iter().position(|b| Some(b.id) == chosen).unwrap_or(0);
        let list = all.iter().enumerate().fold(v_flex().id("mocks-list").h_full().overflow_y_scroll().w(px(260.)).flex_none().gap_1().p_2().border_r_1().border_color(theme.border), |list, (i, b)| {
            list.child(
                Button::new(SharedString::from(format!("mock-{}", b.id)))
                    .ghost()
                    .small()
                    .selected(i == selected)
                    .label(format!("{} · {}", b.phase, b.title))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.default_global::<Mocks>().board = Some(b.id);
                        this.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    })),
            )
        });
        let board: Option<&Board> = all.get(selected);
        let detail = board.map(|b| {
            let points = b.entry_points.iter().enumerate().fold(v_flex().gap_0p5(), |v, (i, p)| {
                v.child(
                    plain(format!("mocks-entry-{i}"), format!("{} → {}{}", p.place, p.opens, if p.new { " (new)" } else { "" }))
                        .text_xs()
                        .text_color(theme.muted_foreground),
                )
            });
            // Names the board shown, for the accessibility tree and tests.
            v_flex()
                .id("mocks-shown")
                .test_support()
                .aria_label(SharedString::from(format!("Board {}", b.id)))
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .child(plain("mocks-title", b.title).font_weight(FontWeight::SEMIBOLD))
                        .child(plain("mocks-phase", format!("phase {} · {}", b.phase, b.id)).text_xs().text_color(theme.muted_foreground))
                        .child(div().flex_1())
                        .child(
                            Button::new("mocks-theme")
                                .outline()
                                .small()
                                .label(if self.dark { "Light" } else { "Dark" })
                                .on_click(cx.listener(|this, _, window, cx| this.set_dark(!this.dark, window, cx))),
                        ),
                )
                .child(plain("mocks-note", b.note).text_sm())
                .child(v_flex().gap_1().child(plain("mocks-entry-heading", "Entry points").text_xs().font_weight(FontWeight::SEMIBOLD)).child(points))
                .child(div().border_1().border_color(theme.border).child(frame(b, window, cx)))
        });
        h_flex()
            .id("mocks")
            .size_full()
            .items_start()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(list)
            // Boards are bigger than most screens: both bars always show, over
            // the board's edge, so what is cut off can be seen and reached.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().id("mocks-board").size_full().overflow_scroll().track_scroll(&self.scroll).p_4().children(detail))
                    .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.scroll).id("mocks-down").mode(ScrollbarMode::Always)))
                    .child(div().absolute().inset_0().child(Scrollbar::horizontal(&self.scroll).id("mocks-sideways").mode(ScrollbarMode::Always))),
            )
    }
}
