//! The dialog's frame and its pages but the first: the header, the footer,
//! the page list, Safety, SSH tunnel, TLS, the engine's session,
//! Connections, and Where to start.
//!
//! Not here: page 1, Connection, and its result band (`connection_page.rs`),
//! or what an action does (`super`).

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, WindowExt as _, h_flex,
    button::{Button, ButtonVariants as _},
    input::Input,
    list::ListItem,
    menu::{DropdownMenu as _, PopupMenuItem},
    spinner::Spinner,
    switch::Switch,
    v_flex,
};
use gpui_kit::component::Disableable as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use jnana_db::{Engine, Environment, TlsMode};

use super::logic::{self, Page, SectionKey};
use super::style::{BODY_HEIGHT, NAV_WIDTH, cv, faint, hint, label, panel, segmented, segmented_fit, success_tint};
use super::{CONTEXT, ConnectionDialog, Kind, Loading, SshKind, Step};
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

/// Something on a page that stops the connection from working, shown in
/// red in the page list and the footer.
pub(crate) struct Problem {
    pub page: Page,
    /// Under the page's name: "Key file missing".
    pub short: String,
    /// In the footer: "SSH tunnel: key file missing."
    pub long: String,
}

/// The dialog's header: the title, then the Open chip (Edit) or what is
/// copied (Duplicate); ⋯ and Close at the right.
pub(crate) fn header(view: &Entity<ConnectionDialog>, _: &mut Window, cx: &mut App) -> AnyElement {
    let this = view.read(cx);
    let theme = cx.theme().clone();
    let note: AnyElement = match &this.kind {
        Kind::Edit { open, .. } => {
            let text = if *open { "Open" } else { "Not open" };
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
                .child(if *open { StatusDot::new(Tone::Success) } else { StatusDot::new(Tone::Muted).ring() })
                .child(text)
                .into_any_element()
        }
        Kind::Duplicate { source, .. } => Caption::new("dialog-header-note", format!("A copy of {source}. The password isn’t copied.")).into_any_element(),
        Kind::New => div().into_any_element(),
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
                .separator()
                // Its dialog opens over the window, so this one closes first.
                .item(PopupMenuItem::new("Import from DBeaver…").on_click(|_, window, cx| {
                    window.close_dialog(cx);
                    window.defer(cx, |window, cx| crate::doors::open_import_dbeaver(window, cx));
                }))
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
    let test = |disabled: bool| {
        let v = view.clone();
        Button::new("test-only")
            .outline()
            .label("Test")
            .disabled(disabled)
            .on_click(move |_, window, cx| v.update(cx, |this, cx| this.connect(true, window, cx)))
            .into_any_element()
    };
    // What stands at the left of the status words.
    let mut left: Vec<AnyElement> = Vec::new();
    let (status, buttons): (Option<AnyElement>, Vec<AnyElement>) = match (this.step, &this.kind) {
        (Step::Form, _) if this.finding => (None, vec![cancel.into_any_element()]),
        (Step::Form, Kind::Edit { original, open }) => {
            let current = this.preview_profile(cx);
            let changes = logic::changes(original, &current);
            let reconnect = *open && this.collect(cx).map_or(true, |p| logic::needs_reconnect(original, &p));
            let s = logic::edit_status(&original.display_name(), *open, &changes, reconnect);
            let status = two_tone(&s.first, &s.rest, theme.foreground, &theme);
            // Phase 15d: a form that matches another saved connection (the
            // band says which, and offers to open it) saves anyway.
            let save = if twin.is_some() {
                primary("save-anyway", "Save anyway".into(), |this, window, cx| this.save_anyway(window, cx))
            } else {
                let label = if reconnect { "Save and reconnect" } else { "Save" };
                primary("save", label.into(), |this, window, cx| this.save_edit(window, cx))
            };
            (Some(status), vec![cancel.into_any_element(), test(running), save.into_any_element()])
        }
        (Step::Form, _) => {
            if matches!(this.kind, Kind::New) {
                let v = view.clone();
                left.push(
                    Button::new("find-on-computer")
                        .ghost()
                        .track_focus(&this.find_focus)
                        .label("Find on this computer…")
                        .on_click(move |_, _, cx| v.update(cx, |this, cx| this.open_find(cx)))
                        .into_any_element(),
                );
            }
            if matches!(this.kind, Kind::Duplicate { from_edit: Some(_), .. }) {
                left.push(link("back", "Back", |this, window, cx| this.back(window, cx)).into_any_element());
            }
            if this.attempt.error().is_some_and(|e| e.offer_save) {
                let v = view.clone();
                left.push(
                    Button::new("save-without-connecting")
                        .ghost()
                        .label("Save without connecting")
                        .tooltip("You can connect later from its tab")
                        .on_click(move |_, window, cx| v.update(cx, |this, cx| this.save_without_connecting(window, cx)))
                        .into_any_element(),
                );
            }
            let status = matches!(this.kind, Kind::Duplicate { .. }).then(|| Caption::new("footer-note-copy", "Connect saves the copy.").into_any_element());
            let mut buttons = vec![cancel.into_any_element(), test(running)];
            // New whose form is already saved: the band's Open takes Connect's
            // place (canvas Dialog.dc.html, variant new). Test stays: it saves
            // nothing.
            if !(matches!(this.kind, Kind::New) && twin.is_some()) {
                buttons.push(
                    primary("connect", if running { "Connecting…".into() } else { "Connect".into() }, |this, window, cx| this.connect(false, window, cx))
                        .disabled(running)
                        .into_any_element(),
                );
            }
            (status, buttons)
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
    let mut band = Band::footer("dialog-footer");
    for button in left {
        band = band.child(button);
    }
    band = band.child(div().id("footer-status").test_support().flex_1().min_w_0().truncate().text_xs().children(status));
    for button in buttons {
        band = band.child(button);
    }
    div().key_context(CONTEXT).child(band).into_any_element()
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
        let nav = self.render_nav(cx).into_any_element();
        let page = if self.step == Step::Pick { self.render_pick(cx).into_any_element() } else { self.render_page(cx) };
        let body = h_flex().size_full().items_stretch().child(nav).child(page);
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

/// A page's name and the line under it.
fn page_heading(title: String, intro: AnyElement, theme: &Theme) -> impl IntoElement + use<> {
    v_flex()
        .gap(cv(2.))
        .child(div().id("page-title").font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_color(theme.muted_foreground).child(intro))
}

impl ConnectionDialog {
    /// Copy details, then redraw in two seconds so "Copied" goes back to
    /// "Copy details".
    pub(super) fn copy_details_and_flash(&mut self, cx: &mut Context<Self>) {
        self.copy_details(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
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
            .p(cv(8.))
            .gap(cv(2.))
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(Page::ALL.into_iter().map(|page| {
                let selected = clickable && self.page == page;
                let problem = problems.iter().find(|x| x.page == page);
                let id = format!("page-{}", page.id());
                let row = ListRow::new(id.clone(), page.title(p.engine)).selected(selected);
                let dot = ElementId::Name(format!("{id}-dot").into());
                // The Address line says what Connection holds: only its marks
                // are here. The others are in ink when they hold something and
                // muted at their defaults.
                let row = if page == Page::Connection {
                    if problem.is_some() || self.address_error.is_some() {
                        row.tone(Tone::Danger).trailing(StatusDot::new(Tone::Danger).label("Failed").id(dot))
                    } else {
                        row.when(changed.contains(&page), |r| r.trailing(StatusDot::accent().label("Changed").id(dot)))
                    }
                } else {
                    let summary = problem.map_or_else(|| logic::page_summary(page, &p, &agents), |x| x.short.clone());
                    let tone = match (problem, logic::page_holds(page, &p)) {
                        (Some(_), _) => Tone::Danger,
                        (None, true) => Tone::Normal,
                        (None, false) => Tone::Muted,
                    };
                    row.tone(tone)
                        .summary(tone, summary)
                        .when(changed.contains(&page), |r| r.trailing(StatusDot::accent().label("Changed").id(dot)))
                };
                row.when(clickable, |r| r.on_click(cx.listener(move |this, _, _, cx| this.show_page(page, cx))))
            }))
    }

    /// The page at the right of the form.
    fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let page = self.page;
        if page == Page::Connection {
            return self.render_connection_page(cx);
        }
        let theme = cx.theme().clone();
        let engine = self.profile.engine;
        let intro: AnyElement = div().child(page.intro()).into_any_element();
        let content: AnyElement = match page {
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
            .child(content)
            .into_any_element()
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
            SectionKey::PasswordSource => self.render_keep_password(cx),
            SectionKey::OpensIn => {
                let engine = self.profile.engine;
                let typed = i.opens_in.read(cx).value().trim().to_string();
                let help = if typed.is_empty() {
                    "The schema its tabs and the sidebar start in. Listed from the server when Jnana can sign in; otherwise type it.".to_string()
                } else if engine == Engine::Postgres {
                    format!("The schema its tabs and the sidebar start in. Sets search_path to “{typed}, then the server’s path” on connect.")
                } else {
                    format!("The schema its tabs and the sidebar start in: the session’s CURRENT_SCHEMA is {typed}.")
                };
                let was = match &self.kind {
                    Kind::Edit { original, .. } => logic::was(&logic::changes(original, &self.preview_profile(cx)), "Opens in"),
                    _ => None,
                };
                v_flex()
                    .gap(cv(6.))
                    .child(Input::new(&self.inputs.opens_in).id("opens-in").aria_label("Opens in").font_family(mono.clone()).list(&self.schema_list))
                    .child(Caption::new("opens-in-help", help))
                    .children(was.map(|w| Caption::new("opens-in-was", w)))
                    .into_any_element()
            }
            SectionKey::EzConnect => div()
                .id("ezconnect")
                .test_support()
                .font_family(mono.clone())
                .child(self.preview_profile(cx).ezconnect())
                .into_any_element(),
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
                    n => format!("{n} aliases from {path}. Choose TNS alias on the Connection page to use one."),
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
