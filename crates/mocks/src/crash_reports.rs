//! Phase 27, crash and bug reports (docs/PHASE27.md): the question asked
//! once, Report a problem and its outcomes, the Privacy group in
//! Preferences > About, and one sent report as it was sent.
//!
//! Not here: capturing, storing or sending a report (`crates/report`, not
//! built), or wiring any of this into the app (not before approval).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A crash is the warning tone, sent is success; the
//!   question and the report itself stay in plain ink.
//! - Type: the dialogs' own sizes; the sent report in the code face.
//! - Layout: every dialog is one centred column under one large glyph;
//!   settings and the sent list are rows.
//! - Principles: one bold idea, what is never sent is a row of struck
//!   glyphs, not a paragraph. Words only where a glyph can't say it.

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window,
    div, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{ActionCard, EmptyState, ExactText, IconButton, IconTiles, ListRow, SectionHeader, SettingGroup, SettingRow, Tone};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the first launch, once", opens: "the question: Send crash reports?", new: true },
    EntryPoint { place: "the launch after a crash, while the question is unanswered", opens: "the same question, saying Jnana closed unexpectedly", new: true },
    EntryPoint { place: "the palette: Report a problem (no shortcut; no new key)", opens: "the Report a problem dialog", new: true },
    EntryPoint { place: "Preferences (⌘; or ⌘,) > About > Privacy", opens: "the switch, Report a problem and the sent reports", new: true },
    EntryPoint { place: "a sent report's row, and See the report in a dialog", opens: "the report exactly as sent", new: true },
    EntryPoint { place: "the rail's foot: About Jnana", opens: "Preferences > About, where Privacy now is", new: false },
    EntryPoint { place: "an app menu", opens: "nothing: Jnana sets no menus, so none is added", new: false },
];

pub const CRASH_REPORTS: Board = Board {
    id: "crash-reports",
    phase: "27",
    title: "Crash and bug reports: the question, Report a problem, Privacy",
    note: "Nothing is sent before the answer is yes. The struck glyphs are what a report never holds.",
    entry_points: OPENS,
    size: (760., 3600.),
    root: "crash-reports",
    render: crash_reports,
};

const WORDS: &str = "The result grid stopped scrolling after I filtered a column.";

const SENT: &str = r#"{
  "event_id": "9f3c2a7d5b1e4f0c8a6d2e4b7c1a9f35",
  "timestamp": "2026-12-22T09:14:07Z",
  "platform": "rust",
  "release": "jnana@0.1.0-alpha.18+46948f6a",
  "tags": { "kind": "crash" },
  "user": {
    "id": "b41e6c0a-2f7d-4c19-9a53-7e0d1c8f5a22"
  },
  "contexts": {
    "os": { "name": "macOS", "version": "15.2" },
    "device": { "arch": "arm64" }
  },
  "exception": { "values": [{
    "type": "panic",
    "stacktrace": { "frames": [
      { "function": "jnana::workspace::render" },
      { "function": "jnana_query::tab::render",
        "filename": "crates/query/src/tab.rs",
        "lineno": 212 }
    ] }
  }] }
}"#;

/// One state: its heading and the drawing, centred.
fn state(id: &'static str, title: &'static str, body: impl IntoElement) -> AnyElement {
    v_flex()
        .w_full()
        .child(SectionHeader::new(id, title))
        .child(h_flex().w_full().justify_center().px_4().py_3().child(body))
        .into_any_element()
}

fn never(id: &'static str) -> IconTiles {
    IconTiles::new(id)
        .caption("Never sent")
        .tile(AppIcon::Query, "SQL")
        .tile(AppIcon::Table, "Results")
        .tile(AppIcon::Lock, "Passwords")
        .tile(AppIcon::Database, "Servers")
        .tile(AppIcon::Scripts, "Your files")
        .never()
}

fn ask() -> ActionCard {
    ActionCard::dialog("cr-ask", "Send crash reports?")
        .hero(AppIcon::Bug, Tone::Normal)
        .line("After a crash or a Jnana error.")
        .tiles(never("cr-ask-never"))
        .more("See what a report holds")
        .quiet("Don't send")
        .primary("Send reports")
}

fn after_crash() -> ActionCard {
    ActionCard::dialog("cr-crashed", "Jnana closed unexpectedly")
        .hero(AppIcon::Warning, Tone::Warning)
        .line("Send this report, and later ones by itself?")
        .tiles(never("cr-crashed-never"))
        .more("See the report")
        .quiet("Don't send")
        .primary("Send reports")
}

fn report(window: &mut Window, cx: &mut App) -> ActionCard {
    let words = window.use_keyed_state("cr-words", cx, |window, cx| {
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(4).default_value(WORDS));
        text
    });
    let words = words.read(cx).clone();
    ActionCard::dialog("cr-report", "Report a problem")
        .hero(AppIcon::Bug, Tone::Normal)
        .field(div().id("cr-report-words").test_support().w_full().child(Textarea::new(&words)))
        .tiles(
            IconTiles::new("cr-report-with")
                .caption("Sent with your words")
                .tile(AppIcon::Brand, "Jnana")
                .tile(AppIcon::Computer, "macOS, chip")
                .tile(AppIcon::Lasts, "Time")
                .tile(AppIcon::Identity, "Random ID"),
        )
        .more("See the report")
        .quiet("Cancel")
        .primary("Send")
}

fn sent() -> ActionCard {
    ActionCard::dialog("cr-sent", "Report sent").hero(AppIcon::Success, Tone::Success).primary("Done")
}

fn not_sent() -> ActionCard {
    ActionCard::dialog("cr-failed", "Couldn't send")
        .hero(AppIcon::Warning, Tone::Warning)
        .line("Nothing was sent. Your words are still here.")
        .quiet("Close")
        .primary("Try again")
}

fn switch_row(id: &'static str, on: bool) -> SettingRow {
    SettingRow::new(id, "Send crash reports")
        .hint(if on { "Crashes and Jnana's own errors." } else { "Off. Report a problem still works." })
        .control(Switch::new(SharedString::from(format!("{id}-switch"))).accessibility_label("Send crash reports").checked(on).small())
}

fn report_row(id: &'static str) -> SettingRow {
    SettingRow::new(id, "Report a problem")
        .control(IconButton::labelled(SharedString::from(format!("{id}-open")), AppIcon::Bug, "Report…").outline())
}

fn sent_row(id: &'static str, icon: AppIcon, what: &'static str, when: &'static str, cx: &App) -> ListRow {
    let muted = cx.theme().muted_foreground;
    ListRow::new(id, what)
        .leading(Icon::new(icon).small().text_color(muted))
        .meta([when])
        .trailing(Icon::new(AppIcon::Forward).small().text_color(muted))
}

fn preferences(cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_4()
        .child(SettingGroup::new("cr-on").title("Privacy").row(switch_row("cr-on-switch-row", true)).row(report_row("cr-on-report")))
        .child(
            SettingGroup::new("cr-list")
                .title("Sent reports")
                .row(sent_row("cr-list-crash", AppIcon::Bug, "Crash", "Today at 09:14", cx).selected(true))
                .row(sent_row("cr-list-error", AppIcon::Warning, "Jnana error", "19 Dec at 18:40", cx))
                .row(sent_row("cr-list-words", AppIcon::Write, "Your report", "18 Dec at 11:02", cx)),
        )
        .child(SettingGroup::new("cr-off").title("Privacy").row(switch_row("cr-off-switch-row", false)).row(report_row("cr-off-report")))
        .child(SettingGroup::new("cr-empty").title("Sent reports").row(EmptyState::new("cr-empty-state", AppIcon::Send, "No reports sent")))
        .child(SettingGroup::new("cr-nokey").title("Privacy").row(SettingRow::new("cr-nokey-row", "Reporting is off in this build")))
        .into_any_element()
}

fn as_sent() -> ActionCard {
    ActionCard::dialog("cr-exact", "Crash report")
        .hero(AppIcon::Bug, Tone::Normal)
        .line("Sent today at 09:14.")
        .field(ExactText::new("cr-exact-text", SENT))
        .quiet("Close")
}

fn crash_reports(window: &mut Window, cx: &mut App) -> AnyElement {
    let report = report(window, cx);
    let cx: &App = cx;
    v_flex()
        .id(CRASH_REPORTS.root)
        .w_full()
        .gap(rems(0.5))
        .child(state("cr-s1", "1. First launch", ask()))
        .child(state("cr-s2", "2. After a crash, not yet answered", after_crash()))
        .child(state("cr-s3", "3. Report a problem", report))
        .child(state("cr-s4", "Sent", sent()))
        .child(state("cr-s5", "Couldn't send", not_sent()))
        .child(state("cr-s6", "4. Preferences > About: on, sent reports, off, none sent, no key", preferences(cx)))
        .child(state("cr-s7", "5. One report, as sent", as_sent()))
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Context, Render, TestAppContext, WindowBounds, WindowOptions, px, size};

    use super::*;

    struct Host;
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(crate::frame(&CRASH_REPORTS, window, cx))
        }
    }

    /// Every state is drawn whole inside the board's frame (it clips what
    /// does not fit).
    #[gpui_kit::test]
    fn every_state_fits_the_frame(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            cx.set_reduce_motion(true);
        });
        let (w, h) = CRASH_REPORTS.size;
        let (window, _host) = cx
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
            let last = window.find("cr-exact").bounds();
            assert!(last.bottom() <= px(h), "the last state ends at {:?}, past the frame's {h}", last.bottom());
            for id in ["cr-ask", "cr-ask-never", "cr-report", "cr-report-with", "cr-exact-text"] {
                let b = window.find(id).bounds();
                assert!(b.left() >= px(0.) && b.right() <= px(w), "{id} spans {:?} to {:?}", b.left(), b.right());
            }
            // The five struck tiles stand in one row of their dialog.
            let (card, tiles) = (window.find("cr-ask").bounds(), window.find("cr-ask-never-4-never").bounds());
            assert!(card.contains(&tiles.center()));
            let (first, fifth) = (window.find("cr-ask-never-0-never").bounds(), window.find("cr-ask-never-4-never").bounds());
            assert_eq!(first.top(), fifth.top(), "one row");
        })
        .expect("the window is open");
    }
}
