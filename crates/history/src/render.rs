//! Drawing the history tab: the location row, the query text, the
//! timeline with its filters, and the selected run's result or the compare.

use chrono::Local;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::LineChart;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::date_picker::DatePicker;
use gpui_kit::component::input::Editor;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::DataTable;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, list, prelude::FluentBuilder as _, relative, rems,
};
use jnana_db::history::{ResultState, RunRecord, RunSource, SourceKind, StatusFilter};
use jnana_query::ExportFormat;
use jnana_ui::AppIcon;
use jnana_ui::actions::{CopyCell, CopyResults, CopyRow, OpenPreferences, RESULTS_CONTEXT};

use crate::compare::FieldState;
use crate::filter::{OUTCOMES, TimeRange, outcome_label};
use crate::tab::{CompareBody, CompareView, HistoryTab, SingleView, TableCompare, View};
use crate::text;
use crate::timeline::Item;
use crate::{Dismiss, HISTORY_CONTEXT, SelectNextRun, SelectPrevRun};

/// The timeline's width: 480 px on the 15 px base, as the canvas.
const TIMELINE_WIDTH: f32 = 32.;
/// Rows of query text shown before it scrolls.
const SQL_LINES: usize = 8;
/// 12 px on the 15 px base: the bars' text.
const SMALL: f32 = 0.8;

/// The icon of where a run started. Palette has no concept icon yet: the
/// command key, as the palette's own shortcut.
pub(crate) fn source_icon(kind: SourceKind) -> Icon {
    match kind {
        SourceKind::File => Icon::new(AppIcon::Scripts),
        SourceKind::Scratch => Icon::new(AppIcon::Scratch),
        SourceKind::QueryTab => Icon::new(AppIcon::Query),
        SourceKind::Terminal => Icon::new(AppIcon::Terminal),
        SourceKind::Palette => Icon::new(AppIcon::Palette),
        SourceKind::Unknown => Icon::new(AppIcon::Info),
        // A statement from another tool's script.
        SourceKind::Imported => Icon::new(AppIcon::Scripts),
    }
}

/// "orders_report.sql", or the file's path for a file run's detail.
fn source_where(source: &RunSource) -> String {
    match source.path() {
        Some(path) => path.display().to_string(),
        None => source.label(),
    }
}

fn hairline(cx: &App) -> AnyElement {
    // A 1 px divider between receipt parts, as the query tab's receipt.
    div().mx_1().w(gpui_kit::px(1.)).h(rems(1.0667)).bg(cx.theme().border).into_any_element()
}

impl Render for HistoryTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The editor's text and the selected run's grid need the window.
        let sql = self.sql().to_string();
        if self.editor_text != sql {
            self.editor_text = sql.clone();
            self.editor.update(cx, |e, cx| e.set_value(sql.clone(), window, cx));
        }
        if self.pending_single {
            self.load_single(window, cx);
        }
        let theme = cx.theme().clone();
        let body = if !self.loaded {
            div().flex_1().into_any_element()
        } else if let Some(error) = &self.load_error {
            div()
                .flex_1()
                .p_4()
                .text_sm()
                .text_color(theme.danger)
                .child(SharedString::from(format!("Couldn’t read the history: {error}")))
                .into_any_element()
        } else if self.counts.total == 0 {
            self.render_empty(cx)
        } else {
            h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(self.render_timeline(cx))
                .child(self.render_pane(window, cx))
                .into_any_element()
        };
        v_flex()
            .id("history-tab")
            .key_context(HISTORY_CONTEXT)
            .track_focus(&self.focus_handle)
            // A click anywhere puts the tab's keys (↑ ↓, Esc) in reach, unless
            // something inside (the grid, the query text) took focus.
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if !this.focus_handle.contains_focused(window, cx) {
                    this.focus_handle.focus(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if !this.dismiss(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectPrevRun, window, cx| this.select_step(false, window, cx)))
            .on_action(cx.listener(|this, _: &SelectNextRun, window, cx| this.select_step(true, window, cx)))
            .on_action(cx.listener(|this, _: &CopyResults, _, cx| this.copy_result(cx)))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_path_bar(cx))
            .child(self.render_sql(cx))
            .child(body)
    }
}

impl HistoryTab {
    // -----------------------------------------------------------------------
    // Location row and query text
    // -----------------------------------------------------------------------

    fn render_path_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let database = jnana_connections::ConnectionRegistry::global(cx)
            .read(cx)
            .profile(self.connection)
            .map(|p| p.database.clone())
            .filter(|d| !d.is_empty());
        let has_sql = !self.sql().trim().is_empty();
        h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.2667))
            .pl_3()
            .pr_1p5()
            .gap_2()
            .justify_between()
            .text_size(rems(SMALL))
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(SharedString::from(self.connection_name(cx)))
                    .when_some(database, |this, db| {
                        this.child("/").child(div().text_color(theme.foreground).child(SharedString::from(db)))
                    })
                    .child(hairline(cx))
                    .child(div().truncate().child("Result history: every run of one statement on this connection")),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1()
                            .px_1()
                            .child(Icon::new(AppIcon::Lock).xsmall())
                            .child("Read-only result history"),
                    )
                    .child(
                        Button::new("open-in-query-tab")
                            .outline()
                            .small()
                            .icon(AppIcon::OpenInTab)
                            .label("Open in new query tab")
                            .disabled(!has_sql)
                            .on_click(cx.listener(|this, _, _, cx| this.open_in_query_tab(cx))),
                    )
                    .child(
                        Button::new("copy-sql")
                            .ghost()
                            .small()
                            .icon(if self.copied == Some("Copied SQL") { AppIcon::Copied } else { AppIcon::Copy })
                            .label(if self.copied == Some("Copied SQL") { "Copied" } else { "Copy SQL" })
                            .disabled(!has_sql)
                            .on_click(cx.listener(|this, _, _, cx| this.copy_sql(cx))),
                    ),
            )
    }

    fn render_sql(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let lines = self.sql().lines().count().clamp(1, SQL_LINES);
        let meta = text::meta_line(self.summary.as_ref(), self.kept, &self.connection_name(cx), Local::now());
        // The query's name heads its SQL, never replacing it (phase 12).
        let name = self.summary.as_ref().and_then(|s| s.name.clone()).map(SharedString::from);
        let tag = self.summary.as_ref().and_then(|s| text::name_tag(s.named_by.as_ref())).map(SharedString::from);
        v_flex()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(theme.border)
            .when_some(name, |this, name| {
                this.child(
                    h_flex()
                        .px_3()
                        .pt_2()
                        .gap_2()
                        .items_center()
                        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
                        .when_some(tag, |this, tag| this.child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(tag))),
                )
            })
            .child(
                div()
                    .h(rems(lines as f32 * 1.4 + 0.8))
                    .child(Editor::new(&self.editor).bordered(false).readonly(true).h(relative(1.)).text_size(rems(SMALL)).aria_label("Query text")),
            )
            .child(div().px_3().pb_2().text_xs().text_color(theme.muted_foreground).child(SharedString::from(meta)))
    }

    /// A statement known from a script and never run here: its script and
    /// line, and the way to run it. Not the tool it came from (phase 11f).
    fn render_imported_empty(&self, from: &jnana_db::history::ImportedFrom, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let place = format!("Script of {}", text::date_label(from.at.date_naive(), Local::now().date_naive()));
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .px_6()
            .child(source_icon(SourceKind::Imported).large().text_color(theme.muted_foreground))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(text::imported_not_run(from))))
            .child(
                // No path: the original one names the tool it came from.
                div().max_w(rems(28.)).truncate().text_sm().text_color(theme.muted_foreground).child(SharedString::from(place)),
            )
            .child(
                Button::new("empty-open")
                    .primary()
                    .small()
                    .label("Open in new query tab")
                    .disabled(self.sql().trim().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.open_in_query_tab(cx))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .max_w(rems(28.))
                    .text_center()
                    .child("Run statement ⌘↵ in the new tab; each run then appears here with its result"),
            )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(from) = self.imported().cloned() {
            return self.render_imported_empty(&from, cx).into_any_element();
        }
        let theme = cx.theme().clone();
        let name = self.connection_name(cx);
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .px_6()
            .child(Icon::new(AppIcon::ResultHistory).large().text_color(theme.muted_foreground))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(format!("No runs on {name} yet"))))
            .child(
                div().max_w(rems(28.)).text_center().text_sm().text_color(theme.muted_foreground).child(
                    "Run this statement from a file, the scratch file, a query tab, a terminal or the palette, and each run appears here with its result.",
                ),
            )
            .child(
                Button::new("empty-open")
                    .primary()
                    .small()
                    .label("Open in new query tab")
                    .disabled(self.sql().trim().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.open_in_query_tab(cx))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .max_w(rems(28.))
                    .text_center()
                    .child(
                        "Run statement ⌘↵ in the new tab, then come back with the result’s Result history button or Show result history in the tab’s menu",
                    ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Timeline
    // -----------------------------------------------------------------------

    fn render_timeline(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let shown = self.counts.matching;
        let count_text = if self.filters.is_filtered() {
            format!("{} shown of {}", jnana_db::fmt::count(shown), text::runs_label(self.counts.total))
        } else {
            text::runs_label(self.counts.total)
        };
        let list_el = list(self.list.clone(), cx.processor(|this, ix: usize, window, cx| this.render_item(ix, window, cx)))
            .flex_1()
            .min_h_0();
        let empty_filtered = self.items.is_empty() && self.filters.is_filtered();
        v_flex()
            .w(rems(TIMELINE_WIDTH))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_none()
                    .h(rems(2.4))
                    .px_2()
                    .gap_1p5()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(h_flex().gap_1().child(self.source_chip(cx)).child(self.time_chip(cx)).child(self.outcome_chip(cx)))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(count_text))),
            )
            .when(self.choosing_dates, |this| {
                this.child(
                    h_flex()
                        .flex_none()
                        .px_2()
                        .py_1p5()
                        .gap_2()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(div().text_xs().text_color(theme.muted_foreground).child("Between"))
                        .child(DatePicker::new(&self.dates).small().number_of_months(2).placeholder("Pick two dates"))
                        .child(
                            Button::new("dates-cancel")
                                .ghost()
                                .xsmall()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.choosing_dates = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(self.picking.and_then(|id| self.run(id)).map(|r| text::when_of(r, Local::now())), |this, from| {
                this.child(
                    h_flex()
                        .flex_none()
                        .px_3()
                        .py_1p5()
                        .gap_2()
                        .justify_between()
                        .text_size(rems(SMALL))
                        .bg(theme.accent)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_1()
                                .min_w_0()
                                .child("Pick a run to compare with")
                                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(from))),
                        )
                        .child(
                            Button::new("cancel-pick")
                                .ghost()
                                .xsmall()
                                .label("Cancel")
                                .tooltip_with_action("Cancel", &Dismiss, Some(HISTORY_CONTEXT))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dismiss(window, cx);
                                })),
                        ),
                )
            })
            .map(|this| {
                if empty_filtered {
                    this.child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .px_4()
                            .child(div().font_weight(FontWeight::MEDIUM).child("No runs match these filters"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(format!(
                                        "{} are hidden by Source, Time or Outcome.",
                                        text::runs_label(self.counts.total)
                                    ))),
                            )
                            .child(
                                Button::new("clear-filters")
                                    .outline()
                                    .small()
                                    .label("Clear filters")
                                    .on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx))),
                            ),
                    )
                } else {
                    this.child(list_el)
                }
            })
            .when(self.next_page.is_some(), |this| {
                this.child(
                    h_flex().flex_none().p_1p5().border_t_1().border_color(theme.border).child(
                        Button::new("older-runs")
                            .ghost()
                            .small()
                            .w_full()
                            .label("Show older runs")
                            .on_click(cx.listener(|this, _, _, cx| this.load_older(cx))),
                    ),
                )
            })
    }

    fn chip(id: &'static str, name: &'static str, value: String, active: bool, cx: &App) -> Button {
        let theme = cx.theme();
        Button::new(id)
            .outline()
            .xsmall()
            .selected(active)
            .child(
                h_flex()
                    .gap_1()
                    .child(div().text_color(theme.muted_foreground).child(name))
                    .child(SharedString::from(value))
                    .child(Icon::new(AppIcon::Expanded).xsmall()),
            )
    }

    fn source_chip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let offered = self.offered_sources();
        let value = self.filters.source_chip(&offered);
        let entity = cx.entity().downgrade();
        let counts = self.counts.sources.clone();
        let filters = self.filters.clone();
        Self::chip("filter-source", "Source:", value, self.filters.sources.is_some(), cx).dropdown_menu(move |mut menu: PopupMenu, _, _| {
            for kind in offered.iter().copied() {
                let entity = entity.clone();
                let count = counts.get(&kind).copied().unwrap_or(0);
                let on = filters.shows_source(kind);
                // Never the tool a statement came from (phase 11f).
                let label = SharedString::from(if kind == SourceKind::Imported { text::NOT_RUN_YET } else { kind.label() });
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(source_icon(kind).xsmall().text_color(cx.theme().muted_foreground))
                            .child(div().flex_1().child(label.clone()))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(SharedString::from(jnana_db::fmt::count(count))))
                    })
                    .checked(on)
                    .on_click(move |_, _, cx| {
                        _ = entity.update(cx, |this, cx| this.toggle_source(kind, cx));
                    }),
                );
            }
            menu.separator().item(PopupMenuItem::label("Where each run started. A file run also names the file."))
        })
    }

    fn time_chip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Local::now();
        let value = self.filters.time.label(now);
        let entity = cx.entity().downgrade();
        let current = self.filters.time;
        let counts = self.counts.times;
        Self::chip("filter-time", "Time:", value, current != TimeRange::All, cx).dropdown_menu(move |mut menu: PopupMenu, _, _| {
            for (i, time) in TimeRange::PRESETS.into_iter().enumerate() {
                let entity = entity.clone();
                let label = time.label(now);
                let count = counts[i];
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(div().flex_1().child(SharedString::from(label.clone())))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(SharedString::from(jnana_db::fmt::count(count))))
                    })
                    .checked(current == time)
                    .on_click(move |_, _, cx| {
                        _ = entity.update(cx, |this, cx| this.set_time(time, cx));
                    }),
                );
            }
            let entity = entity.clone();
            menu.item(PopupMenuItem::new("Between dates…").checked(matches!(current, TimeRange::Between(..))).on_click(move |_, _, cx| {
                _ = entity.update(cx, |this, cx| {
                    this.choosing_dates = true;
                    cx.notify();
                });
            }))
        })
    }

    fn outcome_chip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let current = self.filters.outcome;
        let counts = self.counts.outcomes;
        Self::chip("filter-outcome", "Outcome:", outcome_label(current).into(), current != StatusFilter::All, cx).dropdown_menu(
            move |mut menu: PopupMenu, _, _| {
                for (i, status) in OUTCOMES.into_iter().enumerate() {
                    let entity = entity.clone();
                    let count = counts[i];
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(div().flex_1().child(outcome_label(status)))
                                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(SharedString::from(jnana_db::fmt::count(count))))
                        })
                        .checked(current == status)
                        .on_click(move |_, _, cx| {
                            _ = entity.update(cx, |this, cx| this.set_outcome(status, cx));
                        }),
                    );
                }
                menu
            },
        )
    }

    fn render_item(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(item) = self.items.get(ix).cloned() else { return div().into_any_element() };
        match item {
            Item::Day(label) => div()
                .px_3()
                .pt_2()
                .pb_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(SharedString::from(label))
                .into_any_element(),
            Item::Group { id, label, sub, open } => h_flex()
                .id(("group", id.0 as u64))
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_start()
                .cursor_pointer()
                .hover(|s| s.bg(theme.list_hover))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(id, cx)))
                .child(
                    Icon::new(if open { AppIcon::Expanded } else { AppIcon::Collapsed })
                        .xsmall()
                        .mt(rems(0.2))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .text_size(rems(0.8667))
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(label)))
                        .child(div().truncate().text_xs().text_color(theme.muted_foreground).child(SharedString::from(sub))),
                )
                .into_any_element(),
            Item::Run { index, nested } => self.render_run(index, nested, cx),
            Item::More { group, hidden } => div()
                .id(("more", group.0 as u64))
                .pl(rems(2.1333))
                .py_1()
                .text_xs()
                .text_color(theme.link)
                .cursor_pointer()
                .hover(|s| s.underline())
                .on_click(cx.listener(move |this, _, _, cx| this.show_more(group, cx)))
                .child(SharedString::from(format!("Show {} more runs", jnana_db::fmt::count(hidden as u64))))
                .into_any_element(),
            Item::Change { older, newer, text } => h_flex()
                .px_3()
                .py_1()
                .gap_2()
                .text_xs()
                .text_color(theme.warning)
                .child(div().flex_1().h(gpui_kit::px(1.)).bg(theme.warning.opacity(0.5)))
                .child(div().flex_none().child(SharedString::from(text)))
                .child(
                    Button::new(("compare-change", newer.0 as u64))
                        .link()
                        .xsmall()
                        .label("Compare")
                        .on_click(cx.listener(move |this, _, window, cx| this.compare(older, newer, window, cx))),
                )
                .child(div().flex_1().h(gpui_kit::px(1.)).bg(theme.warning.opacity(0.5)))
                .into_any_element(),
            Item::Imported(label) => h_flex()
                .px_3()
                .py_1p5()
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .border_t_1()
                .border_color(theme.border)
                .child(source_icon(SourceKind::Imported).xsmall())
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(label)))
                .child(
                    Button::new("imported-open")
                        .link()
                        .xsmall()
                        .label("Open in new query tab")
                        .on_click(cx.listener(|this, _, _, cx| this.open_in_query_tab(cx))),
                )
                .into_any_element(),
            Item::Marker(label) => h_flex()
                .px_3()
                .py_1p5()
                .gap_1p5()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(Icon::new(AppIcon::Info).xsmall())
                .child(SharedString::from(label))
                .into_any_element(),
        }
    }

    fn render_run(&self, index: usize, nested: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let run = &self.runs[index];
        let id = run.id;
        let now = Local::now();
        let (a, b) = match &self.view {
            View::Compare(c) => (Some(c.a.id), Some(c.b.id)),
            _ => (None, None),
        };
        let selected = self.selected == Some(id) || a == Some(id);
        let badge = if a == Some(id) {
            Some("A")
        } else if b == Some(id) {
            Some("B")
        } else {
            None
        };
        let rows_text = text::run_rows_text(run, self.cells.get(&run.id));
        let muted_rows = matches!(run.result, ResultState::TooLarge | ResultState::Off);
        h_flex()
            .id(("run", id.0 as u64))
            .w_full()
            .h(rems(2.))
            .flex_none()
            .pr_3()
            .pl(if nested { rems(2.1333) } else { rems(0.8) })
            .gap_2()
            .text_size(rems(0.8667))
            .cursor_pointer()
            .when(selected, |this| this.bg(theme.list_active))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, window, cx| this.click_run(id, window, cx)))
            .child(
                Icon::new(if run.ok { AppIcon::Success } else { AppIcon::Error })
                    .small()
                    .flex_none()
                    .text_color(if run.ok { theme.success } else { theme.danger }),
            )
            .child(div().flex_none().w(rems(4.2)).truncate().text_color(theme.muted_foreground).child(SharedString::from(text::day_label(run.at, now))))
            .child(
                div()
                    .flex_none()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(SharedString::from(text::time_label(run.at))),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(source_icon(run.source.kind()).xsmall().flex_none().text_color(theme.muted_foreground))
                    .child(div().flex_none().max_w(rems(10.)).truncate().child(SharedString::from(run.source.label())))
                    // The name this run had, when it is not the query's name now.
                    .children(text::run_name_note(run, self.summary.as_ref().and_then(|s| s.name.as_deref())).map(|note| {
                        div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(SharedString::from(note))
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .when(!run.ok, |d| d.text_color(theme.danger))
                    .when(muted_rows, |d| d.text_color(theme.muted_foreground))
                    .child(SharedString::from(rows_text)),
            )
            .child(
                div()
                    .flex_none()
                    .w(rems(4.))
                    .text_right()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(text::elapsed_label(run))),
            )
            .when_some(badge, |this, badge| {
                this.child(
                    div()
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(badge),
                )
            })
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // The result pane
    // -----------------------------------------------------------------------

    fn render_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.view {
            View::Empty => div().into_any_element(),
            View::Single(view) => self.render_single(view, cx),
            View::Compare(view) => self.render_compare(view, window, cx),
        };
        v_flex().flex_1().min_w_0().h_full().child(content)
    }

    fn out_bar(&self, left: AnyElement, right: Vec<AnyElement>, cx: &App) -> AnyElement {
        let theme = cx.theme();
        h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.4))
            .pl_3()
            .pr_1p5()
            .gap_2()
            .justify_between()
            .text_size(rems(SMALL))
            .border_b_1()
            .border_color(theme.border)
            .child(left)
            .child(h_flex().gap_1().items_center().children(right))
            .into_any_element()
    }

    fn compare_with_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("compare-with")
            .ghost()
            .small()
            .icon(AppIcon::GroupSort)
            .label("Compare with…")
            .selected(self.picking.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.start_picking(cx)))
            .into_any_element()
    }

    fn copy_button(&self, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let copied = self.copied == Some("Copied");
        Button::new("copy-result")
            .ghost()
            .small()
            .icon(if copied { AppIcon::Copied } else { AppIcon::Copy })
            .label(if copied { "Copied" } else { label })
            .tooltip_with_action(label, &CopyResults, Some(HISTORY_CONTEXT))
            .on_click(cx.listener(|this, _, _, cx| this.copy_result(cx)))
            .into_any_element()
    }

    fn render_single(&self, view: &SingleView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(run) = self.run(view.run).cloned() else { return div().into_any_element() };
        let now = Local::now();
        let when = format!("{} {}", text::day_label(run.at, now), text::time_label(run.at));
        let left = h_flex()
            .gap_1p5()
            .min_w_0()
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(when)))
            .child(div().flex_none().text_color(theme.muted_foreground).child("from"))
            .child(source_icon(run.source.kind()).xsmall().flex_none().text_color(theme.muted_foreground))
            .child(div().truncate().child(SharedString::from(source_where(&run.source))))
            .into_any_element();
        let rows = if run.ok { text::run_rows_text(&run, self.cells.get(&run.id)).replace(" · not kept", "") } else { "failed".into() };
        let mut right = vec![
            div().font_family(theme.mono_font_family.clone()).text_xs().text_color(theme.muted_foreground).child(SharedString::from(rows)).into_any_element(),
            hairline(cx),
            div()
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(text::elapsed_label(&run)))
                .into_any_element(),
            hairline(cx),
            self.compare_with_button(cx),
        ];
        let body = match (run.ok, run.result, &view.table) {
            (false, ..) => {
                right.push(self.copy_button("Copy error", cx));
                self.render_error(&run, cx)
            }
            (true, ResultState::Kept(_), Some(table)) => {
                right.push(self.copy_button("Copy", cx));
                let entity = cx.entity().downgrade();
                right.push(
                    Button::new("export")
                        .ghost()
                        .small()
                        .icon(AppIcon::Export)
                        .label("Export…")
                        .disabled(self.exporting)
                        .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
                            for format in ExportFormat::ALL {
                                let entity = entity.clone();
                                menu = menu.item(PopupMenuItem::new(format.menu_label()).on_click(move |_, window, cx| {
                                    _ = entity.update(cx, |this, cx| this.export(format, window, cx));
                                }));
                            }
                            menu
                        })
                        .into_any_element(),
                );
                self.render_grid(&run, table, cx)
            }
            (true, ResultState::Kept(_), None) if !view.missing => div().flex_1().into_any_element(),
            _ => self.render_record(&run, view.missing, cx),
        };
        v_flex().size_full().child(self.out_bar(left, right, cx)).child(body).into_any_element()
    }

    fn render_grid(&self, run: &RunRecord, table: &gpui_kit::Entity<gpui_kit::component::table::TableState<jnana_query::ResultsGrid>>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let n = table.read(cx).delegate().row_count() as u64;
        let group = self.items.iter().find_map(|i| match i {
            Item::Group { id, label, .. } if self.group_of(run.id) == Some(*id) => Some(label.clone()),
            _ => None,
        });
        let note = match group {
            Some(label) => format!("{label} · stored once"),
            None if self.is_first_result(run.id) => "First result of this query · kept".to_string(),
            None => format!("Kept result · {}", text::rows_label(n)),
        };
        let previous = self.previous_result(run.id);
        let id = run.id;
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .justify_between()
                    .text_size(rems(SMALL))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(Icon::new(AppIcon::ResultHistory).xsmall().text_color(theme.success))
                            .child(div().truncate().child(SharedString::from(note))),
                    )
                    .when_some(previous, |this, prev| {
                        this.child(
                            Button::new("compare-previous")
                                .link()
                                .xsmall()
                                .label("Compare with the previous result")
                                .on_click(cx.listener(move |this, _, window, cx| this.compare(prev, id, window, cx))),
                        )
                    }),
            )
            .child(
                // The query tab's grid keys: ⌘C copies the cell, ⌘⇧C the row.
                div()
                    .flex_1()
                    .min_h_0()
                    .key_context(RESULTS_CONTEXT)
                    .on_action(cx.listener(|this, _: &CopyCell, _, cx| this.copy_cell(false, cx)))
                    .on_action(cx.listener(|this, _: &CopyRow, _, cx| this.copy_cell(true, cx)))
                    .child(
                        DataTable::new(table).small().stripe(true).bordered(false).accessibility_label("Kept result, read-only"),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .justify_between()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .border_t_1()
                    .border_color(theme.border)
                    .child(SharedString::from(format!("{} · kept result, read-only", text::rows_label(n))))
                    .child("read-only"),
            )
            .into_any_element()
    }

    fn render_error(&self, run: &RunRecord, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        // The error as the server sent it (runs from before phase 7: the
        // summary, which is its first line).
        let full = run.error.as_ref().map(|e| e.text.clone()).unwrap_or_else(|| run.summary.clone());
        let headline = text::error_headline(&full);
        let code = run.error.as_ref().and_then(|e| e.code.clone().or_else(|| e.sqlstate.clone()));
        let mut facts = Vec::new();
        if let Some(e) = &run.error {
            if let Some(state) = &e.sqlstate {
                facts.push(("SQLSTATE", state.clone(), true));
            }
            match (e.line, e.column) {
                (Some(l), Some(c)) => facts.push(("Position", format!("line {l}, column {c}"), true)),
                (Some(l), None) => facts.push(("Position", format!("line {l}"), true)),
                _ => {}
            }
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .p_4()
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.danger.opacity(0.4))
                    .bg(theme.danger.opacity(0.08))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(AppIcon::Error).small().text_color(theme.danger))
                            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(headline)))
                            .when_some(code, |this, code| {
                                this.child(
                                    div()
                                        .flex_none()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(theme.danger.opacity(0.13))
                                        .text_color(theme.danger)
                                        .font_family(theme.mono_font_family.clone())
                                        .text_xs()
                                        .child(SharedString::from(code)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .whitespace_normal()
                            .children(full.lines().map(|line| div().min_h(rems(1.)).child(SharedString::from(line.to_string())))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Errors keep the run record and the server’s message verbatim. No rows are kept."),
            )
            .child(self.render_facts(run, facts, cx))
            .into_any_element()
    }

    fn render_record(&self, run: &RunRecord, missing: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let name = self.connection_name(cx);
        let limits = self.history.as_ref().map(|h| h.limits());
        let (icon, title, body): (Icon, String, String) = match run.result {
            ResultState::NotRead => (
                Icon::new(AppIcon::Write),
                "Run record only".into(),
                "This statement writes, so its result history keeps when and where it ran, how long it took and what the server reported. Rows are never kept for writes, DDL or session statements such as SET.".into(),
            ),
            ResultState::TooLarge => {
                let rows = limits.map(|l| l.max_result_rows).unwrap_or(100);
                (
                    Icon::new(AppIcon::Maximize),
                    "Result too large to keep".into(),
                    format!(
                        "{} is over the {rows}-row limit, so this run keeps its record only. Results are kept up to {rows} rows and 1 MB; Preferences › History sets both.",
                        run.rows.map(text::rows_label).unwrap_or_else(|| "This result".into())
                    ),
                )
            }
            ResultState::Off => (
                Icon::new(AppIcon::ResultsOff),
                format!("Results aren’t kept for {name}"),
                "Keep results is off for this connection. It is on by default for every connection, Production included. Runs still keep their record: when, where, how long and how many rows. Results kept before then stay until they are pruned.".into(),
            ),
            state => (
                Icon::new(AppIcon::Info),
                if missing { "Result no longer kept".into() } else { state.label().unwrap_or("No result kept").to_string() },
                "The run’s record is kept: when, where, how long and how many rows.".into(),
            ),
        };
        let buttons: Vec<AnyElement> = match run.result {
            ResultState::TooLarge => vec![
                Button::new("record-open")
                    .outline()
                    .small()
                    .label("Open in new query tab")
                    .on_click(cx.listener(|this, _, _, cx| this.open_in_query_tab(cx)))
                    .into_any_element(),
                Button::new("record-limits")
                    .ghost()
                    .small()
                    .label("Change limits…")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenPreferences), cx))
                    .into_any_element(),
            ],
            ResultState::Off => vec![
                Button::new("record-prefs")
                    .outline()
                    .small()
                    .label("Open Preferences › History")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenPreferences), cx))
                    .into_any_element(),
            ],
            _ => Vec::new(),
        };
        let mut extra = Vec::new();
        if run.result == ResultState::NotRead && run.ok {
            extra.push(("Server reported", run.command.clone().unwrap_or_else(|| run.summary.clone()), true));
            if let Some(class) = run.class {
                extra.push(("Kind", format!("{class:?}, as classified by the safety check"), false));
            }
        } else if let Some(n) = run.rows {
            extra.push(("Rows", jnana_db::fmt::count(n), true));
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .px_6()
            .pt_6()
            .max_w(rems(42.67))
            .child(
                h_flex()
                    .gap_2p5()
                    .child(icon.small().text_color(theme.muted_foreground))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title))),
            )
            .child(div().text_sm().text_color(theme.muted_foreground).child(SharedString::from(body)))
            .when(!buttons.is_empty(), |this| this.child(h_flex().gap_2().children(buttons)))
            .child(self.render_facts(run, extra, cx))
            .into_any_element()
    }

    fn render_facts(&self, run: &RunRecord, extra: Vec<(&'static str, String, bool)>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let now = Local::now();
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(self.connection).cloned();
        let connection = match &profile {
            Some(p) => {
                let env = p.environment.map(|e| format!(" ({})", e.label())).unwrap_or_default();
                format!("{}{env} · {}", p.display_name(), p.engine.label())
            }
            None => self.connection_name(cx),
        };
        let mut facts: Vec<(&'static str, String, bool)> = vec![
            ("Ran", format!("{}, {}", text::day_label(run.at, now), text::time_label(run.at)), false),
            ("From", source_where(&run.source), false),
            ("Connection", connection, false),
            ("Elapsed", text::elapsed_label(run), true),
        ];
        facts.extend(extra);
        v_flex()
            .mt_2()
            .border_t_1()
            .border_color(theme.border)
            .children(facts.into_iter().map(|(k, v, mono)| {
                h_flex()
                    .py_1p5()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_size(rems(0.8667))
                    .child(div().w(rems(8.)).flex_none().text_color(theme.muted_foreground).child(k))
                    .child(
                        div()
                            .min_w_0()
                            .when(mono, |d| d.font_family(theme.mono_font_family.clone()).text_xs())
                            .child(SharedString::from(v)),
                    )
            }))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Compare
    // -----------------------------------------------------------------------

    fn render_compare(&self, view: &CompareView, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let now = Local::now();
        let badge = |label: &'static str| {
            div()
                .flex_none()
                .px_1()
                .rounded_sm()
                .bg(theme.primary)
                .text_color(theme.primary_foreground)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        };
        let left = h_flex()
            .gap_1p5()
            .min_w_0()
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child("Compare"))
            .when_some(view.shape, |this, shape| {
                this.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(shape.label()),
                )
            })
            .child(badge("A"))
            .child(div().truncate().child(SharedString::from(text::when_of(&view.a, now))))
            .child(badge("B"))
            .child(div().truncate().child(SharedString::from(text::when_of(&view.b, now))))
            .into_any_element();
        let right = vec![
            self.copy_button("Copy", cx),
            Button::new("close-compare")
                .ghost()
                .small()
                .icon(AppIcon::Close)
                .label("Close compare")
                .tooltip_with_action("Close compare", &Dismiss, Some(HISTORY_CONTEXT))
                .on_click(cx.listener(|this, _, window, cx| this.close_compare(window, cx)))
                .into_any_element(),
        ];
        let body = match &view.body {
            CompareBody::Loading => div().flex_1().into_any_element(),
            CompareBody::Cell { cell, trend } => self.render_cell(view, cell, trend, cx),
            CompareBody::Row { row, show_same } => self.render_row(row, *show_same, cx),
            CompareBody::Table(t) => self.render_table(t, window, cx),
            CompareBody::Message(lines) => self.render_message(lines, cx),
        };
        v_flex().size_full().child(self.out_bar(left, right, cx)).child(body).into_any_element()
    }

    fn value_box(label: &'static str, value: String, note: Option<String>, color: Option<Hsla>, cx: &App) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(div().text_xs().text_color(theme.muted_foreground).child(label))
            .child(
                div()
                    .truncate()
                    .text_size(rems(1.6))
                    .font_family(theme.mono_font_family.clone())
                    .when_some(color, |d, c| d.text_color(c))
                    .child(SharedString::from(value)),
            )
            .when_some(note, |this, note| this.child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(note))))
            .into_any_element()
    }

    fn render_cell(&self, view: &CompareView, cell: &crate::compare::CellCompare, trend: &[crate::compare::TrendPoint], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let show = |v: &Option<String>| v.as_deref().map(jnana_db::history::pretty_number).unwrap_or_else(|| "NULL".into());
        let change = cell.change.clone().unwrap_or_else(|| "No change".into());
        let change_color = match cell.change.as_deref() {
            Some(c) if c.starts_with('+') => Some(theme.success),
            Some(c) if c.starts_with('−') => Some(theme.danger),
            _ => None,
        };
        let now = Local::now();
        let (aid, bid) = (view.a.id, view.b.id);
        let points: Vec<(String, f64, bool)> = trend
            .iter()
            .map(|p| (format!("{} {}", text::day_label(p.at, now), p.at.format("%H:%M:%S")), p.value, p.run == aid || p.run == bid))
            .collect();
        let first = trend.first().map(|p| text::day_label(p.at, now));
        let last = trend.last().map(|p| text::day_label(p.at, now));
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .p_4()
            .child(
                h_flex()
                    .gap_3()
                    .child(Self::value_box("A", show(&cell.a), None, None, cx))
                    .child(Self::value_box("B", show(&cell.b), None, None, cx))
                    .child(Self::value_box("Change", change, cell.percent.clone(), change_color, cx)),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(cell.type_note.clone())))
            .when(points.len() >= 2, |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(SharedString::from(format!("{} across {} kept runs", cell.column, points.len()))),
                                )
                                .child(div().text_xs().text_color(theme.muted_foreground).child("One dot per run · hover a dot for its run")),
                        )
                        .child(
                            div().h(rems(10.)).child(
                                LineChart::new(points)
                                    .x(|p: &(String, f64, bool)| p.0.clone())
                                    .y(|p: &(String, f64, bool)| p.1)
                                    .linear()
                                    .dot()
                                    .x_axis(false)
                                    .stroke(theme.primary),
                            ),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(first.unwrap_or_default()))
                                .child(SharedString::from(last.unwrap_or_default())),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_row(&self, row: &crate::compare::RowCompare, show_same: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let summary = format!(
            "{} fields changed · {} column added · {} column removed · {} unchanged",
            row.changed, row.added, row.removed, row.same
        );
        let header = |a: &'static str, b: &'static str, c: &'static str, d: &'static str| {
            h_flex()
                .px_3()
                .py_1()
                .gap_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .border_b_1()
                .border_color(theme.border)
                .child(div().w(rems(10.)).flex_none().child(a))
                .child(div().w(rems(15.)).flex_none().child(b))
                .child(div().w(rems(15.)).flex_none().child(c))
                .child(div().flex_1().child(d))
        };
        let fields = row.fields.iter().filter(|f| show_same || f.state != FieldState::Same).map(|f| {
            let (tint, color) = match f.state {
                FieldState::Same => (None, theme.muted_foreground),
                FieldState::Changed => (Some(theme.warning.opacity(0.16)), theme.warning),
                FieldState::Added => (Some(theme.success.opacity(0.13)), theme.success),
                FieldState::Removed => (Some(theme.danger.opacity(0.13)), theme.danger),
            };
            let value = |v: &Option<String>, present: bool, which: &'static str| {
                let d = div().w(rems(15.)).flex_none().truncate();
                if !present {
                    d.italic().text_color(theme.muted_foreground).child(SharedString::from(format!("not in {which}")))
                } else {
                    d.font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(SharedString::from(v.clone().unwrap_or_else(|| "NULL".into())))
                }
            };
            h_flex()
                .px_3()
                .min_h(rems(2.6667))
                .gap_3()
                .border_b_1()
                .border_color(theme.border)
                .when_some(tint, |d, t| d.bg(t))
                .child(
                    v_flex()
                        .w(rems(10.))
                        .flex_none()
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(f.column.clone())))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(f.type_name.clone()))),
                )
                .child(value(&f.a, f.in_a, "A").when(f.state == FieldState::Changed, |d| d.text_color(theme.muted_foreground)))
                .child(value(&f.b, f.in_b, "B").when(f.state == FieldState::Changed, |d| d.font_weight(FontWeight::MEDIUM)))
                .child(div().flex_1().min_w_0().text_xs().font_weight(FontWeight::MEDIUM).text_color(color).child(SharedString::from(f.change.clone())))
                .into_any_element()
        });
        let fold = row.unchanged_note().map(|note| {
            let label = if show_same { format!("Hide {} unchanged fields", row.same) } else { note };
            h_flex()
                .id("fold-unchanged")
                .px_3()
                .py_1p5()
                .gap_1p5()
                .text_xs()
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.toggle_show_same(cx)))
                .child(Icon::new(if show_same { AppIcon::Expanded } else { AppIcon::Collapsed }).xsmall())
                .child(SharedString::from(label))
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1p5()
                    .justify_between()
                    .text_size(rems(SMALL))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(SharedString::from(summary))
                    .child(
                        Checkbox::new("show-unchanged")
                            .label("Show unchanged fields")
                            .checked(show_same)
                            .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_show_same(cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("row-fields")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(header("Column", "A", "B", "Change"))
                    .children(fields)
                    .children(fold),
            )
            .into_any_element()
    }

    fn render_table(&self, t: &TableCompare, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let swatch = |tint: Hsla, edge: Hsla| div().size(rems(0.6667)).rounded_sm().bg(tint).border_1().border_color(edge);
        let part = |n: usize, word: &'static str, tint: Hsla, edge: Hsla, muted: bool| {
            h_flex()
                .gap_1()
                .when(muted, |d| d.text_color(theme.muted_foreground))
                .child(swatch(tint, edge))
                .child(SharedString::from(format!("{} {word}", jnana_db::fmt::count(n as u64))))
        };
        let side_by_side = self.side_by_side;
        let only = t.only_changes;
        let summary = h_flex()
            .flex_none()
            .px_3()
            .py_1p5()
            .gap_3()
            .justify_between()
            .text_size(rems(SMALL))
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_3()
                    .child(part(t.diff.added, "added", theme.success.opacity(0.13), theme.success, false))
                    .child(part(t.diff.removed, "removed", theme.danger.opacity(0.13), theme.danger, false))
                    .child(part(t.diff.changed, "changed", theme.warning.opacity(0.16), theme.warning, false))
                    .child(part(t.diff.unchanged, "unchanged", theme.background, theme.border, true))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(t.diff.alignment.clone()))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Checkbox::new("only-changes")
                            .label("Only changes")
                            .checked(only)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| this.set_only_changes(*checked, cx))),
                    )
                    .child(
                        Button::new("side-by-side")
                            .ghost()
                            .xsmall()
                            .icon(AppIcon::DockRight)
                            .label("Side by side")
                            .selected(side_by_side)
                            .on_click(cx.listener(move |this, _, window, cx| this.set_side_by_side(!side_by_side, window, cx))),
                    ),
            );
        let grids = match (&t.side, side_by_side) {
            (Some((a, b)), true) => {
                let now = Local::now();
                let View::Compare(view) = &self.view else { return div().into_any_element() };
                let titled = |label: &'static str, when: String, table: AnyElement| {
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .px_3()
                                .py_1()
                                .gap_1p5()
                                .text_xs()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(div().px_1().rounded_sm().bg(theme.primary).text_color(theme.primary_foreground).child(label))
                                .child(div().truncate().child(SharedString::from(when))),
                        )
                        .child(div().flex_1().min_h_0().child(table))
                };
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        titled("A", text::when_of(&view.a, now), DataTable::new(a).small().bordered(false).accessibility_label("Run A").into_any_element())
                            .border_r_1()
                            .border_color(theme.border),
                    )
                    .child(titled("B", text::when_of(&view.b, now), DataTable::new(b).small().bordered(false).accessibility_label("Run B").into_any_element()))
                    .into_any_element()
            }
            _ => div()
                .flex_1()
                .min_h_0()
                .child(DataTable::new(&t.grid).small().stripe(false).bordered(false).accessibility_label("Result diff"))
                .into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(summary)
            .child(grids)
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .justify_between()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .border_t_1()
                    .border_color(theme.border)
                    .child("Shown in B’s column order · changed cells: B’s value, “was” A’s")
                    .child("read-only"),
            )
            .into_any_element()
    }

    fn render_message(&self, lines: &[crate::compare::MessageLine], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .p_4()
            .child(
                v_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_3()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().w(rems(8.)).flex_none())
                            .child(div().flex_1().child("A"))
                            .child(div().flex_1().child("B"))
                            .child(div().w(rems(8.)).flex_none().child("Change")),
                    )
                    .children(lines.iter().map(|l| {
                        let color = match l.change.as_deref() {
                            Some("now fails") => theme.danger,
                            Some("now succeeds") => theme.success,
                            _ => theme.warning,
                        };
                        h_flex()
                            .px_3()
                            .py_1p5()
                            .gap_3()
                            .items_start()
                            .text_size(rems(0.8667))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().w(rems(8.)).flex_none().text_color(theme.muted_foreground).child(l.label))
                            .child(div().flex_1().min_w_0().child(SharedString::from(l.a.clone())))
                            .child(div().flex_1().min_w_0().child(SharedString::from(l.b.clone())))
                            .child(
                                div()
                                    .w(rems(8.))
                                    .flex_none()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color)
                                    .child(SharedString::from(l.change.clone().unwrap_or_default())),
                            )
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Writes, DDL and calls keep only their run record, so two runs are compared by what the server reported."),
            )
            .into_any_element()
    }
}
