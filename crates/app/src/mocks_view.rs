//! The Mocks window: every board of `jnana_mocks`, in its own window (a dev
//! tool, debug builds only; palette: Show mocks). The list on the left
//! (phase, title), the selected board on the right with its note and entry
//! points, and a Dark/Light switch. The switch changes the app's theme
//! while the window is open; closing it puts the user's own back. The light
//! theme board also has a palette switch, which lasts while it is shown.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
};
use jnana_mocks::palettes::{PALETTE_BOARD, PALETTES, show_palette};
use jnana_mocks::{Board, boards, frame};
use jnana_ui::AppPrefs;
use jnana_ui::system::SegmentedChoice;

/// Opens the Mocks window on the first board.
pub fn open(cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1100.), px(760.)), cx))),
        ..Default::default()
    };
    if let Err(e) = gpui_kit::open_window(options, cx, |_, cx| cx.new(MocksView::new)) {
        log::warn!("mocks: couldn't open the window: {e:#}");
    }
}

pub struct MocksView {
    selected: usize,
    dark: bool,
    /// The light palette on the app (0: the shipped one).
    palette: usize,
}

impl MocksView {
    fn new(cx: &mut Context<Self>) -> Self {
        // The user's own theme back when the window goes.
        cx.on_release(|_, cx| {
            show_palette(0, cx);
            jnana_ui::apply_theme_mode(AppPrefs::global(cx).prefs().theme, None, cx);
        })
        .detach();
        Self { selected: 0, dark: cx.theme().is_dark(), palette: 0 }
    }

    /// Puts light palette `index` on the app, in the light theme.
    fn set_palette(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = index;
        show_palette(index, cx);
        self.set_dark(false, window, cx);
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
        let list = all.iter().enumerate().fold(v_flex().id("mocks-list").h_full().overflow_y_scroll().w(px(260.)).flex_none().gap_1().p_2().border_r_1().border_color(theme.border), |list, (i, b)| {
            list.child(
                Button::new(SharedString::from(format!("mock-{}", b.id)))
                    .ghost()
                    .small()
                    .selected(i == self.selected)
                    .label(format!("{} · {}", b.phase, b.title))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.palette != 0 {
                            this.palette = 0;
                            show_palette(0, cx);
                        }
                        this.selected = i;
                        cx.notify();
                    })),
            )
        });
        let board: Option<&Board> = all.get(self.selected);
        let detail = board.map(|b| {
            let points = b.entry_points.iter().enumerate().fold(v_flex().gap_0p5(), |v, (i, p)| {
                v.child(
                    plain(format!("mocks-entry-{i}"), format!("{} → {}{}", p.place, p.opens, if p.new { " (new)" } else { "" }))
                        .text_xs()
                        .text_color(theme.muted_foreground),
                )
            });
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .child(plain("mocks-title", b.title).font_weight(FontWeight::SEMIBOLD))
                        .child(plain("mocks-phase", format!("phase {} · {}", b.phase, b.id)).text_xs().text_color(theme.muted_foreground))
                        .child(div().flex_1())
                        .children((b.id == PALETTE_BOARD).then(|| {
                            let weak = cx.weak_entity();
                            let choice = SegmentedChoice::new("mocks-palette", self.palette, move |index, window, cx| {
                                weak.update(cx, |this, cx| this.set_palette(index, window, cx)).ok();
                            });
                            PALETTES.iter().fold(choice, |choice, p| choice.option(p.name))
                        }))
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
            .child(div().id("mocks-board").flex_1().h_full().overflow_scroll().p_4().children(detail))
    }
}
