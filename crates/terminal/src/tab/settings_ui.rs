//! The terminal's settings sheet (#76, decision 14; boards 6.4–6.8): 680px
//! beside the transcript, this terminal only. Its name and client, the
//! one-line rule, a filter and the "N changed" count; the groups in two
//! columns; each row's label, command and Default or "Changed · default X"
//! tag with a reset arrow; COLUMN formats and variables as "Set here" /
//! "Defined here" with a remove button; Jnana's values read only. A change
//! runs the setting's command in the transcript as a block marked
//! "Terminal settings · <time>", so the sheet and typed SET commands are the
//! same thing and the sheet always shows the console as it is. Reset to
//! defaults (6.7) lists the exact commands first; variables stay unless
//! the box is ticked.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, rems,
};

use jnana_ui::AppIcon;

use super::{TerminalEvent, TerminalTab};
use crate::settings::{self, Control, Row, SettingValue};

/// The sheet's width: 680px at Jnana's 15px rem.
const SHEET_REMS: f32 = 45.3333;

/// The open sheet's state.
pub(crate) struct SettingsSheet {
    filter: Entity<InputState>,
    /// The text fields of typed settings, by key.
    texts: HashMap<String, Entity<InputState>>,
    /// The Reset dialog while it is up: whether "Also remove the
    /// variables" is ticked.
    pub(super) confirm: Option<bool>,
    _subscriptions: Vec<Subscription>,
}

impl TerminalTab {
    /// The settings as the sheet lists them, from the console now.
    pub fn settings_rows(&self) -> Vec<Row> {
        let mut rows = settings::rows(self.console.setting_list(), self.engine, |key| self.console.remove_command(key));
        rows.push(settings::colour_row(self.colour_results, self.colour_default, self.engine));
        rows
    }

    /// Colour results: values in their type's tone (Jnana's own setting).
    pub fn colour_results(&self) -> bool {
        self.colour_results
    }

    pub fn set_colour_results(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.colour_results != on {
            self.colour_results = on;
            self.save(cx);
            cx.notify();
        }
    }

    /// How many settings differ from the defaults (the status header's
    /// "2 changed").
    pub fn changed_settings(&self) -> usize {
        self.console.changed_count()
    }

    pub fn settings_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// Opens this terminal's settings beside the transcript (the status
    /// header's Settings, ⌘K → Terminal settings).
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.is_none() {
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder(filter_hint(self.engine)));
            let sub = cx.subscribe(&filter, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            });
            self.sheet = Some(SettingsSheet { filter, texts: HashMap::new(), confirm: None, _subscriptions: vec![sub] });
        }
        if let Some(sheet) = &self.sheet {
            sheet.filter.focus_handle(cx).focus(window, cx);
        }
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.take().is_some() {
            self.focus_prompt(window, cx);
            cx.emit(TerminalEvent::StateChanged);
            cx.notify();
        }
    }

    pub fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.is_some() { self.close_settings(window, cx) } else { self.open_settings(window, cx) }
    }

    /// ⌘K → Reset terminal settings to defaults: the sheet with its Reset
    /// dialog up (nothing runs until Reset).
    pub fn reset_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(sheet) = self.sheet.as_mut() {
            sheet.confirm = Some(false);
        }
        cx.notify();
    }

    pub(super) fn cancel_reset(&mut self, cx: &mut Context<Self>) {
        if let Some(sheet) = self.sheet.as_mut() {
            sheet.confirm = None;
        }
        cx.notify();
    }

    /// What Reset runs now: the changed settings back to their defaults,
    /// COLUMN formats cleared, and the variables too when `also_vars`.
    pub fn reset_commands(&self, also_vars: bool) -> Vec<String> {
        self.console.reset_commands(also_vars)
    }

    fn do_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let also_vars = self.sheet.as_mut().and_then(|s| s.confirm.take()).unwrap_or(false);
        let commands = self.reset_commands(also_vars);
        for command in commands {
            self.run_setting(command, window, cx);
        }
        self.set_colour_results(self.colour_default, cx);
        cx.notify();
    }

    /// Sets `key` to `value` by running its command in the transcript.
    pub fn set_setting(&mut self, key: &str, value: &SettingValue, window: &mut Window, cx: &mut Context<Self>) {
        // Jnana's own: no command, nothing in the transcript.
        if key == settings::COLOUR_RESULTS {
            if let SettingValue::Bool(on) = value {
                self.set_colour_results(*on, cx);
            }
            return;
        }
        if let Some(command) = self.console.command_for(key, value) {
            self.run_setting(command, window, cx);
        }
    }

    /// Runs a command for the sheet as its own block ("Terminal settings ·
    /// 14:07:01"); after the run in progress when there is one.
    fn run_setting(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() || self.held || !self.settings_queue.is_empty() {
            self.settings_queue.push_back(command);
        } else {
            self.launch_as(command, true, window, cx);
        }
    }

    /// A text field was left or Enter was pressed: run its value if it
    /// changed and parses as the setting's kind.
    fn apply_text(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.sheet.as_ref().and_then(|s| s.texts.get(key)).cloned() else { return };
        let text = input.read(cx).value().to_string();
        let Some(row) = self.settings_rows().into_iter().find(|r| r.key == key) else { return };
        let Control::Text(now) = &row.control else { return };
        if text.trim() == now.as_str() {
            return;
        }
        let like = self.console.setting_list().into_iter().find(|s| s.key == key).map(|s| s.value);
        if let Some(value) = like.and_then(|like| settings::parse_value(&text, &like)) {
            self.set_setting(key, &value, window, cx);
        } else {
            // Not a value of its kind: show what is set.
            input.update(cx, |i, cx| i.set_value(now.clone(), window, cx));
        }
    }

    /// Makes the text fields of the typed settings, and shows the value now
    /// in each one that isn't being edited (a typed SET updates the sheet).
    pub(super) fn sync_setting_inputs(&mut self, rows: &[Row], window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet.as_mut() else { return };
        let mut made = Vec::new();
        for row in rows {
            let Control::Text(value) = &row.control else { continue };
            match sheet.texts.get(&row.key) {
                Some(input) => {
                    let editing = input.focus_handle(cx).is_focused(window);
                    if !editing && input.read(cx).value().as_ref() != value.as_str() {
                        input.update(cx, |i, cx| i.set_value(value.clone(), window, cx));
                    }
                }
                None => {
                    let input = cx.new(|cx| InputState::new(window, cx).default_value(value.clone()));
                    sheet.texts.insert(row.key.clone(), input.clone());
                    made.push((row.key.clone(), input));
                }
            }
        }
        for (key, input) in made {
            let sub = cx.subscribe_in(&input, window, move |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.apply_text(&key, window, cx);
                }
            });
            if let Some(sheet) = self.sheet.as_mut() {
                sheet._subscriptions.push(sub);
            }
        }
    }

    /// The status header's Settings button: "Settings" and the ochre
    /// "2 changed", with its tooltip (boards 6.1, 6.8).
    pub(super) fn render_settings_button(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (short, _) = settings::changed_words(self.changed_settings());
        let tip_title: SharedString = format!("Terminal settings for {}", self.title).into();
        // QA pass 2: narrow, the icon alone (its tooltip names it).
        let narrow = self.narrow();
        div()
            .id("terminal-settings-tip")
            .flex()
            .flex_none()
            .child(
                Button::new("terminal-settings")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(AppIcon::Settings))
                    .when(!narrow, |b| b.label("Settings"))
                    .selected(self.sheet.is_some())
                    .accessibility_label(tip_title.clone())
                    .when(!short.is_empty(), |b| b.child(div().text_xs().text_color(theme.warning).child(short)))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
            )
            .tooltip(move |window, cx| {
                let title = tip_title.clone();
                Tooltip::element(move |_, cx| {
                    v_flex()
                        .gap(rems(0.1333))
                        .child(div().child(title.clone()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child("also ⌘K → Terminal settings"))
                })
                .build(window, cx)
            })
            .into_any_element()
    }

    /// The sheet, when open.
    pub(super) fn render_settings_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.sheet.as_ref()?;
        let rows = self.settings_rows();
        self.sync_setting_inputs(&rows, window, cx);
        let sheet = self.sheet.as_ref()?;
        let theme = cx.theme().clone();
        let filter_text = sheet.filter.read(cx).value().to_string();
        let (_, changed_long) = settings::changed_words(settings::changed(&rows));
        let connection = self.connection_name(cx);
        let client = match self.engine {
            jnana_db::Engine::Postgres => "psql",
            jnana_db::Engine::MySql => "mysql client",
            jnana_db::Engine::Oracle => "SQL*Plus / SQLcl",
        };
        let columns: Vec<AnyElement> = settings::columns(self.engine)
            .iter()
            .map(|groups| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(rems(0.9333))
                    .children(groups.iter().filter_map(|g| {
                        let shown: Vec<&Row> = rows.iter().filter(|r| r.group == *g && settings::matches(r, &filter_text)).collect();
                        let add = settings::add_action(self.engine, *g).filter(|_| filter_text.trim().is_empty());
                        if shown.is_empty() && add.is_none() {
                            return None;
                        }
                        Some(
                            v_flex()
                                .child(
                                    div()
                                        .mb(rems(0.1333))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.muted_foreground)
                                        .child(settings::group_label(*g).to_uppercase()),
                                )
                                .children(shown.into_iter().map(|r| self.render_setting_row(r, cx)))
                                .when_some(add, |d, (label, template)| {
                                    d.child(
                                        div().mt_1().child(
                                            Button::new(SharedString::from(format!("settings-add-{}", settings::group_label(*g))))
                                                .ghost()
                                                .xsmall()
                                                .icon(Icon::new(AppIcon::Add))
                                                .label(label)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    // Its command goes to the prompt to finish and run.
                                                    this.set_input(template, window, cx);
                                                    this.focus_prompt(window, cx);
                                                })),
                                        ),
                                    )
                                }),
                        )
                    }))
                    .into_any_element()
            })
            .collect();
        let confirm = sheet.confirm.map(|also| self.render_reset_dialog(also, &rows, cx));
        Some(
            v_flex()
                .id("terminal-settings-sheet")
                .relative()
                .w(rems(SHEET_REMS))
                .flex_none()
                .h_full()
                .bg(theme.background)
                .border_l_1()
                .border_color(theme.border)
                .font_family(theme.font_family.clone())
                .text_sm()
                .child(
                    h_flex()
                        .flex_none()
                        .justify_between()
                        .gap_3()
                        .pt(rems(0.8))
                        .pr(rems(0.6667))
                        .pb(rems(0.5333))
                        .pl(rems(1.2))
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap(rems(0.1333))
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Terminal settings"))
                                .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} on {connection} · {client}", self.title))),
                        )
                        .child(
                            Button::new("terminal-settings-close")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(AppIcon::Close))
                                .accessibility_label("Close terminal settings")
                                .on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx))),
                        ),
                )
                .child(div().flex_none().px(rems(1.2)).pb(rems(0.6667)).text_xs().text_color(theme.muted_foreground).child(
                    "Only this terminal: nothing here, and no command typed in it, changes another terminal. Kept with the terminal across restarts. Changing a value runs its command in the transcript.",
                ))
                .child(
                    h_flex()
                        .flex_none()
                        .gap_3()
                        .px(rems(1.2))
                        .pb(rems(0.6667))
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            div().flex_1().child(
                                Input::new(&sheet.filter)
                                    .small()
                                    .prefix(Icon::new(AppIcon::Search).xsmall().text_color(theme.muted_foreground))
                                    .aria_label("Filter settings"),
                            ),
                        )
                        .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(changed_long)),
                )
                .child(
                    h_flex()
                        .id("terminal-settings-body")
                        .flex_1()
                        .min_h_0()
                        .items_start()
                        .overflow_y_scroll()
                        .gap(rems(1.6))
                        .pt(rems(0.8))
                        .px(rems(1.2))
                        .pb(rems(1.0667))
                        .children(columns),
                )
                .children(confirm)
                .child(
                    h_flex()
                        .flex_none()
                        .justify_between()
                        .h(rems(3.2))
                        .pl(rems(0.9333))
                        .pr(rems(0.8))
                        .border_t_1()
                        .border_color(theme.border)
                        .bg(theme.title_bar)
                        .child(
                            Button::new("terminal-settings-defaults")
                                .ghost()
                                .xsmall()
                                .text_color(theme.primary)
                                .label("Defaults: Preferences › Terminal")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(TerminalEvent::OpenTerminalPreferences))),
                        )
                        .child(
                            Button::new("terminal-settings-reset")
                                .outline()
                                .xsmall()
                                .label("Reset to defaults")
                                .on_click(cx.listener(|this, _, window, cx| this.reset_settings(window, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// One row: label and tag over the command, the control at the right.
    fn render_setting_row(&self, row: &Row, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = |part: &str| SharedString::from(format!("setting-{part}-{}", row.key));
        let tag = row.tag.text();
        let tag_el = div()
            .flex_none()
            .px(rems(0.4))
            .rounded(theme.radius)
            .text_xs()
            .whitespace_nowrap()
            .when(row.tag.is_change(), |d| d.text_color(theme.warning).bg(jnana_ui::tokens::warning_tint(cx)))
            .when(!row.tag.is_change(), |d| d.text_color(theme.muted_foreground))
            .child(tag);
        let key = row.key.clone();
        let reset = row.can_reset().then(|| {
            let (key, default) = (key.clone(), row.default.clone());
            let label: SharedString = format!("Back to the default, {}", settings::word(&row.default, self.engine)).into();
            Button::new(id("reset"))
                .ghost()
                .xsmall()
                .icon(Icon::new(AppIcon::Reset))
                .accessibility_label(label.clone())
                .tooltip(label)
                .on_click(cx.listener(move |this, _, window, cx| this.set_setting(&key, &default, window, cx)))
                .into_any_element()
        });
        let mono = theme.mono_font_family.clone();
        let control: AnyElement = match &row.control {
            Control::Switch(on) => {
                let (key, on) = (key.clone(), *on);
                Switch::new(id("switch"))
                    .checked(on)
                    .small()
                    .accessibility_label(row.label.clone())
                    .on_change(cx.listener(move |this, value: &bool, window, cx| this.set_setting(&key, &SettingValue::Bool(*value), window, cx)))
                    .into_any_element()
            }
            Control::Choice { value, options } => {
                let tab = cx.weak_entity();
                let (key, options, current) = (key.clone(), options.clone(), value.clone());
                Button::new(id("choice"))
                    .outline()
                    .xsmall()
                    .w(rems(7.4667))
                    .font_family(mono.clone())
                    .label(value.clone())
                    .dropdown_caret(true)
                    .accessibility_label(format!("{}: {value}", row.label))
                    .dropdown_menu(move |mut menu, _, _| {
                        for option in &options {
                            let (tab, key, option, all) = (tab.clone(), key.clone(), option.clone(), options.clone());
                            menu = menu.item(PopupMenuItem::new(option.clone()).checked(option == current).on_click(move |_, window, cx| {
                                let value = SettingValue::Choice { value: option.clone(), options: all.clone() };
                                _ = tab.update(cx, |t, cx| t.set_setting(&key, &value, window, cx));
                            }));
                        }
                        menu
                    })
                    .into_any_element()
            }
            Control::Text(value) => match self.sheet.as_ref().and_then(|s| s.texts.get(&row.key)) {
                Some(input) => div()
                    .w(rems(if value.chars().count() > 10 { 12.5333 } else { 5.0667 }))
                    .font_family(mono.clone())
                    .child(Input::new(input).xsmall().aria_label(row.label.clone()))
                    .into_any_element(),
                None => div().font_family(mono.clone()).text_xs().child(value.clone()).into_any_element(),
            },
            Control::ReadOnly(value) => div().font_family(mono.clone()).text_xs().text_color(theme.muted_foreground).whitespace_nowrap().child(value.clone()).into_any_element(),
            Control::Entry(value) => {
                let remove = row.remove.clone();
                h_flex()
                    .gap_1()
                    .child(div().font_family(mono.clone()).text_xs().whitespace_nowrap().child(value.clone()))
                    .when_some(remove, |d, command| {
                        let label: SharedString = format!("Remove: runs {command}").into();
                        d.child(
                            Button::new(id("remove"))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(AppIcon::Close))
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .on_click(cx.listener(move |this, _, window, cx| this.run_setting(command.clone(), window, cx))),
                        )
                    })
                    .into_any_element()
            }
        };
        h_flex()
            .id(id("row"))
            .justify_between()
            .gap(rems(0.6667))
            .min_h(rems(2.8))
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .min_w_0()
                    .gap(rems(0.1333))
                    .child(h_flex().gap(rems(0.4)).min_w_0().child(div().min_w_0().truncate().child(row.label.clone())).child(tag_el))
                    .child(div().font_family(mono.clone()).text_xs().text_color(theme.muted_foreground).truncate().child(row.command.clone())),
            )
            .child(h_flex().flex_none().gap_1().children(reset).child(control))
            .into_any_element()
    }

    /// Reset to defaults (6.7): the commands it will run, the variables kept
    /// unless the box is ticked, Cancel (Esc) and Reset.
    fn render_reset_dialog(&self, also_vars: bool, rows: &[Row], cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let commands = self.reset_commands(also_vars);
        let variables: Vec<String> = rows.iter().filter(|r| r.is_variable()).map(|r| r.label.clone()).collect();
        let text = if commands.is_empty() {
            "Nothing to reset: every setting is at its default."
        } else {
            "Each setting changed here goes back to its default from Preferences › Terminal. Jnana runs these commands in the transcript:"
        };
        v_flex()
            .id("terminal-settings-reset-dialog")
            .role(gpui_kit::Role::AlertDialog)
            .aria_label("Reset to defaults")
            .flex_none()
            .gap_2()
            .mx(rems(1.2))
            .mb(rems(0.8))
            .px(rems(0.9333))
            .py(rems(0.8))
            .rounded(theme.radius_lg)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Reset {} to the defaults?", self.title)))
            .child(div().text_xs().text_color(theme.muted_foreground).child(text))
            .when(!commands.is_empty(), |d| {
                d.child(
                    v_flex()
                        .px(rems(0.6667))
                        .py(rems(0.4))
                        .rounded(theme.radius)
                        .bg(theme.title_bar)
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .children(commands.iter().map(|c| div().whitespace_nowrap().child(c.clone()))),
                )
            })
            .when(!variables.is_empty(), |d| {
                d.child(
                    Checkbox::new("terminal-reset-also-vars")
                        .label(settings::also_remove_text(&variables))
                        .checked(also_vars)
                        .on_change(cx.listener(|this, v: &bool, _, cx| {
                            if let Some(sheet) = this.sheet.as_mut() {
                                sheet.confirm = Some(*v);
                            }
                            cx.notify();
                        })),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("terminal-reset-cancel")
                            .outline()
                            .xsmall()
                            .label("Cancel")
                            .child(div().text_xs().text_color(theme.muted_foreground).child("Esc"))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_reset(cx))),
                    )
                    .child(
                        Button::new("terminal-reset-run")
                            .primary()
                            .xsmall()
                            .label("Reset")
                            .disabled(commands.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| this.do_reset(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

/// The filter's hint, with names from the engine's own settings.
fn filter_hint(engine: jnana_db::Engine) -> &'static str {
    match engine {
        jnana_db::Engine::Oracle => "Filter, e.g. LINESIZE or null",
        jnana_db::Engine::Postgres => "Filter, e.g. null or border",
        jnana_db::Engine::MySql => "Filter, e.g. vertical or tee",
    }
}
