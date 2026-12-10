//! What each step looks like. Copy, order and sizes follow the approved
//! canvas (`ConnDialog.dc.html`); colours come from the theme.

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, WindowExt as _, h_flex,
    button::{Button, ButtonVariants as _},
    input::Input,
    list::ListItem,
    menu::{DropdownMenu as _, PopupMenuItem},
    select::Select,
    spinner::Spinner,
    switch::Switch,
    v_flex,
};
use gpui_kit::component::Disableable as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use jnana_db::{Engine, Environment, OracleConnectAs, OracleConnectBy, PasswordSource, TlsMode};

use super::logic::{self, ErrorPlace, Page, SectionKey};
use super::start::glyph;
use super::style::{
    BODY_HEIGHT, NAV_WIDTH, cv, faint, field, hint, inline_error, label, label_with, panel, segmented, segmented_fit, selection_tint,
    success_tint, warning_tint,
};
use super::{Attempt, CONTEXT, ConnectionDialog, Entry, Kind, Loading, Origin, SshKind, Step};
use super::RowState;
use gpui_kit::base::TestSupportExt as _;
use crate::core_api::Fix;

/// The title at the top left: what the dialog is for.
fn title(this: &ConnectionDialog) -> &'static str {
    match &this.kind {
        Kind::Edit { .. } => "Edit connection",
        Kind::Duplicate { .. } => "Duplicate connection",
        Kind::New => "New connection",
    }
}

/// Where a New connection is ("Step 2 of 3 · PostgreSQL").
fn step_note(this: &ConnectionDialog) -> String {
    match this.step {
        Step::Start => "Step 1 of 3 · Where".into(),
        Step::Engine => "Step 1 of 3 · Which database".into(),
        Step::Form => format!("Step 2 of 3 · {}", logic::engine_title(this.profile.engine)),
        Step::Pick => "Step 3 of 3 · Where to start".into(),
    }
}

/// Something on a page that stops the connection from working, shown in
/// red in the page list and the footer.
pub(crate) struct Problem {
    pub page: Page,
    /// Under the page's name: "Key file missing".
    pub short: String,
    /// In the footer: "SSH tunnel: key file missing."
    pub long: String,
}

/// The dialog's header: the title, then the Open chip (Edit) or the step
/// (New); ⋯ and Close at the right.
pub(crate) fn header(view: &Entity<ConnectionDialog>, _: &mut Window, cx: &mut App) -> AnyElement {
    let this = view.read(cx);
    let theme = cx.theme().clone();
    let note: AnyElement = match &this.kind {
        Kind::Edit { open, .. } => {
            let (text, color) = if *open { ("Open", theme.success) } else { ("Not open", theme.muted_foreground) };
            h_flex()
                .id("open-chip")
                .test_support()
                .gap(cv(6.))
                .px(cv(8.))
                .py(cv(2.))
                .rounded_full()
                .text_xs()
                .font_weight(FontWeight::NORMAL)
                .text_color(if *open { theme.foreground } else { theme.muted_foreground })
                .when(*open, |c| c.bg(success_tint(&theme)))
                .child(
                    div()
                        .size(cv(7.))
                        .rounded_full()
                        .map(|d| if *open { d.bg(color) } else { d.border_1().border_color(color) }),
                )
                .child(text)
                .into_any_element()
        }
        Kind::Duplicate { source, .. } => muted_note(format!("A copy of {source}. The password isn’t copied."), &theme),
        Kind::New => muted_note(step_note(this), &theme),
    };
    let more = (this.step == Step::Form).then(|| {
        let v = view.clone();
        let edit = matches!(this.kind, Kind::Edit { .. });
        Button::new("more").ghost().small().icon(IconName::Ellipsis).accessibility_label("More").dropdown_menu(move |menu, _, cx| {
            let danger = cx.theme().danger;
            let (a, b, c) = (v.clone(), v.clone(), v.clone());
            if edit {
                menu.item(
                    PopupMenuItem::new("Duplicate connection")
                        .on_click(move |_, window, cx| a.update(cx, |this, cx| this.duplicate_from_edit(window, cx))),
                )
                .item(PopupMenuItem::new("Copy connection string").on_click(move |_, _, cx| b.update(cx, |this, cx| this.copy_connection_string(cx))))
                .separator()
                .item(
                    PopupMenuItem::element(move |_, _| div().text_color(danger).child("Delete connection…"))
                        .on_click(move |_, window, cx| c.update(cx, |this, cx| this.delete(window, cx))),
                )
            } else {
                menu.item(
                    PopupMenuItem::new("Save without connecting")
                        .on_click(move |_, window, cx| a.update(cx, |this, cx| this.save_without_connecting(window, cx))),
                )
                .item(PopupMenuItem::new("Copy connection string").on_click(move |_, _, cx| b.update(cx, |this, cx| this.copy_connection_string(cx))))
            }
        })
    });
    h_flex()
        .id("dialog-header")
        .key_context(CONTEXT)
        .items_center()
        .gap_3()
        .h(cv(56.))
        .pl(cv(20.))
        .pr_3()
        .border_b_1()
        .border_color(theme.border)
        .child(div().id("dialog-title").font_weight(FontWeight::SEMIBOLD).child(title(this)))
        .child(note)
        .child(div().flex_1())
        .children(more)
        .child(
            Button::new("close")
                .ghost()
                .small()
                .icon(IconName::Close)
                .accessibility_label("Close")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .into_any_element()
}

fn muted_note(text: String, theme: &Theme) -> AnyElement {
    div().text_sm().font_weight(FontWeight::NORMAL).text_color(theme.muted_foreground).child(text).into_any_element()
}

/// The footer: what saving or connecting will do, at the left; the step's
/// buttons at the right.
pub(crate) fn footer(view: &Entity<ConnectionDialog>, _: &mut Window, cx: &mut App) -> AnyElement {
    let this = view.read(cx);
    let theme = cx.theme().clone();
    let running = this.attempt.is_running();
    let v = view.clone();
    let cancel = Button::new("cancel")
        .outline()
        .label("Cancel")
        .track_focus(&this.cancel_focus)
        .on_click(move |_, window, cx| {
            let close = v.update(cx, |this, cx| {
                if this.attempt.is_running() {
                    this.cancel_connect(cx);
                    false
                } else {
                    this.escape(window, cx)
                }
            });
            if close {
                window.close_dialog(cx);
            }
        });
    let link = |id: &'static str, text: &'static str, action: fn(&mut ConnectionDialog, &mut Window, &mut Context<ConnectionDialog>)| {
        let v = view.clone();
        Button::new(id)
            .ghost()
            .label(text)
            .text_color(theme.primary)
            .on_click(move |_, window, cx| v.update(cx, |this, cx| action(this, window, cx)))
    };
    let primary = |id: &'static str, text: String, action: fn(&mut ConnectionDialog, &mut Window, &mut Context<ConnectionDialog>)| {
        let v = view.clone();
        Button::new(id).primary().label(text).on_click(move |_, window, cx| v.update(cx, |this, cx| action(this, window, cx)))
    };
    // Phase 15d: the saved connection this form already describes; a
    // problem or a connect in progress speaks first.
    let twin = if running || !this.problems(cx).is_empty() { None } else { this.twin(cx) };
    let (status, buttons): (Option<AnyElement>, Vec<AnyElement>) = match (this.step, &this.kind) {
        (Step::Start, _) => (Some(muted_note("Enter to connect · Esc to close".into(), &theme)), vec![cancel.into_any_element()]),
        (Step::Engine, _) => (None, vec![link("back", "Back", |this, window, cx| this.back(window, cx)).into_any_element(), cancel.into_any_element()]),
        // Phase 15d: Edit whose form matches another saved connection.
        (Step::Form, Kind::Edit { .. }) if twin.is_some() => {
            let line = twin.clone().expect("checked");
            let test_only = link("test-only", "Test only", |this, window, cx| this.connect(true, window, cx));
            let v = view.clone();
            let open = Button::new("open-twin").outline().label("Open it").on_click(move |_, window, cx| v.update(cx, |this, cx| this.open_twin(window, cx)));
            (
                Some(twin_status(&line, &theme)),
                vec![
                    test_only.into_any_element(),
                    cancel.into_any_element(),
                    open.into_any_element(),
                    primary("save-anyway", "Save anyway".into(), |this, window, cx| this.save_anyway(window, cx)).into_any_element(),
                ],
            )
        }
        // Phase 15d: New whose form is already saved: Open it, or save a
        // second copy anyway (canvas Dialog.dc.html, variant new).
        (Step::Form, Kind::New) if twin.is_some() => {
            let line = twin.clone().expect("checked");
            let v = view.clone();
            let save = Button::new("save-anyway")
                .outline()
                .label("Save anyway")
                .on_click(move |_, window, cx| v.update(cx, |this, cx| this.save_anyway(window, cx)));
            (
                Some(twin_status(&line, &theme)),
                vec![
                    cancel.ghost().into_any_element(),
                    save.into_any_element(),
                    primary("open-twin", format!("Open {}", line.name), |this, window, cx| this.open_twin(window, cx)).into_any_element(),
                ],
            )
        }
        (Step::Form, Kind::Edit { original, open }) => {
            let current = this.preview_profile(cx);
            let changes = logic::changes(original, &current);
            let agents_changed = this.agents_changed(cx);
            let reconnect = *open && this.collect(cx).map_or(true, |p| logic::needs_reconnect(original, &p));
            let status = match this.problems(cx).into_iter().next() {
                Some(p) => two_tone(&p.long, " Saving keeps it; connecting will fail until it’s fixed.", theme.danger, &theme),
                None => {
                    let mut changes = changes;
                    if agents_changed {
                        changes.push(logic::Change { label: "Agents", old: String::new(), new: String::new() });
                    }
                    let s = logic::edit_status(&original.display_name(), *open, &changes, reconnect);
                    two_tone(&s.first, &s.rest, theme.foreground, &theme)
                }
            };
            let label = if reconnect { "Save and reconnect" } else { "Save" };
            let test_only = link("test-only", "Test only", |this, window, cx| this.connect(true, window, cx));
            (
                Some(status),
                vec![
                    test_only.disabled(running).into_any_element(),
                    cancel.into_any_element(),
                    primary("save", label.into(), |this, window, cx| this.save_edit(window, cx)).into_any_element(),
                ],
            )
        }
        (Step::Form, _) => {
            let status = match (this.problems(cx).into_iter().next(), &this.attempt) {
                (_, Attempt::Running { .. }) => muted_note("Connecting… Esc stops.".into(), &theme),
                (Some(p), _) => two_tone(&p.long, "", theme.danger, &theme),
                (None, Attempt::Tested { summary, .. }) => two_tone(summary, "", theme.success, &theme),
                (None, _) if twin.is_some() => twin_status(twin.as_ref().expect("checked"), &theme),
                (None, _) if matches!(this.kind, Kind::Duplicate { .. }) => muted_note("Connect saves the copy.".into(), &theme),
                (None, _) => muted_note("Save without connecting is in ⋯.".into(), &theme),
            };
            let offer_save = this.attempt.error().is_some_and(|e| e.offer_save);
            let mut buttons = Vec::new();
            if matches!(this.kind, Kind::New) || matches!(this.kind, Kind::Duplicate { from_edit: Some(_), .. }) {
                buttons.push(link("back", "Back", |this, window, cx| this.back(window, cx)).into_any_element());
            }
            buttons.push(link("test-only", "Test only", |this, window, cx| this.connect(true, window, cx)).disabled(running).into_any_element());
            if offer_save {
                let v = view.clone();
                buttons.push(
                    Button::new("save-without-connecting")
                        .outline()
                        .label("Save without connecting")
                        .tooltip("You can connect later from its tab")
                        .on_click(move |_, window, cx| v.update(cx, |this, cx| this.save_without_connecting(window, cx)))
                        .into_any_element(),
                );
            }
            buttons.push(cancel.into_any_element());
            buttons.push(
                primary("connect", if running { "Connecting…".into() } else { "Connect".into() }, |this, window, cx| this.connect(false, window, cx))
                    .disabled(running)
                    .into_any_element(),
            );
            (Some(status), buttons)
        }
        (Step::Pick, _) => {
            let target = match (&this.picked_db, &this.picked_schema) {
                (Some(db), Some(s)) => format!("Open {db} › {s}"),
                (Some(db), None) => format!("Open {db}"),
                (None, Some(s)) => format!("Open {s}"),
                (None, None) => "Open".into(),
            };
            let ready = this.picked_db.is_some() || this.picked_schema.is_some();
            let status = two_tone("● Connected", " · the connection’s settings stay on the pages at the left.", theme.success, &theme);
            (
                Some(status),
                vec![
                    cancel.into_any_element(),
                    primary("open-picked", target, |this, window, cx| this.open_picked(window, cx)).disabled(!ready).into_any_element(),
                ],
            )
        }
    };
    h_flex()
        .id("dialog-footer")
        .key_context(CONTEXT)
        .items_center()
        .gap_2()
        .min_h(cv(60.))
        .px(cv(20.))
        .py(cv(10.))
        .border_t_1()
        .border_color(theme.border)
        .child(div().id("footer-status").test_support().flex_1().min_w_0().text_xs().children(status))
        .children(buttons)
        .into_any_element()
}

/// Phase 15d: "⧉ Already saved as {name}. Same database and user." The
/// glyph in the accent colour, the lead in the foreground, the rest muted.
fn twin_status(line: &super::twin::TwinLine, theme: &Theme) -> AnyElement {
    let rest = if line.detail.is_empty() { String::new() } else { format!(" {}", line.detail) };
    h_flex()
        .id("twin-line")
        .test_support()
        .items_start()
        .gap_2()
        .child(div().text_color(theme.primary).child("⧉"))
        .child(div().flex_1().min_w_0().child(two_tone(&line.lead, &rest, theme.foreground, theme)))
        .into_any_element()
}

/// A footer line: `first` in `color`, `rest` muted after it.
fn two_tone(first: &str, rest: &str, color: gpui_kit::Hsla, theme: &Theme) -> AnyElement {
    let text = format!("{first}{rest}");
    let lead = 0..first.len();
    let style = gpui_kit::HighlightStyle { color: Some(color), ..Default::default() };
    div()
        .text_color(theme.muted_foreground)
        .child(gpui_kit::StyledText::new(gpui_kit::SharedString::from(text)).with_highlights(vec![(lead, style)]))
        .into_any_element()
}

impl Render for ConnectionDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending(window, cx);
        let theme = cx.theme().clone();
        let body: AnyElement = match self.step {
            Step::Start => single(
                "Where’s your database?",
                "Jnana talks to PostgreSQL, MySQL, MariaDB and Oracle directly. Nothing else to install.",
                self.start.clone().into_any_element(),
                &theme,
            ),
            Step::Engine => single("Which database?", "You can change it later.", self.render_engines(cx).into_any_element(), &theme),
            Step::Form | Step::Pick => {
                let nav = self.render_nav(cx).into_any_element();
                let page = if self.step == Step::Pick { self.render_pick(cx).into_any_element() } else { self.render_page(cx) };
                h_flex().size_full().items_stretch().child(nav).child(page).into_any_element()
            }
        };
        v_flex()
            .id("connection-dialog")
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::paste))
            .w_full()
            .h(cv(BODY_HEIGHT))
            .text_sm()
            .child(body)
    }
}

/// A step with one column: its question, a line under it, then `body`.
fn single(heading: &'static str, intro: &'static str, body: AnyElement, theme: &Theme) -> AnyElement {
    v_flex()
        .id("step-body")
        .size_full()
        .overflow_y_scroll()
        .px(cv(28.))
        .pt(cv(22.))
        .pb(cv(20.))
        .gap_4()
        .child(page_heading(heading.into(), div().child(intro).into_any_element(), theme))
        .child(body)
        .into_any_element()
}

/// "Filled from the connection string.": where a New form's details came from.
fn filled_note(text: String, theme: &Theme) -> AnyElement {
    h_flex()
        .id("filled-note")
        .test_support()
        .gap_2()
        .text_color(theme.success)
        .child(Icon::new(IconName::Check).xsmall())
        .child(text)
        .into_any_element()
}

/// A page's name and the line under it.
fn page_heading(title: String, intro: AnyElement, theme: &Theme) -> impl IntoElement + use<> {
    v_flex()
        .gap(cv(2.))
        .child(div().id("page-title").font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_color(theme.muted_foreground).child(intro))
}

/// Two fields side by side; a missing second one leaves its half empty.
fn pair(a: AnyElement, b: Option<AnyElement>) -> impl IntoElement + use<> {
    h_flex()
        .w_full()
        .gap(cv(18.))
        .items_start()
        .child(div().flex_1().min_w_0().child(a))
        .child(div().flex_1().min_w_0().children(b))
}

impl ConnectionDialog {
    fn render_engines(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let notes = [
            (Engine::Postgres, "PostgreSQL", "Port 5432 unless you say otherwise"),
            (Engine::MySql, "MySQL or MariaDB", "Port 3306"),
            (Engine::Oracle, "Oracle", "Port 1521, service name or SID"),
        ];
        v_flex().id("engine-choice").gap_2().children(notes.into_iter().enumerate().map(|(ix, (engine, name, note))| {
            Button::new(ElementId::Name(format!("engine-{}", engine.short()).into()))
                .outline()
                .w_full()
                .h_auto()
                .px_3()
                .py(cv(10.))
                .justify_start()
                .accessibility_label(name)
                .when(ix == 0, |b| b.track_focus(&self.first_engine))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .child(glyph(engine, &theme))
                        .child(
                            v_flex()
                                .flex_1()
                                .items_start()
                                .gap(cv(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child(name))
                                .child(hint(note, &theme)),
                        )
                        .child(Icon::new(IconName::ChevronRight).small().text_color(theme.muted_foreground)),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.enter(Entry::Engine(engine), window, cx)))
        }))
    }

    fn is_tns(&self) -> bool {
        self.profile.engine == Engine::Oracle && matches!(self.profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_))
    }

    fn error_actions(&self, fix: Option<(Fix, String)>, cx: &mut Context<Self>) -> AnyElement {
        let copied = self.copied_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
        let theme = cx.theme().clone();
        h_flex()
            .gap(cv(10.))
            .pt(cv(2.))
            .when_some(fix, |row, (fix, text)| {
                row.child(
                    Button::new("fix-and-retry")
                        .outline()
                        .xsmall()
                        .label(text)
                        .on_click(cx.listener(move |this, _, window, cx| this.apply_fix(fix, window, cx))),
                )
            })
            .child(
                Button::new("copy-details")
                    .ghost()
                    .xsmall()
                    .label(if copied { "Copied" } else { "Copy details" })
                    .text_color(theme.primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_details(cx);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                            _ = this.update(cx, |_, cx| cx.notify());
                        })
                        .detach();
                    })),
            )
            .into_any_element()
    }

    /// The inline error for `place`, if the last connect failed there.
    fn error_at(&self, place: ErrorPlace, cx: &mut Context<Self>) -> Option<AnyElement> {
        let copy = self.attempt.error().filter(|e| e.place == place)?.clone();
        let theme = cx.theme().clone();
        let actions = self.error_actions(copy.fix.clone(), cx);
        Some(inline_error(&copy.title, &copy.body, actions, &theme).id(ElementId::Name(format!("error-{place:?}").into())).test_support().into_any_element())
    }

    fn field_message(&self, focus: super::Focus, cx: &App) -> Option<AnyElement> {
        let (f, message) = self.field_error.as_ref()?;
        (*f == focus).then(|| div().text_xs().text_color(cx.theme().danger).child(message.clone()).into_any_element())
    }

    /// What agents may do here, in words ("Ask before writes"), and whether
    /// it is set on this connection.
    fn agents_label(&self, cx: &App) -> String {
        let prefs = &jnana_ui::AppPrefs::global(cx).prefs().agents;
        let production = self.profile.environment == Some(Environment::Production);
        match self.agent_access.filter(|_| !production) {
            Some(a) => a.label().to_string(),
            None => prefs.access.get(self.profile.environment).label().to_string(),
        }
    }

    /// Whether Edit changed what agents may do on this connection.
    pub(crate) fn agents_changed(&self, cx: &App) -> bool {
        let Kind::Edit { original, .. } = &self.kind else { return false };
        let saved = jnana_ui::AppPrefs::global(cx).prefs().agents.per_connection.get(&original.id).copied();
        let production = self.profile.environment == Some(Environment::Production);
        saved != self.agent_access.filter(|_| !production)
    }

    /// The agents' access as it was before this edit, for "Was:".
    fn agents_was(&self, cx: &App) -> Option<String> {
        let Kind::Edit { original, .. } = &self.kind else { return None };
        if !self.agents_changed(cx) {
            return None;
        }
        let prefs = &jnana_ui::AppPrefs::global(cx).prefs().agents;
        Some(match prefs.per_connection.get(&original.id) {
            Some(a) => format!("Was: {}", a.label()),
            None => format!("Was: As its environment ({})", prefs.access.get(original.environment).label()),
        })
    }

    /// What stops the connection from working, page by page.
    pub(crate) fn problems(&self, cx: &App) -> Vec<Problem> {
        let mut out = Vec::new();
        if let Some((focus, message)) = &self.field_error {
            let page = match focus {
                super::Focus::SshHost => Page::Ssh,
                super::Focus::RowLimit | super::Focus::Timeout => Page::Safety,
                _ => Page::Connection,
            };
            out.push(Problem { page, short: message.clone(), long: message.clone() });
        }
        if let Some(e) = &self.advanced_error {
            out.push(Problem { page: self.page, short: e.clone(), long: e.clone() });
        }
        if self.ssh_on && self.ssh_kind == SshKind::KeyFile {
            let typed = self.inputs.ssh_key.read(cx).value().to_string();
            if logic::key_file_problem(&typed).is_some() {
                let short = if typed.trim().is_empty() { "No key file" } else { "Key file missing" };
                out.push(Problem { page: Page::Ssh, short: short.into(), long: format!("SSH tunnel: {}.", short.to_lowercase()) });
            }
        }
        if let Some(copy) = self.attempt.error() {
            let page = if copy.fix.as_ref().is_some_and(|(f, _)| matches!(f, Fix::EditSsh)) { Page::Ssh } else { Page::Connection };
            out.push(Problem { page, short: copy.title.clone(), long: copy.title.clone() });
        }
        out
    }

    /// The page list at the left: each page's name, what is set there (in
    /// red when something there is wrong), and a dot when Edit changed it.
    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let p = self.preview_profile(cx);
        let agents = self.agents_label(cx).to_lowercase();
        let changed: Vec<Page> = match &self.kind {
            Kind::Edit { original, .. } => {
                let mut pages: Vec<Page> = logic::changes(original, &p).iter().map(|c| c.page()).collect();
                if self.agents_changed(cx) {
                    pages.push(Page::Safety);
                }
                pages
            }
            _ => Vec::new(),
        };
        let problems = self.problems(cx);
        let clickable = self.step == Step::Form;
        v_flex()
            .id("pages")
            .w(cv(NAV_WIDTH))
            .flex_none()
            .h_full()
            .p(cv(10.))
            .gap(cv(2.))
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(Page::ALL.into_iter().map(|page| {
                let selected = clickable && self.page == page;
                let problem = problems.iter().find(|x| x.page == page);
                let summary = problem.map_or_else(|| logic::page_summary(page, &p, &agents), |x| x.short.clone());
                h_flex()
                    .id(ElementId::Name(format!("page-{}", page.id()).into()))
                    .test_support()
                    .gap_2()
                    .px(cv(10.))
                    .py(cv(7.))
                    .rounded(theme.radius)
                    .when(selected, |r| r.bg(selection_tint(&theme)))
                    .when(clickable && !selected, |r| r.hover(|r| r.bg(theme.list_hover)))
                    .when(clickable, |r| r.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.show_page(page, cx))))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(page.title(p.engine)))
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(if problem.is_some() { theme.danger } else { theme.muted_foreground })
                                    .child(summary),
                            ),
                    )
                    .when(changed.contains(&page), |r| r.child(div().size(cv(6.)).flex_none().rounded_full().bg(theme.primary)))
            }))
    }

    /// The page at the right of the form.
    fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let page = self.page;
        let engine = self.profile.engine;
        let intro: AnyElement = match (&self.origin, page, &self.kind) {
            (Origin::Paste, Page::Connection, Kind::New) => filled_note("Filled from the connection string.".into(), &theme),
            (Origin::Local(product), Page::Connection, Kind::New) => filled_note(format!("Filled from {product} on this computer."), &theme),
            (Origin::Manual, Page::Connection, Kind::New) => {
                div().child("Only Host, User and Password are needed. The other pages have sensible defaults.").into_any_element()
            }
            _ => div().child(page.intro()).into_any_element(),
        };
        let content: AnyElement = match page {
            Page::Connection => self.render_connection(cx).into_any_element(),
            Page::Safety => self.render_section_body(SectionKey::Safety, cx),
            _ => {
                let keys = page.sections(engine);
                let titled = keys.len() > 1;
                let parts: Vec<AnyElement> = keys
                    .iter()
                    .map(|key| {
                        let body = self.render_section_body(*key, cx);
                        if titled {
                            v_flex().gap(cv(8.)).child(label(key.title())).child(body).into_any_element()
                        } else {
                            body
                        }
                    })
                    .collect();
                let mut col = v_flex().gap(cv(20.)).children(parts);
                if let Some(e) = &self.advanced_error {
                    col = col.child(div().text_xs().text_color(theme.danger).child(e.clone()));
                }
                col.into_any_element()
            }
        };
        v_flex()
            .id(ElementId::Name(format!("page-body-{}", page.id()).into()))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(cv(26.))
            .pt(cv(20.))
            .pb(cv(24.))
            .gap(cv(14.))
            .child(page_heading(page.title(engine), intro, &theme))
            .when(page == Page::Connection, |body| body.children(self.render_found_strip(cx)))
            .child(content)
            .into_any_element()
    }

    /// A found connection's strip on its Connection page (board
    /// ConnEditRefused): its last sign-in try and where Jnana found it.
    fn render_found_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Kind::Edit { original, .. } = &self.kind else { return None };
        let origin = original.origin.as_ref()?;
        let theme = cx.theme().clone();
        let sign_in = crate::Discovery::try_global(cx).map(|d| d.read(cx).sign_in(original.id));
        let refused = matches!(sign_in, Some(jnana_db::found::SignIn::Refused { .. }));
        let (mark, words, color) = match sign_in {
            Some(jnana_db::found::SignIn::Ok { user, .. }) => ("✓", format!("Signs in as {user}"), theme.success),
            Some(jnana_db::found::SignIn::Refused { .. }) => ("✕", "Password refused".to_string(), theme.danger),
            Some(jnana_db::found::SignIn::NoPassword) => ("–", "No password".to_string(), theme.muted_foreground),
            Some(jnana_db::found::SignIn::Unreachable { .. }) => ("✕", "Can’t reach".to_string(), theme.warning),
            Some(jnana_db::found::SignIn::NeedsYou { what }) if !what.is_empty() => ("!", what, theme.warning),
            Some(jnana_db::found::SignIn::NeedsYou { .. }) => ("!", "Needs you".to_string(), theme.warning),
            Some(jnana_db::found::SignIn::Trying) => ("○", "Trying sign-in…".to_string(), theme.muted_foreground),
            _ => ("", "Not tried yet".to_string(), theme.muted_foreground),
        };
        let when = origin.last_sign_in.as_ref().map(|(_, at)| format!(" · {}", crate::places::ago(*at))).unwrap_or_default();
        // Where it came from shows only while importing (phase 11f); a
        // refused password offers another one Jnana kept for it.
        let another = refused && origin.sources.iter().filter(|s| s.has_password).count() > 1;
        let id = original.id;
        Some(
            h_flex()
                .id("found-strip")
                .test_support()
                .gap(cv(12.))
                .px(cv(12.))
                .py(cv(6.))
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_xs()
                .child(h_flex().flex_none().gap(cv(6.)).text_color(color).child(mark).child(format!("{words}{when}")))
                .when(another, |strip| {
                    strip.child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .text_color(theme.muted_foreground)
                            .child(div().truncate().child("Jnana has another saved password for it:"))
                            .child(
                                Button::new("try-other-password")
                                    .link()
                                    .xsmall()
                                    .label("Try it")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        if let Some(d) = crate::Discovery::try_global(cx) {
                                            d.update(cx, |d, cx| d.try_again(id, cx));
                                        }
                                    })),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    /// The Connection page: where to connect and who signs in, two fields
    /// to a row; Name and Environment first on a saved connection, after
    /// the sign-in on a new one.
    fn render_connection(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let engine = self.profile.engine;
        let mono = theme.mono_font_family.clone();
        let p = self.preview_profile(cx);
        let changes = match &self.kind {
            Kind::Edit { original, .. } => logic::changes(original, &p),
            _ => Vec::new(),
        };
        let was = |label: &str| logic::was(&changes, label).map(|w| hint(w, &theme).into_any_element());
        let new = matches!(self.kind, Kind::New);

        let name = {
            let below = if new { Some(hint("From the database and host until you change it.", &theme).into_any_element()) } else { was("Name") };
            field(label("Name"), Input::new(&self.inputs.name).id("name")).children(below).into_any_element()
        };
        // Group (phase 11f): its list offers the groups, No group, and a
        // new group for a name that isn't one.
        let group = field(label("Group"), Input::new(&self.inputs.group).id("group").aria_label("Group").list(&self.group_list))
            .children(was("Group"))
            .into_any_element();
        // Opens in, under Database: PostgreSQL and Oracle (for MySQL and
        // MariaDB the database is the schema).
        let opens_in = (engine != Engine::MySql).then(|| {
            let typed = self.inputs.opens_in.read(cx).value().trim().to_string();
            let help = if typed.is_empty() {
                "The schema its tabs and the sidebar start in. Listed from the server when Jnana can sign in; otherwise type it.".to_string()
            } else if engine == Engine::Postgres {
                format!("The schema its tabs and the sidebar start in. Sets search_path to “{typed}, then the server’s path” on connect.")
            } else {
                format!("The schema its tabs and the sidebar start in: the session’s CURRENT_SCHEMA is {typed}.")
            };
            field(
                label_with("Opens in", "schema", &theme),
                Input::new(&self.inputs.opens_in).id("opens-in").aria_label("Opens in").font_family(mono.clone()).list(&self.schema_list),
            )
            .child(hint(help, &theme))
            .children(was("Opens in"))
            .into_any_element()
        });
        let environment = {
            let below = if new && !self.env_chosen { Some(hint("Guessed from the host.", &theme).into_any_element()) } else { was("Environment") };
            self.render_environment(cx).children(below).into_any_element()
        };

        let mut cells: Vec<AnyElement> = Vec::new();
        // Host.
        let error_host = self.error_at(ErrorPlace::Host, cx);
        let host_cell = (!self.is_tns()).then(|| {
            let typed = self.inputs.host.read(cx).value().to_string();
            let suffix = self.port.filter(|_| !typed.contains(':') || typed.starts_with('[') && !typed.contains("]:")).map(|p| format!(":{p}"));
            let mut host = Input::new(&self.inputs.host).id("host").aria_label("Host");
            if let Some(suffix) = suffix {
                host = host.suffix(div().font_family(mono.clone()).text_color(theme.muted_foreground).child(suffix));
            }
            if matches!(self.origin, Origin::Manual) {
                host = host.list(&self.recent);
            }
            if error_host.is_some() {
                host = host.border_color(theme.danger);
            }
            let below = error_host.or_else(|| self.field_message(super::Focus::Host, cx)).or_else(|| was("Host")).or_else(|| was("Port"));
            field(label("Host"), host).children(below).into_any_element()
        });
        let user = field(label("User"), Input::new(&self.inputs.user).id("user")).children(was("User")).into_any_element();
        let pass_error = self.attempt.error().is_some_and(|e| e.place == ErrorPlace::Password);
        let mut password = Input::new(&self.inputs.password).id("password").aria_label("Password");
        if pass_error {
            password = password.border_color(theme.danger);
        } else if !matches!(self.kind, Kind::Edit { .. }) {
            password = password.mask_toggle();
        }
        let password = field(label("Password"), password).children(self.error_at(ErrorPlace::Password, cx)).into_any_element();
        match engine {
            Engine::Postgres | Engine::MySql => {
                let l = if engine == Engine::MySql { label_with("Database", "(optional)", &theme) } else { label("Database") };
                let below = self.error_at(ErrorPlace::Database, cx).or_else(|| was("Database"));
                let database = field(l, Input::new(&self.inputs.database).id("database")).children(below).into_any_element();
                cells.extend(host_cell);
                cells.push(database);
                cells.extend(opens_in);
                cells.push(user);
                cells.push(password);
            }
            Engine::Oracle => {
                let by = match self.profile.engine_settings.oracle.connect_by {
                    OracleConnectBy::Service => 0,
                    OracleConnectBy::Sid => 1,
                    OracleConnectBy::Tns(_) => 2,
                };
                let connect_by = field(
                    label("Connect by"),
                    segmented("connect-by", &["Service name", "SID", "TNS alias"], by, cx.listener(|this, ix: &usize, _, cx| this.set_oracle_by(*ix, cx))),
                )
                .children(was("Connect by"))
                .into_any_element();
                let target = if by == 2 {
                    let path = crate::core_api::tnsnames_label();
                    let help = if self.tns_aliases.is_empty() {
                        format!("No aliases found in {path}.")
                    } else {
                        format!("From {path}. The alias sets host, port and service.")
                    };
                    field(label("TNS alias"), Select::new(&self.tns).id("tns-alias").placeholder("Choose an alias").accessibility_label("TNS alias"))
                        .child(hint(help, &theme))
                        .into_any_element()
                } else {
                    let l = if by == 0 { "Service name" } else { "SID" };
                    let below = self.error_at(ErrorPlace::Database, cx).or_else(|| was("Service"));
                    field(label(l), Input::new(&self.inputs.database).id("database").font_family(mono.clone())).children(below).into_any_element()
                };
                let sysdba = self.profile.engine_settings.oracle.connect_as == OracleConnectAs::Sysdba;
                let connect_as = field(
                    label_with("Connect as", "(optional)", &theme),
                    segmented("connect-as", &["Normal", "SYSDBA"], sysdba as usize, cx.listener(|this, ix: &usize, _, cx| this.set_oracle_as(*ix == 1, cx))),
                )
                .children(was("Connect as"))
                .into_any_element();
                match host_cell {
                    Some(host) => cells.extend([host, connect_by, target, connect_as, user, password]),
                    None => cells.extend([connect_by, target, user, password, connect_as]),
                }
                cells.extend(opens_in);
            }
        }
        let keep = self.render_keep_password(cx).children(was("Password from")).into_any_element();
        let preview = self.render_preview(cx).into_any_element();

        // Environment takes a row of its own: its four segments are wider
        // than a half-width cell ("Production" was clipped there).
        let mut rows: Vec<AnyElement> = Vec::new();
        let paired = |ordered: Vec<AnyElement>, rows: &mut Vec<AnyElement>| {
            let mut it = ordered.into_iter();
            while let Some(a) = it.next() {
                rows.push(pair(a, it.next()).into_any_element());
            }
        };
        let tail = vec![keep, preview, self.render_tab_colour(&changes, cx).into_any_element()];
        if new {
            let mut ordered = cells;
            ordered.push(name);
            ordered.push(group);
            paired(ordered, &mut rows);
            rows.push(environment);
        } else {
            paired(vec![name, group], &mut rows);
            rows.push(environment);
            paired(cells, &mut rows);
        }
        paired(tail, &mut rows);
        let mut col = v_flex().id("form").gap(cv(14.)).children(rows);
        if self.profile.environment == Some(Environment::Production) && !matches!(self.kind, Kind::Edit { .. }) {
            col = col.child(
                div()
                    .id("production-line")
                    .test_support()
                    .px_3()
                    .py(cv(8.))
                    .rounded(theme.radius)
                    .text_xs()
                    .bg(warning_tint(&theme))
                    .child("Production: commits wait for your OK and a lost session waits for you. Change them on Safety and agents."),
            );
        }
        if let Some(rows) = self.attempt.rows() {
            col = col.child(self.render_checklist(rows, &theme));
            if let Attempt::Tested { summary, .. } = &self.attempt
                && !summary.is_empty()
            {
                col = col.child(ok_line("tested", summary.clone(), &theme));
            }
            col = col.children(self.error_at(ErrorPlace::Checklist, cx));
        }
        col
    }

    fn render_tab_colour(&self, changes: &[logic::Change], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let swatches = logic::COLORS.iter().enumerate().map(|(ix, color)| {
            let color = *color;
            let on = self.profile.color == color;
            let fill = match color {
                None => None,
                Some(jnana_db::TabColor::Blue) => Some(theme.primary),
                Some(jnana_db::TabColor::Green) => Some(theme.success),
                Some(jnana_db::TabColor::Amber) => Some(theme.warning),
                Some(jnana_db::TabColor::Red) => Some(theme.danger),
            };
            let dot = div()
                .size(cv(18.))
                .rounded_full()
                .map(|d| match fill {
                    Some(c) => d.bg(c),
                    None => d.border_1().border_dashed().border_color(theme.muted_foreground),
                })
                .when(on, |d| d.border_2().border_color(theme.primary));
            Button::new(("tab-colour", ix))
                .ghost()
                .compact()
                .rounded(gpui_kit::component::button::ButtonRounded::Large)
                .accessibility_label(logic::color_label(color))
                .tooltip(logic::color_label(color))
                .toggled(on)
                .child(dot)
                .on_click(cx.listener(move |this, _, _, cx| this.set_color(color, cx)))
        });
        field(label_with("Tab colour", "(optional)", &theme), h_flex().gap_1().children(swatches))
            .children(logic::was(changes, "Tab colour").map(|w| hint(w, &theme)))
    }

    fn render_environment(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let selected = logic::ENVIRONMENTS.iter().position(|e| *e == self.profile.environment).unwrap_or(0);
        field(
            label("Environment"),
            segmented_fit("environment", &["None", "Development", "Staging", "Production"], selected, cx.listener(|this, ix: &usize, _, cx| {
                this.set_environment(logic::ENVIRONMENTS[*ix], cx)
            })),
        )
    }

    /// Agents: what an agent may do here, as its environment says or set
    /// on this connection (phase 10, board "Ask before writes").
    fn render_agent_access(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let theme = cx.theme().clone();
        let prefs = &jnana_ui::AppPrefs::global(cx).prefs().agents;
        let env_access = prefs.access.get(self.profile.environment);
        let production = self.profile.environment == Some(Environment::Production);
        let own = self.agent_access.filter(|_| !production);
        let as_env = format!("As its environment ({})", env_access.label());
        let shown = own.map_or(as_env.clone(), |a| a.label().to_string());
        let weak = cx.weak_entity();
        let button = Button::new("agent-access")
            .outline()
            .small()
            .label(shown)
            .disabled(production)
            .dropdown_menu(move |mut menu, _, _| {
                let set = |weak: gpui_kit::WeakEntity<Self>, v: Option<jnana_db::AgentAccess>| {
                    move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = weak.update(cx, |this, cx| {
                            this.agent_access = v;
                            cx.notify();
                        });
                    }
                };
                menu = menu.item(PopupMenuItem::new(as_env.clone()).checked(own.is_none()).on_click(set(weak.clone(), None)));
                for a in jnana_db::AgentAccess::ALL {
                    menu = menu.item(PopupMenuItem::new(a.label()).checked(own == Some(a)).on_click(set(weak.clone(), Some(a))));
                }
                menu
            });
        let note = if production {
            "Production always follows Preferences › Agents › Production."
        } else {
            "Agents are AI tools such as Claude Code, working over MCP."
        };
        field(label("Agents"), h_flex().child(button)).child(hint(note, &theme))
    }

    fn render_keep_password(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let theme = cx.theme().clone();
        let source = self.profile.password_source;
        field(
            label("Keep the password"),
            segmented(
                "keep-password",
                &["Keychain", "Ask each time"],
                (source == PasswordSource::AskEachTime) as usize,
                cx.listener(|this, ix: &usize, _, cx| {
                    this.set_password_source(if *ix == 1 { PasswordSource::AskEachTime } else { PasswordSource::Keychain }, cx)
                }),
            ),
        )
        .child(hint(logic::keep_hint(source), &theme))
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let p = self.preview_profile(cx);
        let empty = self.form_is_empty(cx) && matches!(self.kind, Kind::New);
        let (text, color) = if empty {
            (logic::preview_placeholder(p.engine).to_string(), faint(&theme))
        } else {
            (logic::preview(&p), theme.foreground)
        };
        let ez = (p.engine == Engine::Oracle && !self.is_tns() && !empty).then(|| p.ezconnect());
        field(
            label("Connection string"),
            h_flex()
                .id("preview").test_support()
                .gap_2()
                .min_h(cv(30.))
                .pl(cv(10.))
                .pr_1()
                .rounded(theme.radius)
                .bg(theme.group_box)
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .id("preview-text")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(color)
                        .child(text),
                )
                .child(
                    Button::new("copy-connection-string")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Copy)
                        .tooltip("Copy, password left out")
                        .accessibility_label("Copy connection string")
                        .disabled(empty)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_connection_string(cx))),
                ),
        )
        .when_some(ez, |f, ez| {
            f.child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("EZConnect")
                    .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(ez)),
            )
        })
    }

    fn render_checklist(&self, rows: &[super::Row], theme: &Theme) -> impl IntoElement + use<> {
        let engine = self.profile.engine;
        panel(theme).id("checklist").test_support().gap(cv(2.)).px_3().py_2().children(rows.iter().enumerate().map(|(ix, row)| {
            let (icon, label_color, detail, detail_color, busy): (AnyElement, _, String, _, bool) = match &row.state {
                None => (wait_dot(theme), theme.muted_foreground, String::new(), theme.muted_foreground, false),
                Some(RowState::Running) => (Spinner::new().xsmall().color(theme.primary).into_any_element(), theme.foreground, String::new(), theme.muted_foreground, true),
                Some(RowState::Done(d)) => (
                    Icon::new(IconName::Check).xsmall().text_color(theme.success).into_any_element(),
                    theme.foreground,
                    d.clone(),
                    theme.muted_foreground,
                    false,
                ),
                Some(RowState::Failed(d)) => (
                    Icon::new(IconName::Close).xsmall().text_color(theme.danger).into_any_element(),
                    theme.danger,
                    d.clone(),
                    theme.danger,
                    false,
                ),
                Some(RowState::Skipped) => (wait_dot(theme), theme.muted_foreground, String::new(), theme.muted_foreground, false),
            };
            h_flex()
                .id(("check-row", ix))
                .h(cv(26.))
                .gap(cv(10.))
                .child(div().size(cv(14.)).flex_none().flex().items_center().justify_center().child(icon))
                .child(
                    div()
                        .text_color(label_color)
                        .when(busy, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(row.stage.label(engine)),
                )
                .child(div().flex_1())
                .child(div().text_xs().text_color(detail_color).child(detail))
        }))
    }

    fn render_section_body(&mut self, key: SectionKey, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let i = &self.inputs;
        let choose = |id: &'static str, target: Entity<gpui_kit::component::input::InputState>, dirs: bool, cx: &mut Context<Self>| {
            Button::new(id)
                .outline()
                .label("Choose…")
                .on_click(cx.listener(move |this, _, window, cx| this.choose_file(target.clone(), dirs, window, cx)))
        };
        match key {
            SectionKey::Ssh => {
                let kind = match self.ssh_kind {
                    SshKind::KeyFile => 0,
                    SshKind::Agent => 1,
                    SshKind::Password => 2,
                };
                let mut body = v_flex().gap(cv(14.)).child(
                    h_flex()
                        .items_start()
                        .gap_3()
                        .pb(cv(12.))
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            v_flex()
                                .flex_1()
                                .gap(cv(2.))
                                .child("Connect through an SSH tunnel")
                                .child(hint("Jnana opens the tunnel, then reaches the host on the Connection page through it.", &theme)),
                        )
                        .child(
                            Switch::new("ssh-on")
                                .checked(self.ssh_on)
                                .accessibility_label("Connect through an SSH tunnel")
                                .on_change(cx.listener(|this, on: &bool, window, cx| this.set_ssh_on(*on, window, cx))),
                        ),
                );
                if self.ssh_on {
                    let credential: AnyElement = match self.ssh_kind {
                        SshKind::KeyFile => {
                            let problem = logic::key_file_problem(&i.ssh_key.read(cx).value());
                            let mut key = Input::new(&i.ssh_key).id("ssh-key").font_family(mono.clone()).flex_1();
                            if problem.is_some() {
                                key = key.border_color(theme.danger);
                            }
                            field(label("Key file"), h_flex().gap_2().child(key).child(choose("ssh-key-choose", i.ssh_key.clone(), false, cx)))
                                .children(problem.map(|m| div().id("ssh-key-problem").test_support().text_xs().text_color(theme.danger).child(m)))
                                .into_any_element()
                        }
                        SshKind::Password => field(label("SSH password"), Input::new(&i.ssh_secret).id("ssh-password")).into_any_element(),
                        SshKind::Agent => hint("Uses the keys your SSH agent holds (SSH_AUTH_SOCK).", &theme).into_any_element(),
                    };
                    let jumps = self.jumps.iter().enumerate().map(|(ix, hop)| {
                        hop_row(ix, hop.label(), &theme).child(
                            Button::new(("remove-jump", ix))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Close)
                                .accessibility_label("Remove jump host")
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_jump(ix, cx))),
                        )
                    });
                    let jumps: Vec<AnyElement> = jumps.map(|j| j.into_any_element()).collect();
                    let add: AnyElement = if self.adding_jump {
                        h_flex()
                            .gap_2()
                            .child(Input::new(&i.jump).id("jump").font_family(mono.clone()).flex_1())
                            .child(Button::new("add-jump-confirm").outline().label("Add").on_click(cx.listener(|this, _, window, cx| this.add_jump(window, cx))))
                            .into_any_element()
                    } else {
                        Button::new("add-jump")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .label("Add jump host")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.adding_jump = true;
                                let handle = gpui_kit::Focusable::focus_handle(this.inputs.jump.read(cx), cx);
                                handle.focus(window, cx);
                                cx.notify();
                            }))
                            .into_any_element()
                    };
                    let route = self.render_route(&theme, cx);
                    body = body
                        .child(
                            h_flex()
                                .gap_3()
                                .items_start()
                                .child(field(label("SSH host"), Input::new(&i.ssh_host).id("ssh-host")).flex_1())
                                .child(field(label("Port"), Input::new(&i.ssh_port).id("ssh-port").font_family(mono.clone())).w(cv(96.)).flex_none()),
                        )
                        .child(
                            h_flex()
                                .gap_3()
                                .items_start()
                                .child(field(label("User"), Input::new(&i.ssh_user).id("ssh-user")).flex_1())
                                .child(
                                    field(
                                        label("Sign in with"),
                                        segmented("ssh-auth", &["Key file", "Agent", "Password"], kind, cx.listener(|this, ix: &usize, _, cx| {
                                            this.ssh_kind = match *ix {
                                                0 => SshKind::KeyFile,
                                                1 => SshKind::Agent,
                                                _ => SshKind::Password,
                                            };
                                            cx.notify();
                                        })),
                                    )
                                    .flex_1(),
                                ),
                        )
                        .child(credential)
                        .child(v_flex().gap(cv(6.)).child(label("Jump hosts")).children(jumps).child(add))
                        .child(route);
                }
                body.into_any_element()
            }
            SectionKey::Tls => {
                let mode = self.profile.tls_mode;
                let verify = match mode {
                    TlsMode::VerifyCa => 1,
                    TlsMode::VerifyFull => 2,
                    _ => 0,
                };
                let verify_hint = match verify {
                    0 if mode.requires_tls() => "The connection is encrypted; the certificate isn’t checked.",
                    0 => "Encrypted when the server offers it; the certificate isn’t checked.",
                    1 => "CA checks that the certificate chain leads to a trusted CA.",
                    _ => "Full checks the certificate chain and that it was issued for this host.",
                };
                let engine = self.profile.engine;
                v_flex()
                    .gap(cv(14.))
                    .child(
                        gpui_kit::component::checkbox::Checkbox::new("tls-required")
                            .label("Require TLS")
                            .checked(mode.requires_tls())
                            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                this.profile.tls_mode = if *on { TlsMode::Require } else { TlsMode::default_for(engine) };
                                this.on_field_changed(cx);
                            })),
                    )
                    .child(
                        field(
                            label("Verify the server"),
                            segmented("tls-verify", &["Off", "CA", "Full"], verify, cx.listener(|this, ix: &usize, _, cx| {
                                this.profile.tls_mode = match *ix {
                                    1 => TlsMode::VerifyCa,
                                    2 => TlsMode::VerifyFull,
                                    _ if this.profile.tls_mode.verifies() => TlsMode::Require,
                                    _ => this.profile.tls_mode,
                                };
                                this.on_field_changed(cx);
                            })),
                        )
                        .child(hint(verify_hint, &theme)),
                    )
                    .child(field(
                        label("CA certificate"),
                        h_flex()
                            .gap_2()
                            .child(Input::new(&i.tls_ca).id("tls-ca").font_family(mono.clone()).flex_1())
                            .child(choose("tls-ca-choose", i.tls_ca.clone(), false, cx)),
                    ))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(field(label("Client certificate"), Input::new(&i.tls_cert).id("tls-cert").font_family(mono.clone())).flex_1())
                            .child(field(label("Client key"), Input::new(&i.tls_key).id("tls-key").font_family(mono.clone())).flex_1()),
                    )
                    .into_any_element()
            }
            SectionKey::Safety => {
                let changes = match &self.kind {
                    Kind::Edit { original, .. } => logic::changes(original, &self.preview_profile(cx)),
                    _ => Vec::new(),
                };
                let was = |label: &str| logic::was(&changes, label).map(|w| hint(w, &theme).text_color(theme.primary));
                let toggle = |id: &'static str, name: &'static str, help: &'static str, on: bool, set: fn(&mut ConnectionDialog, bool), cx: &mut Context<Self>| {
                    let was = was(name);
                    h_flex()
                        .items_start()
                        .gap_3()
                        .pb(cv(12.))
                        .border_b_1()
                        .border_color(theme.border)
                        .child(v_flex().flex_1().gap(cv(2.)).child(name).child(hint(help, &theme)).children(was))
                        .child(
                            Switch::new(id)
                                .checked(on)
                                .accessibility_label(name)
                                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                    set(this, *on);
                                    this.on_field_changed(cx);
                                })),
                        )
                };
                v_flex()
                    .gap(cv(14.))
                    .child(toggle(
                        "read-only",
                        "Read-only",
                        "Only statements that read run here. Writes are blocked.",
                        self.profile.read_only,
                        |this, on| this.profile.read_only = on,
                        cx,
                    ))
                    .children(logic::read_only_enforced_note(&self.profile).map(|note| {
                        h_flex()
                            .id("read-only-enforced")
                            .test_support()
                            .items_start()
                            .gap_2()
                            .text_xs()
                            .child(div().mt(cv(2.)).child(Icon::new(IconName::Check).xsmall().text_color(theme.success)))
                            .child(div().flex_1().child(note))
                    }))
                    .children(logic::oracle_read_only_advice(&self.profile).map(|advice| {
                        let grant = advice.grant.join("\n");
                        v_flex()
                            .id("oracle-read-only-advice")
                            .test_support()
                            .gap_2()
                            .px_3()
                            .py_2p5()
                            .rounded_lg()
                            .text_xs()
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(Icon::new(IconName::Info).small().text_color(theme.primary))
                                    .child(advice.title),
                            )
                            .child(advice.why)
                            // One run of text, so the name wraps with the
                            // words before it; the name stands out by weight.
                            .child({
                                let text = format!("{}{}.", advice.guard, advice.user);
                                let name = advice.guard.len()..advice.guard.len() + advice.user.len();
                                let strong = gpui_kit::HighlightStyle { font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
                                div().id("oracle-advice-guard").test_support().aria_label(gpui_kit::SharedString::from(text.clone())).child(
                                    gpui_kit::StyledText::new(gpui_kit::SharedString::from(text)).with_highlights(vec![(name, strong)]),
                                )
                            })
                            .child(
                                h_flex()
                                    .items_start()
                                    .gap(cv(6.))
                                    .py(cv(6.))
                                    .pr_1()
                                    .pl(cv(10.))
                                    .rounded_md()
                                    .bg(theme.title_bar)
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(mono.clone())
                                            .children(advice.grant.iter().map(|l| div().truncate().child(l.clone()))),
                                    )
                                    .child(
                                        Button::new("oracle-advice-copy")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .accessibility_label("Copy")
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(grant.clone()))
                                            }),
                                    ),
                            )
                            .child(div().text_color(theme.muted_foreground).child(advice.foot))
                    }))
                    .child({
                        // Production always confirms: the switch is locked on.
                        let production = self.profile.environment == Some(Environment::Production);
                        let help = if production {
                            "Production connections always confirm commits."
                        } else {
                            "Writes run in a transaction and wait for Commit or Roll back."
                        };
                        h_flex()
                            .items_start()
                            .gap_3()
                            .pb(cv(12.))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(v_flex().flex_1().gap(cv(2.)).child("Confirm commits").child(hint(help, &theme)).children(was("Confirm commits")))
                            .child(
                                Switch::new("confirm-commits")
                                    .checked(self.profile.confirm_commits || production)
                                    .disabled(production)
                                    .accessibility_label("Confirm commits")
                                    .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                        this.profile.confirm_commits = *on;
                                        this.on_field_changed(cx);
                                    })),
                            )
                    })
                    .child(
                        field(
                            h_flex()
                                .gap_2()
                                .child(label("Reconnect after a lost session"))
                                .when(self.profile.environment == Some(Environment::Production), |row| {
                                    row.child(
                                        div()
                                            .id("reconnect-production-default")
                                            .px(cv(6.))
                                            .rounded(cv(4.))
                                            .text_xs()
                                            .text_color(theme.danger)
                                            .bg(theme.danger.opacity(if theme.is_dark() { 0.16 } else { 0.10 }))
                                            .child("Production default"),
                                    )
                                }),
                            segmented(
                                "reconnect-mode",
                                &["Automatic", "Manual"],
                                usize::from(self.profile.reconnect == jnana_db::ReconnectMode::Manual),
                                cx.listener(|this, ix: &usize, _, cx| {
                                    this.set_reconnect(if *ix == 1 {
                                        jnana_db::ReconnectMode::Manual
                                    } else {
                                        jnana_db::ReconnectMode::Automatic
                                    });
                                    this.on_field_changed(cx);
                                }),
                            ),
                        )
                        .child(hint(logic::RECONNECT_HINT, &theme))
                        .children(was("Reconnect")),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child(field(label("Row limit"), Input::new(&i.row_limit).id("row-limit").font_family(mono.clone())).children(was("Row limit")).flex_1())
                            .child(
                                field(label_with("Statement timeout", "(optional)", &theme), Input::new(&i.timeout).id("statement-timeout").font_family(mono.clone()))
                                    .children(was("Timeout"))
                                    .flex_1(),
                            ),
                    )
                    // Phase 7: on by default everywhere, Production included.
                    .child(toggle(
                        "keep-results",
                        logic::KEEP_RESULTS_LABEL,
                        logic::KEEP_RESULTS_HINT,
                        self.profile.keep_results,
                        |this, on| this.profile.keep_results = on,
                        cx,
                    ))
                    .child(self.render_agent_access(cx).children(self.agents_was(cx).map(|w| hint(w, &theme).text_color(theme.primary))))
                    .into_any_element()
            }
            SectionKey::Connections => {
                let note = |icon: gpui_kit::assets::IconName, text: &'static str| {
                    h_flex()
                        .items_start()
                        .gap(cv(8.))
                        .text_xs()
                        .child(div().flex_none().mt(cv(1.)).text_color(theme.muted_foreground).child(Icon::new(icon).xsmall()))
                        .child(div().flex_1().child(text))
                };
                v_flex()
                    .gap(cv(14.))
                    .child(
                        field(
                            label(logic::POOL_LABEL),
                            h_flex()
                                .items_center()
                                .gap(cv(10.))
                                .text_sm()
                                .child("Up to")
                                .child(
                                    div().w(cv(104.)).child(
                                        gpui_kit::component::input::NumberInput::new(&i.sessions)
                                            .accessibility_label(logic::POOL_LABEL)
                                            .small(),
                                    ),
                                )
                                .child(div().text_color(theme.muted_foreground).child(logic::POOL_RANGE_NOTE)),
                        )
                        .child(hint(logic::POOL_HINT, &theme).id("pool-hint").test_support()),
                    )
                    .child(
                        v_flex()
                            .gap(cv(8.))
                            .px(cv(12.))
                            .py(cv(10.))
                            .rounded(cv(8.))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .child(note(gpui_kit::assets::IconName::ListEnd, logic::POOL_NOTE_UI))
                            .child(note(gpui_kit::assets::IconName::Clock, logic::POOL_NOTE_IDLE)),
                    )
                    .child(hint(logic::POOL_SERVER_HINT, &theme))
                    .into_any_element()
            }
            SectionKey::PgSettings => v_flex()
                .gap(cv(14.))
                .child({
                    // With Opens in set, it comes first (phase 11f).
                    let opens_in = self.inputs.opens_in.read(cx).value().trim().to_string();
                    let typed = i.pg_search_path.read(cx).value().trim().to_string();
                    let help = match (opens_in.is_empty(), typed.is_empty()) {
                        (true, _) => "The schemas looked in, in order.".to_string(),
                        (false, true) => format!("{opens_in}, then the server’s path (from Opens in)."),
                        (false, false) => format!("{opens_in}, then these, in order (Opens in comes first)."),
                    };
                    field(label("search_path"), Input::new(&i.pg_search_path).id("search-path").font_family(mono.clone())).child(hint(help, &theme))
                })
                .child(field(label("Application name"), Input::new(&i.pg_app_name).id("application-name")))
                .into_any_element(),
            SectionKey::SessionSql => field(label("Run on every connect"), Input::new(&i.session_sql).id("session-sql").font_family(mono.clone()))
                .child(hint("Statements separated by semicolons, run after every connect and reconnect.", &theme))
                .into_any_element(),
            SectionKey::PasswordSource => self.render_keep_password(cx).into_any_element(),
            SectionKey::MyCharset => h_flex()
                .gap_3()
                .child(field(label("Character set"), Input::new(&i.my_charset).id("charset").font_family(mono.clone())).flex_1())
                .child(field(label("Collation"), Input::new(&i.my_collation).id("collation").font_family(mono.clone())).flex_1())
                .into_any_element(),
            SectionKey::MyTimeZone => field(label("Session time zone"), Input::new(&i.my_time_zone).id("time-zone").font_family(mono.clone()))
                .child(hint("+00:00, Europe/Oslo or SYSTEM. Empty keeps the server’s.", &theme))
                .into_any_element(),
            SectionKey::MySqlMode => field(label("sql_mode"), Input::new(&i.my_sql_mode).id("sql-mode").font_family(mono.clone()))
                .child(hint("How strict MySQL is with data. Empty keeps the server default.", &theme))
                .into_any_element(),
            SectionKey::OraWallet => field(
                label("Wallet folder"),
                h_flex()
                    .gap_2()
                    .child(Input::new(&i.ora_wallet).id("wallet").font_family(mono.clone()).flex_1())
                    .child(choose("wallet-choose", i.ora_wallet.clone(), true, cx)),
            )
            .child(hint("The folder with ewallet.pem, for TLS with a wallet.", &theme))
            .into_any_element(),
            SectionKey::OraTns => {
                let path = crate::core_api::tnsnames_label();
                let text = match self.tns_aliases.len() {
                    0 => format!("No tnsnames.ora found at {path}. Set TNS_ADMIN to its folder."),
                    n => format!("{n} aliases from {path}. Choose one under Connect by, TNS alias."),
                };
                hint(text, &theme).into_any_element()
            }
            SectionKey::OraNls => v_flex()
                .gap(cv(14.))
                .child(field(label("NLS_DATE_FORMAT"), Input::new(&i.nls_date).id("nls-date").font_family(mono.clone())))
                .child(field(label("NLS_TIMESTAMP_FORMAT"), Input::new(&i.nls_timestamp).id("nls-timestamp").font_family(mono.clone())))
                .child(field(label("NLS_NUMERIC_CHARACTERS"), Input::new(&i.nls_numeric).id("nls-numeric").font_family(mono.clone())))
                .into_any_element(),
        }
    }

    fn render_route(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let testing = matches!(self.tunnel_test, Loading::Busy);
        let rows: Vec<AnyElement> = match &self.tunnel_test {
            Loading::Ready(results) => results
                .iter()
                .enumerate()
                .map(|(ix, r)| {
                    hop_mark_row(
                        ix,
                        if r.ok { "✓" } else { "✕" },
                        if r.ok { theme.success } else { theme.danger },
                        r.label.clone(),
                        r.ms.map(|ms| format!("{ms} ms")).or(r.error.clone()).unwrap_or_default(),
                        theme,
                    )
                    .into_any_element()
                })
                .collect(),
            _ => Vec::new(),
        };
        v_flex()
            .gap(cv(6.))
            .child(
                h_flex().justify_between().child(label("Route")).child(
                    Button::new("test-tunnel")
                        .outline()
                        .xsmall()
                        .label("Test tunnel")
                        .loading(testing)
                        .on_click(cx.listener(|this, _, _, cx| this.test_tunnel(cx))),
                ),
            )
            .children(rows)
    }

    fn render_pick(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let filter = self.inputs.pick_filter.read(cx).value().trim().to_ascii_lowercase();
        let engine = self.profile.engine;
        let list = |id: &'static str, items: &Loading<Vec<crate::core_api::Listed>>, picked: &Option<String>, on_pick: fn(&mut ConnectionDialog, String, &mut Context<ConnectionDialog>), cx: &mut Context<Self>| -> AnyElement {
            let body: AnyElement = match items {
                Loading::Idle => div().into_any_element(),
                Loading::Busy => h_flex().h(cv(30.)).px_2().gap_2().child(Spinner::new().xsmall()).child(hint("Loading…", &theme)).into_any_element(),
                Loading::Failed(e) => div().p_2().text_xs().text_color(theme.danger).child(e.clone()).into_any_element(),
                Loading::Ready(items) => {
                    let rows: Vec<AnyElement> = items
                        .iter()
                        .filter(|d| filter.is_empty() || d.name.to_ascii_lowercase().contains(&filter))
                        .map(|d| {
                            let name = d.name.clone();
                            ListItem::new(ElementId::Name(format!("{id}-{}", d.name).into()))
                                .selected(picked.as_deref() == Some(d.name.as_str()))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_2()
                                        .child(div().flex_1().min_w_0().truncate().child(d.name.clone()))
                                        .child(div().text_xs().text_color(theme.muted_foreground).child(d.meta.clone())),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| on_pick(this, name.clone(), cx)))
                                .into_any_element()
                        })
                        .collect();
                    v_flex().gap(cv(2.)).children(rows).into_any_element()
                }
            };
            panel(&theme).id(id).p_1().max_h(cv(220.)).overflow_y_scroll().child(body).into_any_element()
        };
        let db_list = (engine != Engine::Oracle).then(|| {
            field(label("Database"), list("databases", &self.databases, &self.picked_db, |this, db, cx| this.pick_database(db, cx), cx)).flex_1()
        });
        let schema_list = (engine != Engine::MySql).then(|| {
            let title = match (&self.picked_db, engine) {
                (Some(db), Engine::Postgres) => format!("Schema in {db}"),
                _ => "Schema".to_string(),
            };
            field(label(title), list("schemas", &self.schemas, &self.picked_schema, |this, s, cx| this.pick_schema(s, cx), cx)).flex_1()
        });
        let many = matches!(&self.databases, Loading::Ready(l) if l.len() > 12) || matches!(&self.schemas, Loading::Ready(l) if l.len() > 12);
        let name = self.profile.display_name();
        let checklist = self.attempt.rows().map(|rows| self.render_checklist(rows, &theme));
        v_flex()
            .id("pick")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(cv(26.))
            .pt(cv(20.))
            .pb(cv(24.))
            .gap(cv(14.))
            .child(page_heading(format!("Connected to {name}"), div().child("Saved. Pick where its first tab opens.").into_any_element(), &theme))
            .when(many, |c| {
                c.child(
                    Input::new(&self.inputs.pick_filter)
                        .id("pick-filter")
                        .prefix(Icon::new(IconName::Search).small().text_color(theme.muted_foreground))
                        .aria_label("Filter databases and schemas"),
                )
            })
            .child(h_flex().gap(cv(18.)).items_start().children(db_list).children(schema_list))
            .child(hint("You can switch later from the path bar.", &theme))
            .children(checklist)
    }
}

fn ok_line(id: &'static str, text: String, theme: &Theme) -> impl IntoElement + use<> {
    h_flex()
        .id(id)
        .gap_2()
        .px(cv(10.))
        .py_2()
        .rounded(theme.radius)
        .text_color(theme.success)
        .bg(success_tint(theme))
        .child(Icon::new(IconName::Check).xsmall())
        .child(text)
}

fn wait_dot(theme: &Theme) -> AnyElement {
    div().size(cv(8.)).rounded_full().border_1().border_color(faint(theme)).into_any_element()
}

fn hop_row(ix: usize, label: String, theme: &Theme) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(("jump-row", ix))
        .gap(cv(10.))
        .h(cv(30.))
        .pl(cv(10.))
        .pr_1()
        .rounded(theme.radius)
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(div().text_xs().font_family(theme.mono_font_family.clone()).text_color(theme.muted_foreground).child((ix + 1).to_string()))
        .child(div().flex_1().font_family(theme.mono_font_family.clone()).child(label))
}

fn hop_mark_row(ix: usize, mark: &'static str, color: gpui_kit::Hsla, name: String, note: String, theme: &Theme) -> impl IntoElement + use<> {
    h_flex()
        .id(("route-row", ix))
        .gap(cv(10.))
        .h(cv(30.))
        .pl(cv(10.))
        .pr_1()
        .rounded(theme.radius)
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(div().w(cv(14.)).flex_none().text_xs().text_color(color).child(mark))
        .child(div().flex_1().font_family(theme.mono_font_family.clone()).child(name))
        .child(div().text_xs().text_color(theme.muted_foreground).child(note))
}
