//! TxnParts: whose each change of an open transaction is (board
//! `shared-transaction`): yours first, then each agent's, every change with
//! its statement on one line and the rows it changed. Where a rollback would
//! take them away ([`TxnParts::losing`]), your heading says so in the danger
//! ink. What can't be counted is said, never left out. Nothing is folded: it is
//! what the user is asked about; a long list scrolls in its place.
//!
//! Not here: the question and its buttons (`WriteCard`), whose a change is
//! (`jnana-db`'s session), the one-line summary on the open transaction
//! (`CommitBar`), and rows with old and new values (`DiffTable`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Window,
    div, rems,
};

use crate::sql_hl;
use crate::system::{AgentMark, MarkColumn, Tone, YouMark, tabular_figures, words};

/// One change: its statement, and the rows it changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxnChange {
    sql: SharedString,
    rows: Option<u64>,
}

impl TxnChange {
    /// `rows`: `None` where the server didn't say.
    pub fn new(sql: impl Into<SharedString>, rows: impl Into<Option<u64>>) -> Self {
        Self { sql: sql.into(), rows: rows.into() }
    }
}

#[derive(IntoElement)]
pub struct TxnParts {
    id: SharedString,
    yours: Vec<TxnChange>,
    agents: Vec<(SharedString, Vec<TxnChange>)>,
    unknown: Option<SharedString>,
    losing: bool,
}

impl TxnParts {
    /// Parts: `{id}-yours` and `{id}-agent-{n}`, the headings; `{id}-unknown`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), yours: Vec::new(), agents: Vec::new(), unknown: None, losing: false }
    }

    /// What you changed; always drawn first.
    pub fn yours(mut self, changes: impl IntoIterator<Item = TxnChange>) -> Self {
        self.yours = changes.into_iter().collect();
        self
    }

    /// What one agent changed.
    pub fn agents(mut self, name: impl Into<SharedString>, changes: impl IntoIterator<Item = TxnChange>) -> Self {
        self.agents.push((name.into(), changes.into_iter().collect()));
        self
    }

    /// What it may hold besides, and why that isn't known.
    pub fn unknown(mut self, why: impl Into<SharedString>) -> Self {
        self.unknown = Some(why.into());
        self
    }

    /// They would be lost, not saved.
    pub fn losing(mut self) -> Self {
        self.losing = true;
        self
    }
}

impl RenderOnce for TxnParts {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id;
        let part = |what: String| SharedString::from(format!("{id}-{what}"));
        let heading = |name: SharedString, mark: AnyElement, said: String, tone: Tone| {
            h_flex()
                .w_full()
                .min_h(rems(1.35))
                .gap_1p5()
                .items_center()
                .child(MarkColumn::new(mark))
                .child(div().id(name).test_support().role(Role::Label).aria_label(said.clone()).font_weight(FontWeight::SEMIBOLD).text_color(tone.fg(cx)).child(said))
        };
        let line = |change: TxnChange| {
            let colours = sql_hl::highlights(&change.sql, theme);
            let rows = change.rows.map_or_else(|| "rows not known".to_string(), |n| jnana_db::fmt::counted(n, "row"));
            h_flex()
                .w_full()
                .min_h(rems(1.35))
                .gap_3()
                .items_center()
                // Under the heading's words.
                .pl(rems(1.375))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.foreground)
                        .child(StyledText::new(colours.line.clone()).with_highlights(colours.line_styles.clone())),
                )
                .child(div().flex_none().text_color(theme.muted_foreground).font_features(tabular_figures()).child(rows))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if !self.yours.is_empty() {
            let (said, tone) = if self.losing { ("Yours, would be lost", Tone::Danger) } else { ("Yours", Tone::Normal) };
            let mark = YouMark::new(part("yours-mark".into())).xsmall().into_any_element();
            rows.push(heading(part("yours".into()), mark, said.into(), tone).into_any_element());
            rows.extend(self.yours.into_iter().map(|change| line(change).into_any_element()));
        }
        for (n, (name, changes)) in self.agents.into_iter().enumerate() {
            let mark = AgentMark::new(part(format!("agent-{n}-mark")), name.clone()).xsmall().into_any_element();
            rows.push(heading(part(format!("agent-{n}")), mark, format!("{name}’s"), Tone::Normal).into_any_element());
            rows.extend(changes.into_iter().map(|change| line(change).into_any_element()));
        }
        let unknown = self.unknown.map(|why| words(why).id(part("unknown".into())).text_color(theme.muted_foreground));
        v_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .text_xs()
            .child(v_flex().id(part("list".into())).w_full().max_h(rems(14.)).overflow_y_scroll().children(rows))
            .children(unknown)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Yours stand first, whatever was given first; a rollback says what
    /// becomes of them; what isn't known is said.
    #[gpui_kit::test]
    fn yours_come_first_and_the_unknown_is_said(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 400., |_, _| {
            let parts = |id: &'static str| {
                TxnParts::new(id)
                    .agents("RaviBot", [TxnChange::new("UPDATE orders SET status = 'paid' WHERE id = 7", 1)])
                    .yours([TxnChange::new("DELETE FROM refunds WHERE id = 3", 1), TxnChange::new("CALL close_month()", None)])
            };
            v_flex().child(parts("saved")).child(parts("lost").losing().unknown("Whether it holds more isn’t known.")).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("saved-yours").label(), Some("Yours"));
            assert_eq!(window.find("saved-agent-0").label(), Some("RaviBot’s"));
            assert!(window.find("saved-yours").bounds().top() < window.find("saved-agent-0").bounds().top());
            assert!(window.try_find("saved-unknown").is_none());
            assert_eq!(window.find("lost-yours").label(), Some("Yours, would be lost"));
            assert!(harness::labels(window).iter().any(|said| said == "Whether it holds more isn’t known."));
        });
    }
}
