//! The start of a new connection: paste a connection string, pick an engine,
//! find local databases, or enter details manually. [`StartPanel`] is the
//! content, shared by the dialog's first step and [`StartView`], the window
//! the shell shows on first run.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, h_flex,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    progress::Progress,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _,
};
use jnana_db::Engine;

use super::style::{cv, field, hint, label, panel};
use super::{CONTEXT, Entry, Mode, PasteConnectionString, logic, open_with};
use crate::core_api::{self, Found, ParsedConnection};

#[derive(Debug, Clone)]
pub(crate) enum StartEvent {
    /// A string was pasted and read: show it in the form.
    Pasted(ParsedConnection),
    /// Enter on a typed string: fill the form and connect.
    Submitted(ParsedConnection),
    Engine(Engine),
    Manual,
    Local(Found),
}

pub(crate) enum Scan {
    Idle,
    Scanning,
    Found(Vec<Found>),
    Nothing,
}

pub struct StartPanel {
    /// On the first-run window rather than in the dialog.
    first_run: bool,
    paste: Entity<InputState>,
    paste_error: Option<String>,
    was_empty: bool,
    scan: Scan,
    _scan_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StartEvent> for StartPanel {}

impl StartPanel {
    pub(crate) fn new(first_run: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let paste = cx.new(|cx| InputState::new(window, cx).placeholder("postgres://user@host:5432/database"));
        let subscriptions = vec![cx.subscribe_in(&paste, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.on_change(cx),
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            _ => {}
        })];
        Self { first_run, paste, paste_error: None, was_empty: true, scan: Scan::Idle, _scan_task: None, _subscriptions: subscriptions }
    }

    /// A change from empty to a readable string is a paste: fill the form.
    fn on_change(&mut self, cx: &mut Context<Self>) {
        let text = self.paste.read(cx).value().to_string();
        let was_empty = std::mem::replace(&mut self.was_empty, text.trim().is_empty());
        self.paste_error = None;
        if was_empty
            && text.trim().len() > 3
            && let Ok(parsed) = core_api::connection_string(&text)
        {
            cx.emit(StartEvent::Pasted(parsed));
        }
        cx.notify();
    }

    /// Enter: read what was typed and connect.
    pub(crate) fn submit(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.paste.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        match core_api::connection_string(&text) {
            Ok(parsed) => cx.emit(StartEvent::Submitted(parsed)),
            Err(e) => self.paste_error = Some(e),
        }
        cx.notify();
    }

    /// Shows `text` in the field with the reason it can't be read.
    pub(crate) fn show_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let error = core_api::connection_string(text).err();
        self.was_empty = false;
        self.paste.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
        self.paste_error = error;
        cx.notify();
    }

    /// ⌘V on the start screen outside the field.
    fn paste_clipboard(&mut self, _: &PasteConnectionString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        match core_api::connection_string(&text) {
            Ok(parsed) => cx.emit(StartEvent::Pasted(parsed)),
            Err(_) => self.show_text(&text, window, cx),
        }
    }

    pub(crate) fn scan(&mut self, cx: &mut Context<Self>) {
        self.scan = Scan::Scanning;
        let task = cx.background_spawn(async { core_api::local() });
        self._scan_task = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            _ = this.update(cx, |this, cx| {
                this.scan = if found.is_empty() { Scan::Nothing } else { Scan::Found(found) };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_engines(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let tiles = Engine::ALL.iter().map(|engine| {
            let engine = *engine;
            let name = match engine {
                Engine::MySql => "MySQL / MariaDB",
                e => e.label(),
            };
            Button::new(gpui_kit::ElementId::Name(format!("engine-tile-{}", engine.short()).into()))
                .outline()
                .flex_1()
                .min_w_0()
                .h(cv(52.))
                .justify_start()
                .accessibility_label(name)
                .child(
                    v_flex()
                        .items_start()
                        .gap(cv(2.))
                        .child(div().font_weight(FontWeight::MEDIUM).child(name))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(engine.default_port().to_string())),
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(StartEvent::Engine(engine))))
        });
        field(label("Or start with an engine"), h_flex().gap_2().children(tiles))
    }

    fn render_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let scanning = matches!(self.scan, Scan::Scanning);
        let find = Button::new("find-local")
            .icon(IconName::Search)
            .label("Find local databases")
            .disabled(scanning)
            .on_click(cx.listener(|this, _, _, cx| this.scan(cx)));
        let find = if self.first_run { find.outline() } else { find.ghost() };
        h_flex().gap_2().child(find).child(
            Button::new("enter-manually")
                .ghost()
                .icon(Icon::new(gpui_kit::assets::IconName::Pencil))
                .label("Enter details manually")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(StartEvent::Manual))),
        )
    }

    fn render_scan(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let theme = cx.theme().clone();
        Some(match &self.scan {
            Scan::Idle => return None,
            Scan::Scanning => panel(&theme)
                .id("local-scanning")
                .flex_row()
                .items_center()
                .gap_3()
                .p_3()
                .child(gpui_kit::component::spinner::Spinner::new().small())
                .child(
                    v_flex()
                        .flex_1()
                        .gap(cv(2.))
                        .text_sm()
                        .child(div().font_weight(FontWeight::MEDIUM).child("Checking localhost and Docker…"))
                        .child(hint("Ports 5432, 3306 and 1521, and running containers", &theme)),
                )
                .child(div().w(cv(96.)).flex_none().child(Progress::new("local-progress").loading(true).accessibility_label("Scanning")))
                .into_any_element(),
            Scan::Nothing => panel(&theme)
                .id("local-none")
                .gap_1()
                .p_3()
                .text_sm()
                .child(div().font_weight(FontWeight::MEDIUM).child("Nothing found on this computer."))
                .child(hint("Is the database running in Docker or on another port?", &theme))
                .child(
                    h_flex()
                        .gap_2()
                        .pt_1()
                        .child(
                            Button::new("none-manual")
                                .outline()
                                .label("Enter details manually")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(StartEvent::Manual))),
                        )
                        .child(Button::new("none-rescan").ghost().label("Scan again").on_click(cx.listener(|this, _, _, cx| this.scan(cx)))),
                )
                .into_any_element(),
            Scan::Found(found) => {
                let count = found.len();
                let rows = found.iter().map(|f| {
                    let found = f.clone();
                    let place = match (&f.container, &f.database) {
                        (Some(c), Some(db)) => format!("Docker “{c}” · {} / {db}", f.port),
                        (Some(c), None) => format!("Docker “{c}” · {}", f.port),
                        (None, Some(db)) => format!("{}:{} · {db}", f.host, f.port),
                        (None, None) => format!("{}:{}", f.host, f.port),
                    };
                    Button::new(gpui_kit::ElementId::Name(format!("found-{}", f.port).into()))
                        .ghost()
                        .w_full()
                        .h_auto()
                        .py_2()
                        .px_2()
                        .justify_start()
                        .accessibility_label(format!("{} on {}", f.product, place))
                        .child(
                            h_flex()
                                .w_full()
                                .gap(cv(10.))
                                .child(glyph(f.engine, &theme))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start()
                                        .gap(cv(2.))
                                        .child(
                                            h_flex()
                                                .child(div().font_weight(FontWeight::MEDIUM).child(f.product.clone()))
                                                .when_some(f.version.clone(), |row, v| {
                                                    row.child(div().text_color(theme.muted_foreground).child(format!(" · {v}")))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(theme.mono_font_family.clone())
                                                .text_color(theme.muted_foreground)
                                                .child(place),
                                        ),
                                )
                                .child(Icon::new(IconName::ChevronRight).small().text_color(theme.muted_foreground)),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(StartEvent::Local(found.clone()))))
                });
                panel(&theme)
                    .id("local-found")
                    .text_sm()
                    .child(
                        h_flex()
                            .justify_between()
                            .h(cv(34.))
                            .pl_3()
                            .pr(cv(6.))
                            .text_xs()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().font_weight(FontWeight::MEDIUM).child(format!("Found {count} on this computer")))
                            .child(
                                Button::new("rescan")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::RefreshCw)
                                    .tooltip("Scan again")
                                    .accessibility_label("Scan again")
                                    .on_click(cx.listener(|this, _, _, cx| this.scan(cx))),
                            ),
                    )
                    .child(v_flex().p_1().children(rows))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .border_t_1()
                            .border_color(theme.border)
                            .child("Scanned ports 5432, 3306 and 1521 and running Docker containers."),
                    )
                    .into_any_element()
            }
        })
    }
}

/// The two-letter engine mark on a muted square.
pub(crate) fn glyph(engine: Engine, theme: &gpui_kit::component::Theme) -> impl IntoElement + use<> {
    div()
        .size(cv(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.radius)
        .bg(theme.muted)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .font_family(theme.mono_font_family.clone())
        .child(logic::engine_glyph(engine))
}

impl Focusable for StartPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.paste.read(cx).focus_handle(cx)
    }
}

impl Render for StartPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let paste_hint = match &self.paste_error {
            Some(e) => div().text_xs().text_color(theme.danger).child(e.clone()),
            None => hint("A URL, JDBC string, psql or mysql command, or a .env line. Pasting anywhere in this window lands here.", &theme),
        };
        v_flex()
            .id("start")
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::paste_clipboard))
            .w_full()
            .gap(cv(20.))
            .child(
                field(
                    label("Paste a connection string"),
                    Input::new(&self.paste)
                        .id("paste")
                        .h(cv(64.))
                        .font_family(theme.mono_font_family.clone())
                        .aria_label("Paste a connection string"),
                )
                .child(paste_hint),
            )
            .child(self.render_engines(cx))
            .child(self.render_actions(cx))
            .children(self.render_scan(cx))
    }
}

/// The first-run window content: no saved connections yet, so the start
/// screen is the window. The shell places it between its title bar and
/// status bar ("No connections yet").
pub struct StartView {
    panel: Entity<StartPanel>,
    _subscriptions: Vec<Subscription>,
}

impl StartView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panel = cx.new(|cx| StartPanel::new(true, window, cx));
        let subscriptions = vec![cx.subscribe_in(&panel, window, |_, _, event: &StartEvent, window, cx| {
            let (entry, connect) = match event.clone() {
                StartEvent::Pasted(p) => (Entry::Pasted(p), false),
                StartEvent::Submitted(p) => (Entry::Pasted(p), true),
                StartEvent::Engine(e) => (Entry::Engine(e), false),
                StartEvent::Manual => (Entry::ChooseEngine, false),
                StartEvent::Local(f) => (Entry::Local(f), false),
            };
            open_with(Mode::New, entry, connect, window, cx);
        })];
        Self { panel, _subscriptions: subscriptions }
    }

    /// Starts finding local databases (the window's own button does too).
    pub fn find_local(&mut self, cx: &mut Context<Self>) {
        self.panel.update(cx, |p, cx| p.scan(cx));
    }
}

impl Focusable for StartView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.panel.read(cx).focus_handle(cx)
    }
}

impl Render for StartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div().size_full().flex().items_center().justify_center().bg(theme.background).child(
            v_flex()
                .w(cv(super::style::DIALOG_WIDTH))
                .gap(cv(20.))
                .child(
                    v_flex()
                        .gap(cv(6.))
                        .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Where’s your database?"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Jnana talks to PostgreSQL, MySQL, MariaDB and Oracle directly. Nothing else to install."),
                        ),
                )
                .child(self.panel.clone()),
        )
    }
}
