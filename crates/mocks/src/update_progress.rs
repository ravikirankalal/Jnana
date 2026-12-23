//! Phase 28, the update's download made visible (board "update-progress"):
//! the status bar item and its popover while downloading and checking, the
//! Preferences > About row for each, an unknown size, and a failure.
//!
//! Not here: the ready update and what restarting does (`app_update.rs`),
//! downloading and checking (`crates/update`), or the app (not before
//! approval).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Work under way is plain ink with the bar's own lapis;
//!   only a failure takes a tone.
//! - Type: the status bar's and settings rows' own sizes.
//! - Layout: the item stands where "Update ready" will, so the eye learns one
//!   place; the bar is under the words it measures.
//! - Principles: one bold idea, a bar only ever shows what was measured: a
//!   share when the size is known, a slide when it is not.

use gpui_kit::component::label::Label;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{ActionCard, IconButton, ProgressBar, SectionHeader, SettingGroup, SettingRow, Tone};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the status bar's right end, while an update downloads or is checked", opens: "the popover with the download's progress", new: true },
    EntryPoint { place: "Preferences (⌘; or ⌘,) > About > Updates", opens: "the same progress in the group's row", new: false },
    EntryPoint { place: "the palette: Check for updates", opens: "Preferences > About and checks at once; a download it finds shows there", new: false },
    EntryPoint { place: "the rail's foot: About Jnana", opens: "Preferences > About", new: false },
];

pub const UPDATE_PROGRESS: Board = Board {
    id: "update-progress",
    phase: "28",
    title: "The update's download: progress, checking and failure",
    note: "The item stands where Update ready will. No Cancel: the download changes nothing until Restart to update, and the automatic-check switch turns it off.",
    entry_points: OPENS,
    size: (760., 1700.),
    root: "update-progress",
    render: update_progress,
};

const NOTES_URL: &str = "https://github.com/ravikirankalal/Jnana/releases/tag/v0.1.0-alpha.20";
const LATER: &str = "Nothing installs until you restart to update.";
const SHARE: f32 = 18.4 / 42.7;

/// One state: its heading and the drawing.
fn state(id: &'static str, title: &'static str, body: impl IntoElement) -> AnyElement {
    v_flex()
        .w_full()
        .child(SectionHeader::new(id, title))
        .child(div().w_full().px_4().py_2().child(body))
        .into_any_element()
}

/// The status bar's foot of a window, with the update's item at its right end.
fn status_bar(scope: &'static str, item: IconButton, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let segment = |id: &'static str, text: &'static str| {
        div().px_2().text_xs().text_color(muted).child(Label::new(text).id(SharedString::from(format!("{scope}-{id}"))))
    };
    let left = h_flex().w_full().min_w_0().gap_2().child(segment("engine", "PostgreSQL 16.15")).child(segment("db", "shop"));
    StatusBar::new()
        .child(left)
        .child(div().flex_none().child(segment("cursor", "Ln 4, Col 18")))
        .child(div().flex_none().child(item))
        .into_any_element()
}

fn item(id: &'static str, label: &'static str) -> IconButton {
    IconButton::labelled(id, AppIcon::Refresh, label)
}

fn items(cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_3()
        .child(status_bar("up-known", item("up-known-item", "Downloading 43%").under_way(Some(SHARE)), cx))
        .child(status_bar("up-unknown", item("up-unknown-item", "Downloading").under_way(None), cx))
        .child(status_bar("up-checking", item("up-checking-item", "Checking update").under_way(None), cx))
        .into_any_element()
}

/// A popover over the status bar item that opened it.
fn over(card: ActionCard, scope: &'static str, item: IconButton, cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .items_end()
        .child(card)
        .child(div().w_full().child(status_bar(scope, item.pressed(true).expanded(true), cx)))
        .into_any_element()
}

fn popovers(cx: &App) -> AnyElement {
    let card = |id: &'static str, title: &'static str| ActionCard::popover(id, title).app_mark();
    v_flex()
        .w_full()
        .gap_4()
        .child(over(
            card("up-pop", "Downloading Jnana 0.1.0-alpha.20").progress(Some(SHARE)).line("18.4 of 42.7 MB").line(LATER).link("What's new", NOTES_URL),
            "up-pop-bar",
            item("up-pop-item", "Downloading 43%").under_way(Some(SHARE)),
            cx,
        ))
        .child(over(
            card("up-pop-unknown", "Downloading Jnana 0.1.0-alpha.20").progress(None).line("18.4 MB so far").line(LATER),
            "up-pop-unknown-bar",
            item("up-pop-unknown-item", "Downloading").under_way(None),
            cx,
        ))
        .child(over(
            card("up-pop-checking", "Checking Jnana 0.1.0-alpha.20").progress(None).line("Its signature and contents, before it can be installed."),
            "up-pop-checking-bar",
            item("up-pop-checking-item", "Checking update").under_way(None),
            cx,
        ))
        .child(over(
            card("up-pop-failed", "0.1.0-alpha.20 didn't download").line("The connection was lost. You still have 0.1.0-alpha.19.").primary("Try again"),
            "up-pop-failed-bar",
            item("up-pop-failed-item", "Update failed").tone(Tone::Warning),
            cx,
        ))
        .into_any_element()
}

fn row(group: &'static str, row: SettingRow) -> SettingGroup {
    SettingGroup::new(group).title("Updates").row(row)
}

fn preferences() -> AnyElement {
    const DOWNLOADING: &str = "Downloading Jnana 0.1.0-alpha.20…";
    let bar = |id: &'static str, label: &'static str| ProgressBar::new(id, label);
    v_flex()
        .w_full()
        .gap_4()
        .child(row(
            "up-prefs",
            SettingRow::new("up-prefs-row", DOWNLOADING)
                .hint("18.4 of 42.7 MB. Nothing installs until you restart to update.")
                .below(bar("up-prefs-bar", DOWNLOADING).value(SHARE)),
        ))
        .child(row(
            "up-prefs-unknown",
            SettingRow::new("up-prefs-unknown-row", DOWNLOADING)
                .hint("18.4 MB so far. Nothing installs until you restart to update.")
                .below(bar("up-prefs-unknown-bar", DOWNLOADING)),
        ))
        .child(row(
            "up-prefs-checking",
            SettingRow::new("up-prefs-checking-row", "Checking Jnana 0.1.0-alpha.20…")
                .hint("Downloaded. Checking it before it can be installed.")
                .below(bar("up-prefs-checking-bar", "Checking Jnana 0.1.0-alpha.20…")),
        ))
        .child(row(
            "up-prefs-failed",
            SettingRow::new("up-prefs-failed-row", "0.1.0-alpha.20 didn't download")
                .hint("The connection was lost. You still have 0.1.0-alpha.19.")
                .hint_tone(Tone::Warning)
                .control(IconButton::labelled("up-prefs-failed-retry", AppIcon::Refresh, "Try again").outline()),
        ))
        .into_any_element()
}

fn update_progress(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(UPDATE_PROGRESS.root)
        .w_full()
        .gap(rems(0.5))
        .child(state("up-s1", "1. In the status bar: downloading, size unknown, checking", items(cx)))
        .child(state("up-s2", "2. Its popover, and after a failure", popovers(cx)))
        .child(state("up-s3", "3. Preferences > About", preferences()))
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Context, Render, TestAppContext, WindowBounds, WindowOptions, px, size};

    use super::*;

    struct Host;
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(crate::frame(&UPDATE_PROGRESS, window, cx))
        }
    }

    /// Every state is drawn whole inside the board's frame (it clips what
    /// does not fit), and each bar is named for what it measures.
    #[gpui_kit::test]
    fn every_state_fits_the_frame(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            cx.set_reduce_motion(true);
        });
        let (w, h) = UPDATE_PROGRESS.size;
        let (window, _) = cx
            .update(|cx| {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host))
            })
            .expect("open the window");
        let window: gpui_kit::AnyWindowHandle = window.into();
        for _ in 0..3 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("draw");
            cx.run_until_parked();
        }
        cx.update_window(window, |_, window, _| {
            let last = window.find("up-prefs-failed").bounds();
            eprintln!("the last state ends at {:?}", last.bottom());
            assert!(last.bottom() <= px(h), "the last state ends at {:?}, past the frame's {h}", last.bottom());
            for id in ["up-pop", "up-pop-failed", "up-prefs-failed-retry"] {
                assert!(window.find(id).bounds().right() <= px(w), "{id} is cut off");
            }
            assert_eq!(window.find("up-known-item-bar").label(), Some("Downloading 43%"));
            assert_eq!(window.find("up-pop-progress").label(), Some("Downloading Jnana 0.1.0-alpha.20"));
            assert_eq!(window.find("up-prefs-bar").label(), Some("Downloading Jnana 0.1.0-alpha.20…"));
        })
        .expect("the window is open");
    }
}
