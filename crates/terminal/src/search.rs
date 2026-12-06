//! ⌃R: searches the app's History (every statement any tab ran), for this
//! connection or all of them, with a preview. ↵ puts the statement in the
//! prompt; ⌘↵ runs it; Esc closes (Terminal canvas, History artboard).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription,
    Window, actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnectionRegistry, StatementLog};
use std::collections::HashMap;

use jnana_db::HistoryEntry;
use jnana_ui::AppIcon;
use jnana_ui::actions::key_binding;
use uuid::Uuid;

use crate::block::{BlockName, NameBy, RunBy};
use crate::history::{Scope, hits, search_named};
use crate::tab::sql_key;

actions!(jnana_terminal_search, [SearchPrev, SearchNext, SearchPut, SearchRun, SearchClose, SearchScope]);

const CONTEXT: &str = "TerminalSearch";
const LIMIT: usize = 200;

pub(crate) fn init(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        key_binding("up", Box::new(SearchPrev), c, cx),
        key_binding("down", Box::new(SearchNext), c, cx),
        key_binding("enter", Box::new(SearchPut), c, cx),
        key_binding("secondary-enter", Box::new(SearchRun), c, cx),
        key_binding("escape", Box::new(SearchClose), c, cx),
        key_binding("ctrl-r", Box::new(SearchNext), c, cx),
        key_binding("tab", Box::new(SearchScope), c, cx),
    ]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchEvent {
    Put(String),
    Run(String),
    Close,
}

pub struct HistorySearch {
    connection: Uuid,
    input: Entity<InputState>,
    scope: Scope,
    results: Vec<HistoryEntry>,
    selected: usize,
    focus: FocusHandle,
    /// Who ran each input of the terminal and the agent's name, once an
    /// agent worked there (phase 9): rows say whose they are, and a filter
    /// shows one kind. `None` in other terminals (no change there).
    kinds: Option<(HashMap<String, RunBy>, String)>,
    by: Option<RunBy>,
    /// Query names by statement ([`sql_key`]): this terminal's blocks, then
    /// History's (phase 12d). ⌃R finds runs by them and shows them.
    names: HashMap<String, BlockName>,
    _sub: Subscription,
}

impl EventEmitter<SearchEvent> for HistorySearch {}

impl Focusable for HistorySearch {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HistorySearch {
    /// `names`: the terminal's own blocks' names by statement; History's
    /// are added under them.
    pub fn new(
        connection: Uuid,
        initial: &str,
        kinds: Option<(HashMap<String, RunBy>, String)>,
        mut names: HashMap<String, BlockName>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        for (key, name) in crate::names::api::history_names(None, cx) {
            names.entry(key).or_insert(name);
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search History by name or SQL").default_value(initial.to_string()));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                this.refresh(cx);
            }
        });
        let mut this = Self { connection, input, scope: Scope::default(), results: Vec::new(), selected: 0, focus: cx.focus_handle(), kinds, by: None, names, _sub: sub };
        this.refresh(cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.focus(window, cx));
    }

    pub fn results(&self) -> &[HistoryEntry] {
        &self.results
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn selected(&self) -> Option<&HistoryEntry> {
        self.results.get(self.selected)
    }

    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_value(query.to_string(), window, cx));
        self.refresh(cx);
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        let entries = StatementLog::global(cx).read(cx).history().map(|h| h.recent(None, usize::MAX)).unwrap_or_default();
        let this = (self.scope == Scope::ThisConnection).then_some(self.connection);
        let names = &self.names;
        let mut results = search_named(&entries, &query, this, usize::MAX, |sql| names.get(&sql_key(sql)).map(|n| n.text.as_str()));
        if let Some(by) = self.by {
            results.retain(|e| self.kind_of(&e.sql) == Some(by));
        }
        results.truncate(LIMIT);
        self.results = results;
        self.selected = 0;
        cx.notify();
    }

    /// Who ran `sql`, when kinds are shown: this terminal's block, else the
    /// user (statements from other tabs).
    fn kind_of(&self, sql: &str) -> Option<RunBy> {
        let (map, _) = self.kinds.as_ref()?;
        Some(map.get(&sql_key(sql)).copied().unwrap_or(RunBy::You))
    }

    /// A statement's query name, if it has one.
    pub fn name_of(&self, sql: &str) -> Option<&BlockName> {
        self.names.get(&sql_key(sql))
    }

    pub fn set_by(&mut self, by: Option<RunBy>, cx: &mut Context<Self>) {
        self.by = by;
        self.refresh(cx);
    }

    fn on_prev(&mut self, _: &SearchPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.selected.saturating_sub(1);
        cx.notify();
    }

    fn on_next(&mut self, _: &SearchNext, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = (self.selected + 1).min(self.results.len().saturating_sub(1));
        cx.notify();
    }

    fn on_put(&mut self, _: &SearchPut, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.selected() {
            cx.emit(SearchEvent::Put(e.sql.clone()));
        }
    }

    fn on_run(&mut self, _: &SearchRun, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.selected() {
            cx.emit(SearchEvent::Run(e.sql.clone()));
        }
    }

    fn on_close(&mut self, _: &SearchClose, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SearchEvent::Close);
    }

    fn on_scope(&mut self, _: &SearchScope, _: &mut Window, cx: &mut Context<Self>) {
        let next = match self.scope {
            Scope::ThisConnection => Scope::AllConnections,
            Scope::AllConnections => Scope::ThisConnection,
        };
        self.set_scope(next, cx);
    }
}

/// "2 h ago", "just now".
fn ago(at: chrono::DateTime<chrono::Local>) -> String {
    let s = (chrono::Local::now() - at).num_seconds().max(0);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

impl HistorySearch {
    /// Phase 9: All, You, the agent, You + agent, Jnana (only once an agent
    /// worked in the terminal).
    fn render_kind_filter(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let name = self.kinds.as_ref()?.1.clone();
        let theme = cx.theme().clone();
        let by = self.by;
        let chip = |id: &'static str, label: String, value: Option<RunBy>| {
            Button::new(id).label(label).xsmall().ghost().selected(by == value).on_click(cx.listener(move |this, _, _, cx| this.set_by(value, cx)))
        };
        let row = h_flex()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(chip("by-all", "All".into(), None))
            .child(chip("by-you", RunBy::You.label(&name), Some(RunBy::You)))
            .child(chip("by-agent", RunBy::Agent.label(&name), Some(RunBy::Agent)))
            .child(chip("by-assisted", RunBy::Assisted.label(&name), Some(RunBy::Assisted)))
            .child(chip("by-jnana", RunBy::Jnana.label(&name), Some(RunBy::Jnana)));
        Some(gpui_kit::IntoElement::into_any_element(row))
    }
}

impl Render for HistorySearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = self.render_kind_filter(cx);
        let theme = cx.theme().clone();
        let query = self.input.read(cx).value().to_string();
        let registry = ConnectionRegistry::global(cx).read(cx);
        let name_of = |id: Uuid| registry.profile(id).map(|p| p.display_name()).unwrap_or_else(|| "Removed connection".into());
        let this_name = name_of(self.connection);
        let hit = HighlightStyle { color: Some(theme.primary), font_weight: Some(gpui_kit::FontWeight::SEMIBOLD), ..Default::default() };
        let scope = self.scope;
        let rows = self.results.iter().enumerate().map(|(i, e)| {
            let one_line: String = e.sql.split_whitespace().collect::<Vec<_>>().join(" ");
            let highlights: Vec<_> = hits(&one_line, &query).into_iter().map(|r| (r, hit)).collect();
            let selected = i == self.selected;
            // The name on top as a heading, the SQL under it (board
            // TerminalSearch); an agent's name says whose it is.
            let name = self.name_of(&e.sql).map(|n| {
                let name_hits: Vec<_> = hits(&n.text, &query).into_iter().map(|r| (r, hit)).collect();
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().min_w_0().truncate().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child(StyledText::new(SharedString::from(n.text.clone())).with_highlights(name_hits)))
                    .when_some(if let NameBy::Agent(a) = &n.by { Some(a.clone()) } else { None }, |d, agent| {
                        d.child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(format!("by {agent}")))
                    })
            });
            let named = name.is_some();
            let kind = self.kind_of(&e.sql).zip(self.kinds.as_ref().map(|(_, n)| n.clone())).map(|(by, name)| {
                let tone = if matches!(by, RunBy::Agent | RunBy::Assisted) { theme.primary } else { theme.muted_foreground };
                div().text_xs().text_color(tone).child(by.label(&name))
            });
            div()
                .id(("history-row", i))
                .children(kind)
                .px_3()
                .py_1()
                .rounded(theme.radius)
                .when(selected, |d| d.bg(theme.list_active))
                .hover(|d| d.bg(theme.list_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = i;
                    cx.notify();
                }))
                .children(name)
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .when(named, |d| d.text_xs().text_color(theme.muted_foreground))
                        .when(!named, |d| d.text_sm())
                        .truncate()
                        .child(StyledText::new(SharedString::from(one_line)).with_highlights(highlights)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} · {}", name_of(e.connection), ago(e.at))),
                )
        });
        let preview = self.selected().map(|e| {
            let fact = |label: &str, value: String| {
                h_flex().gap_2().text_xs().child(div().w(rems(4.)).text_color(theme.muted_foreground).child(label.to_string())).child(value)
            };
            v_flex()
                .gap_2()
                .child(
                    div()
                        .p_2()
                        .rounded(theme.radius)
                        .bg(theme.muted)
                        .font_family(theme.mono_font_family.clone())
                        .text_sm()
                        .child(match self.name_of(&e.sql) {
                            Some(n) => format!("{}\n{}", crate::names::comment_line(&n.text), e.sql),
                            None => e.sql.clone(),
                        }),
                )
                .child(fact("Ran on", name_of(e.connection)))
                .child(fact("When", format!("{} · {}", e.at.format("%-d %b %H:%M"), ago(e.at))))
                .child(fact("Result", if e.summary.is_empty() { (if e.ok { "OK" } else { "Failed" }).into() } else { e.summary.clone() }))
        });
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_prev))
            .on_action(cx.listener(Self::on_next))
            .on_action(cx.listener(Self::on_put))
            .on_action(cx.listener(Self::on_run))
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_scope))
            .size_full()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_lg()
            .child(
                h_flex()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().child(Input::new(&self.input).prefix(Icon::new(AppIcon::History).small().text_color(theme.muted_foreground))))
                    .child(
                        h_flex()
                            .child(
                                Button::new("scope-this")
                                    .label(this_name)
                                    .small()
                                    .ghost()
                                    .selected(scope == Scope::ThisConnection)
                                    .on_click(cx.listener(|this, _, _, cx| this.set_scope(Scope::ThisConnection, cx))),
                            )
                            .child(
                                Button::new("scope-all")
                                    .label("All connections")
                                    .small()
                                    .ghost()
                                    .selected(scope == Scope::AllConnections)
                                    .on_click(cx.listener(|this, _, _, cx| this.set_scope(Scope::AllConnections, cx))),
                            ),
                    ),
            )
            .children(filter)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        v_flex()
                            .id("history-list")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p_1()
                            .overflow_y_scroll()
                            .children(rows)
                            .when(self.results.is_empty(), |d| {
                                d.child(div().p_3().text_sm().text_color(theme.muted_foreground).child("No statements in History match."))
                            }),
                    )
                    .child(div().w(rems(20.)).h_full().p_3().border_l_1().border_color(theme.border).children(preview)),
            )
            .child(
                h_flex()
                    .gap_4()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("↵ Put the SQL at the prompt")
                    .child(format!("{} Run now", if cfg!(target_os = "macos") { "⌘↵" } else { "Ctrl+↵" }))
                    .child("Tab Connections")
                    .child("Esc Close"),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_like_the_canvas() {
        let ago_s = |s: i64| ago(chrono::Local::now() - chrono::Duration::seconds(s));
        assert_eq!(ago_s(0), "just now");
        assert_eq!(ago_s(59), "just now");
        assert_eq!(ago_s(60), "1 min ago");
        assert_eq!(ago_s(3_599), "59 min ago");
        assert_eq!(ago_s(7_200), "2 h ago");
        assert_eq!(ago_s(3 * 86_400), "3 d ago");
        // A clock that moved back: never a negative age.
        assert_eq!(ago_s(-30), "just now");
    }
}
