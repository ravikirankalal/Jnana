//! Preferences › Terminal (phase 6, decision 14; approved canvas 6.9
//! Prefs, PrefsPostgres, PrefsMariaDB): what a new terminal starts with,
//! per engine. One table per engine (Group, Setting, Default, the command a
//! new terminal starts with); each default can be changed; a note says what
//! is not a setting here; "Restore Jnana’s defaults" puts the engine back.
//! A change applies to new terminals only: open ones keep their settings.

use std::collections::HashMap;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::Engine;
use jnana_db::console::{ConsoleDefaults, SettingGroup, SettingInfo, SettingValue};
use jnana_ui::AppPrefs;
use jnana_ui::system::{SheetTab, SheetTabs};

/// The engine tabs, in the canvas's order: name and client.
const ENGINES: [(Engine, &str, &str); 3] =
    [(Engine::Postgres, "Postgres", "psql"), (Engine::MySql, "MariaDB", "the mariadb client"), (Engine::Oracle, "Oracle", "SQL*Plus / SQLcl")];

pub(crate) fn engine_name(engine: Engine) -> &'static str {
    ENGINES.iter().find(|(e, _, _)| *e == engine).map_or("", |(_, name, _)| name)
}

/// The client a terminal on `engine` behaves like, said on its page.
fn client_words(engine: Engine) -> String {
    let client = ENGINES.iter().find(|(e, _, _)| *e == engine).map_or("", |(_, _, client)| client);
    format!("A terminal here works like {client}.")
}

/// What is not a setting here, per engine (the canvas's note).
pub(crate) fn fixed_note(engine: Engine) -> &'static str {
    match engine {
        Engine::Oracle => {
            "Not settings here: COLUMN … FORMAT and DEFINE variables belong to one terminal; AUTOCOMMIT is Jnana’s (Commit and Roll back); SPOOL is per terminal. LINESIZE 32767 because results never wrap: wide output scrolls sideways."
        }
        Engine::Postgres => {
            "Not settings here: \\set variables and \\o belong to one terminal; AUTOCOMMIT is Jnana’s (BEGIN opens a transaction, Commit and Roll back end it); the pager is off, as Jnana pages long results inside their block."
        }
        Engine::MySql => {
            "Fixed by the client: +---+ table borders, NULL for nulls, and “(0.006 sec)” after every result. AUTOCOMMIT is Jnana’s. tee belongs to one terminal; pager is refused."
        }
    }
}

pub(crate) fn group_label(group: SettingGroup) -> &'static str {
    match group {
        SettingGroup::Display => "Display",
        SettingGroup::Output => "Output",
        SettingGroup::Variables => "Variables",
        SettingGroup::Behaviour => "Behaviour",
        SettingGroup::Session => "Session",
    }
}

/// The defaults a new `engine` terminal starts with, as rows in the
/// canvas's order (db's `ConsoleDefaults::setting_list`).
pub(crate) fn rows(engine: Engine, defaults: &ConsoleDefaults) -> Vec<SettingInfo> {
    defaults.setting_list(engine)
}

/// The defaults of `engine` in Preferences.
fn defaults_of(engine: Engine, cx: &App) -> ConsoleDefaults {
    AppPrefs::global(cx).prefs().terminal.for_engine(engine).clone()
}

/// Stores one changed default of `engine`; the message shown under the
/// field when the client wouldn't take the value.
fn set_default(engine: Engine, key: &str, value: SettingValue, cx: &mut App) -> Result<(), String> {
    let mut defaults = defaults_of(engine, cx);
    defaults.set(engine, key, &value)?;
    AppPrefs::update(cx, |p| *p.terminal.for_engine_mut(engine) = defaults);
    Ok(())
}

/// Puts `engine`'s defaults back to Jnana's.
fn restore_defaults(engine: Engine, cx: &mut App) {
    AppPrefs::update(cx, |p| *p.terminal.for_engine_mut(engine) = ConsoleDefaults::jnana(engine));
}

/// A value as the table shows it: "on"/"off", the number, the text.
fn value_text(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => if *b { "on" } else { "off" }.into(),
        SettingValue::Int(n) => n.to_string(),
        SettingValue::Text(t) => t.clone(),
        SettingValue::Choice { value, .. } => value.clone(),
    }
}

/// What was typed for a text or number setting, as its kind.
pub(crate) fn typed_value(old: &SettingValue, text: &str) -> Result<SettingValue, String> {
    match old {
        SettingValue::Int(_) => text
            .replace([',', '_', ' '], "")
            .parse::<i64>()
            .map(SettingValue::Int)
            .map_err(|_| "Type a whole number.".to_string()),
        _ => Ok(SettingValue::Text(text.to_string())),
    }
}

pub(super) struct TerminalPane {
    engine: Engine,
    /// The text and number fields of the engine shown, by setting key.
    inputs: HashMap<String, Entity<InputState>>,
    /// A message under a field whose value wasn't taken.
    errors: HashMap<String, SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl TerminalPane {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The engine of the connection in front, else Postgres.
        let registry = ConnectionRegistry::global(cx).read(cx);
        let engine = registry.active().and_then(|id| registry.profile(id)).map_or(Engine::Postgres, |p| p.engine);
        let mut this = Self { engine, inputs: HashMap::new(), errors: HashMap::new(), _subscriptions: Vec::new() };
        this.make_inputs(window, cx);
        this
    }

    /// Fields for the engine shown, holding its defaults.
    fn make_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs.clear();
        self.errors.clear();
        self._subscriptions.clear();
        let engine = self.engine;
        for row in rows(engine, &defaults_of(engine, cx)) {
            if matches!(row.value, SettingValue::Bool(_) | SettingValue::Choice { .. }) {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value_text(&row.value)));
            let key = row.key.clone();
            self._subscriptions.push(cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let text = input.read(cx).value().to_string();
                    this.commit_text(&key, &text, cx);
                }
            }));
            self.inputs.insert(row.key, input);
        }
    }

    pub(super) fn select_engine(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        if self.engine != engine {
            self.engine = engine;
            self.make_inputs(window, cx);
            cx.notify();
        }
    }

    fn commit(&mut self, key: &str, value: SettingValue, cx: &mut Context<Self>) {
        match set_default(self.engine, key, value, cx) {
            Ok(()) => self.errors.remove(key),
            Err(e) => self.errors.insert(key.to_string(), e.into()),
        };
        cx.notify();
    }

    fn commit_text(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let Some(row) = rows(self.engine, &defaults_of(self.engine, cx)).into_iter().find(|r| r.key == key) else { return };
        if value_text(&row.value) == text {
            self.errors.remove(key);
            return;
        }
        match typed_value(&row.value, text) {
            Ok(value) => self.commit(key, value, cx),
            Err(e) => {
                self.errors.insert(key.to_string(), e.into());
                cx.notify();
            }
        }
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        restore_defaults(self.engine, cx);
        self.make_inputs(window, cx);
        cx.notify();
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = ENGINES.iter().position(|(e, _, _)| *e == self.engine).unwrap_or(0);
        let choose = cx.listener(|this, ix: &usize, window, cx| {
            if let Some((engine, _, _)) = ENGINES.get(*ix) {
                this.select_engine(*engine, window, cx);
            }
        });
        ENGINES
            .iter()
            .fold(SheetTabs::new("terminal-engines", selected, move |n, window, cx| choose(&n, window, cx)), |tabs, (_, name, _)| tabs.tab(SheetTab::place(*name)))
    }

    /// One setting's default: a switch, a choice, or a field.
    fn render_value(&self, row: &SettingInfo, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let key = row.key.clone();
        let label: SharedString = row.label.clone().into();
        // A value the client or Jnana fixes: the value, and its reason tag
        // ("Fixed", "Default"…) where the canvas draws it, muted.
        if let Some(tag) = &row.read_only {
            return h_flex()
                .gap_2()
                .child(div().font_family(theme.mono_font_family.clone()).text_xs().child(value_text(&row.value)))
                .child(div().text_xs().text_color(theme.muted_foreground).child(tag.clone()))
                .into_any_element();
        }
        match &row.value {
            SettingValue::Bool(on) => {
                let on = *on;
                h_flex()
                    .gap_2()
                    .child(
                        Switch::new(SharedString::from(format!("terminal-default-{key}")))
                            .small()
                            .checked(on)
                            .accessibility_label(label)
                            .on_change(cx.listener(move |this, on: &bool, _, cx| this.commit(&key, SettingValue::Bool(*on), cx))),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(if on { "on" } else { "off" }))
                    .into_any_element()
            }
            SettingValue::Choice { value, options } => {
                let options = options.clone();
                let current = value.clone();
                let this = cx.entity().downgrade();
                Button::new(SharedString::from(format!("terminal-default-{key}")))
                    .outline()
                    .xsmall()
                    .w(rems(8.125))
                    .font_family(theme.mono_font_family.clone())
                    .label(current.clone())
                    .accessibility_label(SharedString::from(format!("{label}: {current}")))
                    .dropdown_caret(true)
                    .dropdown_menu(move |mut menu, _, _| {
                        for option in &options {
                            let (this, key, value) = (this.clone(), key.clone(), option.clone());
                            menu = menu.item(PopupMenuItem::new(option.clone()).checked(*option == current).on_click(
                                move |_, _, cx| {
                                    let value = SettingValue::Choice { value: value.clone(), options: Vec::new() };
                                    _ = this.update(cx, |this, cx| this.commit(&key, value, cx));
                                },
                            ));
                        }
                        menu
                    })
                    .into_any_element()
            }
            _ => {
                let long = value_text(&row.value).chars().count() > 12;
                let error = self.errors.get(&row.key).cloned();
                v_flex()
                    .children(self.inputs.get(&row.key).map(|input| {
                        div().w(rems(if long { 11.75 } else { 6. })).child(
                            Input::new(input)
                                .xsmall()
                                .font_family(theme.mono_font_family.clone())
                                .aria_label(label.clone()),
                        )
                    }))
                    .children(error.map(|e| div().text_xs().text_color(theme.danger).child(e)))
                    .into_any_element()
            }
        }
    }

    fn render_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = rows(self.engine, &defaults_of(self.engine, cx));
        let (group_w, name_w, value_w) = (rems(4.75), rems(13.375), rems(12.25));
        let header = h_flex()
            .h(rems(1.75))
            .px_3()
            .text_xs()
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .child(div().w(group_w).flex_none().child("Group"))
            .child(div().w(name_w).flex_none().child("Setting"))
            .child(div().w(value_w).flex_none().child("Default"))
            .child(div().flex_1().min_w_0().child("Command a new terminal starts with"));
        let mut last_group = None;
        let body: Vec<gpui_kit::AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let starts_group = last_group != Some(row.group);
                last_group = Some(row.group);
                let command: SharedString = row.command.clone().into();
                let tip = command.clone();
                h_flex()
                    .min_h(rems(1.875))
                    .py_0p5()
                    .px_3()
                    .when(ix > 0, |r| r.border_t_1().border_color(if starts_group { theme.border } else { theme.sidebar }))
                    .child(
                        div()
                            .w(group_w)
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .when(starts_group, |d| d.child(group_label(row.group))),
                    )
                    .child(div().w(name_w).flex_none().pr_2().truncate().text_sm().child(row.label.clone()))
                    .child(div().w(value_w).flex_none().child(self.render_value(row, cx)))
                    .child(
                        div()
                            .id(SharedString::from(format!("terminal-command-{}", row.key)))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(command)
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                    )
                    .into_any_element()
            })
            .collect();
        v_flex()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(header)
            .children(body)
    }
}

impl Render for TerminalPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let engine = self.engine;
        v_flex()
            .gap_3p5()
            .child(
                v_flex()
                    .gap_1()
                    .child(jnana_ui::system::SectionHeader::new("prefs-terminal", "Terminal").large())
                    // Decision 14: timing is off by default (each block shows
                    // its time), so the canvas's "timing on" is left out.
                    .child(div().text_xs().text_color(muted).child(
                        "Every new terminal starts from these, chosen for a clean render: one line per row, headings once, nulls shown. A terminal’s own changes stay in it; a default changed here leaves open terminals as they are.",
                    )),
            )
            .child(
                v_flex().gap_1().child(self.render_tabs(cx)).child({
                    let said = SharedString::from(client_words(engine));
                    div().id("terminal-client").test_support().aria_label(said.clone()).text_xs().text_color(muted).child(said)
                }),
            )
            .child(self.render_table(cx))
            .child(div().text_xs().text_color(muted).child(fixed_note(engine)))
            .child(
                h_flex()
                    .justify_between()
                    .gap_3()
                    .child(
                        Button::new("terminal-restore-defaults")
                            .link()
                            .small()
                            .label(SharedString::from(format!("Restore Jnana’s defaults for {}", engine_name(engine))))
                            .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx))),
                    )
                    .child(div().text_xs().text_color(muted).child("Changes apply to new terminals.")),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_has_a_name_and_a_note() {
        for (engine, name, _) in ENGINES {
            assert_eq!(engine_name(engine), name);
            assert!(!fixed_note(engine).is_empty());
        }
        assert_eq!(engine_name(Engine::MySql), "MariaDB");
    }

    #[test]
    fn rows_are_defaults_only_grouped_in_order() {
        for (engine, _, _) in ENGINES {
            let rows = rows(engine, &ConsoleDefaults::jnana(engine));
            assert!(!rows.is_empty(), "{engine:?}");
            assert!(rows.iter().all(|r| !r.key.contains(':') && r.read_only.is_none()), "no per-terminal or fixed rows");
            assert!(rows.iter().all(|r| r.value == r.default), "Jnana's defaults show as the defaults");
        }
    }

    #[test]
    fn timing_is_off_by_default_everywhere() {
        // Decision 14.
        for (engine, _, _) in ENGINES {
            let rows = rows(engine, &ConsoleDefaults::jnana(engine));
            if let Some(t) = rows.iter().find(|r| r.key == "timing") {
                assert_eq!(t.default, SettingValue::Bool(false), "{engine:?}");
            }
        }
    }

    #[test]
    fn a_bad_value_is_refused_with_a_hint() {
        let mut d = ConsoleDefaults::jnana(Engine::Oracle);
        let err = d.set(Engine::Oracle, "linesize", &SettingValue::Int(0)).unwrap_err();
        assert!(!err.is_empty());
        assert!(d.set(Engine::Oracle, "linesize", &SettingValue::Int(200)).is_ok());
        assert!(rows(Engine::Oracle, &d).iter().any(|r| r.key == "linesize" && r.value == SettingValue::Int(200)));
    }

    #[test]
    fn typed_numbers_and_text() {
        assert_eq!(typed_value(&SettingValue::Int(1), "32,767"), Ok(SettingValue::Int(32767)));
        assert!(typed_value(&SettingValue::Int(1), "wide").is_err());
        assert_eq!(typed_value(&SettingValue::Text(String::new()), "(null)"), Ok(SettingValue::Text("(null)".into())));
    }
}
