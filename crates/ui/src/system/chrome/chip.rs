//! Chip: a small pill that states one condition the user has put on a view
//! (a filter "status = 'paid'", a sort "placed_at ↓", "Grouped by region",
//! "3 hidden") and, when it can be taken off, a close button at its end. The
//! body can act too (a click edits the filter, turns the sort around). One
//! look: 1.4667 rem tall, 12 px words, the tone's tint behind them (neutral by
//! default, the agent's tint for a condition an agent set), the accent fill
//! while it is the one being edited. Used by the "chips, facts and
//! headings" board; the table tab's pill row is its screen.
//!
//! Its words come in up to four quiet-to-loud parts so a call site passes
//! content, not styling: `lead` (muted, before: "Grouped by"), the label
//! (ink), `detail` (muted, after: the operator "="), `value` (the code face,
//! ink: the filter's value) and a trailing `icon` (muted: the sort arrow).
//!
//! Not here: a label that only names a kind (`Tag`, which never acts), a
//! count on a corner (`CountBadge`), what an agent may do without asking
//! (`AllowChip`, with its own menu and Revoke), a command with an icon alone
//! (`IconButton`), and the "add" button that follows the chips (a screen's
//! popover trigger).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::{IconButton, OnClick, Tone, words};

/// The chip's height (rem): a 22 px chip at the 15 px base.
const HEIGHT: f32 = 1.4667;

#[derive(IntoElement)]
pub struct Chip {
    id: SharedString,
    label: SharedString,
    lead: Option<SharedString>,
    detail: Option<SharedString>,
    value: Option<SharedString>,
    icon: Option<AppIcon>,
    mono: bool,
    tone: Tone,
    selected: bool,
    tooltip: Option<SharedString>,
    on_click: Option<OnClick>,
    on_remove: Option<OnClick>,
    remove_label: Option<SharedString>,
    spoken: Option<SharedString>,
}

impl Chip {
    /// `id` is unique per chip: the chip (`{id}`), its body (`{id}-body`),
    /// its words (`{id}-lead`, `{id}-label`, `{id}-detail`, `{id}-value`) and
    /// its close button (`{id}-remove`) are named from it.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            lead: None,
            detail: None,
            value: None,
            icon: None,
            mono: false,
            tone: Tone::Muted,
            selected: false,
            tooltip: None,
            on_click: None,
            on_remove: None,
            remove_label: None,
            spoken: None,
        }
    }

    /// What a screen reader says for the chip when its words alone don't say
    /// what they count ("3 ›" is "3 more tabs to the right"). It also gives
    /// the body a role: a button when the chip acts, else a label.
    pub fn spoken(mut self, name: impl Into<SharedString>) -> Self {
        self.spoken = Some(name.into());
        self
    }

    /// Quiet words before the label ("Grouped by"). Blank draws nothing.
    pub fn lead(mut self, lead: impl Into<SharedString>) -> Self {
        self.lead = Some(lead.into()).filter(|s: &SharedString| !s.trim().is_empty());
        self
    }

    /// Quiet words after the label (a filter's operator, "is empty").
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into()).filter(|s: &SharedString| !s.trim().is_empty());
        self
    }

    /// The value the chip holds, in the code face ('paid', 42).
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into()).filter(|s: &SharedString| !s.trim().is_empty());
        self
    }

    /// A small mark after the words (the sort's arrow), in quiet ink.
    pub fn icon(mut self, icon: AppIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The label is an identifier (a column, a table): the code face.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// What it means: the tint behind it. Neutral by default; the agent's
    /// tint says an agent set this condition.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// The chip being edited (its popover is open): the accent fill.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// What the body will do ("Edit filter"): its tooltip.
    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    /// The body acts (edits the filter, turns the sort around).
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(std::rc::Rc::new(handler));
        self
    }

    /// The condition can be taken off: a close button at the end, named
    /// "Remove {label}" for a screen reader and its tooltip.
    pub fn removable(mut self, on_remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(std::rc::Rc::new(on_remove));
        self
    }

    /// A name for the close button when "Remove {label}" is not what it does
    /// ("Stop grouping", "Show hidden columns", "Remove filter on status").
    pub fn remove_label(mut self, name: impl Into<SharedString>) -> Self {
        self.remove_label = Some(name.into());
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, mono_font, accent, accent_ink, foreground) =
            (theme.muted_foreground, theme.mono_font_family.clone(), theme.accent, theme.accent_foreground, theme.foreground);
        let radius = theme.radius;
        let (fill, ink) = if self.selected {
            (accent, accent_ink)
        } else {
            (self.tone.tint(cx), if matches!(self.tone, Tone::Muted | Tone::Normal) { foreground } else { self.tone.fg(cx) })
        };
        let id = self.id.clone();
        let part = |suffix: &str| SharedString::from(format!("{id}-{suffix}"));
        let removable = self.on_remove.is_some();
        let named = self.spoken.is_some();
        let acts = self.on_click.is_some();
        let spoken: SharedString = self.spoken.clone().unwrap_or_else(|| {
            [self.lead.as_ref(), Some(&self.label), self.detail.as_ref(), self.value.as_ref()].into_iter().flatten().map(|s| s.as_ref()).collect::<Vec<_>>().join(" ").into()
        });
        let label = words(self.label.clone()).id(part("label")).text_color(ink);
        let label = if self.mono { label.font_family(mono_font.clone()) } else { label };
        let body = h_flex()
            .id(part("body"))
            .test_support()
            .aria_label(spoken)
            .when(named, |d| d.role(if acts { Role::Button } else { Role::Label }))
            .h_full()
            .items_center()
            .gap_1()
            .pl_2()
            .when(removable, |d| d.pr(rems(0.1333)))
            .when(!removable, |d| d.pr_2())
            .when_some(self.lead, |d, lead| d.child(words(lead).id(part("lead")).text_color(muted)))
            .child(label)
            .when_some(self.detail, |d, detail| d.child(words(detail).id(part("detail")).text_color(muted)))
            .when_some(self.value, |d, value| d.child(words(value).id(part("value")).font_family(mono_font).text_color(ink)))
            .when_some(self.icon, |d, icon| d.child(Icon::new(icon).xsmall().text_color(muted)))
            .when_some(self.tooltip, |d, tip| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .when_some(self.on_click, |d, handler| d.cursor_pointer().on_click(move |e, w, cx| handler(e, w, cx)));
        let name = self.remove_label.unwrap_or_else(|| format!("Remove {}", self.label).into());
        h_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .items_center()
            .h(rems(HEIGHT))
            .rounded(radius)
            .bg(fill)
            .text_xs()
            .child(body)
            .when_some(self.on_remove, |d, remove| {
                d.child(h_flex().flex_none().mr(rems(0.1333)).child(IconButton::new(part("remove"), AppIcon::Close, name).on_click(move |e, w, cx| remove(e, w, cx))))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    /// Each part of the words is drawn once, in order (lead, label, detail,
    /// value), and every chip, with or without a close button, is one height.
    #[gpui_kit::test]
    fn the_words_read_in_order_and_every_chip_is_one_height(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .w(px(360.))
                .child(Chip::new("chip-filter", "status").detail("is").value("'paid'").removable(|_, _, _| {}))
                .child(Chip::new("chip-sort", "placed_at").mono().icon(AppIcon::SortDown).on_click(|_, _, _| {}).removable(|_, _, _| {}))
                .child(Chip::new("chip-group", "region").lead("Grouped by").tone(Tone::Agent).removable(|_, _, _| {}))
                .child(Chip::new("chip-plain", "3 hidden"))
                .child(Chip::new("chip-open", "status").selected(true).detail("is").value("'paid'").lead("  "))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(
                harness::labels(window),
                ["status", "is", "'paid'", "placed_at", "Grouped by", "region", "3 hidden", "status", "is", "'paid'"],
                "a blank lead draws nothing; the others read lead, label, detail, value"
            );
            let height = window.find("chip-filter").bounds().size.height;
            for id in ["chip-sort", "chip-group", "chip-plain", "chip-open"] {
                assert_eq!(window.find(id).bounds().size.height, height, "{id}: one height with or without a close button");
            }
            assert!(window.find("chip-filter-remove").bounds().left() > window.find("chip-filter-value").bounds().right(), "the close button is at the end");
        });
    }

    /// The body acts and the close button removes, each on its own.
    #[gpui_kit::test]
    fn the_body_and_the_close_button_act_separately(cx: &mut TestAppContext) {
        let (opened, removed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (o, r) = (opened.clone(), removed.clone());
        let window = harness::mount(cx, move |_, _| {
            let (o, r) = (o.clone(), r.clone());
            Chip::new("chip-edit", "status")
                .tooltip("Edit filter")
                .on_click(move |_, _, _| o.set(o.get() + 1))
                .removable(move |_, _, _| r.set(r.get() + 1))
                .into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("chip-edit-body", cx));
        assert_eq!((opened.get(), removed.get()), (1, 0), "the body edits, it does not remove");
        harness::act(cx, window, |window, cx| window.click("chip-edit-remove", cx));
        assert_eq!((opened.get(), removed.get()), (1, 1), "the close button removes, it does not edit");
    }
}
