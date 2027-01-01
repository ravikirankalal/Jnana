//! The panel docked under a tab's grid with the chosen cell's whole value
//! (board `whole-value`): its header (column, type and size, Lay out, Wrap,
//! Copy) and the value, read or typed into.
//!
//! Not here: whether it is open and what it shows of the value
//! (`crate::grid`'s `whole`), what is typed and its keys (`editing`, `open`),
//! the panel and the value's look (`jnana_ui::system`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Copy as CopyText, Escape, Textarea};
use gpui_kit::component::table::TableState;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div, relative,
};
use jnana_ui::AppIcon;
use jnana_ui::actions::{RunScript, RunStatement};
use jnana_ui::system::{DockedPanel, EmptyState, IconButton, WholeValue};

use crate::grid::{ResultsGrid, ValueShown};

const CLOSES: &str = if cfg!(target_os = "macos") { "⇧↵ closes" } else { "Shift+Enter closes" };

type Table = Entity<TableState<ResultsGrid>>;

/// The panel for `table`'s grid, while it is open.
pub(super) fn panel(table: &Table, window: &mut Window, cx: &mut App) -> Option<DockedPanel> {
    let view = table.update(cx, |t, cx| ResultsGrid::whole_view(t, window, cx))?;
    let grid = table.read(cx).delegate();
    let typed = grid.panel_area();
    let typing = grid.typing(cx).filter(|_| typed.is_some());
    let count = grid.typed_chars().filter(|_| typed.is_some()).and_then(|(chars, col)| {
        let column = grid.columns().get(col)?;
        // Bytes typed as hex digits, two each, after a prefix where written.
        let (size, unit) = match column.kind {
            jnana_db::ValueKind::Binary => {
                let mut start = typed.as_ref()?.read(cx).text().chars();
                let prefixed = matches!((start.next(), start.next()), (Some('0' | '\\'), Some('x')));
                (chars.saturating_sub(if prefixed { 2 } else { 0 }) / 2, "byte")
            }
            _ => (chars, "character"),
        };
        let plural = if size == 1 { "" } else { "s" };
        Some(SharedString::from(format!("{} · {} {unit}{plural}", column.type_name.to_ascii_lowercase(), jnana_db::fmt::count(size as u64))))
    });
    let note = grid.value_note();
    let muted = cx.theme().muted_foreground;
    let reading = view.area.focus_handle(cx).contains_focused(window, cx);
    let mac = cfg!(target_os = "macos");
    // Typing: what ↵ does here, said in the header (and to a screen reader).
    let hint = match (typed.is_some(), grid.enter_breaks()) {
        (true, true) if mac => "↵ new line · ⌘↵ keep · Esc drop",
        (true, true) => "Enter new line · Ctrl+Enter keep · Esc drop",
        (true, false) if mac => "↵ keep · Esc drop",
        (true, false) => "Enter keep · Esc drop",
        (false, _) if reading => "Esc closes",
        (false, _) => CLOSES,
    };
    let shut = table.clone();
    let mut panel = DockedPanel::new("whole-value", view.column.clone())
        .context(count.unwrap_or_else(|| view.context.clone()))
        .hint(hint)
        .on_close(move |window, cx| shut.update(cx, |t, cx| ResultsGrid::close_whole(t, window, cx)));

    // Laid out to be read only: what is typed into is the value itself.
    if typed.is_none() && matches!(view.shown, ValueShown::Text { json: true, .. }) {
        let table = table.clone();
        panel = panel.action(
            IconButton::labelled("whole-value-lay-out", AppIcon::Format, "Lay out")
                .pressed(view.laid_out)
                .tooltip("Lay out the JSON to read it; the value stays as it is")
                .on_click(move |_, _, cx| table.update(cx, ResultsGrid::toggle_laid_out)),
        );
    }
    let wrapped = table.clone();
    panel = panel.action(
        IconButton::in_bar("whole-value-wrap", AppIcon::WordWrap, "Wrap long lines")
            .pressed(view.wrap)
            .on_click(move |_, window, cx| wrapped.update(cx, |t, cx| ResultsGrid::set_whole_wrap(t, window, cx))),
    );
    let copied = table.clone();
    let copy = IconButton::in_bar("whole-value-copy", AppIcon::Copy, "Copy value").on_click(move |_, _, cx| {
        if let Some(text) = ResultsGrid::whole_copy(copied.read(cx), cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    });
    panel = panel.action(match (&view.shown, typed.is_some()) {
        (ValueShown::Text { .. } | ValueShown::Empty, false) | (_, true) => copy,
        (ValueShown::Unshown(_), false) => copy.disabled_because("the value isn’t here"),
        _ => copy.disabled_because("nothing to copy"),
    });

    let name = SharedString::from(view.column.clone());
    let words = |text: &'static str| -> AnyElement { div().italic().text_color(muted).child(text).into_any_element() };
    let (mut value, code) = match (&typed, &view.shown) {
        (Some(area), shown) => {
            let field = Textarea::new(area).appearance(false).bordered(false).xsmall().h(relative(1.)).aria_label(format!("Edit {name}"));
            let keys = ResultsGrid::typing_keys(div().size_full(), table, true)
                // Nothing runs while the panel's field has the keyboard
                // (⌘⇧↵ is no Enter of the field's).
                .capture_action(|_: &RunStatement, _, cx| cx.stop_propagation())
                .capture_action(|_: &RunScript, _, cx| cx.stop_propagation())
                .child(field);
            (WholeValue::new("whole-value-value", keys).typing(), matches!(shown, ValueShown::Text { code: true, .. }))
        }
        (None, ValueShown::Text { code, .. }) => {
            let field = Textarea::new(&view.area)
                .readonly(true)
                .appearance(false)
                .bordered(false)
                .xsmall()
                .h(relative(1.))
                .aria_label(format!("Value of {name}"));
            let (shut, copied, area) = (table.clone(), table.clone(), view.area.clone());
            let field = div()
                .size_full()
                .capture_action(move |_: &Escape, window, cx| {
                    cx.stop_propagation();
                    shut.update(cx, |t, cx| ResultsGrid::close_whole(t, window, cx));
                })
                // All that is shown, selected and copied, is the value: whole
                // and as sent, not its first part or its layout.
                .capture_action(move |_: &CopyText, _, cx| {
                    let (selected, shown) = (area.read(cx).selected_range(), area.read(cx).text().len());
                    if shown == 0 || selected.start != 0 || selected.end != shown {
                        return;
                    }
                    if let Some(text) = ResultsGrid::whole_copy(copied.read(cx), cx) {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                })
                .child(field);
            (WholeValue::new("whole-value-value", field), *code)
        }
        (None, ValueShown::Null(shown)) => (WholeValue::new("whole-value-value", words(*shown)), false),
        (None, ValueShown::Empty) => (WholeValue::new("whole-value-value", words("empty")), false),
        (None, ValueShown::Nothing) => (WholeValue::new("whole-value-value", words("Select a cell to see its value.")), false),
        (None, ValueShown::Unshown(why)) => {
            let why = EmptyState::new("whole-value-unshown", AppIcon::Info, "This value isn’t here").description(why.clone()).inline();
            (WholeValue::new("whole-value-value", why), false)
        }
    };
    if code {
        value = value.code();
    }
    if view.gone {
        value = value.note(if mac {
            "This row is no longer shown. ⌘↵ still keeps what you typed in it; Copy takes it."
        } else {
            "This row is no longer shown. Ctrl+Enter still keeps what you typed in it; Copy takes it."
        });
    }
    match typing {
        Some(typing) => {
            if typing.changed {
                value = value.changed();
            }
            if typing.agent.is_some() {
                value = value.agent();
            }
            if typing.misfit.is_some() {
                value = value.wrong();
            }
            if typing.empty && !typing.not_null {
                let table = table.clone();
                value = value.offer("NULL", move |_, window, cx| table.update(cx, |t, cx| ResultsGrid::null_here(t, window, cx)));
            }
            if typing.empty && typing.new {
                let table = table.clone();
                value = value.offer("default", move |_, window, cx| table.update(cx, |t, cx| ResultsGrid::default_here(t, window, cx)));
            }
        }
        None => {
            let (cut, long) = match view.shown {
                ValueShown::Text { cut, long, .. } => (cut, long),
                _ => (false, false),
            };
            let opens = long && view.editable;
            if cut {
                let table = table.clone();
                value = value
                    .note(match opens {
                        true => "The first 262,144 characters; it is too long to open for typing by itself. Copy takes the whole value.",
                        false => "The first 262,144 characters. Copy takes the whole value.",
                    })
                    .offer("Show all", move |_, _, cx| table.update(cx, ResultsGrid::show_all_of_value));
            } else if opens {
                value = value.note("Too long to open for typing by itself.");
            } else if let Some(note) = note {
                value = value.note(note);
            }
            if opens {
                let table = table.clone();
                value = value.offer("Edit all of it", move |_, window, cx| table.update(cx, |t, cx| ResultsGrid::edit_all(t, window, cx)));
            }
        }
    }
    Some(panel.child(div().id("whole-value-panel-body").test_support().size_full().child(value).into_any_element()))
}
