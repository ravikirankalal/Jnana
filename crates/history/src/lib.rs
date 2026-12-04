//! The history tab (phase 7, step 4): one query's past runs on a
//! connection, read-only.
//!
//! First cut: the contract the app hosts (the tab, its title, tooltip and
//! events) with the query text. The timeline, the run's result and Compare
//! follow behind the same API.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::v_flex;
use gpui_kit::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div,
};
use jnana_db::history::{QueryKey, QuerySummary};
use uuid::Uuid;

/// Key context of the history tab.
pub const HISTORY_CONTEXT: &str = "HistoryTab";

/// Characters of the query the tab's label shows.
const TITLE_CHARS: usize = 24;

/// Binds the history tab's keys.
pub fn init(_cx: &mut App) {}

/// What the tab tells its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryTabEvent {
    /// The query's text came (from the store or [`HistoryTab::set_sql`]).
    TitleChanged,
    /// "Open in new query tab": the SQL, copied out.
    OpenInQueryTab { connection: Uuid, sql: String },
}

/// The read-only history of one query on one connection.
pub struct HistoryTab {
    connection: Uuid,
    key: QueryKey,
    summary: Option<QuerySummary>,
    opened_sql: Option<String>,
    focus_handle: FocusHandle,
}

impl EventEmitter<HistoryTabEvent> for HistoryTab {}

impl Focusable for HistoryTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryTab {
    pub fn new(connection: Uuid, key: QueryKey, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let summary = jnana_connections::StatementLog::global(cx).read(cx).history().and_then(|h| h.query(key).ok().flatten());
        Self { connection, key, summary, opened_sql: None, focus_handle: cx.focus_handle() }
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    pub fn key(&self) -> QueryKey {
        self.key
    }

    /// The query's text: the store's most recent original text, else the
    /// text the tab was opened with.
    pub fn sql(&self) -> &str {
        match &self.summary {
            Some(s) if !s.text.trim().is_empty() => &s.text,
            _ => self.opened_sql.as_deref().unwrap_or(""),
        }
    }

    /// The query's first words, about 24 characters.
    pub fn title(&self) -> SharedString {
        let flat = self.sql().split_whitespace().collect::<Vec<_>>().join(" ");
        if flat.is_empty() {
            return "History".into();
        }
        if flat.chars().count() <= TITLE_CHARS {
            return flat.into();
        }
        let cut: String = flat.chars().take(TITLE_CHARS - 1).collect();
        format!("{}…", cut.trim_end()).into()
    }

    /// The full SQL.
    pub fn tooltip(&self) -> SharedString {
        self.sql().to_string().into()
    }

    /// The SQL shown while the store has no text (the query never ran).
    pub fn set_sql(&mut self, sql: String, cx: &mut Context<Self>) {
        let before = self.title();
        self.opened_sql = Some(sql);
        if self.title() != before {
            cx.emit(HistoryTabEvent::TitleChanged);
        }
        cx.notify();
    }
}

impl Render for HistoryTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .key_context(HISTORY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .p_3()
            .child(
                div()
                    .font_family(theme.mono_font_family.clone())
                    .text_sm()
                    .text_color(theme.foreground)
                    .child(SharedString::from(self.sql().to_string())),
            )
    }
}
