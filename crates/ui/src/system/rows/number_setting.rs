//! NumberSetting: a Preferences row for a number (canvas component
//! NumberSetting, phase 17): its label and note (which names the default),
//! the kit's NumberInput with its unit, and Reset to default, enabled only
//! off the default. `error` marks a value Preferences won't take (out of
//! range, not saved): the field's border in Danger and the message under
//! the note.
//!
//! The field is the component's own (keyed by its id); the value shown is
//! the caller's, put back whenever the field isn't being typed in. Every
//! whole number typed reaches `on_change`; the caller saves it when it is
//! in range and passes `error` otherwise.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Entity, Focusable as _, InteractiveElement as _, StatefulInteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{Tone, words};

type OnChange = Rc<dyn Fn(i64, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct NumberSetting {
    id: SharedString,
    label: SharedString,
    value: i64,
    unit: SharedString,
    note: Option<SharedString>,
    range: Option<(i64, i64)>,
    default: Option<i64>,
    error: Option<SharedString>,
    on_change: Option<OnChange>,
}

/// What the field's subscription needs from the latest render.
struct Shared {
    value: i64,
    has_error: bool,
    on_change: Option<OnChange>,
}

/// The field, kept across frames.
struct Field {
    input: Entity<InputState>,
    shared: Rc<RefCell<Shared>>,
    _changes: Subscription,
}

/// The field is 72 px wide; the unit's column 38 px.
const FIELD_W: f32 = 4.8;
const UNIT_W: f32 = 2.5333;

/// A typed number: digits, with an optional sign and grouping.
fn parse(text: &str) -> Option<i64> {
    text.replace([',', '_', ' '], "").parse().ok()
}

impl NumberSetting {
    /// "Memory", 96, "MB".
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, value: i64, unit: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), value, unit: unit.into(), note: None, range: None, default: None, error: None, on_change: None }
    }

    /// What it limits, in a sentence ("A ceiling on the run’s memory, not a
    /// reservation. 16 to 256 MB.").
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into()).filter(|n: &SharedString| !n.is_empty());
        self
    }

    /// The values it takes (the field steps within them).
    pub fn range(mut self, min: i64, max: i64) -> Self {
        self.range = Some((min, max));
        self
    }

    /// The default: the note names it, Reset to default goes back to it.
    pub fn default_value(mut self, value: i64) -> Self {
        self.default = Some(value);
        self
    }

    /// A whole number was typed, stepped or reset to.
    pub fn on_change(mut self, handler: impl Fn(i64, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// The value isn't taken ("Enter 16 to 256 MB. Not saved."): shown under
    /// the note, the field in Danger.
    pub fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = Some(error.into()).filter(|e: &SharedString| !e.is_empty());
        self
    }

    /// "{label}. Default 64 MB." as the note reads.
    pub fn note_text(&self) -> String {
        // Board AC: a one-line hint, no full stop ("Default 30 s").
        let default = self.default.map(|d| if self.unit.is_empty() { format!("Default {d}") } else { format!("Default {d} {}", self.unit) });
        match (&self.note, default) {
            (Some(note), Some(default)) => format!("{note} {default}"),
            (Some(note), None) => note.to_string(),
            (None, Some(default)) => default,
            (None, None) => String::new(),
        }
    }

    /// The Reset to default button's id ("{id}-reset"), the field's
    /// ("{id}-field") and the error's ("{id}-error").
    pub fn part(id: &str, part: &str) -> SharedString {
        format!("{id}-{part}").into()
    }
}

impl RenderOnce for NumberSetting {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let (value, range) = (self.value, self.range);
        let field = window.use_keyed_state(NumberSetting::part(&id, "state"), cx, |window, cx| {
            let input = cx.new(|cx| {
                let state = InputState::new(window, cx).step(1.).default_value(value.to_string());
                match range {
                    Some((min, max)) => state.min(min as f64).max(max as f64),
                    None => state,
                }
            });
            let shared = Rc::new(RefCell::new(Shared { value, has_error: false, on_change: None }));
            let seen = shared.clone();
            let changes = window.subscribe(&input, cx, move |input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let Some(n) = parse(&input.read(cx).value()) else { return };
                let handler = {
                    let shared = seen.borrow();
                    (n != shared.value || shared.has_error).then(|| shared.on_change.clone()).flatten()
                };
                if let Some(handler) = handler {
                    handler(n, window, cx);
                }
            });
            Field { input, shared, _changes: changes }
        });
        let (input, shared) = {
            let f = field.read(cx);
            (f.input.clone(), f.shared.clone())
        };
        // The caller's value is the truth: put it back unless it is being typed.
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        let shown = parse(&input.read(cx).value());
        if !typing && shown != Some(value) {
            input.update(cx, |state, cx| state.set_value(value.to_string(), window, cx));
        }
        {
            let mut s = shared.borrow_mut();
            s.value = value;
            s.has_error = self.error.is_some();
            s.on_change = self.on_change.clone();
        }

        let note = self.note_text();
        let at_default = self.default.is_none_or(|d| d == value);
        let reset = self.default.map(|default| {
            let (input, on_change) = (input.clone(), self.on_change.clone());
            Button::new(NumberSetting::part(&id, "reset"))
                .ghost()
                .xsmall()
                .label("Reset")
                .accessibility_label(format!("Reset {} to its default", self.label))
                .disabled(at_default)
                .on_click(move |_, window, cx| {
                    input.update(cx, |state, cx| state.set_value(default.to_string(), window, cx));
                    if let Some(change) = &on_change {
                        change(default, window, cx);
                    }
                })
        });
        let error = self.error.clone();
        // A screen reader hears the error with the field's name (there is
        // no aria-invalid to set).
        let spoken = match &error {
            Some(e) => format!("{}, {e}", self.label),
            None => self.label.to_string(),
        };
        h_flex()
            .id(id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .test_support()
            .w_full()
            .items_center()
            .gap_4()
            // The settings row's spacing (SettingRow, board AC).
            .min_h(rems(2.75))
            .px_3p5()
            .py_1p5()
            .text_sm()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(words(self.label.clone()).id(NumberSetting::part(&id, "label")))
                    .when(!note.is_empty(), |d| d.child(words(note).id(NumberSetting::part(&id, "note")).text_xs().text_color(theme.muted_foreground)))
                    .children(error.clone().map(|e| words(e).id(NumberSetting::part(&id, "error")).text_xs().text_color(Tone::Danger.fg(cx)))),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(NumberSetting::part(&id, "field"))
                            .w(rems(FIELD_W))
                            .child(NumberInput::new(&input).small().stepper(false).accessibility_label(spoken).when(error.is_some(), |f| f.border_color(Tone::Danger.fg(cx)))),
                    )
                    .child(words(self.unit.clone()).id(NumberSetting::part(&id, "unit")).w(rems(UNIT_W)).text_xs().text_color(theme.muted_foreground)),
            )
            .children(reset)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[test]
    fn the_note_names_the_default() {
        let s = NumberSetting::new("m", "Memory", 96, "MB").note("A ceiling on the run’s memory, not a reservation. 16 to 256 MB.").default_value(64);
        assert_eq!(s.note_text(), "A ceiling on the run’s memory, not a reservation. 16 to 256 MB. Default 64 MB");
        assert_eq!(NumberSetting::new("s", "Steps", 200, "").default_value(200).note_text(), "Default 200");
        assert_eq!(parse(" 1,200 "), Some(1200));
        assert_eq!(parse("abc"), None);
    }

    #[gpui_kit::test]
    fn reset_goes_back_to_the_default_and_an_error_shows_under_the_note(cx: &mut TestAppContext) {
        let value = Rc::new(Cell::new(96i64));
        let state = value.clone();
        let window = harness::mount(cx, move |_, _| {
            let set = state.clone();
            let v = state.get();
            NumberSetting::new("memory", "Memory", v, "MB")
                .note("A ceiling on the run’s memory, not a reservation. 16 to 256 MB.")
                .range(16, 256)
                .default_value(64)
                .on_change(move |n, _, _| set.set(n))
                .when(!(16..=256).contains(&v), |s| s.error("Enter 16 to 256 MB. Not saved."))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.starts_with(&["Memory".into(), "A ceiling on the run’s memory, not a reservation. 16 to 256 MB. Default 64 MB".into()]), "{labels:?}");
            assert!(window.try_find("memory-error").is_none(), "in range: no error");
            assert_eq!(window.find("memory").label(), Some("Memory"));
        });
        harness::act(cx, window, |window, cx| window.click("memory-reset", cx));
        assert_eq!(value.get(), 64, "Reset to default");
        value.set(300);
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.contains(&"Enter 16 to 256 MB. Not saved.".to_string()), "{labels:?}");
        });
    }
}
