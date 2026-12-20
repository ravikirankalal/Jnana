//! Phase 25: four font sets for one Terminal block, side by side, so the
//! user can choose how the name, the reason, the times, the statement and the
//! result are set. Each option draws the board's agent block (the same one as
//! `terminal-line`) in its own faces; only the fonts and sizes differ.
//!
//! Inter and JetBrains Mono ship with the app. The other families are the
//! Mac's own (the system SF and SF Mono, by their internal names `.SystemUIFont`
//! and `.SF NS Mono`; Menlo, Avenir Next, Georgia): not on Linux, where GPUI
//! substitutes another face, so judge this board on the Mac.
//!
//! Not here: the block's layout (`terminal_line.rs`), the app's font setting.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div};
use jnana_ui::tabular_figures;

use crate::terminal_line::{Face, Faces, agent_block};
use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[EntryPoint { place: "Preferences › Appearance (not built)", opens: "the chosen set for the Terminal tab", new: true }];

pub const FONTS: Board = Board {
    id: "terminal-fonts",
    phase: "25",
    title: "Terminal tab: four font sets",
    note: "The same agent block in four sets of faces. Each part has its own job: the name is a label (semibold, a touch larger than the rest), the reason is prose (muted, a lighter face is allowed), the times are figures (a face with fixed-width digits, small), the statement is code (a code face, the largest of the block's text, the SQL colours), the result is data (a code face one step smaller so a wide table fits). \
           A (today): Inter for everything written, JetBrains Mono for code and result. B (one family for figures and code): Inter for the name and reason, JetBrains Mono also for the times, so every digit on the right edge lines up with the code. C (the Mac's own): SF for the name and reason, SF Mono for the times and the statement, Menlo for the result. D (a voice for the reason): Avenir Next for the name, Georgia for the agent's reason so it reads as the agent speaking, Menlo for the times, the statement and the result. \
           Sizes are printed in each caption (name, reason, times in px; statement and result in px). Inter and JetBrains Mono ship with the app; SF, Menlo, Avenir Next and Georgia are the Mac's, so the choice D and C cost no download.",
    entry_points: OPENS,
    size: (760., 1280.),
    root: "terminal-fonts",
    render: fonts,
};

fn face(family: &'static str, size: f32) -> Face {
    Face { family: SharedString::from(family), size }
}

/// A caption under which an option's block stands.
fn option(id: &'static str, block_id: &'static str, title: &'static str, detail: String, f: &Faces, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .w_full()
        .child(
            h_flex()
                .w_full()
                .px_4()
                .py_2()
                .gap_3()
                .bg(theme.title_bar)
                .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_sm().text_color(theme.foreground).child(title))
                .child(div().min_w_0().text_xs().font_features(tabular_figures()).text_color(theme.muted_foreground).child(detail)),
        )
        .child(agent_block(block_id, f, cx))
        .into_any_element()
}

fn fonts(_: &mut Window, cx: &mut App) -> AnyElement {
    let m = cx.theme().mono_font_size;
    let px = |scale: f32| (f32::from(m) * scale).round();
    let today = Faces::today(cx);
    let ui = |rem: f32| (rem * 16.).round();
    let a = option("tf-a", "tf-a-block", "A  Today", format!("Inter {} · {} · times 12  /  JetBrains Mono statement {} · result {}", ui(0.8667), ui(0.8667), px(14. / 13.), px(1.)), &today, cx);
    let b = Faces {
        name: face("Inter", 0.875),
        reason: face("Inter", 0.8125),
        time: face("JetBrains Mono", 0.6875),
        query: face("JetBrains Mono", 14. / 13.),
        result: face("JetBrains Mono", 12.5 / 13.),
    };
    let b = option("tf-b", "tf-b-block", "B  One code face for figures", format!("Inter {} · {}  /  JetBrains Mono times 11 · statement {} · result {}", ui(0.875), ui(0.8125), px(14. / 13.), px(12.5 / 13.)), &b, cx);
    let c = Faces {
        name: face(".SystemUIFont", 0.875),
        reason: face(".SystemUIFont", 0.8125),
        // GPUI cannot open SF Mono under either name ("SF Mono" or
        // ".SF NS Mono": "no font found" in the log), so Menlo stands in.
        time: face("Menlo", 0.6875),
        query: face("Menlo", 13.5 / 13.),
        result: face("Menlo", 12. / 13.),
    };
    let c = option("tf-c", "tf-c-block", "C  The Mac's own", format!("SF {} · {}  /  Menlo times 11 · statement {} · result {} (SF Mono cannot be opened)", ui(0.875), ui(0.8125), px(13.5 / 13.), px(12. / 13.)), &c, cx);
    let d = Faces {
        name: face("Avenir Next", 0.9),
        reason: face("Georgia", 0.8125),
        time: face("Menlo", 0.6875),
        query: face("Menlo", 13. / 13.),
        result: face("Menlo", 12. / 13.),
    };
    let d = option("tf-d", "tf-d-block", "D  A voice for the reason", format!("Avenir Next {} / Georgia {}  /  Menlo times 11 · statement {} · result {}", ui(0.9), ui(0.8125), px(1.), px(12. / 13.)), &d, cx);
    v_flex().id(FONTS.root).w_full().child(a).child(b).child(c).child(d).into_any_element()
}
