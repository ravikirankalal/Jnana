//! Preferences › Editor › Suggestions (phase 13, board Prefs): a switch for
//! each thing that suggests, and for the keys.

use gpui_kit::component::{ActiveTheme as _, h_flex, switch::Switch, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div, rems};
use jnana_db::Preferences;
use jnana_ui::AppPrefs;

/// One switch row: its id, title, description, and the preference it sets.
pub(crate) struct SuggestSwitch {
    pub id: &'static str,
    pub title: &'static str,
    pub description: fn() -> String,
    pub get: fn(&AppPrefs) -> bool,
    pub set: fn(&mut Preferences, bool),
}

/// Queries' key as this platform spells it: ⌘Y on macOS, Ctrl+H elsewhere.
fn queries_key() -> &'static str {
    if cfg!(target_os = "macos") { "⌘Y" } else { "Ctrl+H" }
}

/// The five switches, in the board's order and copy.
pub(crate) const SWITCHES: [SuggestSwitch; 5] = [
    SuggestSwitch {
        id: "suggest-grey",
        title: "Show the top suggestion in grey",
        description: || "The next word, or the rest of a clause you wrote before. Tab takes a word, → takes all of it.".into(),
        get: AppPrefs::suggest_grey,
        set: |p, on| p.suggestions.grey = on,
    },
    SuggestSwitch {
        id: "suggest-words",
        title: "List tables, columns and keywords",
        description: || "Up to four words at the top of the list, with the kind of each.".into(),
        get: AppPrefs::suggest_words,
        set: |p, on| p.suggestions.words = on,
    },
    SuggestSwitch {
        id: "suggest-history",
        title: "List lines and queries from your history",
        description: || {
            format!(
                "Parts that finish your line, then whole queries that replace it, from this connection only. The same queries as {}.",
                queries_key()
            )
        },
        get: AppPrefs::suggest_history,
        set: |p, on| p.suggestions.history = on,
    },
    SuggestSwitch {
        id: "suggest-key-hints",
        title: "Show keys next to suggestions",
        description: || "Small keycaps in the grey text where each key would stop. After ten uses of each key they shrink to marks.".into(),
        get: AppPrefs::suggest_key_hints,
        set: |p, on| p.suggestions.key_hints = on,
    },
    SuggestSwitch {
        id: "suggest-terminal",
        title: "Suggest at the terminal prompt",
        description: || "The same grey text and list in the terminal. Tab there takes a word instead of listing names.".into(),
        get: AppPrefs::suggest_terminal,
        set: |p, on| p.suggestions.terminal = on,
    },
];

/// The footnote under the switches.
fn footnote() -> String {
    format!("History rows come from the queries in {}. Clearing history in Preferences › History clears them too.", queries_key())
}

/// The Suggestions section, under the Editor's font size.
pub(crate) fn render(cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let muted = theme.muted_foreground;
    let prefs = AppPrefs::global(cx);

    let rows = SWITCHES.iter().map(|s| {
        let set = s.set;
        let control = Switch::new(s.id).checked((s.get)(prefs)).accessibility_label(s.title).on_change(move |on: &bool, _, cx| {
            let on = *on;
            AppPrefs::update(cx, move |p| set(p, on));
        });
        h_flex()
            .items_start()
            .gap(rems(1.0667))
            .py(rems(0.7333))
            .border_t_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(rems(0.1333))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(s.title))
                    .child(div().text_xs().text_color(muted).child(SharedString::from((s.description)()))),
            )
            .child(div().flex_none().mt(rems(0.1333)).child(control))
    });

    v_flex()
        .gap_1()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Suggestions"))
        .child(v_flex().mt_1().children(rows))
        .child(div().mt(rems(0.9333)).text_xs().text_color(muted).child(SharedString::from(footnote())))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_switches_in_the_boards_order() {
        let titles: Vec<&str> = SWITCHES.iter().map(|s| s.title).collect();
        assert_eq!(
            titles,
            [
                "Show the top suggestion in grey",
                "List tables, columns and keywords",
                "List lines and queries from your history",
                "Show keys next to suggestions",
                "Suggest at the terminal prompt",
            ]
        );
    }

    #[test]
    fn each_switch_sets_its_own_preference() {
        for (ix, s) in SWITCHES.iter().enumerate() {
            let mut p = Preferences::default();
            (s.set)(&mut p, false);
            let flags = [p.suggestions.grey, p.suggestions.words, p.suggestions.history, p.suggestions.key_hints, p.suggestions.terminal];
            for (jx, on) in flags.into_iter().enumerate() {
                assert_eq!(on, jx != ix, "{} turns off only its own switch", s.id);
            }
        }
    }

    #[test]
    fn the_queries_key_is_spelled_for_the_platform() {
        assert!(footnote().contains(queries_key()));
        assert!((SWITCHES[2].description)().ends_with(&format!("The same queries as {}.", queries_key())));
    }
}
