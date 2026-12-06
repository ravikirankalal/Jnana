//! The Statements dialog (⌘E): the file's statements, in the frame of Query
//! history (⌘Y). Each is a query row (phase 12, board Elsewhere): its name,
//! the SQL under it, the line on the right, and ⋯ for Rename query…; a
//! statement without a name shows its SQL first. The filter matches names
//! and SQL. The cursor's statement is preselected; Enter runs the selected
//! one, ⌥Enter moves the cursor to it, Esc closes. In a table tab the first
//! row is the table query (⌘0).

use std::cell::Cell;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, StyledText,
    Styled as _, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use jnana_ui::actions::{QUERY_CONTEXT, RunTableQuery};
use jnana_ui::{AppIcon, Shortcut};

use super::QueryTab;
use crate::statements::{compact_sql, matches_search};

/// The dialog's width: the mockup's 800 px on the 15 px base.
const WIDTH_REMS: f32 = 53.333;

/// One row of the dialog.
#[derive(Clone)]
enum Entry {
    /// A table tab's table query (⌘0).
    TableQuery,
    /// Statement `ix` (0-based) of the file.
    Statement { ix: usize, line: usize, start: usize, name: Option<SharedString>, sql: SharedString, kind: crate::StatementKind },
}

pub(super) struct StatementsView {
    tab: WeakEntity<QueryTab>,
    /// Focus to give back when the dialog closes without moving the cursor.
    editor_focus: FocusHandle,
    search: Entity<InputState>,
    all: Vec<Entry>,
    shown: Vec<Entry>,
    /// Statement texts, for the search.
    text: String,
    selected: usize,
    engine: Option<jnana_db::Engine>,
    _subscription: Subscription,
}

impl QueryTab {
    /// Opens the Statements dialog (⌘E) over the window.
    pub fn open_statements(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        let text = self.editor.read(cx).value().to_string();
        let mut all = Vec::new();
        if self.table.is_some() {
            all.push(Entry::TableQuery);
        }
        for (ix, statement) in self.statements.iter().enumerate() {
            all.push(Entry::Statement {
                ix,
                line: statement.first_line() + 1,
                start: statement.range().start,
                name: statement.name().map(|n| SharedString::from(n.to_string())),
                sql: SharedString::from(compact_sql(&text, statement)),
                kind: statement.kind(),
            });
        }
        let preselect = self
            .cursor_statement
            .and_then(|current| all.iter().position(|e| matches!(e, Entry::Statement { ix, .. } if *ix == current)))
            .unwrap_or(0);
        let tab = cx.entity().downgrade();
        let editor_focus = self.editor.focus_handle(cx);
        let engine = self.engine(cx);
        let view = cx.new(|cx| StatementsView::new(tab, editor_focus, text, all, preselect, engine, window, cx));
        let width = rems(WIDTH_REMS).to_pixels(window.rem_size());
        let first = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                view.read(cx).search.focus_handle(cx).focus(window, cx);
            }
            dialog.w(width).centered().title("Statements").child(view.clone())
        });
    }

    /// Puts the cursor at the start of the statement beginning at byte
    /// `start` and gives the editor the keyboard.
    fn go_to_statement(&mut self, start: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        let start = start.min(text.len());
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let line = text[..line_start].matches('\n').count();
        let character = text[line_start..start].encode_utf16().count();
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(lsp_types::Position::new(line as u32, character as u32), window, cx);
        });
        cx.notify();
    }
}

impl StatementsView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        tab: WeakEntity<QueryTab>,
        editor_focus: FocusHandle,
        text: String,
        all: Vec<Entry>,
        selected: usize,
        engine: Option<jnana_db::Engine>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by name or SQL"));
        let subscription = cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter(cx);
            }
        });
        let shown = all.clone();
        Self { tab, editor_focus, search, all, shown, text, selected, engine, _subscription: subscription }
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        let tab = self.tab.upgrade();
        self.shown = self
            .all
            .iter()
            .filter(|entry| match entry {
                Entry::TableQuery => {
                    let q = query.trim().to_lowercase();
                    q.is_empty() || "table query".contains(&q) || "0" == q
                }
                Entry::Statement { ix, .. } => tab
                    .as_ref()
                    .and_then(|tab| tab.read(cx).statements.get(*ix).cloned())
                    .is_some_and(|s| matches_search(&self.text, &s, ix + 1, &query)),
            })
            .cloned()
            .collect();
        self.selected = 0;
        cx.notify();
    }

    /// Enter: runs the selected row's statement (or the table query).
    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.shown.get(self.selected).cloned() else { return };
        window.close_dialog(cx);
        self.editor_focus.focus(window, cx);
        _ = self.tab.update(cx, |tab, cx| match entry {
            Entry::TableQuery => tab.run_table_query(window, cx),
            Entry::Statement { ix, .. } => tab.run_statement_number(ix + 1, window, cx),
        });
    }

    /// ⌥Enter: moves the editor's cursor to the selected statement.
    fn go_to_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.shown.get(self.selected).cloned() else { return };
        window.close_dialog(cx);
        self.editor_focus.focus(window, cx);
        if let Entry::Statement { start, .. } = entry {
            _ = self.tab.update(cx, |tab, cx| tab.go_to_statement(start, window, cx));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.shown.len().saturating_sub(1);
        match event.keystroke.key.as_str() {
            "up" => self.selected = self.selected.saturating_sub(1),
            "down" => self.selected = (self.selected + 1).min(last),
            "home" if event.keystroke.modifiers.secondary(cx) => self.selected = 0,
            "end" if event.keystroke.modifiers.secondary(cx) => self.selected = last,
            "enter" if event.keystroke.modifiers.alt => self.go_to_selected(window, cx),
            "enter" => self.run_selected(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_row(&self, row: usize, entry: &Entry, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let selected = row == self.selected;
        let mono = theme.mono_font_family.clone();
        // The gutter's badge: number in a muted box, brighter when selected.
        let tint = jnana_ui::tokens::warning_tint(cx);
        let badge = |content: gpui_kit::AnyElement, change: bool| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(rems(1.2))
                .h(rems(1.0667))
                .rounded(rems(0.2667))
                .bg(if change { tint } else { theme.muted })
                .child(content)
        };
        let (id, lead, body, line, keys): (SharedString, _, gpui_kit::AnyElement, Option<SharedString>, Shortcut) = match entry {
            Entry::TableQuery => (
                "statement-row-table".into(),
                badge(Icon::new(AppIcon::Table).xsmall().text_color(theme.muted_foreground).into_any_element(), false),
                div().flex_1().min_w_0().truncate().child("Table query").into_any_element(),
                None,
                Shortcut::new(Box::new(RunTableQuery), Some(QUERY_CONTEXT)).plain(),
            ),
            Entry::Statement { ix, line, start, name, sql, kind } => {
                // A query row (board Elsewhere): the name over its SQL, the
                // line on the right, ⋯ for Rename query….
                let (ix, start) = (*ix, *start);
                let tab = self.tab.clone();
                let row_ix = row;
                let query = jnana_ui::QueryRow::new(("statement-query", ix), sql.clone())
                    .name(name.clone())
                    .engine(self.engine)
                    .mark(Some(if kind.is_change() { jnana_ui::QueryMark::Write } else { jnana_ui::QueryMark::Read }))
                    .place(Some(format!("line {line}").into()))
                    .selected(selected)
                    .preview_elsewhere();
                let more = Button::new(("statement-more", ix))
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::More)
                    .tooltip("Rename query…")
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        _ = tab.update(cx, |tab, cx| tab.rename_query_at(start, window, cx));
                    });
                return ListItem::new(SharedString::from(format!("statement-row-{}", ix + 1)))
                    .selected(selected)
                    .rounded(theme.radius)
                    .px_2()
                    .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                        this.selected = row_ix;
                        if event.click_count() >= 2 {
                            this.run_selected(window, cx);
                        }
                        cx.notify();
                    }))
                    .child(h_flex().w_full().gap_2().items_center().child(div().flex_1().min_w_0().child(query)).child(more))
                    .into_any_element();
            }
        };
        let numbered = match entry {
            Entry::Statement { ix, .. } => *ix < 9,
            Entry::TableQuery => true,
        };
        ListItem::new(id)
            .selected(selected)
            .rounded(theme.radius)
            .px_2()
            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                this.selected = row;
                if event.click_count() >= 2 {
                    this.run_selected(window, cx);
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .h(rems(2.1333))
                    .gap_3()
                    .text_sm()
                    .child(lead)
                    .child(body)
                    .child(
                        div()
                            .w(rems(4.8))
                            .flex_none()
                            .text_right()
                            .font_family(mono)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .children(line),
                    )
                    .child(
                        div()
                            .w(rems(4.2667))
                            .flex_none()
                            .text_right()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .when(numbered, |d| d.child(keys)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for StatementsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let rows: Vec<_> = self.shown.clone().iter().enumerate().map(|(ix, e)| self.render_row(ix, e, cx)).collect();
        let empty = rows.is_empty();
        let nothing = if self.all.is_empty() { "This file has no statements yet." } else { "No statements match." };
        v_flex()
            .gap_3()
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(Input::new(&self.search).prefix(Icon::new(AppIcon::Search).small().text_color(muted)))
            .child(
                div()
                    .id("statement-rows")
                    .role(gpui_kit::Role::ListBox)
                    .aria_label("Statements")
                    .h(rems(23.4667))
                    .overflow_y_scroll()
                    .when(empty, |this| this.child(div().py_6().text_sm().text_color(muted).child(nothing)))
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_4()
                    .text_xs()
                    .text_color(muted)
                    .child("Enter runs")
                    .child(if cfg!(target_os = "macos") { "⌥Enter goes to statement" } else { "Alt+Enter goes to statement" })
                    .child("Esc closes"),
            )
    }
}
