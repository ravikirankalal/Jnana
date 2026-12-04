//! Query history (⌘Y): every statement you ran, searchable; Enter opens the
//! chosen statement in a new query tab without running it.

use std::cell::Cell;

use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::{HistoryEntry, fmt};
use jnana_ui::AppIcon;

use crate::workspace::Workspace;

/// Rows shown at most; the search narrows further back.
const LIMIT: usize = 500;

struct HistoryView {
    workspace: WeakEntity<Workspace>,
    search: Entity<InputState>,
    all_connections: bool,
    entries: Vec<HistoryEntry>,
    selected: usize,
    _subscription: Subscription,
}

pub fn open_history(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    open_history_with(workspace, None, window, cx);
}

/// Opens query history searching for `search` across all connections (the
/// palette's Show in query history), or as ⌘Y does with `None`.
pub fn open_history_with(workspace: WeakEntity<Workspace>, search: Option<String>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| HistoryView::new(workspace, window, cx));
    if let Some(search) = search {
        view.update(cx, |view, cx| {
            view.all_connections = true;
            view.search.update(cx, |input, cx| input.set_value(search, window, cx));
            view.reload(cx);
        });
    }
    let width = rems(50.).to_pixels(window.rem_size());
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            view.read(cx).search.focus_handle(cx).focus(window, cx);
        }
        dialog.w(width).title("Query history").child(view.clone())
    });
}

impl HistoryView {
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search statements"));
        let subscription = cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.selected = 0;
                this.reload(cx);
            }
            InputEvent::PressEnter { .. } => this.open_selected(window, cx),
            _ => {}
        });
        let mut this =
            Self { workspace, search, all_connections: false, entries: Vec::new(), selected: 0, _subscription: subscription };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let connections = ConnectionRegistry::global(cx).read(cx);
        let active = if self.all_connections { None } else { connections.active() };
        let query = self.search.read(cx).value().trim().to_string();
        self.entries = match jnana_connections::StatementLog::global(cx).read(cx).history() {
            None => Vec::new(),
            Some(history) if query.is_empty() => history.recent(active, LIMIT),
            Some(history) => history
                .search(&query)
                .into_iter()
                .filter(|e| active.is_none_or(|id| e.connection == id))
                .take(LIMIT)
                .collect(),
        };
        self.selected = self.selected.min(self.entries.len().saturating_sub(1));
        cx.notify();
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(self.selected).cloned() else { return };
        window.close_dialog(cx);
        _ = self.workspace.update(cx, |ws, cx| ws.open_sql_tab(entry.connection, entry.sql, window, cx));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.selected = self.selected.saturating_sub(1),
            "down" => self.selected = (self.selected + 1).min(self.entries.len().saturating_sub(1)),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_row(&self, ix: usize, entry: &HistoryEntry, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        let connection: SharedString =
            connections.profile(entry.connection).map(|p| p.display_name()).unwrap_or_else(|| "—".into()).into();
        let today = chrono::Local::now().date_naive() == entry.at.date_naive();
        let time = if today { entry.at.format("%H:%M:%S").to_string() } else { entry.at.format("%b %d %H:%M").to_string() };
        let sql: SharedString = entry.sql.split_whitespace().collect::<Vec<_>>().join(" ").into();
        let mono = theme.mono_font_family.clone();
        // A statement that worked is the quiet norm: the same glyph as a
        // success elsewhere, without its colour.
        let (icon, status_color) = if entry.ok {
            (AppIcon::Success, theme.muted_foreground)
        } else {
            (AppIcon::Error, theme.danger)
        };
        ListItem::new(("history", ix))
            .selected(ix == self.selected)
            .rounded(theme.radius)
            .px_2()
            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                this.selected = ix;
                if event.click_count() >= 2 {
                    this.open_selected(window, cx);
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().w(rems(6.)).flex_none().font_family(mono.clone()).text_xs().text_color(theme.muted_foreground).child(time))
                    .when(self.all_connections, |row| {
                        row.child(div().w(rems(6.)).flex_none().truncate().text_color(theme.muted_foreground).child(connection))
                    })
                    .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).child(sql))
                    .child(
                        div()
                            .w(rems(4.5))
                            .flex_none()
                            .text_right()
                            .font_family(mono)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(fmt::duration(entry.elapsed)),
                    )
                    .child(
                        h_flex()
                            .w(rems(10.))
                            .flex_none()
                            .gap_1()
                            .text_xs()
                            .text_color(status_color)
                            .child(Icon::new(icon).xsmall().flex_none())
                            .child(div().truncate().child(if entry.ok { entry.summary.clone() } else { first_line(&entry.summary) })),
                    ),
            )
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_string()
}

impl Render for HistoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let has_history = jnana_connections::StatementLog::global(cx).read(cx).history().is_some();
        let rows: Vec<_> = self.entries.iter().enumerate().map(|(ix, e)| self.render_row(ix, e, cx)).collect();
        let empty = rows.is_empty();
        v_flex()
            .gap_3()
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search).prefix(Icon::new(AppIcon::Search).small().text_color(muted)),
                        ),
                    )
                    .child(
                        Checkbox::new("history-all")
                            .label("All connections")
                            .checked(self.all_connections)
                            .on_change(cx.listener(|this, v: &bool, _, cx| {
                                this.all_connections = *v;
                                this.reload(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("history-rows")
                    .h(rems(22.))
                    .overflow_y_scroll()
                    .when(empty, |this| {
                        this.child(
                            div().py_6().text_sm().text_color(muted).child(if has_history {
                                "No statements match."
                            } else {
                                "History is unavailable: the settings folder couldn’t be opened."
                            }),
                        )
                    })
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_4()
                    .text_xs()
                    .text_color(muted)
                    .child("↑↓ to move")
                    .child("↵ to open in a new tab")
                    .child("Esc to close"),
            )
    }
}
