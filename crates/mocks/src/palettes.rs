//! The candidate light palettes of board "light-theme", and putting one on the
//! app while that board is looked at: each is a list of colour swaps over the
//! shipped theme file, which stays as it is.
//!
//! Not here: the shipped themes (`jnana-ui`'s `themes/jnana.json`), the screen
//! they are judged on (`light_theme.rs`) or the switch that picks one (the
//! app's Mocks window).

use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeSet};

/// The board whose palette can be switched.
pub const PALETTE_BOARD: &str = "light-theme";

/// One light palette.
pub struct Palette {
    /// The switch's word for it.
    pub name: &'static str,
    /// `(shipped colour, its replacement)`; every use of the colour follows,
    /// an alpha suffix kept. Colours not listed (ink, lapis) stay.
    pub swaps: &'static [(&'static str, &'static str)],
    /// Lapis used as text (links, matched letters), where it has to darken.
    pub link: Option<&'static str>,
}

pub const PALETTES: [Palette; 3] = [
    Palette { name: "Now", swaps: &[], link: None },
    Palette {
        name: "A: dimmed",
        swaps: &[
            // Surfaces: the work surface, then chrome a clear step behind it.
            ("#F7F7F4", "#EDEDE8"),
            ("#EFEFEA", "#DFDFD9"),
            ("#F1F1EC", "#E7E7E2"),
            ("#FBFBF9", "#F4F4F0"),
            ("#EAEAE4", "#DADAD3"),
            ("#E5E5DF", "#D8D8D1"),
            ("#EFEFE9", "#E5E5DF"),
            ("#DADAD2", "#C6C6BD"),
            ("#D0D0C7", "#BDBDB3"),
            // Text and states, darkened to stay readable on them.
            ("#5B616C", "#4B515C"),
            ("#9A9EA6", "#666A73"),
            ("#7C818A", "#585D66"),
            ("#16679F", "#125583"),
            ("#7D6A4F", "#665640"),
            ("#5C6B10", "#4B570D"),
            ("#2E8070", "#22665A"),
            ("#8F5A0D", "#794C0B"),
            ("#7C4E0B", "#6A4209"),
            ("#B3362F", "#9E2F29"),
            ("#9E2F29", "#8A2924"),
        ],
        link: Some("#2850BD"),
    },
    Palette {
        name: "B: dimmer",
        swaps: &[
            ("#F7F7F4", "#E3E3DD"),
            ("#EFEFEA", "#D2D2CB"),
            ("#F1F1EC", "#DCDCD6"),
            ("#FBFBF9", "#ECECE7"),
            ("#EAEAE4", "#CDCDC5"),
            ("#E5E5DF", "#CBCBC3"),
            ("#EFEFE9", "#DADAD3"),
            ("#DADAD2", "#B7B7AD"),
            ("#D0D0C7", "#ADADA3"),
            ("#5B616C", "#424853"),
            ("#9A9EA6", "#5D616A"),
            ("#7C818A", "#4C515A"),
            ("#16679F", "#0F4A73"),
            ("#7D6A4F", "#584A37"),
            ("#5C6B10", "#414C0B"),
            ("#2E8070", "#1D584E"),
            ("#8F5A0D", "#694209"),
            ("#7C4E0B", "#5A3807"),
            ("#B3362F", "#8A2924"),
            ("#9E2F29", "#77231F"),
        ],
        link: Some("#2447A8"),
    },
];

/// The theme file with `swaps` made, each colour once.
fn swapped(file: &str, swaps: &[(&str, &str)]) -> String {
    let mut pieces = file.split('#');
    let mut out = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let to = piece.get(..6).and_then(|hex| swaps.iter().find(|(from, _)| &from[1..] == hex));
        match to {
            Some((_, to)) => {
                out.push_str(to);
                out.push_str(&piece[6..]);
            }
            None => {
                out.push('#');
                out.push_str(piece);
            }
        }
    }
    out
}

/// Palette `index`'s light theme.
fn config(index: usize) -> ThemeConfig {
    let palette = &PALETTES[index];
    let set: ThemeSet = serde_json::from_str(&swapped(jnana_ui::theme_file(), palette.swaps)).expect("the swapped theme parses");
    let mut light = set.themes.into_iter().find(|t| t.name == "Jnana Light").expect("the light theme");
    if let Some(link) = palette.link {
        light.colors.link = Some(link.into());
        light.colors.link_active = Some(link.into());
        light.colors.list_highlight_foreground = Some(link.into());
    }
    light
}

/// Makes palette `index` the app's light theme (0 puts the shipped one back).
/// The mode in use stays; it shows in the light one.
pub fn show_palette(index: usize, cx: &mut App) {
    Theme::global_mut(cx).light_theme = Rc::new(config(index));
    let mode = cx.theme().mode;
    Theme::change(mode, None, cx);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{Hsla, TestAppContext};

    use super::*;

    fn luminance(c: Hsla) -> f32 {
        let c = c.to_rgb();
        let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        (luminance(a).max(luminance(b)) + 0.05) / (luminance(a).min(luminance(b)) + 0.05)
    }

    /// The text and state colours of the theme in use against its surfaces.
    fn table(cx: &App) -> (Vec<(&'static str, Vec<f32>)>, f32) {
        let theme = cx.theme();
        let syntax = |name: &str| theme.highlight_theme.style.syntax.style(name).and_then(|s| s.color).expect("a syntax colour");
        let surfaces = [theme.background, theme.sidebar, theme.table_even, theme.popover, theme.list_hover, theme.muted];
        let colours = [
            ("ink", theme.foreground),
            ("muted", theme.muted_foreground),
            ("lapis", theme.primary),
            ("link", theme.link),
            ("danger", theme.danger),
            ("warning", theme.warning),
            ("success", theme.success),
            ("comment", syntax("comment")),
            ("keyword", syntax("keyword")),
            ("string", syntax("string")),
            ("type", syntax("type")),
        ];
        (colours.map(|(n, c)| (n, surfaces.map(|s| contrast(c, s)).to_vec())).to_vec(), contrast(theme.primary, theme.foreground))
    }

    /// Both candidates keep text and states at AA on every surface, lapis (as
    /// a mark) at 3:1 or more, and the ink and lapis as shipped; going back to
    /// the first gives the shipped theme again, and dark is never touched.
    #[gpui_kit::test]
    fn candidates_read_at_aa_and_the_shipped_theme_comes_back(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
        });
        let shipped = cx.update(|cx| (cx.theme().background, cx.theme().sidebar, cx.theme().foreground, cx.theme().primary));
        let dark = cx.update(|cx| {
            Theme::change(ThemeMode::Dark, None, cx);
            let dark = cx.theme().background;
            Theme::change(ThemeMode::Light, None, cx);
            dark
        });
        for (i, palette) in PALETTES.iter().enumerate() {
            cx.update(|cx| {
                show_palette(i, cx);
                let (rows, mark_on_ink) = table(cx);
                eprintln!("== {} (work, chrome, stripe, popover, hover, fill); lapis:ink {mark_on_ink:.2}", palette.name);
                for (name, ratios) in &rows {
                    eprintln!("{name:8} {}", ratios.iter().map(|r| format!("{r:6.2}")).collect::<String>());
                }
                if i == 0 {
                    return;
                }
                assert_eq!((cx.theme().foreground, cx.theme().primary), (shipped.2, shipped.3), "{}", palette.name);
                assert!(luminance(cx.theme().background) < luminance(shipped.0), "{}: dimmer", palette.name);
                for (name, ratios) in &rows {
                    // Lapis as a fill or a mark needs 3:1; as text it is "link".
                    let least = if *name == "lapis" { 3. } else { 4.5 };
                    assert!(ratios.iter().all(|r| *r >= least), "{} {name}: {ratios:?}", palette.name);
                }
            });
        }
        cx.update(|cx| {
            show_palette(0, cx);
            assert_eq!((cx.theme().background, cx.theme().sidebar, cx.theme().foreground, cx.theme().primary), shipped);
            Theme::change(ThemeMode::Dark, None, cx);
            assert_eq!(cx.theme().background, dark);
        });
    }
}
