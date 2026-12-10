//! FactList: label · value rows with one label width everywhere (canvas
//! component FactList, label column 90 px = 6 rem). Wraps the kit's
//! DescriptionList (horizontal, unbordered), so the width rule lives here
//! and nowhere else.

use gpui_kit::component::description_list::{DescriptionItem, DescriptionList};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{App, FontWeight, IntoElement, RenderOnce, SharedString, Styled as _, Window, rems};

use super::{Tone, words};

/// How a value reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    /// In its tone's colour, medium weight ("Connected").
    Toned(Tone),
    /// Monospace: an identifier as the server gave it ("pid 41830").
    Mono,
}

#[derive(IntoElement, Default)]
pub struct FactList {
    facts: Vec<(SharedString, SharedString, Kind)>,
}

impl FactList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fact(mut self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.facts.push((label.into(), value.into(), Kind::Plain));
        self
    }

    /// A value whose meaning has a tone ("Result: Error 42703" in Danger).
    pub fn fact_tone(mut self, label: impl Into<SharedString>, value: impl Into<SharedString>, tone: Tone) -> Self {
        self.facts.push((label.into(), value.into(), Kind::Toned(tone)));
        self
    }

    /// A value that is an identifier, in monospace.
    pub fn fact_mono(mut self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.facts.push((label.into(), value.into(), Kind::Mono));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.facts.is_empty()
    }
}

/// The label column: 90 px at the 15 px base (canvas decision 3).
const LABEL_WIDTH: f32 = 6.;

impl RenderOnce for FactList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let items = self.facts.into_iter().enumerate().map(|(i, (label, value, kind))| {
            let value = words(value).id(("fact-value", i)).text_xs().min_w_0();
            let value = match kind {
                Kind::Plain => value.text_color(theme.foreground),
                Kind::Toned(tone) => value.text_color(tone.fg(cx)).font_weight(FontWeight::MEDIUM),
                Kind::Mono => value.text_color(theme.foreground).font_family(theme.mono_font_family.clone()),
            };
            // The column gap sits inside the label's width (canvas: 90 px
            // column, then the value).
            DescriptionItem::new(words(label).id(("fact-label", i)).pr_2().text_xs().text_color(theme.muted_foreground).into_any_element()).value(value.into_any_element())
        });
        DescriptionList::horizontal().columns(1).label_width(rems(LABEL_WIDTH)).bordered(false).xsmall().children(items)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn each_fact_reads_label_then_value(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            FactList::new()
                .fact_tone("Result", "Connected", Tone::Success)
                .fact("Attempts", "2 of 3 (the first didn’t answer)")
                .fact_mono("Session", "pid 41830")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Result", "Connected", "Attempts", "2 of 3 (the first didn’t answer)", "Session", "pid 41830"]);
        });
        assert!(FactList::new().is_empty());
    }
}
