use gpui_kit::component::{Theme, ThemeMode as KitThemeMode, ThemeRegistry};
use gpui_kit::{App, Window};
use jnana_db::ThemeMode;

use crate::AppPrefs;

const THEMES: &str = include_str!("themes/jnana.json");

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

pub(crate) fn init(cx: &mut App) {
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
