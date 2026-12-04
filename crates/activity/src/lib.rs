//! The Activity view: every statement Jnana sent to a server, by you or by
//! Jnana itself, newest first. Reads the shared [`jnana_db::ActivityLog`] and
//! refreshes when [`Connections`] reports new activity.

use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    FontWeight,
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Window,
    div, prelude::FluentBuilder as _,
};
use jnana_connections::{Connections, ConnectionsEvent};
use jnana_db::{ActivityEntry, Origin};
use jnana_ui::actions::{CopyCell, CopyRow, RESULTS_CONTEXT};
use jnana_ui::{AppIcon, AppPrefs};

/// Characters of a statement shown in its single-line cell.
const STATEMENT_CHARS: usize = 400;

pub struct ActivityView {
    table: Entity<TableState<ActivityGrid>>,
    _subscriptions: Vec<Subscription>,
}

impl ActivityView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = ActivityGrid { entries: Vec::new() };
        let table = cx.new(|cx| {
            TableState::new(grid, window, cx)
                .cell_selectable(true)
                .row_selectable(true)
                .row_header(false)
                .col_movable(false)
                .sortable(false)
        });
        let connections = Connections::global(cx);
        let mut subscriptions = vec![cx.subscribe(&connections, |this, _, event, cx| {
            if matches!(event, ConnectionsEvent::ActivityChanged) {
                this.reload(cx);
            }
        })];
        subscriptions.push(cx.observe_global::<AppPrefs>(|this, cx| this.reload(cx)));
        let mut view = Self { table, _subscriptions: subscriptions };
        view.reload(cx);
        view
    }

    /// Number of entries shown.
    pub fn count(&self, cx: &App) -> usize {
        self.table.read(cx).delegate().entries.len()
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let show_internal = AppPrefs::global(cx).is_show_internal();
        let log = Connections::global(cx).read(cx).activity().clone();
        let mut entries = log.read(0, usize::MAX).entries;
        if !show_internal {
            entries.retain(|e| e.origin == Origin::User);
        }
        entries.reverse();
        self.table.update(cx, |table, cx| {
            table.delegate_mut().entries = entries;
            cx.notify();
        });
        cx.notify();
    }

    fn selected_row(&self, cx: &App) -> Option<usize> {
        let table = self.table.read(cx);
        table.selected_cell().map(|(r, _)| r).or(table.selected_row())
    }

    fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let table = self.table.read(cx);
        let text = match table.selected_cell() {
            Some((r, c)) => table.delegate().copy_text(r, c),
            None => match table.selected_row() {
                Some(r) => table.delegate().copy_text(r, STATEMENT_COL),
                None => return,
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn copy_row(&mut self, _: &CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.selected_row(cx) else { return };
        let grid = self.table.read(cx).delegate();
        let text = (0..COLUMNS.len()).map(|c| grid.copy_text(r, c)).collect::<Vec<_>>().join("\t");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl Focusable for ActivityView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.table.focus_handle(cx)
    }
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.count(cx) == 0;
        div()
            .id("activity")
            .key_context(RESULTS_CONTEXT)
            .on_action(cx.listener(Self::copy_cell))
            .on_action(cx.listener(Self::copy_row))
            .size_full()
            .map(|this| {
                if empty {
                    this.child(
                        h_flex()
                            .size_full()
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Statements you and Jnana send to a server appear here."),
                    )
                } else {
                    this.child(
                        DataTable::new(&self.table)
                            .small()
                            .stripe(true)
                            .bordered(false)
                            .accessibility_label("Activity"),
                    )
                }
            })
    }
}

const STATEMENT_COL: usize = 3;
/// Title, key and width in rem of each column.
const COLUMNS: [(&str, &str, f32); 6] = [
    ("Time", "time", 6.),
    ("Origin", "origin", 4.5),
    ("Connection", "connection", 8.),
    ("Statement", "statement", 28.),
    ("Duration", "duration", 6.),
    ("Result", "result", 14.),
];

struct ActivityGrid {
    entries: Vec<ActivityEntry>,
}

fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::User => "You",
        Origin::Internal => "Jnana",
    }
}

/// A statement on one line: line breaks and runs of spaces become one space.
fn one_line(sql: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(sql.len().min(max_chars + 1));
    let mut last_space = false;
    for c in sql.chars() {
        if out.chars().count() >= max_chars {
            out.push('…');
            break;
        }
        if c.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

impl ActivityGrid {
    fn result_text(entry: &ActivityEntry) -> String {
        match &entry.status {
            Ok(s) => s.clone(),
            Err(e) => e.lines().next().unwrap_or("").to_string(),
        }
    }

    /// The full text of a cell for copying (the whole statement, the whole error).
    fn copy_text(&self, row: usize, col: usize) -> String {
        let Some(e) = self.entries.get(row) else { return String::new() };
        match col {
            0 => e.at.format("%H:%M:%S%.3f").to_string(),
            1 => origin_label(e.origin).to_string(),
            2 => e.connection.clone(),
            3 => e.sql.clone(),
            4 => jnana_db::fmt::duration(e.elapsed),
            _ => match &e.status {
                Ok(s) | Err(s) => s.clone(),
            },
        }
    }
}

impl TableDelegate for ActivityGrid {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.entries.len()
    }

    fn column(&self, col_ix: usize, cx: &App) -> Column {
        let (name, key, width) = COLUMNS[col_ix];
        let rem: Pixels = cx.theme().font_size;
        Column::new(key, name)
            .width(rem * width)
            .movable(false)
            .when(col_ix == 4, |c| c.text_right())
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
            .w_full()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .when(col_ix == 4, |this| this.text_right())
            .child(COLUMNS[col_ix].0)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let theme = cx.theme();
        let Some(e) = self.entries.get(row_ix) else { return div().into_any_element() };
        let mono = theme.mono_font_family.clone();
        match col_ix {
            0 => div()
                .text_xs()
                .font_family(mono)
                .text_color(theme.muted_foreground)
                .child(SharedString::from(e.at.format("%H:%M:%S").to_string()))
                .into_any_element(),
            1 => {
                let user = e.origin == Origin::User;
                div()
                    .px_1()
                    .text_xs()
                    .rounded(theme.radius / 2.)
                    .border_1()
                    .border_color(theme.border)
                    .when(user, |this| this.bg(theme.muted).text_color(theme.foreground))
                    .when(!user, |this| this.text_color(theme.muted_foreground))
                    .child(origin_label(e.origin))
                    .into_any_element()
            }
            2 => div()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(e.connection.clone()))
                .into_any_element(),
            3 => div()
                .w_full()
                .truncate()
                .font_family(mono)
                .child(SharedString::from(one_line(&e.sql, STATEMENT_CHARS)))
                .into_any_element(),
            4 => div()
                .w_full()
                .text_right()
                .font_family(mono)
                .child(SharedString::from(jnana_db::fmt::duration(e.elapsed)))
                .into_any_element(),
            // A failure is marked by the error icon as well as its colour.
            _ if e.status.is_err() => h_flex()
                .w_full()
                .gap_1()
                .text_color(theme.danger)
                .child(Icon::new(AppIcon::Error).xsmall().flex_none())
                .child(div().min_w_0().truncate().child(SharedString::from(Self::result_text(e))))
                .into_any_element(),
            _ => div()
                .w_full()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(Self::result_text(e)))
                .into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let e = self.entries.get(row_ix)?;
        Some(match col_ix {
            3 => one_line(&e.sql, STATEMENT_CHARS).into(),
            5 if e.status.is_err() => format!("Failed: {}", Self::result_text(e)).into(),
            5 => Self::result_text(e).into(),
            c => self.copy_text(row_ix, c).into(),
        })
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.copy_text(row_ix, col_ix)
    }
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn statements_fold_to_one_line() {
        assert_eq!(one_line("SELECT *\n  FROM t\n", 100), "SELECT * FROM t");
        assert_eq!(one_line("  SELECT 1", 100), "SELECT 1");
        assert_eq!(one_line("abcdef", 3), "abc…");
    }
}
