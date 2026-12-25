//! The start view's head, as board `start-view` draws it: the page's name,
//! the scan in one line (progress and Stop while it runs; when it ran, Scan
//! again and Where Jnana looks… after), and on the first start what Jnana
//! does with what it reads.
//!
//! Not here: the places one by one (`crate::places`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, rems};
use jnana_ui::system::{Caption, ScanStrip};

use super::{LOOKING_OFF, TARGET};
use crate::discovery::{Discovery, PlaceState, Progress};
use crate::places;

/// What a scan does, said on the first start.
pub(super) const PROMISE: &str = "Jnana only reads these places, then signs in once to databases on this computer to see whether it can. It changes nothing.";

/// A quiet button beside the words it belongs to.
pub(super) fn small(id: &'static str, label: &'static str) -> Button {
    Button::new(id).ghost().xsmall().h(rems(TARGET)).label(label)
}

/// When the last scan ran, as the line says it.
pub(super) fn looked(progress: &Progress, scanned: bool) -> String {
    let total = progress.total;
    let Some(at) = progress.finished_at else {
        return if scanned { format!("Looked in {total} places") } else { "Jnana hasn’t looked for databases on this computer yet.".into() };
    };
    let recent = at.elapsed().is_ok_and(|e| e.as_secs() < 12 * 3600);
    let when = if recent { format!("at {}", jnana_ui::status::clock(at)) } else { places::ago(at) };
    if progress.places.iter().any(|p| p.state == PlaceState::Stopped) {
        format!("Stopped after {} of {total} places {when}", progress.done)
    } else {
        format!("Looked in {total} places {when}")
    }
}

fn scan_line(progress: &Progress, cx: &App) -> AnyElement {
    let line = h_flex().w_full().min_h(rems(TARGET)).items_center();
    let discovery = Discovery::try_global(cx);
    if progress.running {
        let words = progress.now.as_ref().map_or_else(|| "Looking for databases".to_string(), |now| format!("Looking in {now}"));
        let strip = ScanStrip::new("start-scan", words)
            .count(format!("{} of {} places", progress.done, progress.total))
            .progress(progress.fraction())
            .compact();
        let stop = small("start-stop", "Stop").on_click(move |_, _, cx| {
            if let Some(d) = &discovery {
                d.update(cx, |d, cx| d.stop(cx));
            }
        });
        return line.gap_2().child(strip).child(stop).into_any_element();
    }
    let off = crate::discovery::scanning_off();
    let scanned = discovery.as_ref().is_some_and(|d| d.read(cx).has_scanned());
    let words: SharedString = if off { LOOKING_OFF.into() } else { looked(progress, scanned).into() };
    let again = small("start-again", "Scan again")
        .disabled(off)
        .on_click(move |_, _, cx| {
            if let Some(d) = &discovery {
                d.update(cx, |d, cx| d.scan_again(cx));
            }
        });
    let again = if off { again.tooltip("Looking for databases is off for this run (JNANA_NO_DISCOVERY).") } else { again };
    line.flex_wrap()
        .gap_1()
        .child(Caption::new("start-looked", words))
        .child(again)
        .child(small("start-where", "Where Jnana looks…").on_click(|_, window, cx| places::open_where_jnana_looks(window, cx)))
        .into_any_element()
}

/// The page's name, the scan's line and, on the first start, the promise.
pub(super) fn head(progress: &Progress, cx: &App) -> AnyElement {
    let first = !crate::discovery::scanning_off() && Discovery::try_global(cx).is_some_and(|d| d.read(cx).is_first_run());
    v_flex()
        .w_full()
        .gap_1()
        .child(Label::new("Connect to a database").id("start-title").text_xl().line_height(rems(1.75)).font_weight(FontWeight::SEMIBOLD))
        .child(gpui_kit::div().id("start-scan-line").test_support().w_full().child(scan_line(progress, cx)))
        .children(first.then(|| Caption::new("start-promise", PROMISE)))
        .into_any_element()
}
