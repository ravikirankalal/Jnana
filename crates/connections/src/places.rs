//! The places column (boards `ConnStart*`): where Jnana looks, with the
//! scan's progress and Stop, and the small Where Jnana looks dialog that
//! shows the same list with Scan again.

use std::time::SystemTime;

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress as ProgressBar,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::discovery::{Discovery, PlaceState, PlaceStatus, Progress};

/// "just now", "4 min ago", "3 hours ago", "yesterday", "3 days ago".
pub fn ago(at: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(at).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..7200 => "1 hour ago".into(),
        7200..86400 => format!("{} hours ago", secs / 3600),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86400),
    }
}

/// The mark before a place: ✓ read and found some, ○ being read, · waiting,
/// – nothing there.
fn mark(place: &PlaceStatus) -> &'static str {
    match place.state {
        PlaceState::Done if place.found > 0 => "✓",
        PlaceState::Done | PlaceState::Stopped => "–",
        PlaceState::Looking => "○",
        PlaceState::Waiting => "·",
    }
}

/// What a place's row says at its right: the count, the note, "reading…".
fn trailing(place: &PlaceStatus) -> SharedString {
    match place.state {
        PlaceState::Looking => "reading…".into(),
        PlaceState::Waiting => "".into(),
        PlaceState::Stopped => "stopped".into(),
        PlaceState::Done => match (&place.note, place.found) {
            (Some(note), _) => note.clone().into(),
            (None, 0) => "none".into(),
            (None, n) => n.to_string().into(),
        },
    }
}

/// The column's head: "Looking in 17 places  5 of 17 · Stop" while a scan
/// runs, else "Looked in 17 places  3 days ago"; then the bar.
pub fn header(progress: &Progress, discovery: &Entity<Discovery>, theme: &Theme) -> impl IntoElement + use<> {
    let total = progress.total;
    let title = if progress.running { format!("Looking in {total} places") } else { format!("Looked in {total} places") };
    let right: AnyElement = if progress.running {
        let discovery = discovery.clone();
        h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(format!("{} of {total} ·", progress.done))
            .child(
                Button::new("places-stop")
                    .ghost()
                    .xsmall()
                    .label("Stop")
                    .on_click(move |_, _, cx| discovery.update(cx, |d, cx| d.stop(cx))),
            )
            .into_any_element()
    } else {
        div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .children(progress.finished_at.map(ago))
            .into_any_element()
    };
    let value = if progress.running { progress.fraction() * 100. } else if progress.finished_at.is_some() { 100. } else { 0. };
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .justify_between()
                .min_h(rems(1.5))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(right),
        )
        .child(ProgressBar::new("places-progress").xsmall().value(value).accessibility_label("Places read"))
}

/// The list of places, one row each.
pub fn rows(progress: &Progress, theme: &Theme) -> impl IntoElement + use<> {
    v_flex().gap_0p5().children(progress.places.iter().map(|place| {
        let quiet = matches!(place.state, PlaceState::Waiting | PlaceState::Stopped)
            || (place.state == PlaceState::Done && place.found == 0);
        let looking = place.state == PlaceState::Looking;
        let mark_color = match place.state {
            PlaceState::Done if place.found > 0 => theme.success,
            _ => theme.muted_foreground,
        };
        h_flex()
            .id(SharedString::from(format!("place-{}", place.id)))
            .h(rems(1.375))
            .gap_2()
            .text_sm()
            .child(div().w(rems(0.75)).flex_none().text_color(mark_color).child(mark(place)))
            .child(
                div()
                    .flex_1()
                    .min_w(rems(6.))
                    .truncate()
                    .when(quiet, |d| d.text_color(theme.muted_foreground))
                    .when(looking, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(place.label),
            )
            // The note gives way before the place's name does.
            .child(div().flex_shrink_0().min_w_0().max_w(rems(7.5)).truncate().text_xs().text_color(theme.muted_foreground).child(trailing(place)))
    }))
}

/// The Where Jnana looks dialog: every place, what each gave, Scan again.
struct WhereJnanaLooks {
    _discovery: Subscription,
}

impl Render for WhereJnanaLooks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let discovery = Discovery::global(cx);
        let progress = discovery.read(cx).progress().clone();
        v_flex()
            .id("where-jnana-looks")
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Jnana only reads these, on this computer; nothing leaves it except the read-only sign-in try to each database."),
            )
            .child(header(&progress, &discovery, &theme))
            .child(rows(&progress, &theme))
    }
}

/// Opens Where Jnana looks… over the window.
pub fn open_where_jnana_looks(window: &mut Window, cx: &mut App) {
    let discovery = Discovery::global(cx);
    let view = cx.new(|cx| WhereJnanaLooks { _discovery: cx.observe(&discovery, |_, _, cx| cx.notify()) });
    let width = rems(30.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, cx| {
        let running = Discovery::global(cx).read(cx).progress().running;
        let scan = Discovery::global(cx);
        dialog
            .w(width)
            .title("Where Jnana looks")
            .child(view.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .when(!running, |row| {
                        row.child(
                            Button::new("where-scan-again")
                                .outline()
                                .label("Scan again")
                                .on_click(move |_, _, cx| scan.update(cx, |d, cx| d.scan_again(cx))),
                        )
                    })
                    .child(
                        Button::new("where-done")
                            .primary()
                            .label("Done")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}
