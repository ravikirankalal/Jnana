//! Placeholders for feature crates that are still being written, with the
//! contract API from docs/OWNERSHIP.md. Replaced by the real crates as they land.

use gpui_kit::component::{ActiveTheme as _, input::{Editor, EditorState}, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
};
use uuid::Uuid;

#[allow(dead_code)] // Mirrors the contract until jnana-query lands.
pub enum QueryTabEvent {
    TitleChanged,
    RunningChanged,
    CursorMoved { line: usize, col: usize },
}

pub struct QueryTab {
    editor: Entity<EditorState>,
    title: SharedString,
}

impl EventEmitter<QueryTabEvent> for QueryTab {}

impl QueryTab {
    pub fn new(_connection: Option<Uuid>, sql: String, _run_now: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(true).default_value(sql));
        Self { editor, title: "Query".into() }
    }
    pub fn title(&self) -> SharedString {
        self.title.clone()
    }
    pub fn is_running(&self) -> bool {
        false
    }
    pub fn run_statement(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    pub fn run_script(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    pub fn cancel(&mut self, _: &mut Context<Self>) {}
}

impl Focusable for QueryTab {
    fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl Render for QueryTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(div().h(gpui_kit::relative(0.4)).child(Editor::new(&self.editor).bordered(false).h_full()))
            .child(div().flex_1().p_4().text_color(cx.theme().muted_foreground).child("Results appear here."))
    }
}

