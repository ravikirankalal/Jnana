//! The New/Edit connection dialog.

use std::cell::Cell;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    form::{Field, Form},
    h_flex,
    input::{Input, InputEvent, InputState},
    spinner::Spinner,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{ConnectionProfile, Engine, fmt, store::PasswordStorage};
use uuid::Uuid;

use crate::Connections;

enum TestState {
    Idle,
    Testing,
    Passed { elapsed: std::time::Duration, version: String },
    Failed(String),
}

struct ConnectionForm {
    id: Uuid,
    is_new: bool,
    engine: Engine,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    database: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    tls: bool,
    /// The password already saved for this profile, kept unless the user replaces it.
    saved_password: Option<String>,
    test: TestState,
    validation: Option<SharedString>,
    _test_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Opens the connection dialog: a new profile, or `edit` to change a saved one.
pub fn open_connection_dialog(edit: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let existing = edit.and_then(|id| Connections::global(cx).read(cx).profile(id).cloned());
    let form = cx.new(|cx| ConnectionForm::new(existing, window, cx));
    let title: SharedString = if form.read(cx).is_new { "New connection".into() } else { "Edit connection".into() };
    let width = rems(32.5).to_pixels(window.rem_size());
    let initial_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            form.read(cx).name.focus_handle(cx).focus(window, cx);
        }
        dialog
            .w(width)
            .title(
                v_flex()
                    .gap_1()
                    .child(title.clone())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::NORMAL)
                            .text_color(cx.theme().muted_foreground)
                            .child("Jnana talks to the server directly. No client libraries needed, Oracle included."),
                    ),
            )
            .child(form.clone())
    });
}

impl ConnectionForm {
    fn new(existing: Option<ConnectionProfile>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let is_new = existing.is_none();
        let profile = existing.unwrap_or_else(|| ConnectionProfile::new(Engine::Postgres));
        let input = |value: String, placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let name = input(profile.name.clone(), "Production replica", window, cx);
        let host = input(profile.host.clone(), "localhost", window, cx);
        let port = input(profile.port.to_string(), "", window, cx);
        let database = input(profile.database.clone(), "", window, cx);
        let user = input(profile.user.clone(), "", window, cx);
        let saved_password = (!is_new && !profile.password.is_empty()).then(|| profile.password.clone());
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut subscriptions = Vec::new();
        for field in [&name, &host, &port, &database, &user, &password] {
            subscriptions.push(cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save_and_connect(window, cx),
                InputEvent::Change => {
                    if !matches!(this.test, TestState::Idle | TestState::Testing) {
                        this.test = TestState::Idle;
                        cx.notify();
                    }
                }
                _ => {}
            }));
        }
        Self {
            id: profile.id,
            is_new,
            engine: profile.engine,
            name,
            host,
            port,
            database,
            user,
            password,
            tls: profile.tls,
            saved_password,
            test: TestState::Idle,
            validation: None,
            _test_task: None,
            _subscriptions: subscriptions,
        }
    }

    fn value(state: &Entity<InputState>, cx: &App) -> String {
        state.read(cx).value().trim().to_string()
    }

    /// Switches engine; fields still holding the previous engine's defaults follow.
    fn set_engine(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.engine;
        if old == engine {
            return;
        }
        let swap = |state: &Entity<InputState>, old_default: String, new_default: String, window: &mut Window, cx: &mut Context<Self>| {
            let current = state.read(cx).value().trim().to_string();
            if current.is_empty() || current == old_default {
                state.update(cx, |s, cx| s.set_value(new_default, window, cx));
            }
        };
        swap(&self.port, old.default_port().to_string(), engine.default_port().to_string(), window, cx);
        swap(&self.database, old.default_database().into(), engine.default_database().into(), window, cx);
        swap(&self.user, old.default_user().into(), engine.default_user().into(), window, cx);
        self.engine = engine;
        self.test = TestState::Idle;
        cx.notify();
    }

    fn profile(&mut self, cx: &App) -> Option<ConnectionProfile> {
        let port = Self::value(&self.port, cx);
        let Ok(port) = port.parse::<u16>() else {
            self.validation = Some("Port must be a number from 1 to 65535.".into());
            return None;
        };
        let host = Self::value(&self.host, cx);
        if host.is_empty() {
            self.validation = Some("Enter the server’s host name or address.".into());
            return None;
        }
        self.validation = None;
        Some(ConnectionProfile {
            id: self.id,
            name: Self::value(&self.name, cx),
            engine: self.engine,
            host,
            port,
            database: Self::value(&self.database, cx),
            user: Self::value(&self.user, cx),
            password: match &self.saved_password {
                Some(saved) => saved.clone(),
                None => self.password.read(cx).value().to_string(),
            },
            tls: self.tls,
        })
    }

    fn test_connection(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.profile(cx) else {
            cx.notify();
            return;
        };
        self.test = TestState::Testing;
        let connections = Connections::global(cx);
        let fut = connections.read(cx).test_profile(profile, cx);
        self._test_task = Some(cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = connections.update(cx, |c, cx| c.notify_activity(cx));
            _ = this.update(cx, |this, cx| {
                this.test = match result {
                    Ok((elapsed, version)) => TestState::Passed { elapsed, version },
                    Err(e) => TestState::Failed(e),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_and_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profile(cx) else {
            cx.notify();
            return;
        };
        let id = profile.id;
        let connections = Connections::global(cx);
        connections.update(cx, |c, cx| {
            c.save_profile(profile, cx);
            c.disconnect(id, cx);
            c.set_active(id, cx);
        });
        window.close_dialog(cx);
    }

    fn render_test_result(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme();
        let row = h_flex().gap_2().items_start().text_sm();
        Some(match &self.test {
            TestState::Idle => return None,
            TestState::Testing => row
                .text_color(theme.muted_foreground)
                .child(Spinner::new().small())
                .child("Connecting…"),
            TestState::Passed { elapsed, version } => row
                .text_color(theme.foreground)
                .child(Icon::new(IconName::Check).small().text_color(theme.success))
                .child(
                    h_flex()
                        .gap_1()
                        .child("Connected in")
                        .child(div().font_family(theme.mono_font_family.clone()).child(fmt::duration(*elapsed)))
                        .child(format!("to {version}")),
                ),
            TestState::Failed(message) => row
                .text_color(theme.danger)
                .child(Icon::new(IconName::CircleX).small().flex_none())
                .child(div().flex_1().min_w_0().child(message.clone())),
        })
    }
}

impl ConnectionForm {
    /// A saved password is never shown: the field reads "•••• saved" until the
    /// user chooses to replace it.
    fn render_password(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        if self.saved_password.is_none() {
            return Input::new(&self.password).mask_toggle().into_any_element();
        }
        h_flex()
            .gap_2()
            .h_full()
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .font_family(cx.theme().mono_font_family.clone())
                    .child("•••• saved"),
            )
            .child(
                Button::new("replace-password")
                    .small()
                    .label("Replace")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.saved_password = None;
                        this.password.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

impl Render for ConnectionForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let engine_ix = Engine::ALL.iter().position(|e| *e == self.engine).unwrap_or(0);
        let testing = matches!(self.test, TestState::Testing);
        let _ = window;
        let storage_note = Connections::global(cx).read(cx).password_storage().map(|storage| match storage {
            PasswordStorage::Keychain => "Saved in your system keychain",
            PasswordStorage::File => "Saved in a file only your user can read (no system keychain found)",
        });
        v_flex()
            .gap_4()
            .child(
                Field::new().label("Engine").child(
                    TabBar::new("engine")
                        .segmented()
                        .selected_index(engine_ix)
                        .on_click(cx.listener(|this, ix: &usize, window, cx| {
                            if let Some(engine) = Engine::ALL.get(*ix) {
                                this.set_engine(*engine, window, cx);
                            }
                        }))
                        .children(Engine::ALL.iter().map(|e| Tab::new().label(e.label()))),
                ),
            )
            .child(
                Form::new()
                    .columns(4)
                    .child(Field::new().label("Name").col_span(4).child(Input::new(&self.name)))
                    .child(Field::new().label("Host").col_span(3).child(Input::new(&self.host)))
                    .child(Field::new().label("Port").col_span(1).child(Input::new(&self.port)))
                    .child(
                        Field::new()
                            .label(self.engine.database_label())
                            .col_span(4)
                            .child(Input::new(&self.database)),
                    )
                    .child(Field::new().label("User").col_span(2).child(Input::new(&self.user)))
                    .child(
                        Field::new()
                            .label("Password")
                            .col_span(2)
                            .child(self.render_password(cx)),
                    )
                    .children(storage_note.map(|note| {
                        Field::new()
                            .col_span(4)
                            .label_indent(false)
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(note))
                    }))
                    .child(
                        Field::new().col_span(4).label_indent(false).child(
                            Checkbox::new("tls")
                                .label("Require TLS")
                                .checked(self.tls)
                                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                    this.tls = *checked;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .when_some(self.validation.clone(), |this, message| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(message))
            })
            .children(self.render_test_result(cx))
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("test")
                            .outline()
                            .label("Test connection")
                            .disabled(testing)
                            .on_click(cx.listener(|this, _, _, cx| this.test_connection(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("cancel")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save")
                            .primary()
                            .label("Save and connect")
                            .on_click(cx.listener(|this, _, window, cx| this.save_and_connect(window, cx))),
                    ),
            )
    }
}
