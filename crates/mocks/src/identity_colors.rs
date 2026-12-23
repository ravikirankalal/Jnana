//! Phase 25: a colour of its own for the user and for the agent, each used
//! for nothing else in the app. Today the user's mark is muted grey and the
//! agent's is the theme's primary blue, which also colours buttons,
//! selection and links, so neither says "this was them" by colour alone. This
//! board lays out every colour that already carries a meaning, with its hue,
//! then the candidates for the two identities, each with the nearest taken
//! colour and how many degrees of hue away it is, so the choice is made on
//! the numbers and not by eye alone. Nothing here is drawn from a token yet:
//! the candidates are the board's own until one is approved and moves into
//! `Accent`.
//!
//! Not here: the marks' sizes and places (`agent-kinds-list`,
//! `terminal-line`), and the final tokens (`crates/ui/src/accents.rs`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::assets::IconName;
use gpui_kit::{AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems, rgb};
use jnana_ui::system::SectionHeader;
use jnana_ui::{Accent, AppIcon};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "every person mark and agent mark in the app", opens: "the same marks in their own colours (Agent panel rows, terminal blocks, strips, the Agent page)", new: true },
];

pub const IDENTITY_COLORS: Board = Board {
    id: "identity-colors",
    phase: "25",
    title: "A colour of its own for you and for the agent",
    note: "Top: every colour that already means something, with its hue in degrees (the theme's own tones, then the fixed accents). Today the agent is the theme's primary blue (shared with buttons and selection) and you are muted grey. Below: sixteen candidates around the colour wheel (and one neutral, Sand), each shown on the person mark and the agent mark in its colour, with the nearest taken colour and the hue distance to it. Pick one for you and one for the agent (any two, they are listed independently); the two must also differ from each other. \
           What to look at: the distance (the wheel is full: only one gap, 95°–137°, is 25° clear of every colour in use, so almost any pick shares a hue with something; you said the rest can change later, so pick freely and the colour it shares a hue with moves or merges afterwards; the board marks those, informationally), and the marks themselves at icon size. The ink is never the only signal: the marks keep their glyphs and labels. \
           Bottom: eight glyphs for the agent (today's Bot first), each at the mark's size and at 1.5 rem, in the ink, with what it says; the colour is chosen above, the glyph here, independently. \
           Decision made: You = Emerald (dark 0x5BD68B, light 0x166B38, darkened for the dimmed light paper), Agent = Violet (dark 0xA58CFF, light 0x5B38C9), and the agent's glyph is Sparkles. They are now `Accent::You` and `Accent::Agent`, replace the muted grey and the primary blue on the person and agent marks (and `Tone::Agent`), and a test keeps the two 25° or more apart; the candidates stay here for reference.",
    entry_points: OPENS,
    size: (760., 1700.),
    root: "identity-colors",
    render: identity_colors,
};

/// A candidate: its name and its colour in the dark and the light theme.
struct Candidate {
    name: &'static str,
    dark: u32,
    light: u32,
}

/// Sixteen candidates, in order around the colour wheel from red, plus a
/// neutral (Sand), so the user can pick freely for both marks.
const CANDIDATES: [Candidate; 16] = [
    Candidate { name: "Crimson", dark: 0xFF7A8A, light: 0xC42B45 },
    Candidate { name: "Coral", dark: 0xFF9B7A, light: 0xC4492A },
    Candidate { name: "Tangerine", dark: 0xFFB070, light: 0xB85A0A },
    Candidate { name: "Gold", dark: 0xF2D15C, light: 0x8A6D00 },
    Candidate { name: "Sand", dark: 0xD9C7A0, light: 0x7A6536 },
    Candidate { name: "Chartreuse", dark: 0xB4E05A, light: 0x5D8A0C },
    Candidate { name: "Lime", dark: 0x9BE564, light: 0x3F8A12 },
    Candidate { name: "Emerald", dark: 0x5BD68B, light: 0x166B38 },
    Candidate { name: "Mint", dark: 0x6FE0B0, light: 0x14805A },
    Candidate { name: "Cyan", dark: 0x5FD6E8, light: 0x0B7A8C },
    Candidate { name: "Sky", dark: 0x7CC4FF, light: 0x1F6FB3 },
    Candidate { name: "Cobalt", dark: 0x6C8CFF, light: 0x2A4FC9 },
    Candidate { name: "Indigo", dark: 0x8A94FF, light: 0x4147C9 },
    Candidate { name: "Violet", dark: 0xA58CFF, light: 0x5B38C9 },
    Candidate { name: "Orchid", dark: 0xD58CFF, light: 0x8E2FC0 },
    Candidate { name: "Pink", dark: 0xFF8FC8, light: 0xC21F7E },
];

fn degrees(c: Hsla) -> f32 {
    c.h * 360.
}

/// The shortest way round the hue wheel, in degrees.
fn apart(a: Hsla, b: Hsla) -> f32 {
    let d = (degrees(a) - degrees(b)).abs();
    d.min(360. - d)
}

/// Every colour that already carries a meaning, in the current theme.
fn taken(cx: &App) -> Vec<(&'static str, Hsla)> {
    let theme = cx.theme();
    vec![
        ("Primary (also the agent today)", theme.primary),
        ("Success", theme.success),
        ("Warning", theme.warning),
        ("Danger", theme.danger),
        ("Info", theme.info),
        ("Run time", Accent::RunTime.color(cx)),
        ("Rolled back", Accent::RolledBack.color(cx)),
        ("Schema change", Accent::Schema.color(cx)),
        ("Code run", Accent::CodeBlock.color(cx)),
        ("Terminal tab", Accent::TabTerminal.color(cx)),
        ("Query tab", Accent::TabQuery.color(cx)),
        ("Table tab", Accent::TabTable.color(cx)),
    ]
}

fn swatch(color: Hsla) -> gpui_kit::Div {
    div().flex_none().size(rems(1.)).rounded(rems(0.25)).bg(color)
}

fn taken_row(id: String, name: &'static str, color: Hsla, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Image)
        .aria_label(format!("Taken: {name}, {:.0} degrees", degrees(color)))
        .w(rems(17.))
        .items_center()
        .gap_2()
        .text_xs()
        .child(swatch(color))
        .child(div().flex_1().text_color(theme.foreground).child(name))
        .child(div().flex_none().text_color(theme.muted_foreground).child(format!("{:.0}°", degrees(color))))
        .into_any_element()
}

fn candidate_row(c: &Candidate, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color: Hsla = rgb(if theme.is_dark() { c.dark } else { c.light }).into();
    let (nearest, gap) = taken(cx).into_iter().map(|(n, t)| (n, apart(color, t))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(("", 360.));
    let close = gap < 25.;
    h_flex()
        .id(SharedString::from(format!("identity-{}", c.name.to_lowercase())))
        .test_support()
        .role(Role::Image)
        .aria_label(format!("Candidate colour {}: nearest taken colour {nearest}, {gap:.0} degrees away", c.name))
        .w_full()
        .items_center()
        .gap_3()
        .py_1p5()
        .border_t_1()
        .border_color(theme.border)
        .child(div().flex_none().w(rems(7.)).text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(c.name))
        .child(Icon::new(AppIcon::You).size(rems(1.)).text_color(color))
        .child(Icon::new(AppIcon::Agent).size(rems(1.)).text_color(color))
        .child(swatch(color))
        .child(div().flex_none().w(rems(3.)).text_xs().text_color(theme.muted_foreground).child(format!("{:.0}°", degrees(color))))
        .child(div().flex_1().text_xs().text_color(if close { theme.warning } else { theme.muted_foreground }).child(format!("nearest: {nearest}, {gap:.0}° away{}", if close { format!(" (shares a hue with {nearest}, which could change)") } else { String::new() })))
        .into_any_element()
}

/// The agent's glyph candidates: today's Bot, then others from the same
/// icon family (Lucide), with what each says.
const AGENT_ICONS: [(&str, IconName, &str); 8] = [
    ("Bot", IconName::Bot, "today: a robot head; reads as a chatbot, not as someone doing work on your database"),
    ("Sparkles", IconName::Sparkles, "AI by convention; widely used, so it reads at a glance, but it is also the generic 'magic' mark"),
    ("Brain circuit", IconName::BrainCircuit, "thinking machine; detailed, so it needs the larger size to read"),
    ("Orbit", IconName::Orbit, "something that works around your data on its own; abstract, no face"),
    ("Wand sparkles", IconName::WandSparkles, "does things for you; suggests magic more than care"),
    ("Atom", IconName::Atom, "a unit of work; abstract, reads as science"),
    ("Circuit board", IconName::CircuitBoard, "a machine; reads as hardware"),
    ("Workflow", IconName::Workflow, "steps handed on; says what it does (runs steps) and matches the code-run idea"),
];

fn agent_icon_row(name: &'static str, icon: IconName, says: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id(SharedString::from(format!("identity-icon-{}", name.to_lowercase().replace(' ', "-"))))
        .test_support()
        .role(Role::Image)
        .aria_label(format!("Agent glyph {name}: {says}"))
        .w_full()
        .items_center()
        .gap_3()
        .py_1()
        .border_t_1()
        .border_color(theme.border)
        .child(div().flex_none().w(rems(7.)).text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(name))
        .child(Icon::new(icon.clone()).size(rems(0.875)).text_color(theme.foreground))
        .child(Icon::new(icon).size(rems(1.5)).text_color(theme.foreground))
        .child(div().flex_1().text_xs().text_color(theme.muted_foreground).child(says))
        .into_any_element()
}

fn identity_colors(_: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme();
    let rows = taken(cx);
    let half = rows.len().div_ceil(2);
    let (left, right) = rows.split_at(half);
    v_flex()
        .id(IDENTITY_COLORS.root)
        .w_full()
        .child(SectionHeader::new("identity-colors-taken-header", "Colours that already mean something").meta("hue in degrees"))
        .child(
            h_flex()
                .w_full()
                .px_4()
                .py_3()
                .gap_6()
                .items_start()
                .child(v_flex().gap_1p5().children(left.iter().map(|(n, c)| taken_row(format!("identity-taken-{}", n.to_lowercase().replace(' ', "-")), n, *c, cx))))
                .child(v_flex().gap_1p5().children(right.iter().map(|(n, c)| taken_row(format!("identity-taken-{}", n.to_lowercase().replace(' ', "-")), n, *c, cx)))),
        )
        .child(SectionHeader::new("identity-colors-candidates-header", "Candidates for you and the agent").meta("person mark, agent mark"))
        .child(v_flex().w_full().px_4().py_2().children(CANDIDATES.iter().map(|c| candidate_row(c, cx))))
        .child(
            div()
                .px_4()
                .pt_2()
                .pb_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Today: you are muted grey, the agent is Primary blue (shared with buttons, selection and links)."),
        )
        .child(SectionHeader::new("identity-colors-icons-header", "A better icon for the agent").meta("at the mark's size and larger"))
        .child(v_flex().w_full().px_4().py_2().children(AGENT_ICONS.into_iter().map(|(n, i, s)| agent_icon_row(n, i, s, cx))))
        .test_support()
        .into_any_element()
}
