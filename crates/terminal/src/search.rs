//! ⌃R: searches the app's History (every statement any tab ran), for this
//! connection or all of them, with a preview. ↵ puts the statement in the
//! prompt; ⌘↵ runs it; Esc closes (Terminal canvas, History artboard).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnectionRegistry, StatementLog};
use std::collections::HashMap;

use jnana_db::HistoryEntry;
use jnana_ui::system::EmptyState;
use jnana_ui::{AppIcon, QueryMark, QueryRow};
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
    /// Runs of each statement in the searched History ([`sql_key`]).
    runs: HashMap<String, usize>,
    /// The tables each statement names ("refunds, customers"), by
    /// [`sql_key`]: shown on its row, and searched.
    tables: HashMap<String, String>,
    /// History's runs, read once when the search opens; each key filters
    /// them in memory.
    entries: Vec<HistoryEntry>,
    _read: Option<gpui_kit::Task<()>>,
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
        let read = StatementLog::global(cx).read(cx).history().map(|history| {
            cx.spawn(async move |this, cx| {
                let entries = cx.background_spawn(async move { history.recent(None, usize::MAX) }).await;
                _ = this.update(cx, |this: &mut Self, cx| {
                    this.entries = entries;
                    this.refresh(cx);
                });
            })
        });
        let mut this = Self { connection, input, scope: Scope::default(), results: Vec::new(), selected: 0, focus: cx.focus_handle(), kinds, by: None, names, runs: HashMap::new(), tables: HashMap::new(), entries: Vec::new(), _read: read, _sub: sub };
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

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        let entries = &self.entries;
        let this = (self.scope == Scope::ThisConnection).then_some(self.connection);
        self.runs.clear();
        for e in entries.iter().filter(|e| this.is_none_or(|c| e.connection == c)) {
            let key = sql_key(&e.sql);
            if !self.tables.contains_key(&key) {
                self.tables.insert(key.clone(), tables_of(&e.sql));
            }
            *self.runs.entry(key).or_default() += 1;
        }
        // Each word in the name, the tables or the SQL (board TerminalSearch).
        let beside: HashMap<&String, String> = self
            .tables
            .iter()
            .map(|(key, tables)| (key, format!("{}\n{tables}", self.names.get(key).map_or("", |n| n.text.as_str()))))
            .collect();
        let mut results = search_named(&entries, &query, this, usize::MAX, |sql| beside.get(&sql_key(sql)).map(String::as_str));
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

/// The tables a statement names, as its row lists them: "refunds,
/// customers" (History's own extraction, schema-qualified when written so).
fn tables_of(sql: &str) -> String {
    jnana_db::history::tables_used(sql)
        .into_iter()
        .map(|(schema, table)| match schema {
            Some(s) => format!("{s}.{table}"),
            None => table,
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// When a run was, as the board writes it: "07:31" today, "yesterday",
/// else "Dec 2".
fn when(at: chrono::DateTime<chrono::Local>) -> String {
    let today = chrono::Local::now().date_naive();
    match (today - at.date_naive()).num_days() {
        0 => at.format("%H:%M").to_string(),
        1 => "yesterday".into(),
        _ => at.format("%b %-d").to_string(),
    }
}

/// The engine for classifying a statement when the connection is gone.
fn e_engine(engine: Option<jnana_db::Engine>) -> jnana_db::Engine {
    engine.unwrap_or(jnana_db::Engine::DEFAULT)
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
        let scope = self.scope;
        let engine = registry.profile(self.connection).map(|p| p.engine);
        let rows = self.results.iter().enumerate().map(|(i, e)| {
            // The shared query row (board TerminalSearch): the name over the
            // SQL, "No name yet" without one, whose name it is, then where
            // it ran, its runs, its outcome and when. The preview beside the
            // list shows the full SQL.
            let key = sql_key(&e.sql);
            let compact = jnana_ui::compact_sql(&e.sql);
            let name = self.name_of(&e.sql);
            let tag = match name.map(|n| &n.by) {
                Some(NameBy::Agent(agent)) => Some(format!("by {agent}")),
                _ => self
                    .kind_of(&e.sql)
                    .filter(|by| matches!(by, RunBy::Agent | RunBy::Assisted))
                    .zip(self.kinds.as_ref().map(|(_, n)| n.clone()))
                    .map(|(by, agent)| by.label(&agent)),
            };
            let runs = self.runs.get(&key).copied().unwrap_or(1);
            let write = matches!(jnana_db::safety::classify(&e.sql, e_engine(engine)), jnana_db::StatementClass::Write);
            let id = {
                use std::hash::{Hash as _, Hasher as _};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (e.connection, &key).hash(&mut h);
                h.finish() as usize
            };
            QueryRow::new(("history-row", id), e.sql.clone())
                .name(name.map(|n| SharedString::from(n.text.clone())))
                .name_matches(name.map(|n| hits(&n.text, &query)).unwrap_or_default())
                .sql_matches(hits(&compact, &query))
                .tag(tag.map(SharedString::from))
                .engine(engine)
                .place(self.tables.get(&key).filter(|t| !t.is_empty()).map(|t| SharedString::from(t.clone())))
                .runs_label(Some(format!("{runs} {}", if runs == 1 { "run" } else { "runs" }).into()))
                .meta(
                    (scope == Scope::AllConnections)
                        .then(|| SharedString::from(name_of(e.connection)))
                        .into_iter()
                        .chain((!e.summary.is_empty()).then(|| SharedString::from(e.summary.clone())))
                        .collect(),
                )
                .time(Some(when(e.at).into()))
                .mark(Some(if write { QueryMark::Write } else { QueryMark::Read }))
                .failed(!e.ok)
                .selected(i == self.selected)
                .preview_elsewhere()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = i;
                    cx.notify();
                }))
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
                        .child(jnana_ui::query_full_text(self.name_of(&e.sql).map(|n| n.text.as_str()), &e.sql)),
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
            // What it searches (board TerminalSearch).
            .child(div().px_3().pt_1().text_xs().text_color(theme.muted_foreground).child(match scope {
                Scope::ThisConnection => "Matches names, tables and SQL on this connection",
                Scope::AllConnections => "Matches names, tables and SQL on all connections",
            }))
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
                                d.child(EmptyState::new("history-none", AppIcon::History, "No statements in History match.").inline())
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
                    .child("↵ put the SQL at the prompt")
                    .child(jnana_ui::system_keys("⌃R older matches", "Ctrl+R older matches"))
                    .child("Esc back"),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_list_the_tables_a_query_names() {
        assert_eq!(tables_of("select c.full_name, count(*) from refunds r join customers c on c.id = r.customer_id group by 1"), "refunds, customers");
        assert_eq!(tables_of("update shop.orders set status = 'closed'"), "shop.orders");
        assert_eq!(tables_of("select 1"), "");
    }

    #[test]
    fn times_read_like_the_board() {
        let now = chrono::Local::now();
        assert_eq!(when(now), now.format("%H:%M").to_string());
        assert_eq!(when(now - chrono::Duration::days(1)), "yesterday");
        let old = now - chrono::Duration::days(9);
        assert_eq!(when(old), old.format("%b %-d").to_string());
    }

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
