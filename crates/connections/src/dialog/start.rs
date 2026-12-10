//! The start of a new connection: paste a connection string, pick an engine,
//! find local databases, or enter details manually. [`StartPanel`] is the
//! content of the dialog's first step. (The window's start view, with what
//! Jnana found on this computer, is `crate::start_view`.)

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
use super::{CONTEXT, PasteConnectionString};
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
    /// Looking is switched off for this run (`JNANA_NO_DISCOVERY`): nothing
    /// was looked for, and it says so (last QA).
    Off,
}

/// The local scan panel's title when it ends with nothing: that nothing
/// was found, or, with looking off, the Start view's words for it.
fn nothing_title(off: bool) -> &'static str {
    if off { crate::start_view::LOOKING_OFF } else { "Nothing found on this computer." }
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
        if crate::discovery::scanning_off() {
            self.scan = Scan::Off;
            cx.notify();
            return;
        }
        self.scan = Scan::Scanning;
        let task = jnana_ui::on_tokio(cx, jnana_db::discover::local());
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
                .child(div().font_weight(FontWeight::MEDIUM).child(nothing_title(false)))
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
            // Looking is off for this run: no Scan again (it would do
            // nothing), only the way to make one.
            Scan::Off => panel(&theme)
                .id("local-off")
                .gap_1()
                .p_3()
                .text_sm()
                .child(div().font_weight(FontWeight::MEDIUM).child(nothing_title(true)))
                .child(hint(crate::start_view::MAKE_ONE, &theme))
                .child(
                    h_flex().pt_1().child(
                        Button::new("off-manual")
                            .outline()
                            .label("Enter details manually")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(StartEvent::Manual))),
                    ),
                )
                .into_any_element(),
            Scan::Found(found) => {
                let count = found.len();
                let rows = found.iter().map(|f| {
                    let found = f.clone();
                    let place = f.location();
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
                                .child(if f.product.contains("MariaDB") {
                                    marks_slot(&[jnana_db::EngineMark::MariaDb], &theme).into_any_element()
                                } else {
                                    glyph(f.engine, &theme).into_any_element()
                                })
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

/// The database's mark (phase 11f), muted; MySQL or MariaDB shows both
/// until the server says which.
pub(crate) fn glyph(engine: Engine, theme: &gpui_kit::component::Theme) -> impl IntoElement + use<> {
    let marks: &[jnana_db::EngineMark] = match engine {
        Engine::Postgres => &[jnana_db::EngineMark::Postgres],
        Engine::MySql => &[jnana_db::EngineMark::MySql, jnana_db::EngineMark::MariaDb],
        Engine::Oracle => &[jnana_db::EngineMark::Oracle],
    };
    marks_slot(marks, theme)
}

/// One mark, or two side by side, in the 28-unit slot.
pub(crate) fn marks_slot(marks: &[jnana_db::EngineMark], theme: &gpui_kit::component::Theme) -> impl IntoElement + use<> {
    let size = if marks.len() > 1 { cv(14.) } else { cv(20.) };
    let dark = theme.is_dark();
    gpui_kit::component::h_flex()
        .min_w(cv(28.))
        .h(cv(28.))
        .flex_none()
        .gap(cv(2.))
        .items_center()
        .justify_center()
        .children(marks.iter().map(move |m| jnana_ui::engine_mark(*m).size(size).text_color(jnana_ui::engine_color(*m, dark))))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Last QA: with looking off for this run, the dialog's local scan says
    /// so in the Start view's words, not "Nothing found".
    #[test]
    fn looking_off_says_so_in_the_start_views_words() {
        assert_eq!(nothing_title(false), "Nothing found on this computer.");
        assert_eq!(nothing_title(true), "Looking for databases on this computer is off for this run.");
        assert_eq!(crate::start_view::MAKE_ONE, "Make one yourself: it takes a host, a user and a password.");
    }
}
