//! The field of the open cell: one line, or, for a value with line breaks or
//! tabs, several lines that keep them; filling it, what it holds, and turning
//! a one-line field into several when a break is pasted or typed into it. A
//! value's breaks are never stripped.
//!
//! Not here: opening a cell and keeping what was typed (`editing`), drawing
//! the field (`open`).

use gpui_kit::component::input::TextareaState;

use super::*;

/// Rows a field of several lines grows down to before it scrolls.
pub(super) const MOST_ROWS: usize = 8;

/// Characters of the longest value that opens with all of it selected.
const SELECTED_UP_TO: usize = 80;

#[derive(Clone)]
pub(super) enum Field {
    Line(Entity<InputState>),
    Lines(Entity<TextareaState>),
}

/// Whether a one-line field would strip something of `text`.
pub(super) fn has_breaks(text: &str) -> bool {
    text.contains(['\n', '\r', '\t'])
}

/// Whether a value is typed into in the panel rather than in its cell: one of
/// several lines, or longer than [`SELECTED_UP_TO`].
pub(super) fn wants_panel(text: &str) -> bool {
    has_breaks(text) || text.chars().nth(SELECTED_UP_TO).is_some()
}

impl Field {
    pub(super) fn value(&self, cx: &App) -> String {
        match self {
            Field::Line(input) => input.read(cx).value().to_string(),
            Field::Lines(area) => area.read(cx).value().to_string(),
        }
    }

    /// Puts the cursor after the last character, nothing selected.
    pub(super) fn to_end(&self, cx: &mut App) {
        match self {
            Field::Line(input) => input.update(cx, |input, cx| {
                let end = input.text().len();
                input.set_selected_range(end..end, cx);
            }),
            Field::Lines(area) => area.update(cx, |area, cx| {
                let end = area.text().len();
                area.set_selected_range(end..end, cx);
            }),
        }
    }

    /// Selects all of it: what is typed next takes its place.
    pub(super) fn select_all(&self, window: &mut Window, cx: &mut App) {
        match self {
            Field::Line(input) => input.update(cx, |input, cx| input.select_all(window, cx)),
            Field::Lines(area) => area.update(cx, |area, cx| area.select_all(window, cx)),
        }
    }

    /// Puts `text` in place of what is selected, or at the cursor.
    pub(super) fn replace(&self, text: String, window: &mut Window, cx: &mut App) {
        let text = SharedString::from(text);
        match self {
            Field::Line(input) => input.update(cx, |input, cx| input.replace(text, window, cx)),
            Field::Lines(area) => area.update(cx, |area, cx| area.replace(text, window, cx)),
        }
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        match self {
            Field::Line(input) => input.focus_handle(cx).is_focused(window),
            Field::Lines(area) => area.focus_handle(cx).is_focused(window),
        }
    }

    pub(super) fn is_lines(&self) -> bool {
        matches!(self, Field::Lines(_))
    }
}

impl ResultsGrid {
    /// A field filled with `text`, holding the keyboard: one line with all of
    /// it selected, or, when `text` is longer than [`SELECTED_UP_TO`], with
    /// the cursor at its end and nothing selected, so one key doesn't take a
    /// long value away; when `text` has breaks, several lines with the cursor
    /// at the end.
    pub(super) fn new_field(text: String, window: &mut Window, cx: &mut Context<TableState<Self>>) -> (Field, Subscription) {
        if has_breaks(&text) {
            let (field, subscription) = Self::new_lines(String::new(), false, window, cx);
            field.replace(text, window, cx);
            return (field, subscription);
        }
        let long = text.chars().nth(SELECTED_UP_TO).is_some();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let subscription = cx.subscribe_in(&input, window, |table, _, event: &InputEvent, window, cx| Self::field_event(table, event, window, cx));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            if long {
                let end = input.text().len();
                input.set_selected_range(end..end, cx);
            } else {
                input.select_all(window, cx);
            }
        });
        (Field::Line(input), subscription)
    }

    /// The panel's field filled with `text`, the cursor at its end.
    pub(super) fn new_panel_field(text: String, window: &mut Window, cx: &mut Context<TableState<Self>>) -> (Field, Subscription) {
        // Filled as the field is made, not typed in: ⌘Z must never undo the
        // value itself away.
        let (field, subscription) = Self::new_lines(text, true, window, cx);
        field.to_end(cx);
        (field, subscription)
    }

    /// Several lines filled with `after`, the cursor before it (what fills
    /// them is no step of ⌘Z); `panel`: as tall as the panel gives, else
    /// growing with its rows.
    fn new_lines(after: String, panel: bool, window: &mut Window, cx: &mut Context<TableState<Self>>) -> (Field, Subscription) {
        let area = cx.new(|cx| {
            let state = TextareaState::new(window, cx);
            let state = if panel { state.soft_wrap(true) } else { state.auto_grow(1, MOST_ROWS) };
            state.submit_on_enter(true).default_value(after)
        });
        let subscription = cx.subscribe_in(&area, window, |table, _, event: &InputEvent, window, cx| Self::field_event(table, event, window, cx));
        area.update(cx, |area, cx| area.focus(window, cx));
        (Field::Lines(area), subscription)
    }

    fn field_event(table: &mut TableState<Self>, event: &InputEvent, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        match event {
            InputEvent::Change => {
                if let Some(editor) = table.delegate_mut().editor.as_mut() {
                    editor.touched = true;
                    table.delegate_mut().read_field(cx);
                    table.delegate_mut().typed_in_field();
                    // The line under the rows reads the field, and the idle
                    // limit starts again.
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } => {
                table.delegate_mut().commit_edit(cx);
                table.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            InputEvent::Blur => {
                table.delegate_mut().commit_edit(cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// `added`, which has a line break or a tab, goes into the open one-line
    /// field where its selection is: the field becomes one of several lines.
    /// One of several lines takes it as it is.
    pub(crate) fn add_breaking(table: &mut TableState<Self>, added: &str, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some(editor) = table.delegate().editor.as_ref() else { return };
        match &editor.field {
            Field::Lines(_) => editor.field.clone().replace(added.to_string(), window, cx),
            Field::Line(input) => {
                let (value, selected) = {
                    let input = input.read(cx);
                    (input.value().to_string(), input.selected_range())
                };
                let head = value.get(..selected.start).unwrap_or(&value);
                let tail = value.get(selected.end..).unwrap_or_default();
                let (at, around) = (head.len(), format!("{head}{tail}"));
                // A break typed or pasted into a cell goes on in the panel.
                // Only what was added is typed in, so ⌘Z takes that alone.
                let panel = table.delegate().paneled;
                let (field, subscription) = Self::new_lines(around, panel, window, cx);
                if let Field::Lines(area) = &field {
                    area.update(cx, |area, cx| area.set_selected_range(at..at, cx));
                }
                field.replace(added.to_string(), window, cx);
                if panel {
                    table.delegate_mut().keep_whole_open(window, cx);
                    if let Field::Lines(area) = &field {
                        table.delegate().wrap_as_read(area, window, cx);
                    }
                }
                let Some(editor) = table.delegate_mut().editor.as_mut() else { return };
                editor.field = field;
                editor.panel = panel;
                editor.rows.set(MOST_ROWS);
                editor.subscription = subscription;
            }
        }
        if let Some(editor) = table.delegate_mut().editor.as_mut() {
            editor.touched = true;
        }
        // A field just made may say nothing of what filled it.
        table.delegate_mut().read_field(cx);
        cx.notify();
    }
}
