//! The New/Edit connection dialog.

use std::cell::Cell;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    form::{Field, Form},
    h_flex,
    input::{Input, InputEvent, InputState},
    spinner::Spinner,
    radio::RadioGroup,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{ConnectionProfile, Engine, Environment, fmt, store::PasswordStorage};
use jnana_ui::AppIcon;
use uuid::Uuid;

use crate::Connections;

enum TestState {
    Idle,
    Testing,
    Passed { elapsed: std::time::Duration, version: String },
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryMode {
    Host,
    Url,
}

struct ConnectionForm {
    id: Uuid,
    mode: EntryMode,
    url: Entity<InputState>,
    /// The parser's message for the current URL, shown verbatim under it.
    url_error: Option<String>,
    /// Whether the current URL carries its own password.
    url_has_password: bool,
    is_new: bool,
    engine: Engine,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    database: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    tls: bool,
    environment: Option<Environment>,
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

/// Example URL for an engine, used as the placeholder.
fn url_example(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres://user@localhost:5432/shop",
        Engine::MySql => "mysql://root@localhost:3306/shop",
        Engine::Oracle => "oracle://system@localhost:1521/FREEPDB1",
    }
}

/// A URL with a scheme picks its own engine; without one (Oracle EZConnect
/// `host:port/service`) it is read for the selected engine.
fn parse_url(engine: Engine, text: &str) -> Result<ConnectionProfile, String> {
    let parsed = if text.contains("://") {
        ConnectionProfile::from_url(text)
    } else {
        ConnectionProfile::from_url_for(engine, text)
    };
    parsed.map_err(|e| format!("{e:#}"))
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
        let url = cx.new(|cx| InputState::new(window, cx).placeholder(url_example(profile.engine)));
        let mut subscriptions = vec![cx.subscribe_in(&url, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save_and_connect(window, cx),
            InputEvent::Change => this.on_url_changed(cx),
            _ => {}
        })];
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
            mode: EntryMode::Host,
            url,
            url_error: None,
            url_has_password: false,
            is_new,
            engine: profile.engine,
            name,
            host,
            port,
            database,
            user,
            password,
            tls: profile.tls_mode.requires_tls(),
            environment: profile.environment,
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
        self.url.update(cx, |s, cx| s.set_placeholder(url_example(engine), window, cx));
        self.test = TestState::Idle;
        cx.notify();
    }

    /// Re-parses the URL: the engine follows its scheme, errors show inline.
    fn on_url_changed(&mut self, cx: &mut Context<Self>) {
        let text = Self::value(&self.url, cx);
        if text.is_empty() {
            self.url_error = None;
            self.url_has_password = false;
        } else {
            match parse_url(self.engine, &text) {
                Ok(parsed) => {
                    self.url_error = None;
                    self.url_has_password = !parsed.password.is_empty();
                    self.engine = parsed.engine;
                }
                Err(e) => self.url_error = Some(e),
            }
        }
        self.test = TestState::Idle;
        cx.notify();
    }

    fn set_mode(&mut self, mode: EntryMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == self.mode {
            return;
        }
        match mode {
            EntryMode::Url => {
                // The URL never carries the password: it stays in its own field.
                let Some(profile) = self.host_profile(cx) else {
                    cx.notify();
                    return;
                };
                let url = profile.to_url(false);
                self.url.update(cx, |s, cx| s.set_value(url, window, cx));
                self.url_error = None;
                self.url_has_password = false;
            }
            EntryMode::Host => {
                let text = Self::value(&self.url, cx);
                if !text.is_empty() {
                    match parse_url(self.engine, &text) {
                        Ok(parsed) => self.fill_from(&parsed, window, cx),
                        Err(e) => {
                            self.url_error = Some(e);
                            cx.notify();
                            return;
                        }
                    }
                }
            }
        }
        self.mode = mode;
        self.validation = None;
        cx.notify();
    }

    fn fill_from(&mut self, parsed: &ConnectionProfile, window: &mut Window, cx: &mut Context<Self>) {
        self.engine = parsed.engine;
        let set = |state: &Entity<InputState>, value: String, window: &mut Window, cx: &mut Context<Self>| {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        };
        set(&self.host, parsed.host.clone(), window, cx);
        set(&self.port, parsed.port.to_string(), window, cx);
        set(&self.database, parsed.database.clone(), window, cx);
        set(&self.user, parsed.user.clone(), window, cx);
        if !parsed.password.is_empty() {
            self.saved_password = None;
            set(&self.password, parsed.password.clone(), window, cx);
        }
        if parsed.tls_mode.requires_tls() {
            self.tls = true;
        }
    }

    fn password_value(&self, cx: &App) -> String {
        match &self.saved_password {
            Some(saved) => saved.clone(),
            None => self.password.read(cx).value().to_string(),
        }
    }

    fn profile(&mut self, cx: &App) -> Option<ConnectionProfile> {
        match self.mode {
            EntryMode::Host => self.host_profile(cx),
            EntryMode::Url => self.url_profile(cx),
        }
    }

    fn url_profile(&mut self, cx: &App) -> Option<ConnectionProfile> {
        let text = Self::value(&self.url, cx);
        if text.is_empty() {
            self.validation = Some("Enter a connection URL.".into());
            return None;
        }
        let mut parsed = match parse_url(self.engine, &text) {
            Ok(p) => p,
            Err(e) => {
                self.url_error = Some(e);
                return None;
            }
        };
        self.validation = None;
        parsed.id = self.id;
        parsed.name = Self::value(&self.name, cx);
        if self.tls {
            parsed.tls_mode = jnana_db::TlsMode::Require;
        }
        parsed.environment = self.environment;
        if parsed.password.is_empty() {
            parsed.password = self.password_value(cx);
        }
        Some(parsed)
    }

    fn host_profile(&mut self, cx: &App) -> Option<ConnectionProfile> {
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
        let mut profile = ConnectionProfile::new(self.engine);
        profile.id = self.id;
        profile.name = Self::value(&self.name, cx);
        profile.host = host;
        profile.port = port;
        profile.database = Self::value(&self.database, cx);
        profile.user = Self::value(&self.user, cx);
        profile.password = self.password_value(cx);
        profile.tls_mode = if self.tls { jnana_db::TlsMode::Require } else { jnana_db::TlsMode::Off };
        profile.environment = self.environment;
        Some(profile)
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
                .child(Icon::new(AppIcon::Success).small().flex_none().text_color(theme.success))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("Connected in {} to {version}", fmt::duration(*elapsed))),
                ),
            TestState::Failed(message) => row
                .text_color(theme.danger)
                .child(Icon::new(AppIcon::Error).small().flex_none())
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

impl ConnectionForm {
    /// What the database is for. Production and staging are marked wherever
    /// the connection appears, so it is never mistaken for a scratch database.
    fn render_environment(&self, cx: &mut Context<Self>) -> Field {
        let selected = match self.environment {
            None => 0,
            Some(env) => Environment::ALL.iter().position(|e| *e == env).map_or(0, |ix| ix + 1),
        };
        let hint = match self.environment {
            Some(Environment::Production) => Some("Marked in red in the tab bar, with a line across the window while it is in front."),
            Some(Environment::Staging) => Some("Marked in amber in the tab bar."),
            _ => None,
        };
        Field::new()
            .label("Environment")
            .col_span(4)
            .child(
                RadioGroup::horizontal("environment")
                    .selected_index(Some(selected))
                    .on_change(cx.listener(|this, ix: &usize, _, cx| {
                        this.environment = ix.checked_sub(1).and_then(|i| Environment::ALL.get(i).copied());
                        cx.notify();
                    }))
                    .child("None")
                    .children(Environment::ALL.iter().map(|e| e.label())),
            )
            .when_some(hint, |field, hint| field.description(hint))
    }

    fn render_fields(&self, storage_note: Option<&'static str>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let mode_ix = if self.mode == EntryMode::Host { 0 } else { 1 };
        let note = |text: &'static str| {
            Field::new()
                .col_span(4)
                .label_indent(false)
                .child(div().text_xs().text_color(theme.muted_foreground).child(text))
        };
        let mut form = Form::new()
            .columns(4)
            .child(Field::new().label("Name").col_span(4).child(Input::new(&self.name)))
            .child(self.render_environment(cx))
            .child(
                Field::new().col_span(4).label("Connect with").child(
                    RadioGroup::horizontal("entry-mode")
                        .selected_index(Some(mode_ix))
                        .on_change(cx.listener(|this, ix: &usize, window, cx| {
                            let mode = if *ix == 0 { EntryMode::Host } else { EntryMode::Url };
                            this.set_mode(mode, window, cx);
                        }))
                        .child("Host and port")
                        .child("Connection URL"),
                ),
            );
        match self.mode {
            EntryMode::Host => {
                form = form
                    .child(Field::new().label("Host").col_span(3).child(Input::new(&self.host)))
                    .child(Field::new().label("Port").col_span(1).child(Input::new(&self.port)))
                    .child(
                        Field::new()
                            .label(self.engine.database_label())
                            .col_span(4)
                            .child(Input::new(&self.database)),
                    )
                    .child(Field::new().label("User").col_span(2).child(Input::new(&self.user)))
                    .child(Field::new().label("Password").col_span(2).child(self.render_password(cx)))
                    .children(storage_note.map(note));
            }
            EntryMode::Url => {
                form = form.child(
                    Field::new().label("URL").col_span(4).child(
                        Input::new(&self.url).font_family(theme.mono_font_family.clone()),
                    ),
                );
                if let Some(error) = self.url_error.clone() {
                    form = form.child(
                        Field::new()
                            .col_span(4)
                            .label_indent(false)
                            .child(div().text_xs().text_color(theme.danger).child(error)),
                    );
                }
                if self.url_has_password {
                    form = form.child(note("This URL includes a password; it is saved like any other password."));
                } else {
                    form = form
                        .child(Field::new().label("Password").col_span(4).child(self.render_password(cx)))
                        .child(note("Password is kept separately"))
                        .children(storage_note.map(note));
                }
            }
        }
        form.child(
            Field::new().col_span(4).label_indent(false).child(
                Checkbox::new("tls")
                    .label("Require TLS")
                    .checked(self.tls)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.tls = *checked;
                        cx.notify();
                    })),
            ),
        )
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
                    RadioGroup::horizontal("engine")
                        .selected_index(Some(engine_ix))
                        .on_change(cx.listener(|this, ix: &usize, window, cx| {
                            if let Some(engine) = Engine::ALL.get(*ix) {
                                this.set_engine(*engine, window, cx);
                            }
                        }))
                        .children(Engine::ALL.iter().map(|e| e.label())),
                ),
            )
            .child(self.render_fields(storage_note, cx))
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
