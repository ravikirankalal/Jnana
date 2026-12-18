//! The one row every list of queries uses: History, Activity, ⌘K, ⌘Y and ⌘E
//! (Phase 12 boards RowAnatomy, Activity, HistoryPalette, Elsewhere).
//!
//! ```text
//!  ○  Revenue by customer, delivered orders  by Claude Code   customers, orders  ▂█▃▁ 4 runs   24 rows  07:27
//!     select c.full_name as customer, c.country, sum(o.total) …
//! ```
//!
//! - A named query: the name is a heading (UI font, medium weight) with the
//!   compacted SQL under it in mono, muted, highlighted. The name never
//!   replaces the SQL.
//! - An unnamed query: the SQL is the first line, as before, with "No name
//!   yet" under it.
//! - The right side says where the query lives (`place`), then `meta`, then
//!   the time.
//! - Selected: the selected fill, and the full SQL with its `-- jnana:` line
//!   laid out as written under the row (unless the list shows it in a
//!   preview, [`QueryRow::preview_elsewhere`]).
//!
//! The row only draws; the list owns selection, clicks and keys. Wrap it, or
//! pass [`QueryRow::on_click`].

use std::ops::Range;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, relative, rems,
};
use jnana_db::Engine;

use crate::sql_hl;

/// What the query does to data: the row's leading mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryMark {
    /// Reads: a ring.
    Read,
    /// Writes: an ochre (warning) dot.
    Write,
}

/// One run in the row's run strip: one tick per run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunTick {
    /// How long it took, 0..=1 of the tallest tick.
    pub height: f32,
    /// Drawn in the danger colour.
    pub failed: bool,
    /// The latest run: drawn in the primary colour.
    pub latest: bool,
}

impl RunTick {
    pub fn new(height: f32) -> Self {
        Self { height, failed: false, latest: false }
    }

    pub fn failed(mut self, failed: bool) -> Self {
        self.failed = failed;
        self
    }

    pub fn latest(mut self, latest: bool) -> Self {
        self.latest = latest;
        self
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A query in a list of queries. See the module docs.
///
/// ```ignore
/// QueryRow::new(("history-run", run.id), run.sql.clone())
///     .name(run.name.clone())
///     .tag(Some("by Claude Code".into()))
///     .place(Some("customers, orders".into()))
///     .meta(vec!["24 rows".into()])
///     .time(Some("07:27".into()))
///     .mark(Some(QueryMark::Read))
///     .selected(ix == selected)
/// ```
#[derive(IntoElement)]
pub struct QueryRow {
    id: ElementId,
    name: Option<SharedString>,
    tag: Option<SharedString>,
    sql: SharedString,
    engine: Option<Engine>,
    place: Option<SharedString>,
    meta: Vec<SharedString>,
    meta_tooltip: Option<SharedString>,
    /// Phase 23: what became of the facts since, in its own tone, after
    /// them ("41 updated · rolled back").
    meta_after: Option<(SharedString, crate::system::Tone)>,
    time: Option<SharedString>,
    mark: Option<QueryMark>,
    runs: Vec<RunTick>,
    selected: bool,
    failed: bool,
    // Extensions beyond the Phase 12 contract.
    columns: bool,
    expand: bool,
    runs_label: Option<SharedString>,
    name_matches: Vec<Range<usize>>,
    sql_matches: Vec<Range<usize>>,
    on_click: Option<ClickHandler>,
    suggestion: bool,
}

impl QueryRow {
    /// A row for `sql` (as written; the row compacts it). `id` must come
    /// from the query's identity (run id, statement offset), never a list index.
    pub fn new(id: impl Into<ElementId>, sql: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: None,
            tag: None,
            sql: sql.into(),
            engine: None,
            place: None,
            meta: Vec::new(),
            meta_tooltip: None,
            meta_after: None,
            time: None,
            mark: None,
            runs: Vec::new(),
            selected: false,
            failed: false,
            columns: false,
            expand: true,
            runs_label: None,
            name_matches: Vec::new(),
            sql_matches: Vec::new(),
            on_click: None,
            suggestion: false,
        }
    }

    /// The query's name: the heading. `None`: the SQL leads, "No name yet" under it.
    pub fn name(mut self, name: Option<SharedString>) -> Self {
        self.name = name.filter(|n| !n.trim().is_empty());
        self
    }

    /// Quiet words after the name: "by Claude Code", "your name", "was …", "now …".
    pub fn tag(mut self, tag: Option<SharedString>) -> Self {
        self.tag = tag;
        self
    }

    pub fn engine(mut self, engine: Option<Engine>) -> Self {
        self.engine = engine;
        self
    }

    /// Where the query lives, on the right: "month_end.sql:12", "this tab", "customers, orders", "line 3".
    pub fn place(mut self, place: Option<SharedString>) -> Self {
        self.place = place;
        self
    }

    /// Facts before the time: "24 rows", "812 updated".
    pub fn meta(mut self, meta: Vec<SharedString>) -> Self {
        self.meta = meta;
        self
    }

    /// The facts in full on hover (an outcome's whole first paragraph, the
    /// reconnect line), where the cell shows at most two lines.
    pub fn meta_tooltip(mut self, full: Option<SharedString>) -> Self {
        self.meta_tooltip = full;
        self
    }

    /// What became of the facts since, after them in `tone` ("41 updated ·
    /// rolled back"): the fate of the transaction a write ran in, so a row
    /// never goes on claiming what the server undid.
    pub fn meta_after(mut self, after: Option<(SharedString, crate::system::Tone)>) -> Self {
        self.meta_after = after.filter(|(w, _)| !w.is_empty());
        self
    }

    /// The facts as shown: the facts, then what became of them.
    pub fn meta_text(&self) -> String {
        let facts = join(&self.meta);
        match (&self.meta_after, facts.is_empty()) {
            (Some((after, _)), true) => after.to_string(),
            (Some((after, _)), false) => format!("{facts} · {after}"),
            (None, _) => facts,
        }
    }

    pub fn time(mut self, time: Option<SharedString>) -> Self {
        self.time = time;
        self
    }

    pub fn mark(mut self, mark: Option<QueryMark>) -> Self {
        self.mark = mark;
        self
    }

    /// The run strip: one tick per run, oldest first.
    pub fn runs(mut self, runs: Vec<RunTick>) -> Self {
        self.runs = runs;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The latest run failed: the mark and the facts in the danger colour.
    pub fn failed(mut self, failed: bool) -> Self {
        self.failed = failed;
        self
    }

    /// Fixed-width right columns (place, run strip, facts, time) so rows of a
    /// full-width list (History, Activity) line up. Off: the right side takes
    /// what it needs (palettes, ⌘E).
    pub fn columns(mut self, columns: bool) -> Self {
        self.columns = columns;
        self
    }

    /// The list shows the selected query in a preview beside it: the
    /// selected row keeps its fill but does not open the full SQL.
    pub fn preview_elsewhere(mut self) -> Self {
        self.expand = false;
        self
    }

    /// Words after the run strip ("4 runs", "14").
    pub fn runs_label(mut self, label: Option<SharedString>) -> Self {
        self.runs_label = label;
        self
    }

    /// Search matches in the name (byte ranges), drawn emphasised.
    pub fn name_matches(mut self, matches: Vec<Range<usize>>) -> Self {
        self.name_matches = matches;
        self
    }

    /// Search matches in the compacted SQL ([`compact_sql`](crate::compact_sql); byte ranges).
    pub fn sql_matches(mut self, matches: Vec<Range<usize>>) -> Self {
        self.sql_matches = matches;
        self
    }

    /// Search matches as byte ranges in the SQL as written (not compacted):
    /// moved onto the compacted line the row draws, so collapsed spaces and
    /// newlines before a match don't shift it. Use this when the matcher ran
    /// on the original text.
    pub fn sql_matches_as_written(mut self, matches: Vec<Range<usize>>) -> Self {
        self.sql_matches = compact_ranges(&self.sql, &matches);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// A whole query in the suggestion list (phase 13, board Scene): the
    /// name (12.5 px, medium) over the SQL in the editor's mono 13 px, then
    /// `place` and `time` in the list's where and when columns. Matches are
    /// drawn in the primary colour, underlined. No mark, run strip or facts,
    /// and the selected row never opens: choosing it replaces the statement.
    pub fn suggestion(mut self) -> Self {
        self.suggestion = true;
        self
    }
}

/// Column widths (rem) as drawn: place 150px, strip 110px, facts 90px, time 56px.
/// Crate-wide so ActivityRunRow's not-sent row keeps the same columns.
pub(crate) const PLACE_W: f32 = 10.;
pub(crate) const RUNS_W: f32 = 7.3333;
pub(crate) const META_W: f32 = 6.;
pub(crate) const TIME_W: f32 = 3.7333;
/// A tick at its tallest: 16px, 3px wide.
const TICK_H: f32 = 1.0667;
const TICK_W: f32 = 0.2;

/// The full SQL as the selected row shows it: the `-- jnana:` line first
/// (unless the text already starts with one), then the SQL as written.
pub fn full_text(name: Option<&str>, sql: &str) -> String {
    let sql = sql.trim_matches(|c| c == '\n' || c == '\r');
    match name {
        Some(name) if !sql.trim_start().starts_with("-- jnana:") => format!("-- jnana: {name}\n{sql}"),
        _ => sql.to_string(),
    }
}

impl QueryRow {
    fn render_suggestion(self, cx: &App) -> AnyElement {
        use crate::suggest;
        let body = v_flex()
            .flex_1()
            .min_w(rems(suggest::SQL_MIN_W))
            .gap(rems(0.1333))
            .children(self.name.map(|name| suggest::query_name(name, &self.name_matches, cx)))
            .child(suggest::query_sql(&self.sql, &self.sql_matches, cx));
        suggest::suggestion_grid(self.id, true, self.selected, self.on_click, cx)
            .child(body)
            .child(suggest::side(self.place, false, cx))
            .child(suggest::side(self.time, true, cx))
            .into_any_element()
    }
}

impl RenderOnce for QueryRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.suggestion {
            return self.render_suggestion(cx);
        }
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let hl = sql_hl::highlights(&self.sql, &theme);
        let line: SharedString = hl.line.clone().into();
        let sql_styles = sql_hl::emphasize(&hl.line_styles, &self.sql_matches, hl.line.len(), theme.foreground);
        let sql_text = StyledText::new(line).with_highlights(sql_styles);
        let named = self.name.is_some();

        let mark = div().flex_none().w(rems(1.0667)).pt(rems(0.4)).children(self.mark.map(|mark| {
            let dot = div().size(rems(0.5333)).rounded_full();
            match mark {
                QueryMark::Read => dot.border_1().border_color(if self.failed { theme.danger } else { muted }),
                QueryMark::Write => dot.bg(if self.failed { theme.danger } else { theme.warning }),
            }
        }));

        let body = match &self.name {
            Some(name) => {
                let name_styles = sql_hl::emphasize(&[], &self.name_matches, name.len(), theme.foreground);
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_shrink(1.)
                                    .truncate()
                                    .text_size(rems(0.9))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(StyledText::new(name.clone()).with_highlights(name_styles)),
                            )
                            .children(self.tag.clone().map(|tag| {
                                div().flex_shrink_0().max_w(relative(0.5)).truncate().text_xs().text_color(muted).child(tag)
                            })),
                    )
                    .child(div().min_w_0().truncate().font_family(mono.clone()).text_xs().text_color(muted).child(sql_text))
            }
            None => v_flex()
                .min_w_0()
                .flex_1()
                .child(div().min_w_0().truncate().font_family(mono.clone()).text_size(rems(0.8333)).text_color(theme.foreground).child(sql_text))
                .child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .text_color(muted)
                        .child("No name yet")
                        .children(self.tag.clone()),
                ),
        };

        let fact_color = if self.failed { theme.danger } else { theme.foreground };
        // The facts, then what became of them in that ending's own tone.
        let meta_text = self.meta_text();
        let has_meta = !meta_text.is_empty();
        let meta_styled = {
            let styles: Vec<(Range<usize>, gpui_kit::HighlightStyle)> = match &self.meta_after {
                Some((after, tone)) => {
                    let start = meta_text.len() - after.len();
                    vec![(start..meta_text.len(), gpui_kit::HighlightStyle { color: Some(tone.fg(cx)), ..Default::default() })]
                }
                None => Vec::new(),
            };
            move || StyledText::new(SharedString::from(meta_text.clone())).with_highlights(styles.clone())
        };
        let strip = (!self.runs.is_empty()).then(|| {
            h_flex()
                .items_end()
                .gap(rems(0.1333))
                .h(rems(TICK_H))
                .children(self.runs.iter().map(|t| {
                    let color = if t.failed {
                        theme.danger
                    } else if t.latest {
                        theme.primary
                    } else {
                        muted.opacity(0.6)
                    };
                    div().flex_none().w(rems(TICK_W)).h(rems(TICK_H * t.height.clamp(0.25, 1.))).bg(color)
                }))
                .children(self.runs_label.clone().map(|l| div().ml(rems(0.4)).min_w_0().truncate().text_xs().text_color(muted).child(l)))
        });

        // A transaction's ending is the one thing such a row must say, so it
        // is never cut: on its own line under the facts, unwrapped, ending
        // at the outcome column's right edge and free to run left past the
        // column's start ("outcome unknown" is wider than the column). The
        // place and strip columns are on the first line only, so nothing
        // is under it (phase 23: the board showed "outcome un…").
        let ended_line = self.meta_after.clone().map(|(after, tone)| {
            h_flex().w_full().justify_end().child(
                crate::system::words(after)
                    .id(ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "ended".into()))
                    .flex_none()
                    .whitespace_nowrap()
                    .text_sm()
                    .text_color(tone.fg(cx)),
            )
        });
        let facts = join(&self.meta);
        let right = if self.columns {
            h_flex()
                // Narrower than its columns (a docked panel at 370 px), the
                // place and strip give way first, so the outcome and time
                // stay in sight and aligned with every other row's.
                .flex_shrink(1.)
                .min_w_0()
                .items_start()
                .gap(rems(0.9333))
                .child(
                    div()
                        .id(ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "place".into()))
                        .test_support()
                        .w(rems(PLACE_W))
                        .flex_shrink(1.)
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(muted)
                        .children(self.place.clone()),
                )
                .child(
                    div()
                        .id(ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "runs".into()))
                        .test_support()
                        .w(rems(RUNS_W))
                        .flex_shrink(1.)
                        .min_w_0()
                        .overflow_hidden()
                        .pt(rems(0.1333))
                        .children(strip),
                )
                .child(
                    v_flex().flex_none().w(rems(META_W)).items_end().child(
                        // Outcomes wrap to two lines (the row is two lines
                        // tall), one when an ending takes the second; the
                        // whole text on hover when given.
                        div()
                            .id(ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "meta".into()))
                            .test_support()
                            .w_full()
                            .whitespace_normal()
                            // Past its lines it keeps the start and ends in
                            // "…" (never clipped on the left by the right
                            // alignment).
                            .line_clamp(if ended_line.is_some() { 1 } else { 2 })
                            .text_ellipsis()
                            .text_right()
                            .text_sm()
                            .text_color(fact_color)
                            .when(ended_line.is_some() && !facts.is_empty(), |d| d.child(facts.clone()))
                            .when(ended_line.is_none() && has_meta, |d| d.child(meta_styled()))
                            .when_some(self.meta_tooltip.clone(), |d, full| {
                                d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx))
                            }),
                    )
                    .children(ended_line),
                )
                .child(div().flex_none().w(rems(TIME_W)).text_right().text_xs().text_color(muted).children(self.time.clone()))
        } else {
            h_flex()
                .flex_none()
                .max_w(relative(0.4))
                .items_start()
                .gap(rems(0.6667))
                .children(self.place.clone().map(|p| div().min_w_0().truncate().text_xs().text_color(muted).child(p)))
                .children(strip)
                .when(has_meta, |d| d.child(div().flex_none().text_xs().text_color(fact_color).child(meta_styled())))
                .children(self.time.clone().map(|t| div().flex_none().text_xs().text_color(muted).child(t)))
        };

        let row = h_flex()
            .w_full()
            .items_start()
            .gap(rems(if self.columns { 0.9333 } else { 0.6667 }))
            .px(rems(if self.columns { 1.0667 } else { 0.8 }))
            .py(rems(if self.columns { 0.5333 } else { 0.4 }))
            .child(mark)
            .child(body)
            .child(right);

        let full = (self.selected && self.expand).then(|| {
            let text = full_text(self.name.as_deref(), &self.sql);
            // The comment line was added in front: shift the SQL's styles past it.
            let shift = text.len() - self.sql.trim_matches(|c| c == '\n' || c == '\r').len();
            let lead = self.sql.len() - self.sql.trim_start_matches(|c| c == '\n' || c == '\r').len();
            let styles: sql_hl::Styles = hl
                .full_styles
                .iter()
                .filter(|(r, _)| r.start >= lead)
                .map(|(r, s)| (r.start - lead + shift..r.end - lead + shift, *s))
                .filter(|(r, _)| r.end <= text.len())
                .collect();
            let mut lines: Vec<AnyElement> = Vec::new();
            let mut at = 0;
            for (ix, l) in text.split('\n').enumerate() {
                let range = at..at + l.len();
                at += l.len() + 1;
                let mut line_styles = sql_hl::slice(&styles, range);
                // The comment line: the marker muted, the name in the text colour.
                if ix == 0 && named && shift > 0 {
                    line_styles = vec![(0.."-- jnana: ".len(), gpui_kit::HighlightStyle { color: Some(muted), ..Default::default() })];
                }
                lines.push(
                    div()
                        .whitespace_nowrap()
                        .child(StyledText::new(SharedString::from(l.to_string())).with_highlights(line_styles))
                        .into_any_element(),
                );
            }
            div()
                .pl(rems(if self.columns { 3.0667 } else { 2.4 }))
                .pr(rems(1.0667))
                .pb(rems(0.8))
                .child(
                    v_flex()
                        .overflow_hidden()
                        .px(rems(0.8))
                        .py(rems(0.6667))
                        .rounded(theme.radius)
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(theme.foreground)
                        .children(lines),
                )
        });

        let on_click = self.on_click;
        v_flex()
            .id(self.id)
            .w_full()
            .min_w_0()
            .when(self.selected, |d| d.bg(crate::tokens::primary_tint(cx)))
            .when(!self.selected, |d| d.hover(|s| s.bg(theme.list_hover)))
            .when_some(on_click, |d, f| d.on_click(f))
            .child(row)
            .children(full)
            .into_any_element()
    }
}

/// Byte ranges in `sql` as written, moved onto [`compact_sql`](crate::compact_sql)'s line.
pub(crate) fn compact_ranges(sql: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let spans: Vec<(Range<usize>, ())> = ranges.iter().map(|r| (r.clone(), ())).collect();
    sql_hl::collapse(sql, &spans).1.into_iter().map(|(r, ())| r).collect()
}

fn join(meta: &[SharedString]) -> String {
    meta.iter().map(|m| m.as_ref()).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_text_puts_the_comment_line_first() {
        assert_eq!(full_text(Some("Failed payments"), "select 1"), "-- jnana: Failed payments\nselect 1");
    }

    #[test]
    fn full_text_never_doubles_the_comment() {
        let sql = "-- jnana: Failed payments\nselect 1";
        assert_eq!(full_text(Some("Failed payments"), sql), sql);
    }

    #[test]
    fn full_text_unnamed_is_the_sql() {
        assert_eq!(full_text(None, "\nselect 1\n"), "select 1");
    }

    #[test]
    fn matches_as_written_follow_collapsed_whitespace() {
        // A newline after single spaces.
        let sql = "select id\nfrom t";
        let at = sql.find("from").unwrap();
        let row = QueryRow::new("q", sql).sql_matches_as_written(vec![at..at + 4]);
        assert_eq!(&crate::compact_sql(sql)[row.sql_matches[0].clone()], "from");
        // Repeated spaces before a multibyte character.
        let sql = "select  coalesce(xé, 0) from t";
        let at = sql.find('x').unwrap();
        let row = QueryRow::new("q", sql).sql_matches_as_written(vec![at..at + 1]);
        assert_eq!(&crate::compact_sql(sql)[row.sql_matches[0].clone()], "x");
    }

    #[test]
    fn blank_names_count_as_no_name() {
        let row = QueryRow::new("q", "select 1").name(Some("  ".into()));
        assert!(row.name.is_none());
    }
}
