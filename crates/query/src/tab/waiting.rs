//! A run waiting for a query connection (phase 5a): every connection of the
//! tab's connection is busy, so the output area says so, lists who holds
//! them (each tab a link to it), and offers Cancel (Esc) and Show
//! connections. The run starts by itself once a connection is free; the
//! output bar reads "Waiting 0:07" meanwhile. While the run waits only for a
//! new connection to open, the panel says it is connecting.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_connections::pool_ui::{self, BusyRow};
use jnana_ui::Shortcut;
use jnana_ui::system::LoadingRow;
use jnana_ui::actions::{CancelRun, QUERY_CONTEXT};

use super::{QueryTab, QueryTabEvent};

/// "Waiting 0:07": the output bar's status while the run waits.
pub fn waiting_label(waited: std::time::Duration) -> String {
    format!("Waiting {}", pool_ui::clock(waited))
}

impl QueryTab {
    /// The output bar's status while the run waits for a connection.
    pub(super) fn render_waiting_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waited = self.waited()?;
        Some(
            div()
                .px_1()
                .text_size(rems(0.8))
                // Ochre, like the status segment's "busy · waiting".
                .text_color(cx.theme().warning)
                .child(waiting_label(waited))
                .into_any_element(),
        )
    }

    /// The panel in the output area while the run waits for a connection.
    pub(super) fn render_waiting(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting = self.waiting.as_ref()?;
        let id = waiting.connection;
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        // Nothing busy, or nobody in line and one opening: this run waits
        // for a new connection (a first one, or a lost one's replacement),
        // not for a busy one to come free.
        let connecting = connections.pool(id).is_some_and(|p| p.busy() == 0 || (p.waiting.is_empty() && p.opening > 0));
        let n = waiting.statement.map_or(1, |ix| ix + 1);
        let (title, hint) = if connecting {
            ("Connecting to the server".to_string(), format!("Statement {n} runs as soon as the new connection is open."))
        } else {
            let title = connections.pool(id).map(pool_ui::waiting_title).unwrap_or_else(|| "Waiting for a connection".into());
            (title, pool_ui::waiting_hint(n))
        };
        let elapsed = pool_ui::clock(waiting.since.elapsed());
        let rows: Vec<BusyRow> = pool_ui::busy_rows(id, cx);
        let mono = theme.mono_font_family.clone();
        let list = v_flex()
            .py_1()
            .rounded_md()
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .children(rows.into_iter().map(|row| {
                let state_color = row.state.color(&theme);
                let state = row.state.text();
                let row_id = SharedString::from(format!("waiting-row-{}", row.pid));
                h_flex()
                    .id(row_id)
                    .items_center()
                    // 26px rows, as drawn.
                    .h(rems(1.7333))
                    .px(rems(0.6667))
                    .text_xs()
                    .child(div().w(rems(5.6)).flex_none().font_family(mono.clone()).text_color(theme.muted_foreground).child(row.pid.clone()))
                    .child(div().w(rems(12.)).flex_none().text_color(state_color).truncate().child(state))
                    .children(row.tab.map(|tab| {
                        let label = row.title.clone();
                        Button::new(SharedString::from(format!("waiting-tab-{}", row.pid)))
                            .ghost()
                            .xsmall()
                            .label(label.clone())
                            .tooltip(format!("Switch to {label}"))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(QueryTabEvent::ShowTab(tab))))
                    }))
            }));
        Some(
            v_flex()
                .id("waiting-panel")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(SharedString::from(format!("{title} {elapsed}")))
                .self_start()
                .w(rems(37.3333))
                .max_w_full()
                .mx_4()
                .my_5()
                .px_4()
                .py(rems(0.9333))
                .gap(rems(0.6667))
                .rounded_lg()
                .bg(theme.title_bar)
                .border_1()
                .border_color(theme.border)
                .child(LoadingRow::new(title).id("waiting").elapsed(elapsed))
                .child(div().text_xs().text_color(theme.muted_foreground).child(hint))
                // Who holds them, only when that is what the run waits on.
                .children((!connecting).then_some(list))
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new("waiting-cancel")
                                .outline()
                                .small()
                                .label("Cancel")
                                .child(Shortcut::new(Box::new(CancelRun), Some(QUERY_CONTEXT)).plain())
                                .on_click(cx.listener(|this, _, _, cx| this.end_wait(cx))),
                        )
                        .child(
                            Button::new("waiting-show-connections")
                                .ghost()
                                .small()
                                .label("Show connections")
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(QueryTabEvent::ShowConnections(id)))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_output_bar_counts_the_wait() {
        assert_eq!(waiting_label(Duration::from_secs(7)), "Waiting 0:07");
        assert_eq!(waiting_label(Duration::from_secs(75)), "Waiting 1:15");
    }
}
