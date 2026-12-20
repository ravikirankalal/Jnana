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
    BODY_HEIGHT, NAV_WIDTH, cv, faint, hint, inline_error, label, panel, segmented, segmented_fit, success_tint, warning_tint,
};
use super::{Attempt, CONTEXT, ConnectionDialog, Entry, Kind, Loading, Origin, SshKind, Step};
use super::RowState;
use gpui_kit::base::TestSupportExt as _;
use crate::core_api::Fix;
use jnana_ui::system::{Band, Caption, IconButton, ListRow, MenuRow, StatusDot};
use jnana_ui::{AppIcon, FormField, SettingGroup, SettingRow, Tone};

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
        Kind::Duplicate { source, .. } => Caption::new("dialog-header-note", format!("A copy of {source}. The password isn’t copied.")).into_any_element(),
        Kind::New => Caption::new("dialog-header-note", step_note(this)).into_any_element(),
    };
    let more = (this.step == Step::Form).then(|| {
        let v = view.clone();
        let edit = matches!(this.kind, Kind::Edit { .. });
        Button::new("more").ghost().small().icon(IconName::Ellipsis).accessibility_label("More").dropdown_menu(move |menu, _, cx| {
            let (a, b, c) = (v.clone(), v.clone(), v.clone());
            if edit {
                menu.item(
                    PopupMenuItem::new("Duplicate connection")
                        .on_click(move |_, window, cx| a.update(cx, |this, cx| this.duplicate_from_edit(window, cx))),
                )
                .item(PopupMenuItem::new("Copy connection string").on_click(move |_, _, cx| b.update(cx, |this, cx| this.copy_connection_string(cx))))
                .separator()
                .item(
                    MenuRow::new("dialog-menu-delete", "Delete connection…")
                        .danger()
                        .on_click(move |_, window, cx| c.update(cx, |this, cx| this.delete(window, cx)))
                        .into_item(cx),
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
    let mut band = Band::header("dialog-header")
        .child(div().id("dialog-title").font_weight(FontWeight::SEMIBOLD).child(title(this)))
        .child(note)
        .child(div().flex_1());
    if let Some(more) = more {
        band = band.child(more);
    }
    div()
        .key_context(CONTEXT)
        .child(band.child(
            IconButton::new("close", AppIcon::Close, "Close").on_click(|_, window, cx| window.close_dialog(cx)),
        ))
        .into_any_element()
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
        (Step::Start, _) => (Some(Caption::new("footer-note-start", "Enter to connect · Esc to close").into_any_element()), vec![cancel.into_any_element()]),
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
            let reconnect = *open && this.collect(cx).map_or(true, |p| logic::needs_reconnect(original, &p));
            let status = match this.problems(cx).into_iter().next() {
                Some(p) => two_tone(&p.long, " Saving keeps it; connecting will fail until it’s fixed.", theme.danger, &theme),
                None => {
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
                (_, Attempt::Running { .. }) => Caption::new("footer-note-running", "Connecting… Esc stops.").into_any_element(),
                (Some(p), _) => two_tone(&p.long, "", theme.danger, &theme),
                (None, Attempt::Tested { summary, .. }) => two_tone(summary, "", theme.success, &theme),
                (None, _) if twin.is_some() => twin_status(twin.as_ref().expect("checked"), &theme),
                (None, _) if matches!(this.kind, Kind::Duplicate { .. }) => Caption::new("footer-note-copy", "Connect saves the copy.").into_any_element(),
                (None, _) => Caption::new("footer-note-save", "Save without connecting is in ⋯.").into_any_element(),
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
    let mut band = Band::footer("dialog-footer").child(div().id("footer-status").test_support().flex_1().min_w_0().text_xs().children(status));
    for button in buttons {
        band = band.child(button);
    }
    div().key_context(CONTEXT).child(band).into_any_element()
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
                                .child(Caption::new(format!("engine-note-{}", engine.short()), note)),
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
                    .on_click(cx.listener(|this, _, _, cx| this.copy_details_and_flash(cx))),
            )
            .into_any_element()
    }

    /// Copy details, then redraw in two seconds so "Copied" goes back to
    /// "Copy details".
    fn copy_details_and_flash(&mut self, cx: &mut Context<Self>) {
        self.copy_details(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Whether the last connect failed at `place`.
    fn has_error_at(&self, place: ErrorPlace) -> bool {
        self.attempt.error().is_some_and(|e| e.place == place)
    }

    /// The field's words under its control: the connect error for `place`
    /// with its fix (from `error_copy`: "Use port N and retry", ...) and
    /// Copy details, if the last connect failed there; otherwise `hint`
    /// (what Edit changed), which an error replaces.
    fn with_error_at(&self, field: FormField, place: ErrorPlace, hint: String, cx: &mut Context<Self>) -> FormField {
        let Some(copy) = self.attempt.error().filter(|e| e.place == place).cloned() else {
            return field.hint(hint);
        };
        let copied = self.copied_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
        let mut field = field.error(copy.title, copy.body);
        if let Some((fix, text)) = copy.fix {
            field = field.fix(text, cx.listener(move |this, _, window, cx| this.apply_fix(fix, window, cx)));
        }
        field.quiet_action(if copied { "Copied" } else { "Copy details" }, cx.listener(|this, _, _, cx| this.copy_details_and_flash(cx)))
    }

    /// The inline error for `place` under the checklist, if the last connect
    /// failed there (a field's error is `with_error_at`).
    fn error_at(&self, place: ErrorPlace, cx: &mut Context<Self>) -> Option<AnyElement> {
        let copy = self.attempt.error().filter(|e| e.place == place)?.clone();
        let theme = cx.theme().clone();
        let actions = self.error_actions(copy.fix.clone(), cx);
        Some(inline_error(&copy.title, &copy.body, actions, &theme).id(ElementId::Name(format!("error-{place:?}").into())).test_support().into_any_element())
    }

    /// What is wrong with the value at `focus`, if anything (drawn as the
    /// field's Danger message).
    fn field_message(&self, focus: super::Focus) -> Option<String> {
        let (f, message) = self.field_error.as_ref()?;
        (*f == focus).then(|| message.clone())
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
        // No agent access to summarize: it is the same everywhere (16 Dec).
        let agents = String::new();
        let changed: Vec<Page> = match &self.kind {
            Kind::Edit { original, .. } => logic::changes(original, &p).iter().map(|c| c.page()).collect(),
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
                let tone = if problem.is_some() { Tone::Danger } else { Tone::Muted };
                let id = format!("page-{}", page.id());
                let row = ListRow::new(id.clone(), page.title(p.engine)).summary(tone, summary).selected(selected);
                let row = row.when(changed.contains(&page), |r| r.trailing(StatusDot::accent().label("Changed").id(ElementId::Name(format!("{id}-dot").into()))));
                row.when(clickable, |r| r.on_click(cx.listener(move |this, _, _, cx| this.show_page(page, cx))))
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
                            FormField::new(key.title()).child(body).into_any_element()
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
        // What Edit changed, as a field's hint ("" when nothing: no hint).
        let was = |label: &str| logic::was(&changes, label).unwrap_or_default();
        let new = matches!(self.kind, Kind::New);

        let name = {
            let below = if new { "From the database and host until you change it.".to_string() } else { was("Name") };
            FormField::new("Name").child(Input::new(&self.inputs.name).id("name")).hint(below).into_any_element()
        };
        // Group (phase 11f): its list offers the groups, No group, and a
        // new group for a name that isn't one.
        let group = FormField::new("Group")
            .child(Input::new(&self.inputs.group).id("group").aria_label("Group").list(&self.group_list))
            .hint(was("Group"))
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
            FormField::new("Opens in")
                .suffix("schema")
                .child(Input::new(&self.inputs.opens_in).id("opens-in").aria_label("Opens in").font_family(mono.clone()).list(&self.schema_list))
                .hint(help)
                .hint(was("Opens in"))
                .into_any_element()
        });
        let environment = {
            let below = if new && !self.env_chosen { "Guessed from the host.".to_string() } else { was("Environment") };
            self.render_environment(cx).hint(below).into_any_element()
        };

        let mut cells: Vec<AnyElement> = Vec::new();
        // Host.
        let error_host = self.has_error_at(ErrorPlace::Host);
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
            if error_host {
                host = host.border_color(theme.danger);
            }
            // Under the host: the connect error (with its actions), else
            // what is wrong with the value, else what Edit changed.
            let message = self.field_message(super::Focus::Host).filter(|_| !error_host);
            let changed = if message.is_some() { String::new() } else { Some(was("Host")).filter(|w| !w.is_empty()).unwrap_or_else(|| was("Port")) };
            let field = FormField::new("Host").child(host).message(Tone::Danger, message.unwrap_or_default());
            self.with_error_at(field, ErrorPlace::Host, changed, cx).into_any_element()
        });
        let user = FormField::new("User").child(Input::new(&self.inputs.user).id("user")).hint(was("User")).into_any_element();
        let pass_error = self.attempt.error().is_some_and(|e| e.place == ErrorPlace::Password);
        let mut password = Input::new(&self.inputs.password).id("password").aria_label("Password");
        if pass_error {
            password = password.border_color(theme.danger);
        } else if !matches!(self.kind, Kind::Edit { .. }) {
            password = password.mask_toggle();
        }
        let password = self.with_error_at(FormField::new("Password").child(password), ErrorPlace::Password, String::new(), cx).into_any_element();
        match engine {
            Engine::Postgres | Engine::MySql => {
                let suffix = if engine == Engine::MySql { "(optional)" } else { "" };
                let database = FormField::new("Database").suffix(suffix).child(Input::new(&self.inputs.database).id("database"));
                let database = self.with_error_at(database, ErrorPlace::Database, was("Database"), cx).into_any_element();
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
                let connect_by = FormField::new("Connect by")
                    .child(segmented("connect-by", &["Service name", "SID", "TNS alias"], by, cx.listener(|this, ix: &usize, _, cx| this.set_oracle_by(*ix, cx))))
                    .hint(was("Connect by"))
                    .into_any_element();
                let target = if by == 2 {
                    let path = crate::core_api::tnsnames_label();
                    let help = if self.tns_aliases.is_empty() {
                        format!("No aliases found in {path}.")
                    } else {
                        format!("From {path}. The alias sets host, port and service.")
                    };
                    FormField::new("TNS alias")
                        .child(Select::new(&self.tns).id("tns-alias").placeholder("Choose an alias").accessibility_label("TNS alias"))
                        .hint(help)
                        .into_any_element()
                } else {
                    let l = if by == 0 { "Service name" } else { "SID" };
                    let service = FormField::new(l).child(Input::new(&self.inputs.database).id("database").font_family(mono.clone()));
                    self.with_error_at(service, ErrorPlace::Database, was("Service"), cx).into_any_element()
                };
                let sysdba = self.profile.engine_settings.oracle.connect_as == OracleConnectAs::Sysdba;
                let connect_as = FormField::new("Connect as")
                    .suffix("(optional)")
                    .child(segmented("connect-as", &["Normal", "SYSDBA"], sysdba as usize, cx.listener(|this, ix: &usize, _, cx| this.set_oracle_as(*ix == 1, cx))))
                    .hint(was("Connect as"))
                    .into_any_element();
                match host_cell {
                    Some(host) => cells.extend([host, connect_by, target, connect_as, user, password]),
                    None => cells.extend([connect_by, target, user, password, connect_as]),
                }
                cells.extend(opens_in);
            }
        }
        let keep = self.render_keep_password(cx).hint(was("Password from")).into_any_element();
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
                    .child("Production: commits always wait for your OK, and a lost session waits for you (Reconnect, on Safety)."),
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
        FormField::new("Tab colour")
            .suffix("(optional)")
            .child(h_flex().gap_1().children(swatches))
            .hint(logic::was(changes, "Tab colour").unwrap_or_default())
    }

    fn render_environment(&self, cx: &mut Context<Self>) -> FormField {
        let selected = logic::ENVIRONMENTS.iter().position(|e| *e == self.profile.environment).unwrap_or(0);
        FormField::new("Environment").child(segmented_fit(
            "environment",
            &["None", "Development", "Staging", "Production"],
            selected,
            cx.listener(|this, ix: &usize, _, cx| this.set_environment(logic::ENVIRONMENTS[*ix], cx)),
        ))
    }

    fn render_keep_password(&self, cx: &mut Context<Self>) -> FormField {
        let source = self.profile.password_source;
        FormField::new("Keep the password")
            .child(segmented(
                "keep-password",
                &["Keychain", "Ask each time"],
                (source == PasswordSource::AskEachTime) as usize,
                cx.listener(|this, ix: &usize, _, cx| {
                    this.set_password_source(if *ix == 1 { PasswordSource::AskEachTime } else { PasswordSource::Keychain }, cx)
                }),
            ))
            .hint(logic::keep_hint(source))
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
        // The box, then Oracle's EZConnect line under it (a mono run in ink
        // after muted words, which a hint cannot draw), 6 px apart as the
        // field's own parts are.
        FormField::new("Connection string").child(
            v_flex()
                .gap(cv(6.))
                .min_w_0()
                .child(
                    h_flex()
                        .id("preview")
                        .test_support()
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
                            IconButton::new("copy-connection-string", AppIcon::Copy, "Copy connection string")
                                .tooltip("Copy connection string · password left out")
                                .when(empty, |b| b.disabled_because("nothing to copy yet"))
                                .on_click(cx.listener(|this, _, _, cx| this.copy_connection_string(cx))),
                        ),
                )
                .children(ez.map(|ez| {
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("EZConnect")
                        .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(ez))
                })),
        )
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
                                .child(Caption::new("ssh-tunnel-note", "Jnana opens the tunnel, then reaches the host on the Connection page through it.")),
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
                            FormField::new("Key file")
                                .child(
                                    v_flex()
                                        .gap(cv(6.))
                                        .child(h_flex().gap_2().child(key).child(choose("ssh-key-choose", i.ssh_key.clone(), false, cx)))
                                        .children(problem.map(|m| div().id("ssh-key-problem").test_support().text_xs().text_color(theme.danger).child(m))),
                                )
                                .into_any_element()
                        }
                        SshKind::Password => FormField::new("SSH password").child(Input::new(&i.ssh_secret).id("ssh-password")).into_any_element(),
                        SshKind::Agent => Caption::new("ssh-agent-note", "Uses the keys your SSH agent holds (SSH_AUTH_SOCK).").into_any_element(),
                    };
                    let jumps = self.jumps.iter().enumerate().map(|(ix, hop)| {
                        hop_row(ix, hop.label(), &theme).child(
                            IconButton::new(format!("remove-jump-{ix}"), AppIcon::Close, "Remove jump host")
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
                        IconButton::labelled("add-jump", AppIcon::Add, "Add jump host")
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
                                .child(share(FormField::new("SSH host").child(Input::new(&i.ssh_host).id("ssh-host"))))
                                .child(div().w(cv(96.)).flex_none().min_w_0().child(FormField::new("Port").child(Input::new(&i.ssh_port).id("ssh-port").font_family(mono.clone())))),
                        )
                        .child(
                            h_flex()
                                .gap_3()
                                .items_start()
                                .child(share(FormField::new("User").child(Input::new(&i.ssh_user).id("ssh-user"))))
                                .child(share(FormField::new("Sign in with").child(segmented(
                                    "ssh-auth",
                                    &["Key file", "Agent", "Password"],
                                    kind,
                                    cx.listener(|this, ix: &usize, _, cx| {
                                        this.ssh_kind = match *ix {
                                            0 => SshKind::KeyFile,
                                            1 => SshKind::Agent,
                                            _ => SshKind::Password,
                                        };
                                        cx.notify();
                                    }),
                                )))),
                        )
                        .child(credential)
                        .child(FormField::new("Jump hosts").child(v_flex().gap(cv(6.)).children(jumps).child(add)))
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
                        FormField::new("Verify the server")
                            .child(segmented("tls-verify", &["Off", "CA", "Full"], verify, cx.listener(|this, ix: &usize, _, cx| {
                                this.profile.tls_mode = match *ix {
                                    1 => TlsMode::VerifyCa,
                                    2 => TlsMode::VerifyFull,
                                    _ if this.profile.tls_mode.verifies() => TlsMode::Require,
                                    _ => this.profile.tls_mode,
                                };
                                this.on_field_changed(cx);
                            })))
                            .hint(verify_hint),
                    )
                    .child(
                        FormField::new("CA certificate").child(
                            h_flex()
                                .gap_2()
                                .child(Input::new(&i.tls_ca).id("tls-ca").font_family(mono.clone()).flex_1())
                                .child(choose("tls-ca-choose", i.tls_ca.clone(), false, cx)),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(share(FormField::new("Client certificate").child(Input::new(&i.tls_cert).id("tls-cert").font_family(mono.clone()))))
                            .child(share(FormField::new("Client key").child(Input::new(&i.tls_key).id("tls-key").font_family(mono.clone())))),
                    )
                    .into_any_element()
            }
            SectionKey::Safety => {
                let changes = match &self.kind {
                    Kind::Edit { original, .. } => logic::changes(original, &self.preview_profile(cx)),
                    _ => Vec::new(),
                };
                let was = |label: &str| logic::was(&changes, label).map(|w| hint(w, &theme).text_color(theme.primary));
                // Board AC: one hairline group of setting rows (label, one
                // hint, the control on the right; descriptions behind ⓘ).
                // No agent settings and no Confirm commits: agents' grants
                // are Jnana's, and commits follow the Autocommit tick.
                let switch = |id: &'static str, name: &'static str, on: bool, set: fn(&mut ConnectionDialog, bool), cx: &mut Context<Self>| {
                    Switch::new(id).checked(on).accessibility_label(name).on_change(cx.listener(move |this, on: &bool, _, cx| {
                        set(this, *on);
                        this.on_field_changed(cx);
                    }))
                };
                let production = self.profile.environment == Some(Environment::Production);
                let mut read_only = SettingRow::new("safety-read-only", "Read-only")
                    .hint(logic::READ_ONLY_HINT)
                    .control(switch("read-only", "Read-only", self.profile.read_only, |this, on| this.profile.read_only = on, cx));
                if let Some(w) = was("Read-only") {
                    read_only = read_only.below(w);
                }
                if let Some(note) = logic::read_only_enforced_note(&self.profile) {
                    read_only = read_only.below(
                        h_flex()
                            .id("read-only-enforced")
                            .test_support()
                            .items_start()
                            .gap_2()
                            .child(div().mt(cv(2.)).child(Icon::new(IconName::Check).xsmall().text_color(theme.success)))
                            .child(div().flex_1().child(note)),
                    );
                }
                let mut reconnect = SettingRow::new("safety-reconnect", "Reconnect after a lost session")
                    .hint(if production { "Production default" } else { logic::RECONNECT_SHORT })
                    .info(logic::RECONNECT_HINT)
                    .control(
                        segmented_fit(
                            "reconnect-mode",
                            &["Automatic", "Manual"],
                            usize::from(self.profile.reconnect == jnana_db::ReconnectMode::Manual),
                            cx.listener(|this, ix: &usize, _, cx| {
                                this.set_reconnect(if *ix == 1 { jnana_db::ReconnectMode::Manual } else { jnana_db::ReconnectMode::Automatic });
                                this.on_field_changed(cx);
                            }),
                        ),
                    );
                if production {
                    reconnect = reconnect.hint_tone(Tone::Danger);
                }
                if let Some(w) = was("Reconnect") {
                    reconnect = reconnect.below(w);
                }
                let mut row_limit =
                    SettingRow::new("safety-row-limit", "Row limit").control(div().w(cv(140.)).child(Input::new(&i.row_limit).id("row-limit").font_family(mono.clone())));
                if let Some(w) = was("Row limit") {
                    row_limit = row_limit.below(w);
                }
                let mut timeout = SettingRow::new("safety-timeout", "Statement timeout")
                    .hint("Optional")
                    .control(div().w(cv(140.)).child(Input::new(&i.timeout).id("statement-timeout").font_family(mono.clone())));
                if let Some(w) = was("Timeout") {
                    timeout = timeout.below(w);
                }
                // Phase 23: Keep results went with Result history.
                // Oracle's advice shows under Read-only, as before.
                if let Some(advice) = logic::oracle_read_only_advice(&self.profile) {
                        let grant = advice.grant.join("\n");
                        read_only = read_only.below(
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
                                        IconButton::new("oracle-advice-copy", AppIcon::Copy, "Copy")
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(grant.clone()))
                                            }),
                                    ),
                            )
                            .child(div().text_color(theme.muted_foreground).child(advice.foot)),
                        );
                }
                SettingGroup::new("safety-group").row(read_only).row(reconnect).row(row_limit).row(timeout).into_any_element()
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
                        FormField::new(logic::POOL_LABEL)
                            .child(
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
                            .hint(logic::POOL_HINT),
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
                    .child(Caption::new("pool-server-note", logic::POOL_SERVER_HINT))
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
                    FormField::new("search_path").child(Input::new(&i.pg_search_path).id("search-path").font_family(mono.clone())).hint(help)
                })
                .child(FormField::new("Application name").child(Input::new(&i.pg_app_name).id("application-name")))
                .into_any_element(),
            SectionKey::SessionSql => FormField::new("Run on every connect")
                .child(Input::new(&i.session_sql).id("session-sql").font_family(mono.clone()))
                .hint("Statements separated by semicolons, run after every connect and reconnect.")
                .into_any_element(),
            SectionKey::PasswordSource => self.render_keep_password(cx).into_any_element(),
            SectionKey::MyCharset => h_flex()
                .gap_3()
                .child(share(FormField::new("Character set").child(Input::new(&i.my_charset).id("charset").font_family(mono.clone()))))
                .child(share(FormField::new("Collation").child(Input::new(&i.my_collation).id("collation").font_family(mono.clone()))))
                .into_any_element(),
            SectionKey::MyTimeZone => FormField::new("Session time zone")
                .child(Input::new(&i.my_time_zone).id("time-zone").font_family(mono.clone()))
                .hint("+00:00, Europe/Oslo or SYSTEM. Empty keeps the server’s.")
                .into_any_element(),
            SectionKey::MySqlMode => FormField::new("sql_mode")
                .child(Input::new(&i.my_sql_mode).id("sql-mode").font_family(mono.clone()))
                .hint("How strict MySQL is with data. Empty keeps the server default.")
                .into_any_element(),
            SectionKey::OraWallet => FormField::new("Wallet folder")
                .child(
                    v_flex()
                        .gap(cv(6.))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(Input::new(&i.ora_wallet).id("wallet").font_family(mono.clone()).flex_1())
                                .child(choose("wallet-choose", i.ora_wallet.clone(), true, cx)),
                        )
                        .child(Caption::new("wallet-note", "The folder with ewallet.pem, for TLS with a wallet.")),
                )
                .into_any_element(),
            SectionKey::OraTns => {
                let path = crate::core_api::tnsnames_label();
                let text = match self.tns_aliases.len() {
                    0 => format!("No tnsnames.ora found at {path}. Set TNS_ADMIN to its folder."),
                    n => format!("{n} aliases from {path}. Choose one under Connect by, TNS alias."),
                };
                Caption::new("tns-note", text).into_any_element()
            }
            SectionKey::OraNls => v_flex()
                .gap(cv(14.))
                .child(FormField::new("NLS_DATE_FORMAT").child(Input::new(&i.nls_date).id("nls-date").font_family(mono.clone())))
                .child(FormField::new("NLS_TIMESTAMP_FORMAT").child(Input::new(&i.nls_timestamp).id("nls-timestamp").font_family(mono.clone())))
                .child(FormField::new("NLS_NUMERIC_CHARACTERS").child(Input::new(&i.nls_numeric).id("nls-numeric").font_family(mono.clone())))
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
                Loading::Busy => h_flex().h(cv(30.)).px_2().gap_2().child(Spinner::new().xsmall()).child(Caption::new(format!("{id}-loading"), "Loading…")).into_any_element(),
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
            share(FormField::new("Database").child(list("databases", &self.databases, &self.picked_db, |this, db, cx| this.pick_database(db, cx), cx)))
        });
        let schema_list = (engine != Engine::MySql).then(|| {
            let title = match (&self.picked_db, engine) {
                (Some(db), Engine::Postgres) => format!("Schema in {db}"),
                _ => "Schema".to_string(),
            };
            share(FormField::new(title).child(list("schemas", &self.schemas, &self.picked_schema, |this, s, cx| this.pick_schema(s, cx), cx)))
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
            .child(Caption::new("switch-later-note", "You can switch later from the path bar."))
            .children(checklist)
    }
}

/// A field sharing a row's width equally with its neighbours: the row's
/// cell holds it (a FormField takes no style of its own).
fn share(field: FormField) -> gpui_kit::Div {
    div().flex_1().min_w_0().child(field)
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
