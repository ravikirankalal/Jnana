//! How a block's result shows (phase 9b, board "Results in the form that
//! fits"; phase 25, board `terminal-result-grid`): the client's printed table
//! (the bar's "Raw", how a new block shows), the grid, or the rows as CSV, TSV,
//! unaligned, JSON or a summary. The user switches it with Show as and the
//! result bar; the agent's `show_as` tool sets it. Forms other than the grid
//! and the table come from the block's rows.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use jnana_ui::system::SegmentedChoice;
use gpui_kit::{AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, SharedString, Styled as _, div, rems};

use super::TerminalTab;
use crate::block::{Block, PAGE_LINES, ShowAs};

impl TerminalTab {
    /// Shows block `block`'s result as `show_as`. A form other than the
    /// table needs a block that returned rows.
    pub fn set_show_as(&mut self, block: u64, show_as: ShowAs, cx: &mut Context<Self>) -> Result<(), String> {
        let b = self.block_by_id_mut(block).ok_or_else(|| format!("no block {block} in this terminal"))?;
        if !show_as.is_grid_or_table() && b.table.is_none() {
            return Err(format!("block {block} returned no rows to show as {}", show_as.label()));
        }
        b.show_as = show_as;
        self.save(cx);
        cx.notify();
        Ok(())
    }

    /// The block's result as it shows now (the summary as a small table),
    /// for Copy and for the agent.
    pub fn shown_result(&self, block: u64) -> Option<String> {
        let b = self.block_by_id(block)?;
        match b.show_as {
            ShowAs::Summary => b.table.as_ref().map(|t| {
                let mut out = String::from("column\tdistinct\tnulls");
                for c in t.summary() {
                    out.push_str(&format!("\n{}\t{}\t{}", c.name, c.distinct, c.nulls));
                }
                out
            }),
            ShowAs::Grid | ShowAs::Table => Some(b.output_text()),
            _ => b.shown_text(),
        }
    }

    /// The Show as panel in place of the block's output: the bar, then the
    /// rows in the form chosen. `None` while it shows as the table.
    pub(super) fn render_show_as(&self, block: &Block, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        if block.show_as.is_grid_or_table() {
            return None;
        }
        let table = block.table.as_ref()?;
        let theme = cx.theme();
        let id = block.id;
        let tab = cx.weak_entity();
        let bar = h_flex()
            .gap(rems(0.5))
            .px(rems(0.375))
            .py(rems(0.25))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size * 0.92)
            .child({
                let tab = tab.clone();
                let selected = ShowAs::ALL.iter().position(|f| *f == block.show_as).unwrap_or(0);
                let mut choice = SegmentedChoice::new(SharedString::from(format!("show-as-choice-{id}")), selected, move |ix, _, cx| {
                    if let Some(f) = ShowAs::ALL.get(ix).copied() {
                        _ = tab.update(cx, |t, cx| t.set_show_as(id, f, cx));
                    }
                });
                for f in ShowAs::ALL {
                    choice = choice.option(f.label());
                }
                choice
            })
            .child(div().flex_1())
            .child({
                let tab = tab.clone();
                Button::new(SharedString::from(format!("show-as-copy-{id}"))).outline().xsmall().label("Copy").on_click(move |_, _, cx| {
                    let text = tab.upgrade().and_then(|t| t.read(cx).shown_result(id));
                    if let Some(text) = text {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                })
            });
        let body = match block.show_as {
            ShowAs::Summary => {
                let cell = |text: String, right: bool| div().px(rems(0.625)).py(rems(0.25)).when(right, |d| d.w(rems(5.)).text_right()).when(!right, |d| d.flex_1().min_w_0()).child(text);
                let head = h_flex()
                    .text_color(theme.muted_foreground)
                    .font_weight(FontWeight::MEDIUM)
                    .child(cell("column".into(), false))
                    .child(cell("distinct".into(), true))
                    .child(cell("nulls".into(), true));
                let rows = table.summary().into_iter().map(|c| {
                    h_flex()
                        .border_t_1()
                        .border_color(theme.border)
                        .child(cell(c.name, false).font_family(theme.mono_font_family.clone()))
                        .child(cell(c.distinct.to_string(), true))
                        .child(cell(c.nulls.to_string(), true))
                });
                let caption = h_flex()
                    .gap_2()
                    .px(rems(0.625))
                    .py(rems(0.3125))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().font_weight(FontWeight::MEDIUM).child("Summary"))
                    .child(div().flex_1().text_color(theme.muted_foreground).child(format!("{} rows", table.rows.len())))
                    .child({
                        let tab = tab.clone();
                        Button::new(SharedString::from(format!("show-rows-{id}"))).outline().xsmall().label("Show rows").on_click(move |_, _, cx| {
                            _ = tab.update(cx, |t, cx| t.set_show_as(id, ShowAs::Table, cx));
                        })
                    });
                v_flex()
                    .w(rems(30.))
                    .font_family(theme.font_family.clone())
                    .text_size(theme.font_size * 0.92)
                    .child(caption)
                    .child(head)
                    .children(rows)
                    .into_any_element()
            }
            _ => {
                let text = block.shown_text().unwrap_or_default();
                let all: Vec<&str> = text.lines().collect();
                let more = all.len().saturating_sub(PAGE_LINES);
                v_flex()
                    .px(rems(0.75))
                    .py(rems(0.5))
                    .children(all.into_iter().take(PAGE_LINES).map(|l| div().h(line_h).whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.to_string() })))
                    .when(more > 0, |d| d.child(div().h(line_h).text_color(theme.muted_foreground).child(format!("… {more} more lines; Copy has them all"))))
                    .into_any_element()
            }
        };
        Some(
            v_flex()
                .id(("show-as", id as usize))
                .my_1()
                .min_w(rems(30.))
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .child(bar)
                .child(body)
                .into_any_element(),
        )
    }
}
