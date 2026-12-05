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

use super::logic::{self, ErrorPlace, SectionKey};
use super::start::glyph;
use super::style::{
    cv, faint, field, hint, inline_error, label, label_with, panel, segmented, segmented_compact, selection_tint,
    success_tint, warning_tint,
};
use super::{Attempt, CONTEXT, ConnectionDialog, Entry, Kind, Loading, Origin, SshKind, Step};
use super::RowState;
use gpui_kit::base::TestSupportExt as _;
use crate::core_api::Fix;

fn title(this: &ConnectionDialog) -> String {
    match this.step {
        Step::Start => "Where’s your database?".into(),
        Step::Engine => "Which database?".into(),
        Step::Form => match &this.kind {
            Kind::Edit { .. } => "Edit connection".into(),
            Kind::Duplicate { .. } => "Duplicate connection".into(),
            Kind::New => format!("Connect to {}", logic::engine_title(this.profile.engine)),
        },
        Step::SaveAs => "Save this connection".into(),
        Step::Pick => {
            if this.profile.engine == Engine::Oracle { "Choose a schema".into() } else { "Choose a database".into() }
        }
    }
}

fn subtitle(this: &ConnectionDialog) -> Option<String> {
    match (this.step, &this.kind, &this.origin) {
        (Step::Start, _, _) => Some("Jnana talks to the server directly. Nothing else to install.".into()),
        (Step::Engine, _, _) => Some("You can change it later.".into()),
        (Step::Form, Kind::Duplicate { source, .. }, _) => Some(format!("A copy of {source}. The password isn’t copied.")),
        (Step::Form, Kind::New, Origin::Manual) => Some("Only these four are needed. The rest has sensible defaults.".into()),
        _ => None,
    }
}

fn has_back(this: &ConnectionDialog) -> bool {
    !matches!(this.step, Step::Start) && !matches!(this.kind, Kind::Edit { .. } if this.step == Step::Form)
}

/// The dialog's header: Back, the title and subtitle, ⋯ (Edit), Close; then
/// the Edit banner when the connection is open.
pub(crate) fn header(view: &Entity<ConnectionDialog>, _: &mut Window, cx: &mut App) -> AnyElement {
    let this = view.read(cx);
    let theme = cx.theme().clone();
    let back = has_back(this).then(|| {
        let v = view.clone();
        Button::new("back")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .accessibility_label("Back")
            .ml(cv(-6.))
            .mt(cv(-3.))
            .on_click(move |_, window, cx| v.update(cx, |this, cx| this.back(window, cx)))
    });
    let edit_menu = matches!(this.kind, Kind::Edit { .. }).then(|| {
        let v = view.clone();
        Button::new("more")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label("More")
            .dropdown_menu(move |menu, _, cx| {
                let danger = cx.theme().danger;
                let (dup, copy, del) = (v.clone(), v.clone(), v.clone());
                menu.item(
                    PopupMenuItem::new("Duplicate connection")
                        .on_click(move |_, window, cx| dup.update(cx, |this, cx| this.duplicate_from_edit(window, cx))),
                )
                .item(
                    PopupMenuItem::new("Copy connection string")
                        .on_click(move |_, _, cx| copy.update(cx, |this, cx| this.copy_connection_string(cx))),
                )
                .separator()
                .item(
                    PopupMenuItem::element(move |_, _| div().text_color(danger).child("Delete connection…"))
                        .on_click(move |_, window, cx| del.update(cx, |this, cx| this.delete(window, cx))),
                )
            })
    });
    let banner = match &this.kind {
        Kind::Edit { original, open: true } if this.step == Step::Form => Some(
            h_flex()
                .mx(cv(20.))
                .mb_1()
                .px(cv(10.))
                .py_2()
                .gap_2()
                .rounded(theme.radius)
                .text_xs()
                .font_weight(FontWeight::NORMAL)
                .bg(selection_tint(&theme))
                .child(Icon::new(IconName::RefreshCw).small().flex_none().text_color(theme.primary))
                .child(format!(
                    "{} is open. Changes apply when you reconnect; unsaved work in its tabs is kept.",
                    original.display_name()
                )),
        ),
        _ => None,
    };
    let sub = subtitle(this);
    let title = title(this);
    v_flex()
        .id("dialog-header")
        .key_context(CONTEXT)
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap_3()
                .pt(cv(18.))
                .pr_4()
                .pb_3()
                .pl(cv(20.))
                .child(
                    h_flex()
                        .items_start()
                        .gap(cv(6.))
                        .children(back)
                        .child(
                            v_flex()
                                .gap_1()
                                .child(div().id("dialog-title").child(title))
                                .when_some(sub, |col, sub| {
                                    col.child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(theme.muted_foreground)
                                            .child(sub),
                                    )
                                }),
                        ),
                )
                .child(
                    h_flex().gap(cv(2.)).children(edit_menu).child(
                        Button::new("close")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .accessibility_label("Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                ),
        )
        .children(banner)
        .into_any_element()
}

/// The footer: the Edit Changes list, then the step's buttons.
pub(crate) fn footer(view: &Entity<ConnectionDialog>, _: &mut Window, cx: &mut App) -> AnyElement {
    let this = view.read(cx);
    let theme = cx.theme().clone();
    let running = this.attempt.is_running();
    let v = view.clone();
    let cancel = Button::new("cancel")
        .ghost()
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
    let test_only = {
        let v = view.clone();
        Button::new("test-only")
            .ghost()
            .label("Test only")
            .text_color(theme.primary)
            .disabled(running)
            .on_click(move |_, window, cx| v.update(cx, |this, cx| this.connect(true, window, cx)))
    };
    let primary = |id: &'static str, text: String, action: fn(&mut ConnectionDialog, &mut Window, &mut Context<ConnectionDialog>)| {
        let v = view.clone();
        Button::new(id).primary().label(text).on_click(move |_, window, cx| v.update(cx, |this, cx| action(this, window, cx)))
    };
    let back = || {
        let v = view.clone();
        Button::new("footer-back").ghost().label("Back").on_click(move |_, window, cx| v.update(cx, |this, cx| this.back(window, cx)))
    };
    let row = h_flex().items_center().gap_2().pt_1().px(cv(20.)).pb(cv(20.));
    let row = match (this.step, &this.kind) {
        (Step::Start, _) => row
            .child(div().text_xs().text_color(theme.muted_foreground).child("Enter to connect · Esc to close"))
            .child(div().flex_1())
            .child(cancel),
        (Step::Engine, _) => row.child(div().flex_1()).child(cancel),
        (Step::Form, Kind::Edit { open, .. }) => {
            // A new query connection limit alone applies without reconnecting.
            let reconnect = *open
                && match &this.kind {
                    Kind::Edit { original, .. } => this.collect(cx).map_or(true, |p| logic::needs_reconnect(original, &p)),
                    _ => true,
                };
            let label = if reconnect { "Save and reconnect" } else { "Save" };
            row.child(test_only).child(div().flex_1()).child(cancel).child(primary("save", label.into(), |this, window, cx| {
                this.save_edit(window, cx)
            }))
        }
        (Step::Form, _) => {
            let offer_save = this.attempt.error().is_some_and(|e| e.offer_save);
            let save_anyway = offer_save.then(|| {
                let v = view.clone();
                Button::new("save-without-connecting")
                    .outline()
                    .label("Save without connecting")
                    .tooltip("You can connect later from its tab")
                    .on_click(move |_, window, cx| v.update(cx, |this, cx| this.save_without_connecting(window, cx)))
            });
            let connect = primary(
                "connect",
                if running { "Connecting…".into() } else { "Connect".into() },
                |this, window, cx| this.connect(false, window, cx),
            )
            .disabled(running);
            row.child(test_only).child(div().flex_1()).children(save_anyway).child(cancel).child(connect)
        }
        (Step::SaveAs, _) => row.child(back()).child(div().flex_1()).child(primary("save-and-open", "Save and open".into(), |this, window, cx| {
            this.save_and_open(window, cx)
        })),
        (Step::Pick, _) => {
            let target = match (&this.picked_db, &this.picked_schema) {
                (Some(db), Some(s)) => format!("Open {db} / {s}"),
                (Some(db), None) => format!("Open {db}"),
                (None, Some(s)) => format!("Open {s}"),
                (None, None) => "Open".into(),
            };
            let ready = this.picked_db.is_some() || this.picked_schema.is_some();
            row.child(back())
                .child(div().flex_1())
                .child(primary("open-picked", target, |this, window, cx| this.open_picked(window, cx)).disabled(!ready))
        }
    };
    let changes = match &this.kind {
        Kind::Edit { original, .. } if this.step == Step::Form => {
            let current = this.preview_profile(cx);
            let changes = logic::changes(original, &current);
            (!changes.is_empty()).then(|| render_changes(&changes, &theme))
        }
        _ => None,
    };
    v_flex().id("dialog-footer").key_context(CONTEXT).children(changes).child(row).into_any_element()
}

fn render_changes(changes: &[logic::Change], theme: &Theme) -> impl IntoElement + use<> {
    let mono = theme.mono_font_family.clone();
    v_flex()
        .id("changes").test_support()
        .gap(cv(6.))
        .mx(cv(20.))
        .mb_2()
        .px_3()
        .py(cv(10.))
        .rounded(theme.radius_lg)
        .bg(theme.group_box)
        .border_1()
        .border_color(theme.border)
        .child(label("Changes"))
        .children(changes.iter().map(|c| {
            h_flex()
                .gap_2()
                .text_xs()
                .child(div().w(cv(72.)).flex_none().text_color(theme.muted_foreground).child(c.label))
                .child(div().font_family(mono.clone()).line_through().text_color(theme.muted_foreground).child(c.old.clone()))
                .child(div().text_color(theme.muted_foreground).child("→"))
                .child(div().font_family(mono.clone()).child(c.new.clone()))
        }))
}

impl Render for ConnectionDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending(window, cx);
        let body: AnyElement = match self.step {
            Step::Start => self.start.clone().into_any_element(),
            Step::Engine => self.render_engines(cx).into_any_element(),
            Step::Form => self.render_form(window, cx).into_any_element(),
            Step::SaveAs => self.render_save(cx).into_any_element(),
            Step::Pick => self.render_pick(cx).into_any_element(),
        };
        v_flex()
            .id("connection-dialog")
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::paste))
            .w_full()
            .gap_4()
            .pt_2()
            .px(cv(20.))
            .pb_4()
            .text_sm()
            .child(body)
    }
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

    fn render_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let _ = window;
        let theme = cx.theme().clone();
        let engine = self.profile.engine;
        let mono = theme.mono_font_family.clone();
        let mut col = v_flex().id("form").gap_4();

        // Where the details came from.
        let filled = match &self.origin {
            Origin::Paste => Some("Filled from the connection string.".to_string()),
            Origin::Local(product) => Some(format!("Filled from {product} on this computer.")),
            _ => None,
        };
        if let Some(text) = filled.filter(|_| matches!(self.kind, Kind::New)) {
            col = col.child(
                h_flex()
                    .id("filled-note").test_support()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.success)
                    .child(Icon::new(IconName::Check).xsmall())
                    .child(text),
            );
        }

        // Name and environment, when the connection already has them.
        if matches!(self.kind, Kind::Edit { .. } | Kind::Duplicate { .. }) {
            col = col.child(field(label("Name"), Input::new(&self.inputs.name).id("name")));
            col = col.child(self.render_environment(cx));
            if matches!(self.kind, Kind::Edit { .. }) {
                col = col.child(self.render_agent_access(cx));
            }
        }

        // Host.
        let error_host = self.error_at(ErrorPlace::Host, cx);
        if !self.is_tns() {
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
            let below = match (error_host, self.field_message(super::Focus::Host, cx)) {
                (Some(e), _) => e,
                (None, Some(m)) => m,
                (None, None) => hint(format!("Add :port if it isn’t {}.", engine.default_port()), &theme).into_any_element(),
            };
            col = col.child(field(label("Host"), host).child(below));
        }

        match engine {
            Engine::Postgres | Engine::MySql => {
                let l = if engine == Engine::MySql { label_with("Database", "(optional)", &theme) } else { label("Database") };
                let mut f = field(l, Input::new(&self.inputs.database).id("database"));
                if engine == Engine::MySql {
                    f = f.child(hint(
                        "In MySQL the database is where tables live; there are no schemas inside it. Leave it empty to pick one after connecting.",
                        &theme,
                    ));
                }
                f = f.children(self.error_at(ErrorPlace::Database, cx));
                col = col.child(f);
            }
            Engine::Oracle => {
                let by = match self.profile.engine_settings.oracle.connect_by {
                    OracleConnectBy::Service => 0,
                    OracleConnectBy::Sid => 1,
                    OracleConnectBy::Tns(_) => 2,
                };
                col = col.child(field(
                    label("Connect by"),
                    segmented("connect-by", &["Service name", "SID", "TNS alias"], by, cx.listener(|this, ix: &usize, _, cx| {
                        this.set_oracle_by(*ix, cx)
                    })),
                ));
                if by == 2 {
                    let path = crate::core_api::tnsnames_label();
                    let help = if self.tns_aliases.is_empty() {
                        format!("No aliases found in {path}.")
                    } else {
                        format!("From {path}. The alias sets host, port and service.")
                    };
                    col = col.child(
                        field(label("TNS alias"), Select::new(&self.tns).id("tns-alias").placeholder("Choose an alias").accessibility_label("TNS alias"))
                            .child(hint(help, &theme)),
                    );
                } else {
                    let (l, h) = if by == 0 {
                        ("Service name", "The name the database registers with its listener. A SID is the older way to name it.")
                    } else {
                        ("SID", "The instance name. Newer databases are reached by service name.")
                    };
                    col = col.child(
                        field(label(l), Input::new(&self.inputs.database).id("database").font_family(mono.clone()))
                            .child(hint(h, &theme)),
                    );
                }
            }
        }

        // User and password.
        let pass_error = self.attempt.error().is_some_and(|e| e.place == ErrorPlace::Password);
        let user_placeholder = engine.default_user();
        let _ = user_placeholder;
        let mut password = Input::new(&self.inputs.password).id("password").aria_label("Password");
        if pass_error {
            password = password.border_color(theme.danger);
        } else if !matches!(self.kind, Kind::Edit { .. }) {
            password = password.mask_toggle();
        }
        col = col.child(
            h_flex()
                .gap_3()
                .items_start()
                .child(field(label("User"), Input::new(&self.inputs.user).id("user")).flex_1())
                .child(field(label("Password"), password).flex_1()),
        );
        if engine == Engine::Oracle {
            let sysdba = self.profile.engine_settings.oracle.connect_as == OracleConnectAs::Sysdba;
            col = col.child(field(
                label_with("Connect as", "(optional)", &theme),
                h_flex()
                    .gap(cv(10.))
                    .child(segmented_compact("connect-as", &["Normal", "SYSDBA"], sysdba as usize, cx.listener(|this, ix: &usize, _, cx| {
                        this.set_oracle_as(*ix == 1, cx)
                    })))
                    .child(hint("SYSDBA is the administrator sign-in.", &theme)),
            ));
        }
        if pass_error {
            col = col.children(self.error_at(ErrorPlace::Password, cx));
        } else {
            col = col.child(self.render_keep_password(cx));
        }

        // Advanced options.
        col = col.child(self.render_advanced(cx));

        // The checklist while connecting (and after), else the live string.
        if let Some(rows) = self.attempt.rows() {
            col = col.child(self.render_checklist(rows, &theme));
            if let Attempt::Tested { summary, .. } = &self.attempt {
                col = col.child(ok_line("tested", summary.clone(), &theme));
            }
            col = col.children(self.error_at(ErrorPlace::Checklist, cx));
        } else {
            col = col.child(self.render_preview(cx));
        }
        col
    }

    fn render_environment(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = logic::ENVIRONMENTS.iter().position(|e| *e == self.profile.environment).unwrap_or(0);
        field(
            label("Environment"),
            segmented("environment", &["None", "Development", "Staging", "Production"], selected, cx.listener(|this, ix: &usize, _, cx| {
                this.set_environment(logic::ENVIRONMENTS[*ix], cx)
            })),
        )
    }

    /// Agents: what an agent may do here, as its environment says or set
    /// on this connection (phase 10, board "Ask before writes").
    fn render_agent_access(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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

    fn render_keep_password(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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

    fn render_advanced(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let p = self.preview_profile(cx);
        let open = self.advanced_open;
        let toggle = Button::new("advanced-options")
            .ghost()
            .w_full()
            .px(cv(2.))
            .justify_start()
            .aria_expanded(open)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_advanced(cx)))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().font_weight(FontWeight::MEDIUM).child("Advanced options"))
                    .child(div().text_color(theme.muted_foreground).child(logic::advanced_summary(&p)))
                    .child(div().flex_1())
                    .child(Icon::new(if open { IconName::ChevronUp } else { IconName::ChevronDown }).small().text_color(theme.muted_foreground)),
            );
        let mut col = v_flex().gap_2().child(toggle);
        if open {
            let keys = SectionKey::for_engine(p.engine);
            let last = keys.len() - 1;
            let sections: Vec<AnyElement> = keys
                .iter()
                .enumerate()
                .map(|(ix, key)| self.render_section(*key, &p, ix == last, cx).into_any_element())
                .collect();
            col = col.child(
                v_flex()
                    .id("advanced-sections")
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .children(sections),
            );
            if let Some(e) = &self.advanced_error {
                col = col.child(div().text_xs().text_color(theme.danger).child(e.clone()));
            }
        }
        col
    }

    fn render_section(&mut self, key: SectionKey, p: &jnana_db::ConnectionProfile, last: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let open = self.open_section == Some(key);
        let summary = logic::section_summary(key, p, self.tns_aliases.len());
        let head = Button::new(ElementId::Name(format!("section-{}", key.id()).into()))
            .ghost()
            .w_full()
            .h(cv(36.))
            .px_3()
            .justify_start()
            .rounded(gpui_kit::component::button::ButtonRounded::None)
            .aria_expanded(open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(key, cx)))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(theme.muted_foreground))
                    .child(div().font_weight(FontWeight::MEDIUM).child(key.title()))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(summary)),
            );
        let body = open.then(|| self.render_section_body(key, cx));
        v_flex()
            .when(!last, |s| s.border_b_1().border_color(theme.border))
            .when(open, |s| s.bg(theme.group_box))
            .child(head)
            .when_some(body, |s, body| s.child(v_flex().gap(cv(14.)).pt_1().pr(cv(14.)).pb_4().pl(cv(32.)).child(body)))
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
                    gpui_kit::component::checkbox::Checkbox::new("ssh-on")
                        .label("Connect through an SSH tunnel")
                        .checked(self.ssh_on)
                        .on_change(cx.listener(|this, on: &bool, window, cx| this.set_ssh_on(*on, window, cx))),
                );
                if self.ssh_on {
                    let credential: AnyElement = match self.ssh_kind {
                        SshKind::KeyFile => field(
                            label("Key file"),
                            h_flex()
                                .gap_2()
                                .child(Input::new(&i.ssh_key).id("ssh-key").font_family(mono.clone()).flex_1())
                                .child(choose("ssh-key-choose", i.ssh_key.clone(), false, cx)),
                        )
                        .into_any_element(),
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
                let toggle = |id: &'static str, name: &'static str, help: &'static str, on: bool, set: fn(&mut ConnectionDialog, bool), cx: &mut Context<Self>| {
                    h_flex()
                        .items_start()
                        .gap_3()
                        .child(v_flex().flex_1().gap(cv(2.)).child(name).child(hint(help, &theme)))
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
                            .child(v_flex().flex_1().gap(cv(2.)).child("Confirm commits").child(hint(help, &theme)))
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
                    // Phase 7: on by default everywhere, Production included.
                    .child(toggle(
                        "keep-results",
                        logic::KEEP_RESULTS_LABEL,
                        logic::KEEP_RESULTS_HINT,
                        self.profile.keep_results,
                        |this, on| this.profile.keep_results = on,
                        cx,
                    ))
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
                        .child(hint(logic::RECONNECT_HINT, &theme)),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(field(label("Row limit"), Input::new(&i.row_limit).id("row-limit").font_family(mono.clone())).flex_1())
                            .child(field(label("Statement timeout"), Input::new(&i.timeout).id("statement-timeout").font_family(mono.clone())).flex_1()),
                    )
                    .child(hint("Production connections always confirm commits.", &theme))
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
                .child(
                    field(label("search_path"), Input::new(&i.pg_search_path).id("search-path").font_family(mono.clone()))
                        .child(hint("The schemas looked in, in order.", &theme)),
                )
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

    fn render_save(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let env = self.profile.environment;
        let selected = logic::ENVIRONMENTS.iter().position(|e| *e == env).unwrap_or(0);
        let production = env == Some(Environment::Production);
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
                .size(cv(22.))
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
        let mut col = v_flex()
            .id("save-as")
            .gap_4()
            .children(self.connected.clone().map(|s| ok_line("connected", s, &theme)))
            .child(field(label("Name"), Input::new(&self.inputs.save_name).id("save-name")))
            .child(
                field(
                    label("Environment"),
                    segmented("save-environment", &["None", "Development", "Staging", "Production"], selected, cx.listener(|this, ix: &usize, _, cx| {
                        this.set_environment(logic::ENVIRONMENTS[*ix], cx)
                    })),
                )
                .child(hint("Guessed from the host.", &theme)),
            );
        if production {
            col = col.child(
                v_flex()
                    .id("production-line").test_support()
                    .gap(cv(10.))
                    .px_3()
                    .py(cv(10.))
                    .rounded(theme.radius_lg)
                    .text_xs()
                    .bg(warning_tint(&theme))
                    .child("Production: commits are confirmed. Change in Advanced.")
                    .child(
                        h_flex().gap_3().child(div().flex_1().child("Confirm commits")).child(
                            Switch::new("save-confirm-commits")
                                .checked(self.profile.confirm_commits)
                                .accessibility_label("Confirm commits")
                                .on_change(cx.listener(|this, on: &bool, _, cx| {
                                    this.profile.confirm_commits = *on;
                                    cx.notify();
                                })),
                        ),
                    ),
            );
        }
        col.child(field(label_with("Tab colour", "(optional)", &theme), h_flex().gap_2().children(swatches)))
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
        v_flex()
            .id("pick")
            .gap_4()
            .children(self.connected.clone().map(|s| ok_line("connected", s, &theme)))
            .child(
                Input::new(&self.inputs.pick_filter)
                    .id("pick-filter")
                    .prefix(Icon::new(IconName::Search).small().text_color(theme.muted_foreground))
                    .aria_label("Filter databases and schemas"),
            )
            .child(h_flex().gap_3().items_start().children(db_list).children(schema_list))
            .child(hint("You can switch later from the path bar.", &theme))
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
