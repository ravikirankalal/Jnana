//! Page 1 of the connection dialog, Connection (board `connection-form`): the
//! Address line; the server, the sign-in and what Jnana keeps about it, in
//! order of importance; and the result band on the footer. It fits the
//! smallest window without scrolling.
//!
//! Not here: the dialog's header, footer, page list and other pages
//! (`render.rs`), what a change does to the form (`super`), the words and
//! decisions (`logic.rs`), or the local scan's list (`find_local.rs`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, h_flex,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    select::Select,
    spinner::Spinner,
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use jnana_db::{Engine, EngineMark, Environment, OracleConnectAs, OracleConnectBy, PasswordSource, TabColor};
use jnana_ui::system::{AddressLine, Caption, ErrorNote, FormField, SegmentedChoice, StatusDot, Tone};
use jnana_ui::{AppIcon, engine_icon, engine_mark_label};

use super::logic::{self, ErrorPlace};
use super::style::cv;
use super::{Attempt, ConnectionDialog, Focus, Kind, Origin, RowState};

/// The board's columns: the port, the database, the colour button. The group
/// takes what the colour leaves of the two, so it starts where the port does.
const PORT: f32 = 82.;
const THIRD: f32 = 210.;
const COLOUR: f32 = 52.;
const GAP: f32 = 11.;
const GROUP: f32 = PORT + THIRD - COLOUR;
/// The result band's height, kept when it has nothing to say.
const BAND: f32 = 49.;

/// A column of a fixed width.
fn column(width: f32, content: impl IntoElement) -> gpui_kit::Div {
    div().flex_none().w(cv(width)).child(content)
}

/// The column that takes what is left.
fn rest(content: impl IntoElement) -> gpui_kit::Div {
    div().flex_1().min_w_0().child(content)
}

/// Fields side by side, their labels level.
fn row() -> gpui_kit::Div {
    h_flex().w_full().items_start().gap(cv(GAP))
}

/// A field's text box, named for a screen reader. A wrong value has a danger
/// border, a mark, and the reason in its name.
fn text_box(state: &Entity<InputState>, id: &'static str, label: &str, wrong: Option<String>, theme: &Theme) -> Input {
    let input = Input::new(state).id(id);
    match wrong {
        None => input.aria_label(SharedString::from(label.to_string())),
        Some(why) => input
            .aria_label(SharedString::from(format!("{label}, wrong: {why}")))
            .border_color(theme.danger)
            .suffix(Icon::new(AppIcon::Error).small().text_color(theme.danger)),
    }
}

/// The band's content and how it is said.
struct Said {
    element: AnyElement,
    words: String,
    tone: Option<Tone>,
}

impl ConnectionDialog {
    /// The page at the right of the list, and the result band under it.
    pub(super) fn render_connection_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let body = v_flex()
            .id("page-body-connection")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(cv(15.))
            .pt(cv(8.))
            .gap(cv(14.));
        if self.finding {
            return v_flex().flex_1().min_w_0().h_full().child(body.pb(cv(15.)).child(self.find.clone())).into_any_element();
        }
        let body = body
            .child(self.render_address(cx))
            .child(self.render_server(cx))
            .child(self.render_sign_in(cx))
            .child(self.render_kept(cx));
        v_flex().id("form").test_support().flex_1().min_w_0().h_full().child(body).child(self.render_band(cx)).into_any_element()
    }

    fn is_tns(&self) -> bool {
        self.profile.engine == Engine::Oracle && matches!(self.profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_))
    }

    /// The old value of a setting Edit changed ("" when unchanged).
    fn old_value(changes: &[logic::Change], label: &str) -> String {
        changes.iter().find(|c| c.label == label).map(|c| c.old.clone()).unwrap_or_default()
    }

    fn edit_changes(&self, cx: &Context<Self>) -> Vec<logic::Change> {
        match &self.kind {
            Kind::Edit { original, .. } => logic::changes(original, &self.preview_profile(cx)),
            _ => Vec::new(),
        }
    }

    /// Why the value at `focus` is wrong, if the last try or reading says so.
    fn wrong(&self, focus: Focus) -> Option<String> {
        if let Some((_, message)) = self.field_error.as_ref().filter(|(f, _)| *f == focus) {
            return Some(message.clone());
        }
        let copy = self.attempt.error()?;
        let at = match copy.place {
            ErrorPlace::Host => matches!(focus, Focus::Host | Focus::Port),
            ErrorPlace::Database => focus == Focus::Database,
            ErrorPlace::Password => focus == Focus::Password,
            ErrorPlace::Checklist => false,
        };
        at.then(|| copy.title.clone())
    }

    /// The connection string. New and Duplicate type or paste into it; Edit
    /// reads it, the changed part lit.
    fn render_address(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let line = AddressLine::new("address").on_copy({
            let view = cx.entity();
            move |_, _, cx| view.update(cx, |this, cx| this.copy_connection_string(cx))
        });
        let now = self.address_preview(cx);
        match &self.kind {
            Kind::Edit { original, .. } => {
                let before = logic::preview(original);
                let (head, changed, tail) = logic::changed_span(&before, &now);
                line.part(head).changed(changed).part(tail).into_any_element()
            }
            _ => {
                let input = Input::new(&self.inputs.address)
                    .id("address-input")
                    .appearance(false)
                    .aria_label("Connection string: a URL, JDBC string, psql or mysql command, or a .env line")
                    .when(self.address_error.is_some(), |input| input.text_color(theme.danger));
                line.part(now).field(input).into_any_element()
            }
        }
    }

    /// The engine (chosen in New, said in words once saved), then host, port
    /// and the database.
    fn render_server(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let engine = self.profile.engine;
        let changes = self.edit_changes(cx);
        let old = |label: &str| Self::old_value(&changes, label);
        let mono = theme.mono_font_family.clone();

        let line = h_flex().w_full().h(cv(30.)).items_center().gap_2();
        let engine_line: AnyElement = if matches!(self.kind, Kind::New) {
            let view = cx.entity();
            let chosen = match engine {
                Engine::Postgres => 0,
                Engine::MySql => 1,
                Engine::Oracle => 2,
            };
            let mark = |m: EngineMark| engine_icon(m, cx).small();
            line.child(
                SegmentedChoice::new("engine", chosen, move |ix, window, cx| {
                    let engine = [Engine::Postgres, Engine::MySql, Engine::Oracle][ix.min(2)];
                    view.update(cx, |this, cx| this.set_engine(engine, window, cx))
                })
                .marked_option("PostgreSQL", [mark(EngineMark::Postgres)])
                .marked_option("MySQL / MariaDB", [mark(EngineMark::MySql), mark(EngineMark::MariaDb)])
                .marked_option("Oracle", [mark(EngineMark::Oracle)]),
            )
            .into_any_element()
        } else {
            let mark = self.profile.mark();
            let version = self.server_version(cx);
            line.child(engine_icon(mark, cx).small())
                .child(div().id("engine-name").test_support().font_weight(FontWeight::MEDIUM).child(engine_mark_label(mark)))
                .children(version.map(|v| Caption::new("engine-version", v)))
                .into_any_element()
        };

        let tns = self.is_tns();
        let host_box: AnyElement = if tns {
            Input::new(&self.inputs.alias_host).id("alias-host").aria_label("Host, from the TNS alias").disabled(true).into_any_element()
        } else {
            let mut host = text_box(&self.inputs.host, "host", "Host", self.wrong(Focus::Host), &theme);
            if matches!(self.origin, Origin::Manual) {
                host = host.list(&self.recent);
            }
            host.into_any_element()
        };
        let port_box: AnyElement = if tns {
            Input::new(&self.inputs.alias_port).id("alias-port").aria_label("Port, from the TNS alias").disabled(true).into_any_element()
        } else {
            text_box(&self.inputs.port, "port", "Port", self.wrong(Focus::Port), &theme).font_family(mono.clone()).into_any_element()
        };
        let host = FormField::new("Host").was(if tns { String::new() } else { old("Host") }).child(host_box);
        let port = FormField::new("Port").was(if tns { String::new() } else { old("Port") }).child(port_box);

        let database = if engine != Engine::Oracle {
            let label = "Database";
            FormField::new(label)
                .suffix(if engine == Engine::MySql { "(optional)" } else { "" })
                .was(old(label))
                .child(text_box(&self.inputs.database, "database", label, self.wrong(Focus::Database), &theme))
        } else {
            let by = match self.profile.engine_settings.oracle.connect_by {
                OracleConnectBy::Service => 0,
                OracleConnectBy::Sid => 1,
                OracleConnectBy::Tns(_) => 2,
            };
            let label = ["Service name", "SID", "TNS alias"][by];
            let field = if by == 2 {
                let none = self.tns_aliases.is_empty();
                FormField::new(label).child(
                    Select::new(&self.tns)
                        .id("tns-alias")
                        .placeholder(if none { "No aliases found" } else { "Choose an alias" })
                        .accessibility_label("TNS alias"),
                )
            } else {
                FormField::new(label).child(text_box(&self.inputs.database, "database", label, self.wrong(Focus::Database), &theme).font_family(mono.clone()))
            };
            let view = cx.entity();
            field.was(Some(old("Connect by")).filter(|w| !w.is_empty()).unwrap_or_else(|| old("Service"))).menu(move |mut menu, _, _| {
                for (ix, name) in ["Service name", "SID", "TNS alias"].into_iter().enumerate() {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(ix == by).on_click(move |_, _, cx| view.update(cx, |this, cx| this.set_oracle_by(ix, cx))));
                }
                menu
            })
        };

        v_flex()
            .w_full()
            .gap(cv(6.))
            .child(engine_line)
            .child(row().child(rest(host)).child(column(PORT, port)).child(column(THIRD, database)))
            .into_any_element()
    }

    /// The server's version, when the connection being edited is open.
    fn server_version(&self, cx: &Context<Self>) -> Option<String> {
        let Kind::Edit { original, .. } = &self.kind else { return None };
        let conn = crate::ConnectionRegistry::global(cx).read(cx).connection(original.id)?;
        Some(conn.info.version.clone()).filter(|v| !v.trim().is_empty())
    }

    /// Who signs in, and where the password is kept.
    fn render_sign_in(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let changes = self.edit_changes(cx);
        let user = FormField::new("User")
            .was(Self::old_value(&changes, "User"))
            .child(text_box(&self.inputs.user, "user", "User", None, &theme));

        // A saved password is never in the field (its dots are the
        // placeholder), so the show button only ever shows one typed now.
        let typed = !self.inputs.password.read(cx).value().is_empty();
        let saved = !typed && matches!(&self.kind, Kind::Edit { original, .. } if !original.password.is_empty());
        let label = if saved { "Password, saved: type to replace it" } else { "Password" };
        let mut password = text_box(&self.inputs.password, "password", label, self.wrong(Focus::Password), &theme);
        if typed {
            password = password.mask_toggle();
        }
        let password = FormField::new("Password").child(password);

        let sysdba = (self.profile.engine == Engine::Oracle).then(|| {
            Checkbox::new("sysdba")
                .label("Connect as SYSDBA")
                .checked(self.profile.engine_settings.oracle.connect_as == OracleConnectAs::Sysdba)
                .on_change(cx.listener(|this, on: &bool, _, cx| this.set_oracle_as(*on, cx)))
                .h(cv(24.))
        });
        let checks = h_flex()
            .w_full()
            .min_h(cv(24.))
            .items_center()
            .gap(cv(GAP))
            .child(div().flex_1().min_w_0().children(sysdba))
            .child(column(PORT + GAP + THIRD, self.render_keep_password(cx)));
        v_flex()
            .w_full()
            .gap(cv(2.))
            .child(row().child(rest(user)).child(column(PORT + GAP + THIRD, password)))
            .child(checks)
            .into_any_element()
    }

    /// "Keep in Keychain": unticked, Jnana asks for it each time.
    pub(super) fn render_keep_password(&self, cx: &mut Context<Self>) -> AnyElement {
        let source = self.profile.password_source;
        Checkbox::new("keep-password")
            .label("Keep in Keychain")
            .checked(source == PasswordSource::Keychain)
            .tooltip(logic::keep_hint(source))
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                this.set_password_source(if *on { PasswordSource::Keychain } else { PasswordSource::AskEachTime }, cx)
            }))
            .h(cv(24.))
            .into_any_element()
    }

    /// Environment and read-only, the name, and how it is filed.
    fn render_kept(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let changes = self.edit_changes(cx);
        let old = |label: &str| Self::old_value(&changes, label);

        let name = FormField::new("Name").was(old("Name")).child(text_box(&self.inputs.name, "name", "Name", None, &theme));
        let selected = logic::ENVIRONMENTS.iter().position(|e| *e == self.profile.environment).unwrap_or(0);
        let view = cx.entity();
        let mut choice = SegmentedChoice::new("environment", selected, move |ix, _, cx| {
            view.update(cx, |this, cx| this.set_environment(logic::ENVIRONMENTS[ix.min(logic::ENVIRONMENTS.len() - 1)], cx))
        });
        for env in logic::ENVIRONMENTS {
            choice = choice.option(logic::environment_label(env));
        }
        let environment = FormField::new("Environment").was(old("Environment")).child(choice);

        let was_read_only = old("Read-only");
        let read_only = h_flex()
            .h(cv(30.))
            .gap_2()
            .items_center()
            .child(
                Switch::new("read-only")
                    .checked(self.profile.read_only)
                    .label("Read-only")
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.profile.read_only = *on;
                        this.on_field_changed(cx);
                    })),
            )
            .when(!was_read_only.is_empty(), |line| line.child(Caption::new("read-only-was", format!("was {was_read_only}"))));

        let group = FormField::new("Group")
            .quiet()
            .was(old("Group"))
            .child(Input::new(&self.inputs.group).id("group").aria_label("Group").list(&self.group_list));
        let colour = FormField::new("Colour").quiet().was(old("Tab colour")).child(self.render_colour(cx));

        v_flex()
            .w_full()
            .gap(cv(6.))
            .child(row().child(rest(name)).child(div().flex_none().child(environment)))
            .child(h_flex().w_full().items_end().gap(cv(GAP)).child(rest(read_only)).child(column(GROUP, group)).child(column(COLOUR, colour)))
            .into_any_element()
    }

    /// The tab colour: a swatch that opens its choices.
    fn render_colour(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let chosen = self.profile.color;
        let fill = chosen.map(|c| match c {
            TabColor::Blue => theme.primary,
            TabColor::Green => theme.success,
            TabColor::Amber => theme.warning,
            TabColor::Red => theme.danger,
        });
        let dot = div().flex_none().size(cv(15.)).rounded_full();
        let dot = match fill {
            Some(color) => dot.bg(color),
            None => dot.border_1().border_dashed().border_color(theme.muted_foreground),
        };
        let view = cx.entity();
        Button::new("tab-colour")
            .outline()
            .accessibility_label(format!("Tab colour: {}", logic::color_label(chosen)))
            .w(cv(COLOUR))
            .h(cv(30.))
            .child(h_flex().gap_1().items_center().child(dot).child(Icon::new(IconName::ChevronDown).xsmall().text_color(theme.muted_foreground)))
            .dropdown_menu(move |mut menu, _, _| {
                for color in logic::COLORS {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(logic::color_label(color)).checked(color == chosen).on_click(move |_, _, cx| view.update(cx, |this, cx| this.set_color(color, cx))),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// One thing on the footer, by importance: an error, the connect under
    /// way, a test's result, "Already saved as …", a found connection's
    /// sign-in, the Production line, where the form was filled from.
    fn render_band(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let said = self.band_content(cx);
        let alert = matches!(said.as_ref().and_then(|s| s.tone), Some(Tone::Danger));
        let band = h_flex().id("result-band").test_support().w_full().flex_none().min_h(cv(BAND)).px(cv(15.)).gap_3().items_center();
        let Some(said) = said else { return band.into_any_element() };
        band.role(if alert { Role::Alert } else { Role::Status })
            .aria_label(SharedString::from(said.words))
            .when_some(said.tone, |band, tone| band.bg(tone.faint(cx)))
            .child(said.element)
            .into_any_element()
    }

    fn band_content(&mut self, cx: &mut Context<Self>) -> Option<Said> {
        self.band_error(cx)
            .or_else(|| self.band_running(cx))
            .or_else(|| self.band_tested(cx))
            .or_else(|| self.band_twin(cx))
            .or_else(|| self.band_found(cx))
            .or_else(|| self.band_quiet(cx))
    }

    fn band_error(&mut self, cx: &mut Context<Self>) -> Option<Said> {
        let wrap = |note: ErrorNote, words: String| Said { element: div().w_full().min_w_0().child(note).into_any_element(), words, tone: Some(Tone::Danger) };
        if let Some(copy) = self.attempt.error().cloned() {
            let copied = self.copied_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
            let mut note = ErrorNote::new("result", copy.title.clone()).body(copy.body.clone()).clamped();
            if let Some((fix, text)) = copy.fix.clone() {
                note = note.fix(text, cx.listener(move |this, _, window, cx| this.apply_fix(fix, window, cx)));
            }
            note = note.quiet_action(if copied { "Copied" } else { "Copy details" }, cx.listener(|this, _, _, cx| this.copy_details_and_flash(cx)));
            return Some(wrap(note, format!("{} {}", copy.title, copy.body)));
        }
        let problem = self.address_error.clone().or_else(|| self.problems(cx).into_iter().next().map(|p| p.long))?;
        let after = if matches!(self.kind, Kind::Edit { .. }) { "Saving keeps it; connecting will fail until it’s fixed." } else { "" };
        let words = format!("{problem} {after}");
        Some(wrap(ErrorNote::new("result", problem).body(after).clamped(), words))
    }

    fn band_running(&self, cx: &mut Context<Self>) -> Option<Said> {
        let Attempt::Running { rows, .. } = &self.attempt else { return None };
        let theme = cx.theme().clone();
        let row = rows.iter().find(|r| r.state == Some(RowState::Running)).or_else(|| rows.iter().rfind(|r| r.state.is_some())).or(rows.first());
        let words = row.map_or_else(|| "Connecting".to_string(), |r| r.stage.label(self.profile.engine));
        let element = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(Spinner::new().xsmall().color(theme.primary))
            .child(div().id("running-stage").test_support().flex_1().min_w_0().truncate().child(words.clone()))
            .child(Button::new("stop").ghost().small().label("Stop").on_click(cx.listener(|this, _, _, cx| this.cancel_connect(cx))))
            .into_any_element();
        Some(Said { element, words: format!("Connecting: {words}"), tone: None })
    }

    fn band_tested(&self, cx: &mut Context<Self>) -> Option<Said> {
        let Attempt::Tested { server, took, .. } = &self.attempt else { return None };
        if server.is_empty() {
            return None;
        }
        let _ = cx;
        let element = h_flex()
            .id("tested")
            .test_support()
            .gap_3()
            .items_center()
            .child(StatusDot::new(Tone::Success))
            .child(div().font_weight(FontWeight::MEDIUM).child("Connected"))
            .child(Caption::new("tested-server", server.clone()))
            .child(Caption::new("tested-took", took.clone()))
            .into_any_element();
        Some(Said { element, words: format!("Connected to {server} in {took}"), tone: Some(Tone::Success) })
    }

    /// "Already saved as …": New offers to open it or save a second copy;
    /// Edit to open it (its footer button saves anyway).
    fn band_twin(&self, cx: &mut Context<Self>) -> Option<Said> {
        let line = self.twin(cx)?;
        let theme = cx.theme().clone();
        let new = matches!(self.kind, Kind::New);
        let edit = matches!(self.kind, Kind::Edit { .. });
        let words = format!("{} {}", line.lead, line.detail);
        let open: Option<AnyElement> = (new || edit).then(|| {
            let button = Button::new("open-twin").small();
            let button = if new { button.primary().label(format!("Open {}", line.name)) } else { button.outline().label("Open it") };
            button.on_click(cx.listener(|this, _, window, cx| this.open_twin(window, cx))).into_any_element()
        });
        let anyway = new.then(|| Button::new("save-anyway").outline().small().label("Save anyway").on_click(cx.listener(|this, _, window, cx| this.save_anyway(window, cx))));
        let element = h_flex()
            .id("twin-line")
            .test_support()
            .w_full()
            .gap_3()
            .items_center()
            .child(div().flex_none().text_color(theme.primary).child("⧉"))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .child(div().truncate().child(line.lead.clone()))
                    .when(!line.detail.is_empty(), |col| col.child(div().truncate().text_color(theme.muted_foreground).child(line.detail.clone()))),
            )
            .children(open)
            .children(anyway)
            .into_any_element();
        Some(Said { element, words, tone: None })
    }

    /// A found connection's last sign-in try (board ConnEditRefused).
    fn band_found(&self, cx: &mut Context<Self>) -> Option<Said> {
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
        let when = origin.last_sign_in.as_ref().map(|(_, at)| crate::places::ago(*at));
        // Where it came from shows only while importing (phase 11f); a
        // refused password offers another one Jnana kept for it.
        let another = refused && origin.sources.iter().filter(|s| s.has_password).count() > 1;
        let id = original.id;
        let said = words.clone();
        let element = h_flex()
            .id("found-strip")
            .test_support()
            .w_full()
            .gap_3()
            .items_center()
            .text_xs()
            .child(h_flex().flex_none().gap(cv(6.)).text_color(color).child(mark).child(words))
            .children(when.map(|w| Caption::new("found-when", w)))
            .when(another, |strip| {
                strip
                    .child(div().flex_1().min_w_0().truncate().text_color(theme.muted_foreground).child("Jnana has another saved password for it:"))
                    .child(Button::new("try-other-password").link().xsmall().label("Try it").on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(d) = crate::Discovery::try_global(cx) {
                            d.update(cx, |d, cx| d.try_again(id, cx));
                        }
                    })))
            })
            .into_any_element();
        Some(Said { element, words: said, tone: None })
    }

    fn band_quiet(&self, _: &mut Context<Self>) -> Option<Said> {
        if self.profile.environment == Some(Environment::Production) {
            let words = "Production: commits always wait for your OK.";
            let element = h_flex()
                .id("production-line")
                .test_support()
                .gap_2()
                .items_center()
                .child(StatusDot::environment(Environment::Production))
                .child(div().child(words))
                .into_any_element();
            return Some(Said { element, words: words.into(), tone: None });
        }
        let words = match (&self.origin, &self.kind) {
            (Origin::Paste, Kind::New) => "Filled from the connection string.".to_string(),
            (Origin::Local(product), Kind::New) => format!("Filled from {product} on this computer."),
            _ => return None,
        };
        let element = div().id("filled-note").test_support().child(Caption::new("filled-note-words", words.clone())).into_any_element();
        Some(Said { element, words, tone: None })
    }
}
