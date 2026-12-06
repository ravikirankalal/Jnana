//! Queries in the palette (phase 12, boards Search, HistoryPalette,
//! HistoryPaletteSearch, RowAnatomy): each query is one `jnana_ui::QueryRow`
//! (the name over its SQL, where it lives, the run strip), the groups'
//! headers, and the preview's action buttons. What they say is decided in
//! `palette::index`, `palette::sources` and `palette::preview`.

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use jnana_ui::{QueryMark, QueryRow, RunTick};

use super::PaletteView;
use super::conns::key_text;
use crate::palette::actions::{RowAction, actions_for};
use crate::palette::index::{Item, Target};
use jnana_db::fuzzy as matcher;

/// Ticks drawn at most in a row's run strip.
const STRIP_TICKS: usize = 12;

/// The run strip's ticks, oldest first, from runs newest first: height is
/// time (against the slowest shown), red failed, blue latest.
pub(super) fn ticks(runs: &[(Duration, bool)]) -> Vec<RunTick> {
    let shown = &runs[..runs.len().min(STRIP_TICKS)];
    let max = shown.iter().map(|(d, _)| d.as_secs_f32()).fold(0.0_f32, f32::max);
    shown
        .iter()
        .enumerate()
        .rev()
        .map(|(ix, (d, ok))| {
            let height = if max > 0.0 { d.as_secs_f32() / max } else { 1.0 };
            RunTick::new(height).failed(!ok).latest(ix == 0)
        })
        .collect()
}

/// The run strip beside the preview's Runs fact.
pub(super) fn run_strip(runs: &[(Duration, bool)], theme: &gpui_kit::component::Theme) -> AnyElement {
    let ticks = ticks(runs);
    h_flex()
        .flex_none()
        .items_end()
        .gap(rems(0.1333))
        .h(rems(1.0667))
        .children(ticks.into_iter().map(|t| {
            let color = if t.failed {
                theme.danger
            } else if t.latest {
                theme.primary
            } else {
                theme.muted_foreground.opacity(0.6)
            };
            div().flex_none().w(rems(0.2)).h(rems(1.0667 * t.height.clamp(0.25, 1.))).bg(color)
        }))
        .into_any_element()
}

impl PaletteView {
    /// A query's row: the shared query row, its name's and SQL's matches
    /// marked; the selected one keeps its SQL in the preview.
    pub(super) fn render_query_row(
        &self,
        ix: usize,
        item: &Item,
        hits: &[usize],
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Target::Query { sql, ok, runs, .. } = &item.target else { return div().into_any_element() };
        let q = item.q.as_deref();
        let name = q.and_then(|q| q.name_text().cloned());
        let tag: Option<SharedString> = match q {
            Some(q) => match (&q.name, &q.comment) {
                (Some(n), _) => n.note().map(Into::into),
                (None, Some(c)) => Some(format!("Your comment: {c}").into()),
                _ => None,
            },
            None => None,
        };
        // The hits are on the label: the name, or the SQL when unnamed.
        let query = self.query(cx);
        let compact = jnana_ui::compact_sql(sql);
        let sql_hits = matcher::substring(query.trim(), &compact)
            .filter(|_| !query.trim().is_empty())
            .map(|m| matcher::byte_ranges(&compact, &m.hits))
            .unwrap_or_default();
        let name_hits = name.as_ref().map(|n| matcher::byte_ranges(n, hits)).unwrap_or_default();
        let mark = q.map(|q| if q.write { QueryMark::Write } else { QueryMark::Read });
        let row = QueryRow::new(Self::row_id(item), sql.clone())
            .name(name)
            .tag(tag)
            .engine(q.and_then(|q| q.engine))
            .place(q.map(|q| q.place.clone()).filter(|p| !p.is_empty()))
            .mark(mark)
            .runs(q.map(|q| ticks(&q.ticks)).unwrap_or_default())
            .selected(selected)
            .failed(!ok && *runs > 0)
            .preview_elsewhere()
            .name_matches(name_hits)
            .sql_matches(sql_hits);
        let (radius, hover) = (cx.theme().radius, cx.theme().list_hover);
        div()
            .id(ElementId::Name(format!("palette-query-{}", item.key).into()))
            .test_support()
            .aria_label(item.label.clone())
            .flex_none()
            .rounded(radius)
            // The row draws the selected fill itself.
            .when(!selected, |this| this.hover(|s| s.bg(hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(row)
            .into_any_element()
    }

    /// A query group's header: "Named queries 4 · ! shows all", "Today
    /// shop-pg, latest first".
    pub(super) fn render_section(&self, label: &SharedString, after: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .flex_none()
            // 24px, the label on the bottom edge, as the other headers.
            .h(rems(1.6))
            .items_end()
            .gap(rems(0.5333))
            .px(rems(0.5333))
            .pb(rems(0.2667))
            .text_xs()
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child(label.clone()))
            .when(!after.is_empty(), |this| this.child(div().text_color(theme.muted_foreground).child(after.clone())))
            .into_any_element()
    }

    /// The preview's buttons, as drawn: Open (primary, Enter), Run it
    /// (⌘Enter), Rename…, Show all runs, Copy SQL (⌘C).
    pub(super) fn render_query_actions(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .flex_wrap()
            .gap(rems(0.4))
            .pt(rems(0.5333))
            .children(actions_for(item).into_iter().enumerate().map(|(n, e)| {
                let action: RowAction = e.action;
                Button::new(ElementId::Name(format!("palette-query-action-{}", e.label).into()))
                    .small()
                    .tab_stop(false)
                    .map(|b| if n == 0 { b.primary() } else { b.outline() })
                    .label(e.label.clone())
                    .when_some(e.key, |b, k| {
                        b.child(
                            div()
                                .text_xs()
                                .text_color(if n == 0 { theme.primary_foreground } else { theme.muted_foreground })
                                .child(key_text(k)),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.run(action, window, cx)))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_has_one_tick_per_run_oldest_first() {
        let ms = Duration::from_millis;
        // Newest first, as History reads them.
        let t = ticks(&[(ms(50), true), (ms(100), false), (ms(25), true)]);
        assert_eq!(t.len(), 3);
        assert!(t[2].latest && !t[0].latest, "the latest is drawn last");
        assert!(t[1].failed);
        assert_eq!(t[1].height, 1.0, "the slowest is the tallest");
        assert_eq!(t[0].height, 0.25);
        assert_eq!(ticks(&vec![(ms(1), true); 30]).len(), STRIP_TICKS);
    }
}
