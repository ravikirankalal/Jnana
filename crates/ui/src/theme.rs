//! Sets up Jnana's look in GPUI Kit (themes, fonts, SQL highlighting,
//! appearance mode), with the colour and word of a connection's environment.
//!
//! Not here: the token values (`themes/jnana.json`, `crate::tokens`), icons
//! (`crate::icons`, `crate::assets`).

use gpui_kit::component::input::CursorBlink;
use gpui_kit::component::{Theme, ThemeMode as KitThemeMode, ThemeRegistry};
use gpui_kit::{App, Window};
use jnana_db::ThemeMode;

use crate::AppPrefs;

const THEMES: &str = include_str!("themes/jnana.json");

/// Bottom toasts' gap from the window's edge: the kit's 16px plus the
/// status bar's 32px (QA D-H).
pub const NOTIFICATION_BOTTOM: gpui_kit::Pixels = gpui_kit::px(48.);

/// The colour of a connection's environment label or dot: red on Production,
/// yellow on Staging, muted text on Development and Local.
pub fn environment_color(env: jnana_db::Environment, theme: &Theme) -> gpui_kit::Hsla {
    use jnana_db::Environment;
    match env {
        Environment::Production => theme.danger,
        Environment::Staging => theme.warning,
        Environment::Development | Environment::Local => theme.muted_foreground,
    }
}

/// The environment's word, shortened in a narrow panel (phase 21, decision
/// 16): the warning stays whole and leaves the name its room.
pub fn environment_word(env: jnana_db::Environment, narrow: bool) -> &'static str {
    use jnana_db::Environment;
    match (env, narrow) {
        (Environment::Production, true) => "Prod",
        (Environment::Staging, true) => "Stg",
        (env, _) => env.label(),
    }
}

/// The approved type: Inter for the interface, JetBrains Mono for SQL, data,
/// identifiers and timings. Embedded so every platform draws the same letters
/// (both under the SIL Open Font License; texts beside the files).
const FONTS: [&[u8]; 9] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// Inter Medium's file, for what draws its letters from their outlines.
pub(crate) const INTER_MEDIUM: &[u8] = FONTS[2];

/// The SQL grammar's (tree-sitter-sequel) highlight captures for data types
/// (`@type.builtin`: integer, numeric, varchar…) and type qualifiers
/// (`@type.qualifier`: stats, check, local…). The kit's syntax theme has a
/// fixed set of names and resolves an unknown `type.builtin` to `type` by
/// prefix, and `type` is the table names' colour (Plum, canvas 7.12). So
/// both are renamed to [`SQL_TYPE_CAPTURE`], a name in the kit's set that SQL
/// never uses, which the theme draws in the keyword colour at normal weight.
const SQL_TYPE_CAPTURES: [&str; 2] = ["@type.builtin", "@type.qualifier"];

/// The theme name that carries the data-type colour in SQL (see
/// [`SQL_TYPE_CAPTURES`]); `syntax.variant` in `themes/jnana.json`.
pub const SQL_TYPE_CAPTURE: &str = "variant";

/// Captures the grammar uses for words the prototype draws as keywords
/// (`renderVals`: `DESC` as a keyword at 500): `@attribute` (asc, desc, nulls,
/// first, last, default, collate…) would be ochre, and `@storageclass`
/// (materialized, temporary, recursive…) and `@conditional` (case, when,
/// then, else) aren't names the kit's theme knows, so they'd be plain.
const SQL_KEYWORD_CAPTURES: [&str; 3] = ["@attribute", "@storageclass", "@conditional"];

/// Patterns put ahead of the grammar's own. For one node the kit keeps the
/// first capture it matched, so:
/// - numbers before the grammar's `(literal) @string` (else 100 is green),
///   decimals too (its `@float` isn't a theme name);
/// - a function's name before the table names' `@type` (else Plum);
/// - a column's qualifier (`o` in `o.total`) as plain text like the column,
///   as the prototype draws it; only table names are Plum (canvas 7.12).
const SQL_FIRST_PATTERNS: &str = r#"
((literal) @number (#match? @number "^[-+]?[0-9]+$"))
((literal) @number (#match? @number "^[-+]?[0-9]*\\.[0-9]*$"))
(invocation (object_reference name: (identifier) @function.call))
(field (object_reference name: (identifier) @variable))
"#;

/// The SQL highlights query as Jnana draws it: data types renamed, keyword
/// captures made keywords, and [`SQL_FIRST_PATTERNS`] first.
fn sql_highlights(query: &str) -> String {
    let to = format!("@{SQL_TYPE_CAPTURE}");
    let query = SQL_TYPE_CAPTURES.iter().fold(query.to_string(), |q, from| q.replace(from, &to));
    let query = SQL_KEYWORD_CAPTURES.iter().fold(query, |q, from| q.replace(from, "@keyword"));
    // Each theme init registers again from the registered query: the
    // patterns go first once, so it doesn't grow every time.
    if query.starts_with(SQL_FIRST_PATTERNS) {
        return query;
    }
    format!("{SQL_FIRST_PATTERNS}\n{query}")
}

/// Re-registers the kit's SQL grammar with [`sql_highlights`].
fn register_sql_highlights() {
    let registry = gpui_kit::component::highlighter::LanguageRegistry::singleton();
    let Some(mut sql) = registry.language("sql") else {
        log::warn!("no SQL grammar registered; data types keep the type colour");
        return;
    };
    sql.highlights = sql_highlights(&sql.highlights).into();
    registry.register("sql", &sql);
}

pub(crate) fn init(cx: &mut App) {
    register_sql_highlights();
    if let Err(e) = cx.text_system().add_fonts(FONTS.iter().map(|f| std::borrow::Cow::Borrowed(*f)).collect()) {
        log::warn!("couldn't load the embedded fonts, using the system fonts: {e:#}");
    }
    ThemeRegistry::global_mut(cx)
        .load_themes_from_str(THEMES)
        .expect("the embedded Jnana theme is valid");
    let registry = ThemeRegistry::global(cx);
    let light = registry.themes().get("Jnana Light").cloned();
    let dark = registry.themes().get("Jnana Dark").cloned();
    {
        let theme = Theme::global_mut(cx);
        if let Some(light) = light {
            theme.light_theme = light;
        }
        if let Some(dark) = dark {
            theme.dark_theme = dark;
        }
        // QA D-H: toasts at the bottom sit above the status bar (one line,
        // about 2rem), not over its right-hand items. The kit's margins are
        // pixels; this is its 16px gap plus the bar.
        theme.notification.margins.bottom = NOTIFICATION_BOTTOM;
        // A focused input's caret blinked every 500 ms for ever, and each
        // blink invalidates the input's whole window (the terminal tab's
        // frame ran about twice a second on an idle screen). The caret now
        // rests, visible, 5 s after the last focus, edit or movement.
        theme.cursor_blink = CursorBlink::default().with_idle_timeout(std::time::Duration::from_secs(5));
    }
    let mode = AppPrefs::global(cx).prefs().theme;
    apply_theme_mode(mode, None, cx);
}

/// Applies the appearance preference: a fixed theme, or the system appearance.
pub fn apply_theme_mode(mode: ThemeMode, window: Option<&mut Window>, cx: &mut App) {
    match mode {
        ThemeMode::System => Theme::sync_system_appearance(window, cx),
        ThemeMode::Light => Theme::change(KitThemeMode::Light, window, cx),
        ThemeMode::Dark => Theme::change(KitThemeMode::Dark, window, cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::ThemeSet;

    fn hex(s: &str) -> gpui_kit::Hsla {
        serde_json::from_value(serde_json::json!(s)).expect("a colour")
    }

    fn luminance(c: gpui_kit::Hsla) -> f32 {
        let c = c.to_rgb();
        let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    fn contrast(a: gpui_kit::Hsla, b: gpui_kit::Hsla) -> f32 {
        (luminance(a).max(luminance(b)) + 0.05) / (luminance(a).min(luminance(b)) + 0.05)
    }

    /// A tab's kind icon (phase 37), full or in a back tab's softer hue, is
    /// seen (3:1) on the title bar, the panels and a selected line, and a
    /// view's hue is 25° or more from the other kinds, the states and the
    /// selection, in both themes.
    #[gpui_kit::test]
    fn a_kind_icon_is_seen_and_a_views_is_its_own(cx: &mut gpui_kit::TestAppContext) {
        use crate::{Accent, TabKind};
        use gpui_kit::component::ActiveTheme as _;

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            for mode in [KitThemeMode::Dark, KitThemeMode::Light] {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                let selected = theme.sidebar.blend(theme.list_active);
                for kind in [TabKind::Query, TabKind::File, TabKind::Table, TabKind::View, TabKind::Terminal, TabKind::Schema] {
                    for front in [true, false] {
                        for ground in [theme.title_bar, theme.sidebar, selected] {
                            let seen = contrast(kind.hue(front, cx), ground);
                            assert!(seen >= 3., "{mode:?} {kind:?} front={front}: {seen}");
                        }
                    }
                }
                let view = Accent::TabView.color(cx);
                let mut others = vec![("primary".to_string(), theme.primary), ("success".into(), theme.success), ("warning".into(), theme.warning), ("danger".into(), theme.danger)];
                others.extend([Accent::TabTable, Accent::TabQuery, Accent::TabTerminal, Accent::ForeignKey, Accent::You, Accent::Agent].map(|a| (format!("{a:?}"), a.color(cx))));
                for (name, other) in others {
                    let apart = (view.h - other.h).abs() * 360.;
                    let apart = apart.min(360. - apart);
                    // Success takes 20°: the wheel is full there, and success always carries a tick, a dot beside its label, or a word.
                    let least = if name == "success" { 20. } else { 25. };
                    assert!(apart >= least, "{mode:?}: a view is {apart}° from {name}");
                }
            }
        });
    }

    /// A table's mark is the brand's emerald in the shade that reads on every
    /// ground (the user, 1 Jan 2027), and 25° of hue or more from the other
    /// kinds, a foreign key, the agent, warning and danger. Left out on
    /// purpose, as they share the brand's green: the accent, success (21° away)
    /// and you. There the glyph tells: a table, a tick or a labelled dot, a
    /// person.
    #[gpui_kit::test]
    fn a_tables_mark_is_the_brands_emerald(cx: &mut gpui_kit::TestAppContext) {
        use crate::Accent;
        use gpui_kit::component::ActiveTheme as _;

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            for mode in [KitThemeMode::Dark, KitThemeMode::Light] {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                let table = Accent::TabTable.color(cx);
                let (own, link) = (table.to_rgb(), theme.link.to_rgb());
                let differs = (own.r - link.r).abs().max((own.g - link.g).abs()).max((own.b - link.b).abs());
                assert!(differs < 0.002, "{mode:?}: the accent's text shade: {own:?}, {link:?}");
                let mut others = vec![("warning".to_string(), theme.warning), ("danger".into(), theme.danger)];
                others.extend([Accent::TabView, Accent::TabQuery, Accent::TabTerminal, Accent::ForeignKey, Accent::Agent].map(|a| (format!("{a:?}"), a.color(cx))));
                for (name, other) in others {
                    let apart = (table.h - other.h).abs() * 360.;
                    let apart = apart.min(360. - apart);
                    assert!(apart >= 25., "{mode:?}: a table is {apart}° from {name}");
                }
            }
        });
    }

    /// A primary key has a key's colour: 25° of hue or more from the accent
    /// (the table chosen and the rows pointed at on a schema map), a table's
    /// mark and a foreign key, so that a line arriving at it is told from them
    /// without its arrow head.
    #[gpui_kit::test]
    fn a_primary_key_is_neither_the_accent_nor_a_table(cx: &mut gpui_kit::TestAppContext) {
        use crate::Accent;
        use gpui_kit::component::ActiveTheme as _;

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            for mode in [KitThemeMode::Dark, KitThemeMode::Light] {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                let key = Accent::PrimaryKey.color(cx);
                let others = [
                    ("the accent", theme.primary),
                    ("its lines", theme.ring),
                    ("a table", Accent::TabTable.color(cx)),
                    ("a foreign key", Accent::ForeignKey.color(cx)),
                ];
                for (name, other) in others {
                    let apart = (key.h - other.h).abs() * 360.;
                    let apart = apart.min(360. - apart);
                    assert!(apart >= 25., "{mode:?}: a primary key is {apart}° from {name}");
                }
            }
        });
    }

    #[test]
    fn table_names_are_olive_and_keywords_and_data_types_the_accent() {
        // Table names (`type`) are lime-olive at 600; keywords are the
        // accent's text shade at 600, data types (the type after `::`) the
        // same at normal weight.
        let set: ThemeSet = serde_json::from_str(THEMES).expect("the embedded theme parses");
        for (name, table_c, keyword) in [("Jnana Light", "#4B570D", "#006B35"), ("Jnana Dark", "#C3D17A", "#00B85C")] {
            let theme = set.themes.iter().find(|t| t.name == name).expect(name);
            let syntax = &theme.highlight.as_ref().expect("a syntax theme").syntax;
            let table = syntax.style("type").expect("type");
            assert_eq!(table.color, Some(hex(table_c)), "{name}: table names");
            assert_eq!(table.font_weight, Some(gpui_kit::FontWeight::SEMIBOLD), "{name}: table names at 600");
            let data_type = syntax.style(SQL_TYPE_CAPTURE).expect("data types");
            assert_eq!(data_type.color, Some(hex(keyword)), "{name}: data types");
            assert_eq!(data_type.font_weight, None, "{name}: data types at normal weight");
            let kw = syntax.style("keyword").expect("keyword");
            assert_eq!(kw.color, Some(hex(keyword)), "{name}: keywords");
            assert_eq!(kw.font_weight, Some(gpui_kit::FontWeight::SEMIBOLD), "{name}: keywords at 600");
        }
    }

    #[test]
    fn no_syntax_colour_repeats_a_state_or_kind_colour() {
        // Phase 19: rollback rose, Schema violet and Code block cyan must not
        // come back as syntax colours (the old function rose was the rollback
        // colour exactly).
        let taken = ["#E79BB8", "#A1366A", "#BFA5F2", "#6A44B5", "#67C6CF", "#0D6770"];
        let set: serde_json::Value = serde_json::from_str(THEMES).expect("the embedded theme parses");
        for theme in set["themes"].as_array().expect("themes") {
            for (key, style) in theme["highlight"]["syntax"].as_object().expect("syntax") {
                if let Some(color) = style["color"].as_str() {
                    assert!(!taken.iter().any(|t| t.eq_ignore_ascii_case(color)), "{key}: {color}");
                }
            }
        }
    }

    /// The accent (emerald), in both themes: its text reads at AA on every
    /// surface, its lines and marks keep 3:1, its fills carry their ink at
    /// AA, success stands 20° of hue or more from it, and no token of the
    /// old blue accent is left.
    #[gpui_kit::test]
    fn the_accent_reads_in_both_themes(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::ActiveTheme as _;

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            for mode in [KitThemeMode::Light, KitThemeMode::Dark] {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                let surfaces = [theme.background, theme.sidebar, theme.table_even, theme.popover, theme.list_hover, theme.muted];
                let worst = |colour| surfaces.map(|s| contrast(colour, s)).into_iter().fold(f32::MAX, f32::min);
                for (name, text) in [("link", theme.link), ("link hover", theme.link_hover), ("link active", theme.link_active)] {
                    assert!(worst(text) >= 4.5, "{mode:?} {name}: {}", worst(text));
                }
                let lines = [
                    ("ring", theme.ring),
                    ("drag border", theme.drag_border),
                    ("list active border", theme.list_active_border),
                    ("table active border", theme.table_active_border),
                    ("progress bar", theme.progress_bar),
                ];
                for (name, line) in lines {
                    assert!(worst(line) >= 3., "{mode:?} {name}: {}", worst(line));
                }
                for (name, fill) in [("primary", theme.primary), ("hover", theme.primary_hover), ("active", theme.primary_active)] {
                    let ink = contrast(theme.primary_foreground, fill);
                    assert!(ink >= 4.5, "{mode:?} {name}: {ink}");
                }
                let apart = (theme.success.h - theme.link.h).abs() * 360.;
                let apart = apart.min(360. - apart);
                // 20°, not 25: the wheel is full there, and success always carries a tick, a dot beside its label, or a word.
                assert!(apart >= 20., "{mode:?}: success is {apart}° from the accent's text");
            }
        });

        // `base.*` are colour names (a tab colour the user picks), not the accent.
        let old = ["#2D56C8", "#2850BD", "#274BB0", "#213F96", "#7D9BF0", "#93ADF3", "#6A8AE6"];
        let set: serde_json::Value = serde_json::from_str(THEMES).expect("the embedded theme parses");
        for theme in set["themes"].as_array().expect("themes") {
            for section in ["colors", "highlight"] {
                for (key, value) in theme[section].as_object().expect("a section") {
                    if let Some(text) = value.as_str().filter(|_| !key.starts_with("base.")) {
                        assert!(!old.iter().any(|o| text.to_ascii_uppercase().starts_with(o)), "{key}: {text}");
                    }
                }
            }
        }
    }

    /// Every syntax colour reads at AA on the editor, on its active line and
    /// on selected text, in both themes, and keywords are the accent's text
    /// shade. One stands lower: the dark comment grey (#80807E: 4.45 on the
    /// editor, 4.08 on the active line, 3.27 selected), as quiet as the grey
    /// it replaced.
    #[gpui_kit::test]
    fn syntax_reads_on_the_editor_and_on_selected_text(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::ActiveTheme as _;

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            let set: serde_json::Value = serde_json::from_str(THEMES).expect("the embedded theme parses");
            for (mode, name) in [(KitThemeMode::Light, "Jnana Light"), (KitThemeMode::Dark, "Jnana Dark")] {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                let style = &theme.highlight_theme.style;
                let editor = style.editor_background.expect("the editor's ground");
                let line = style.editor_active_line.expect("the active line");
                let selected = editor.blend(theme.selection);
                let keyword = style.syntax.style("keyword").and_then(|s| s.color);
                assert_eq!(keyword, Some(theme.link), "{name}: keywords are the accent");
                // The editor paints a selection over the cursor's line too.
                let seen = contrast(theme.link, line.blend(theme.selection));
                assert!(seen >= 4.49, "{name}: a selected keyword on the cursor's line: {seen}");

                let ours = set["themes"].as_array().expect("themes").iter().find(|t| t["name"] == name).expect(name);
                for (token, value) in ours["highlight"]["syntax"].as_object().expect("syntax") {
                    let Some(colour) = value["color"].as_str() else { continue };
                    let quiet = mode == KitThemeMode::Dark && token.starts_with("comment");
                    for (ground, on, floor) in [(editor, "the editor", 4.4), (line, "the active line", 4.0), (selected, "selected text", 3.2)] {
                        let least = if quiet { floor } else { 4.5 };
                        let seen = contrast(hex(colour), ground);
                        assert!(seen >= least, "{name} {token} {colour} on {on}: {seen}");
                    }
                }
            }
        });
    }

    /// The dark theme's greys are neutral, with the faint warmth of the light
    /// theme's paper: no surface, rule or quiet text has more blue than red,
    /// so the blue-black tint can't come back.
    #[test]
    fn no_dark_grey_is_tinted_blue() {
        fn walk(key: &str, value: &serde_json::Value, greys: &mut usize) {
            if let Some(map) = value.as_object() {
                for (key, value) in map {
                    walk(key, value, greys);
                }
            // #0B0B0C is the ink on the accent's fill, not a surface.
            } else if let Some(text) = value.as_str().filter(|t| t.starts_with('#') && *t != "#0B0B0C") {
                let part = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).expect("a hex colour");
                let (r, g, b) = (part(1), part(3), part(5));
                // A grey: its channels lie close; hues stand further apart.
                if r.max(g).max(b) - r.min(g).min(b) <= 40 {
                    *greys += 1;
                    assert!(r >= b, "{key}: {text} leans blue");
                }
            }
        }
        let set: serde_json::Value = serde_json::from_str(THEMES).expect("the embedded theme parses");
        let dark = set["themes"].as_array().expect("themes").iter().find(|t| t["mode"] == "dark").expect("dark");
        let mut greys = 0;
        walk("dark", dark, &mut greys);
        assert!(greys > 60, "the walk saw the greys: {greys}");
    }

    /// The light theme (dimmed paper, phase 28): text, states, syntax and
    /// the fixed accents read at AA on every surface they sit on; the
    /// accent's lines and marks keep 3:1, and engine icons too.
    #[gpui_kit::test]
    fn the_light_theme_reads_at_aa_on_every_surface(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::ActiveTheme as _;

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            Theme::change(KitThemeMode::Light, None, cx);
            let theme = cx.theme();
            let syntax = |name: &str| theme.highlight_theme.style.syntax.style(name).and_then(|s| s.color).expect("a syntax colour");
            let surfaces = [theme.background, theme.sidebar, theme.table_even, theme.popover, theme.list_hover, theme.muted];
            let mut text = vec![
                ("ink".to_string(), theme.foreground),
                ("muted".into(), theme.muted_foreground),
                ("link".into(), theme.link),
                ("danger".into(), theme.danger),
                ("warning".into(), theme.warning),
                ("success".into(), theme.success),
            ];
            text.extend(["comment", "keyword", "string", "type"].map(|n| (n.to_string(), syntax(n))));
            use crate::Accent::*;
            text.extend([RunTime, RolledBack, Schema, CodeBlock, TabTerminal, TabQuery, TabTable, TabView, PrimaryKey, ForeignKey, You, Agent].map(|a| (format!("{a:?}"), a.hex(false))));
            text.extend([TypeNumber, TypeTime, TypeBool, TypeStructured].map(|a| (format!("{a:?}"), a.hex(false))));
            for (name, colour) in text {
                let worst = surfaces.map(|s| contrast(colour, s)).into_iter().fold(f32::MAX, f32::min);
                assert!(worst >= 4.5, "{name}: {worst}");
            }
            use jnana_db::EngineMark as Mark;
            let marks = [Mark::Postgres, Mark::MySql, Mark::MariaDb, Mark::Oracle].map(|e| crate::engine_color(e, false));
            // The accent's fill (`primary`) carries its own ink; alone, as a
            // line or a mark, the accent is `ring`.
            for colour in marks.into_iter().chain([theme.ring]) {
                let worst = surfaces.map(|s| contrast(colour, s)).into_iter().fold(f32::MAX, f32::min);
                assert!(worst >= 3., "{colour:?}: {worst}");
            }
        });
    }

    #[test]
    fn light_and_dark_define_the_same_tokens() {
        // A token set in one theme only falls back to the kit's default in
        // the other: a wrong colour in one appearance.
        let set: serde_json::Value = serde_json::from_str(THEMES).expect("the embedded theme parses");
        let themes = set["themes"].as_array().expect("themes");
        assert_eq!(themes.len(), 2);
        let keys = |theme: &serde_json::Value, section: &str| -> std::collections::BTreeSet<String> {
            let value = match section {
                "syntax" => &theme["highlight"]["syntax"],
                _ => &theme[section],
            };
            value.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
        };
        for section in ["colors", "syntax"] {
            let (light, dark) = (keys(&themes[0], section), keys(&themes[1], section));
            assert!(!light.is_empty(), "{section} is set");
            assert_eq!(light, dark, "{section}: the same tokens in light and dark");
        }
        // Every colour reads as a colour, and the two appearances differ.
        let parsed: ThemeSet = serde_json::from_value(set.clone()).expect("the kit reads it");
        let modes: Vec<_> = parsed.themes.iter().map(|t| t.mode).collect();
        assert_ne!(modes[0], modes[1], "one light, one dark");
        for theme in themes {
            for (key, value) in theme["colors"].as_object().expect("colors") {
                if let Some(text) = value.as_str() {
                    assert!(text.starts_with('#') && matches!(text.len(), 7 | 9), "{key}: {text}");
                }
            }
        }
    }

    /// Resolves capture names with one of our themes' syntax colours.
    struct Syntax(gpui_kit::component::highlighter::SyntaxColors);
    impl gpui_kit::base::input::HighlightStyleResolver for Syntax {
        fn style(&self, name: &str) -> Option<gpui_kit::HighlightStyle> {
            self.0.style(name)
        }
    }

    #[test]
    fn sql_draws_in_the_prototype_colours() {
        // Module sweep (headless shots): numbers were green and DESC ochre.
        register_sql_highlights();
        let set: ThemeSet = serde_json::from_str(THEMES).expect("the embedded theme parses");
        let light = set.themes.iter().find(|t| t.name == "Jnana Light").expect("light");
        let syntax = Syntax(light.highlight.clone().expect("syntax").syntax);
        let sql = "select o.id, count(*) from public.orders o where o.total > 250.00 and o.id = 100 order by o.id desc limit 50";
        let mut highlighter = gpui_kit::component::highlighter::SyntaxHighlighter::new("sql");
        let rope = gpui_kit::component::Rope::from(sql);
        highlighter.update(None, &rope, None);
        let styles = highlighter.styles(&(0..sql.len()), &syntax);
        let color_of = |word: &str| {
            let at = sql.find(word).unwrap_or_else(|| panic!("{word} in the sample"));
            styles.iter().find(|(r, _)| r.contains(&at)).and_then(|(_, s)| s.color)
        };
        // The light palette: keywords in the accent, sand literals, ink
        // functions, lime-olive table names.
        let (keyword, literal, ink, table) = (hex("#006B35"), hex("#665640"), hex("#1E222B"), hex("#4B570D"));
        assert_eq!(color_of("select"), Some(keyword));
        assert_eq!(color_of("desc"), Some(keyword), "DESC is a keyword");
        assert_eq!(color_of("100"), Some(literal), "integers are literals");
        assert_eq!(color_of("250.00"), Some(literal), "decimals too");
        assert_eq!(color_of("count"), Some(ink), "a function is ink");
        assert_eq!(color_of("orders"), Some(table), "table names are lime-olive");
        assert_ne!(color_of("o.id"), Some(table), "an alias qualifier isn't a table");
    }

    #[test]
    fn a_cast_type_comments_and_strings_take_the_palette() {
        register_sql_highlights();
        let set: ThemeSet = serde_json::from_str(THEMES).expect("the embedded theme parses");
        let dark = set.themes.iter().find(|t| t.name == "Jnana Dark").expect("dark");
        let syntax = Syntax(dark.highlight.clone().expect("syntax").syntax);
        let sql = "select '2026-12-12'::date -- when\nfrom orders";
        let mut highlighter = gpui_kit::component::highlighter::SyntaxHighlighter::new("sql");
        let rope = gpui_kit::component::Rope::from(sql);
        highlighter.update(None, &rope, None);
        let styles = highlighter.styles(&(0..sql.len()), &syntax);
        let style_of = |word: &str| {
            let at = sql.find(word).unwrap_or_else(|| panic!("{word} in the sample"));
            styles.iter().find(|(r, _)| r.contains(&at)).map(|(_, s)| *s)
        };
        assert_eq!(style_of("date").and_then(|s| s.color), Some(hex("#00B85C")), "the type after :: in the keyword colour");
        assert_eq!(style_of("'2026").and_then(|s| s.color), Some(hex("#D8C4A2")), "strings are sand");
        assert_eq!(style_of("orders").and_then(|s| s.color), Some(hex("#C3D17A")), "the table name is lime-olive");
        let comment = style_of("-- when").expect("the comment is styled");
        assert_eq!(comment.color, Some(hex("#80807E")));
        assert_eq!(comment.font_style, Some(gpui_kit::FontStyle::Italic), "comments are italic");
    }

    /// Two theme inits leave the same registered query (the first patterns
    /// were prepended on every init, so it grew each time).
    #[test]
    fn registering_twice_leaves_the_same_sql_query() {
        let query = "[(keyword_int)] @type.builtin\n(order_by (direction) @attribute)\n(object_reference name: (identifier) @type)";
        let once = sql_highlights(query);
        assert_eq!(sql_highlights(&once), once);
        register_sql_highlights();
        let registry = gpui_kit::component::highlighter::LanguageRegistry::singleton();
        let first = registry.language("sql").expect("sql").highlights.to_string();
        register_sql_highlights();
        let second = registry.language("sql").expect("sql").highlights.to_string();
        assert_eq!(first, second);
        assert_eq!(second.matches(SQL_FIRST_PATTERNS).count(), 1, "the patterns are there once");
    }

    #[test]
    fn sql_data_type_captures_are_renamed() {
        let query = "[(keyword_int)] @type.builtin\n[(keyword_stats)] @type.qualifier\n(object_reference name: (identifier) @type)";
        let out = sql_highlights(query);
        assert!(!out.contains("@type."), "{out}");
        assert_eq!(out.matches("@variant").count(), 2);
        assert!(out.contains("(identifier) @type)"), "table names keep @type");
    }
}
