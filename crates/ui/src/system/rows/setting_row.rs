//! The settings row system (board AC, approved 16 Dec 2026): Preferences ›
//! Agents and the connection dialog's Safety page draw their settings the
//! same way.
//!
//! - [`SettingRow`]: a label at the left, at most one short muted hint
//!   under it (with an ⓘ for the description), its controls on the right
//!   spine; lines that belong to it (a "Was:" line, a note) under it.
//! - [`SettingGroup`]: rows in one hairline box, divided by hairlines; a
//!   section title with a one-line lead above it; an optional head row and
//!   foot row on the quiet fill (a table is the same group with a head).
//! - [`InfoMark`]: the ⓘ whose tooltip holds what used to be a paragraph.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, prelude::FluentBuilder as _, rems,
};

use crate::system::{Tone, words};
use crate::AppIcon;

/// The ⓘ beside a title or a hint: its tooltip is the description, and
/// what a screen reader says.
#[derive(IntoElement)]
pub struct InfoMark {
    id: SharedString,
    text: SharedString,
}

impl InfoMark {
    /// `text` is the whole description; lines break at "\n".
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into() }
    }
}

impl RenderOnce for InfoMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tip = self.text.clone();
        h_flex()
            .id(self.id)
            .role(Role::Image)
            .aria_label(self.text)
            .test_support()
            .flex_none()
            .child(Icon::new(AppIcon::Info).xsmall().text_color(cx.theme().muted_foreground))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    }
}

/// One setting: label, hint, controls.
#[derive(IntoElement)]
pub struct SettingRow {
    id: SharedString,
    label: SharedString,
    hint: Option<SharedString>,
    hint_tone: Tone,
    info: Option<SharedString>,
    controls: Vec<AnyElement>,
    below: Vec<AnyElement>,
}

impl SettingRow {
    /// `id` is unique per row; its parts derive theirs ("{id}-label",
    /// "{id}-hint", "{id}-info").
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), hint: None, hint_tone: Tone::Normal, info: None, controls: Vec::new(), below: Vec::new() }
    }

    /// One short line under the label ("Default 30 s", "Optional").
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into()).filter(|h: &SharedString| !h.is_empty());
        self
    }

    /// What the hint means (Danger: "Production default").
    pub fn hint_tone(mut self, tone: Tone) -> Self {
        self.hint_tone = tone;
        self
    }

    /// The description, behind an ⓘ after the hint (or the label).
    pub fn info(mut self, text: impl Into<SharedString>) -> Self {
        self.info = Some(text.into());
        self
    }

    /// A control on the right spine, in order.
    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.controls.push(control.into_any_element());
        self
    }

    /// A line that belongs to the row, under it (a "Was:" line, a note).
    pub fn below(mut self, line: impl IntoElement) -> Self {
        self.below.push(line.into_any_element());
        self
    }

    /// The parts' ids: "{id}-label", "{id}-hint", "{id}-info".
    pub fn part(id: &str, part: &str) -> SharedString {
        format!("{id}-{part}").into()
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id.clone();
        let info = self.info.map(|text| InfoMark::new(SettingRow::part(&id, "info"), text));
        let hint_color = match self.hint_tone {
            Tone::Normal => theme.muted_foreground,
            tone => tone.fg(cx),
        };
        let (hint, info_after_label) = match self.hint {
            Some(hint) => (
                Some(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(words(hint).id(SettingRow::part(&id, "hint")).text_xs().text_color(hint_color))
                        .children(info.map(|i| i.into_any_element())),
                ),
                None,
            ),
            None => (None, info),
        };
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .test_support()
            .w_full()
            .min_h(rems(2.75))
            .justify_center()
            .px_3p5()
            .py_1p5()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(words(self.label).id(SettingRow::part(&id, "label")).text_sm())
                                    .children(info_after_label.map(|i| i.into_any_element())),
                            )
                            .children(hint),
                    )
                    .when(!self.controls.is_empty(), |row| row.child(h_flex().flex_none().items_center().gap_2().children(self.controls))),
            )
            .when(!self.below.is_empty(), |row| row.child(v_flex().w_full().pt_1().gap_1().text_xs().children(self.below)))
    }
}

/// Rows in one hairline box, with the section's title above it.
#[derive(IntoElement)]
pub struct SettingGroup {
    id: SharedString,
    title: Option<SharedString>,
    lead: Option<SharedString>,
    head: Option<AnyElement>,
    rows: Vec<AnyElement>,
    foot: Option<AnyElement>,
}

impl SettingGroup {
    /// `id` is unique per group; its title derives "{id}-title", its lead
    /// "{id}-lead".
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: None, lead: None, head: None, rows: Vec::new(), foot: None }
    }

    /// The section's title ("Code runs"); a group without one sits under
    /// the page's title.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// One muted line beside the title, on its baseline.
    pub fn lead(mut self, lead: impl Into<SharedString>) -> Self {
        self.lead = Some(lead.into());
        self
    }

    /// A head row on the quiet fill (a table's column names).
    pub fn head(mut self, head: impl IntoElement) -> Self {
        self.head = Some(head.into_any_element());
        self
    }

    /// A row, in order (usually a [`SettingRow`]).
    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    /// A foot row on the quiet fill (the Agents table's command).
    pub fn foot(mut self, foot: impl IntoElement) -> Self {
        self.foot = Some(foot.into_any_element());
        self
    }
}

impl RenderOnce for SettingGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (border, quiet) = (theme.border, theme.muted);
        let id = self.id.clone();
        let heading = self.title.map(|title| {
            h_flex()
                .items_baseline()
                .gap_2p5()
                .child(words(title).id(SharedString::from(format!("{id}-title"))).text_sm().font_weight(FontWeight::SEMIBOLD))
                .children(self.lead.map(|lead| words(lead).id(SharedString::from(format!("{id}-lead"))).text_xs().text_color(theme.muted_foreground)))
        });
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(head) = self.head {
            parts.push(h_flex().w_full().bg(quiet).child(head).into_any_element());
        }
        parts.extend(self.rows);
        if let Some(foot) = self.foot {
            parts.push(h_flex().w_full().bg(quiet).child(foot).into_any_element());
        }
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .w_full()
            .gap_2()
            .children(heading)
            .child(
                v_flex().w_full().border_1().border_color(border).rounded(theme.radius_lg).overflow_hidden().children(
                    parts.into_iter().enumerate().map(|(i, part)| gpui_kit::div().w_full().when(i > 0, |d| d.border_t_1().border_color(border)).child(part)),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_group_draws_its_title_lead_and_rows_with_hints_and_info(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            SettingGroup::new("code")
                .title("Code runs")
                .lead("A run stops at the first limit it reaches")
                .row(SettingRow::new("saved", "Saved code").hint("4 pieces kept for reuse").info("Agents keep code to run again."))
                .row(SettingRow::new("reconnect", "Reconnect after a lost session").hint("Production default").hint_tone(Tone::Danger))
                .row(SettingRow::new("limit", "Row limit").info("How many rows a result keeps."))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            for want in ["Code runs", "A run stops at the first limit it reaches", "Saved code", "4 pieces kept for reuse", "Reconnect after a lost session", "Production default", "Row limit"] {
                assert!(labels.contains(&want.to_string()), "{want}: {labels:?}");
            }
            assert_eq!(window.find("saved-info").label(), Some("Agents keep code to run again."));
            assert_eq!(window.find("limit-info").label(), Some("How many rows a result keeps."), "no hint: the ⓘ follows the label");
            assert_eq!(window.find("saved").label(), Some("Saved code"));
            assert!(window.try_find("reconnect-info").is_none());
        });
    }
}
