//! Board `connection-form`: the first page of New connection and Edit
//! connection, one form for both, with every detail of the connection in sight
//! and nothing to scroll, down to the smallest window (880 x 560).
//!
//! The page is ordered by importance, in place and in weight:
//! 1. to connect at all: engine, host, port, database, user, password (engine
//!    first, though rarely changed: it decides the fields; port beside host);
//! 2. to be safe: environment and read-only;
//! 3. to recognise it: name;
//! 4. to arrange it: group and colour, last, with quiet labels.
//! Where the password is kept stands with the password. A failed try outranks
//! everything while it is there. The page list follows the same order
//! (Connection, Safety, SSH tunnel, TLS, session, Connections), and a page
//! that holds something is in ink, one at its defaults muted.
//!
//! Where the order is broken, and why:
//! - the Address line comes before the engine: it is all of rank 1 in one
//!   line, and where a string is pasted;
//! - Name (rank 3) leads Environment (rank 2) on their row: it is what a
//!   person looks for later, and it names the group of fields that are
//!   Jnana's own;
//! - "Connect as SYSDBA" (rank 1, Oracle) is a checkbox under User, after the
//!   fields every connection has;
//! - an error is low in place, near Test and Connect that made it, and first in
//!   weight: under its step, with its field marked.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Ink for values, muted for placeholders and extras, the
//!   accent for the one primary button and for what Edit changed, danger for a
//!   failed try.
//! - Type: 12 px labels (medium; regular and muted for extras), 13 px values,
//!   the connection string in the code face.
//! - Layout: labels above their fields; three groups told apart by space alone
//!   (headings would add 54 px that the smallest window doesn't have, and
//!   would repeat the labels); two column edges, at the left and where Port
//!   starts; the result in a band on the footer.
//! - One idea: the Address line. The connection spelled out whole at the top,
//!   where the changed part is lit, as the mark lights the part a query found.
//!   Nothing else on the page repeats it.
//!
//! The text boxes are flat stand-ins for the kit's inputs, which need state a
//! board has none of.
//!
//! While a connection is tried, and after it, the page shows how: a log of its
//! steps (`StepLog`), each with its time. It stands where Name, Environment,
//! Group and Colour are, the fields that have nothing to do with connecting,
//! so what is being tried stays in sight above it, nothing moves, and it fits
//! the smallest window. The step that failed carries its reason, the server's
//! words and the one fix, and the page it belongs to is marked in the list.
//! Hidden, the log is one line on the footer again.
//! Jnana stops waiting after 5 s for a server to answer, 15 s for TLS and 30 s
//! for a sign-in: a slow step says so.
//!
//! Not here: the components (`jnana_ui::system`), the live dialog
//! (`jnana_connections::dialog`), the other pages and the Start step.

use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, div, rems,
};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{AddressLine, Band, Caption, FormField, IconButton, ListRow, LogStep, SectionHeader, SegmentedChoice, StatusDot, StepLog, Tone};
use jnana_ui::{AppIcon, engine_icon};

use crate::{Board, EntryPoint};

/// The dialog: as wide as the smallest window allows (848 of 880 px).
pub(crate) const WIDE: f32 = 848. / 15.;
/// The body between header and footer: the same for every state.
pub(crate) const BODY: f32 = 28.;
/// The other pages' list.
pub(crate) const NAV: f32 = 12.;
/// The columns: the port, the database, the colour button. The group takes
/// what the colour leaves of the two, so it starts where the port does.
pub(crate) const PORT: f32 = 5.5;
const THIRD: f32 = 14.;
const COLOUR: f32 = 3.5;
const GROUP: f32 = PORT + THIRD - COLOUR;
/// Between fields side by side, within a group, and between groups.
pub(crate) const GAP: f32 = 0.75;
const NEAR: f32 = 6. / 15.;
pub(crate) const APART: f32 = 14. / 15.;

pub const CONNECTION_FORM: Board = Board {
    id: "connection-form",
    phase: "34",
    title: "New connection and Edit connection: the first page",
    note: "One page for both dialogs, the most needed first and largest. A test shows its steps, with their times and the one that failed, where Name and Group stand.",
    entry_points: &[
        EntryPoint { place: "⌘N: the palette at Connections, then ⌘N again or its \"+ New connection…\"", opens: "New connection, on this page", new: false },
        EntryPoint { place: "macOS menu File, \"New Connection…\"; the switcher's \"New connection…\"; ⌘K; a tab's \"New connection\"", opens: "the same, by way of the palette", new: false },
        EntryPoint { place: "start view: New connection, an engine tile, a pasted string", opens: "this page, the engine chosen or the string read", new: false },
        EntryPoint { place: "Connections panel +, a group's \"New connection in …\"", opens: "this page, Group filled for a group", new: false },
        EntryPoint { place: "footer of New: \"Find on this computer…\"", opens: "the local scan, whose pick fills this page", new: true },
        EntryPoint { place: "New's More menu, \"Import from DBeaver…\"", opens: "the import dialog, in place of this one", new: true },
        EntryPoint { place: "Edit connection… (panel row menu, start view's Edit…, palette ⌘↵, switcher's \"Edit {name}…\", found connections)", opens: "Edit connection, on this page", new: false },
        EntryPoint { place: "Connections panel's failure card, \"Edit connection…\" after a refused password", opens: "this page, the password focused", new: false },
        EntryPoint { place: "\"Enter password…\" (start view, palette, panel, status bar)", opens: "the small password prompt, not this dialog (unchanged)", new: false },
        EntryPoint { place: "\"Edit SSH…\", \"Edit TLS…\" on an error; \"Change the limit in Edit connection…\"", opens: "Edit on that page, not this one (unchanged)", new: false },
        EntryPoint { place: "Duplicate…", opens: "this page as a copy", new: false },
        EntryPoint { place: "Test, Connect, Enter in a field, a fix beside a failed step", opens: "the steps of the connection, on this page", new: true },
        EntryPoint { place: "Show steps, on the footer's line", opens: "the last try's steps again", new: true },
        EntryPoint { place: "Hide steps, or a change in any field", opens: "Name, Environment, Group and Colour again", new: true },
        EntryPoint { place: "Edit SSH… beside a failed SSH step", opens: "the SSH tunnel page", new: false },
    ],
    size: (1760., 6000.),
    root: "connection-form",
    render,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Db {
    Postgres,
    MariaDb,
    Oracle,
}

/// How a box draws its words.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Typed,
    Placeholder,
    /// The keyboard is here.
    Focused,
    /// Read from elsewhere (a TNS alias), not typed here.
    Fixed,
    /// The last try says this value is wrong.
    Wrong,
}

pub(crate) type Val = (&'static str, Look);

fn typed(text: &'static str) -> Val {
    (text, Look::Typed)
}

fn ghost(text: &'static str) -> Val {
    (text, Look::Placeholder)
}

/// One state of the form.
#[derive(Clone, Copy)]
struct Form {
    db: Db,
    edit: bool,
    host: Val,
    /// The host was changed from this.
    host_was: &'static str,
    port: Val,
    /// Oracle: Service name, SID, TNS alias.
    by: usize,
    database: Val,
    user: Val,
    password: Val,
    /// None, Local, Development, Staging, Production.
    environment: usize,
    read_only: bool,
    name: Val,
    group: Val,
    /// 0 none, then blue, green, amber, red.
    colour: usize,
}

const EMPTY: Form = Form {
    db: Db::Postgres,
    edit: false,
    host: ("localhost", Look::Focused),
    host_was: "",
    port: ("5432", Look::Placeholder),
    by: 0,
    database: ("Choose after connecting", Look::Placeholder),
    user: ("postgres", Look::Placeholder),
    password: ("", Look::Typed),
    environment: 0,
    read_only: false,
    name: ("localhost", Look::Placeholder),
    group: ("No group", Look::Placeholder),
    colour: 0,
};

pub(crate) fn key(p: &str, part: &str) -> SharedString {
    format!("{p}-{part}").into()
}

/// A text box, with what stands at its end inside it.
pub(crate) fn boxed(id: SharedString, value: Val, end: Option<AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (text, look) = value;
    let ink = match look {
        Look::Typed | Look::Wrong => theme.foreground,
        Look::Placeholder | Look::Focused | Look::Fixed => theme.muted_foreground,
    };
    let edge = match look {
        Look::Wrong => Tone::Danger.fg(cx),
        Look::Focused => theme.ring,
        _ => theme.input,
    };
    let row = h_flex()
        .w_full()
        .min_w_0()
        .h(rems(2.))
        .pl(rems(0.6))
        .pr(rems(0.2))
        .gap_1()
        .items_center()
        .rounded(theme.radius)
        .border_color(edge)
        .bg(if look == Look::Fixed { theme.muted } else { theme.transparent });
    let row = if look == Look::Focused { row.border_2() } else { row.border_1() };
    // The border is not the only sign: a mark for the eye, words for a
    // screen reader.
    let wrong = (look == Look::Wrong).then(|| {
        div()
            .id(SharedString::from(format!("{id}-wrong")))
            .test_support()
            .role(Role::Image)
            .aria_label("The last try says this is wrong")
            .flex_none()
            .child(Icon::new(AppIcon::Error).small().text_color(Tone::Danger.fg(cx)))
    });
    row.child(div().flex_1().min_w_0().child(Label::new(text).id(id).truncate().text_sm().text_color(ink))).children(wrong).children(end).into_any_element()
}

pub(crate) fn input(id: SharedString, value: Val, cx: &App) -> AnyElement {
    boxed(id, value, None, cx)
}

/// The password, with its show button inside.
/// Only for one typed now (New): a saved password is never shown again.
fn password(p: &str, f: Form, cx: &App) -> AnyElement {
    let show = (!f.edit).then(|| {
        Button::new(key(p, "show")).ghost().xsmall().icon(IconName::Eye).accessibility_label("Show password").w(rems(1.6)).h(rems(1.6)).into_any_element()
    });
    boxed(key(p, "password"), f.password, show, cx)
}

/// A box that opens a list (the group, a TNS alias), with what the choice
/// stands for in quiet words.
fn select(id: SharedString, value: Val, about: Option<&'static str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let ink = if value.1 == Look::Placeholder { theme.muted_foreground } else { theme.foreground };
    h_flex()
        .w_full()
        .min_w_0()
        .h(rems(2.))
        .px(rems(0.6))
        .gap_2()
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.input)
        .child(div().flex_none().child(Label::new(value.0).id(id.clone()).text_sm().text_color(ink)))
        // One line: a long service name is cut, never wrapped.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .children(about.map(|words| Label::new(words).id(SharedString::from(format!("{id}-about"))).truncate().text_xs().text_color(theme.muted_foreground))),
        )
        .child(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground))
        .into_any_element()
}

/// The tab colour: a small swatch that opens its choices.
fn colour(p: &str, chosen: usize, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (name, fill) = match chosen {
        1 => ("Tab colour: blue", Some(theme.primary)),
        2 => ("Tab colour: green", Some(theme.success)),
        3 => ("Tab colour: amber", Some(theme.warning)),
        4 => ("Tab colour: red", Some(theme.danger)),
        _ => ("Tab colour: none", None),
    };
    let dot = div().flex_none().size(rems(1.)).rounded_full();
    let dot = match fill {
        Some(color) => dot.bg(color),
        None => dot.border_1().border_dashed().border_color(theme.muted_foreground),
    };
    Button::new(key(p, "colour"))
        .outline()
        .accessibility_label(name)
        .w(rems(COLOUR))
        .h(rems(2.))
        .child(h_flex().gap_1().items_center().child(dot).child(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground)))
        .into_any_element()
}

/// A column of a fixed width.
pub(crate) fn column(width: f32, content: impl IntoElement) -> AnyElement {
    div().flex_none().w(rems(width)).child(content).into_any_element()
}

/// The column that takes what is left.
pub(crate) fn rest(content: impl IntoElement) -> AnyElement {
    div().flex_1().min_w_0().child(content).into_any_element()
}

fn mark(db: Db) -> (EngineMark, &'static str, &'static str) {
    match db {
        Db::Postgres => (EngineMark::Postgres, "PostgreSQL", "17.2"),
        Db::MariaDb => (EngineMark::MariaDb, "MariaDB", "11.4"),
        Db::Oracle => (EngineMark::Oracle, "Oracle", "23ai"),
    }
}

/// The engine: chosen in New, said in words once saved. The same height
/// either way.
fn engine(p: &str, f: Form, cx: &App) -> AnyElement {
    let line = h_flex().w_full().h(rems(2.)).items_center().gap_2();
    if f.edit {
        let (brand, name, version) = mark(f.db);
        return line
            .child(engine_icon(brand, cx).small())
            .child(Label::new(name).id(key(p, "engine-name")).text_sm().font_weight(FontWeight::MEDIUM))
            .child(Caption::new(key(p, "engine-version"), version))
            .into_any_element();
    }
    let chosen = match f.db {
        Db::Postgres => 0,
        Db::MariaDb => 1,
        Db::Oracle => 2,
    };
    let icon = |brand| engine_icon(brand, cx).small();
    line.child(
        SegmentedChoice::new(key(p, "engine"), chosen, |_, _, _| {})
            .marked_option("PostgreSQL", [icon(EngineMark::Postgres)])
            .marked_option("MySQL / MariaDB", [icon(EngineMark::MySql), icon(EngineMark::MariaDb)])
            .marked_option("Oracle", [icon(EngineMark::Oracle)]),
    )
    .into_any_element()
}

/// Database; on Oracle the service name, SID or TNS alias, and the label
/// chooses which.
fn database(p: &str, f: Form, cx: &App) -> FormField {
    if f.db != Db::Oracle {
        return FormField::new("Database").child(input(key(p, "database"), f.database, cx));
    }
    let (label, control) = match f.by {
        0 => ("Service name", input(key(p, "database"), f.database, cx)),
        1 => ("SID", input(key(p, "database"), f.database, cx)),
        _ => ("TNS alias", select(key(p, "database"), f.database, Some("shoppdb.example.com"), cx)),
    };
    FormField::new(label).menu(|menu, _, _| menu).child(control)
}

/// Rank 1: where the server is.
fn server(p: &str, f: Form, cx: &App) -> AnyElement {
    let fields = h_flex()
        .w_full()
        .items_start()
        .gap(rems(GAP))
        .child(rest(FormField::new("Host").was(f.host_was).child(input(key(p, "host"), f.host, cx))))
        .child(column(PORT, FormField::new("Port").child(input(key(p, "port"), f.port, cx))))
        .child(column(THIRD, database(p, f, cx)));
    v_flex().w_full().gap(rems(NEAR)).child(engine(p, f, cx)).child(fields).into_any_element()
}

/// Rank 1: who signs in, and where the password is kept.
fn sign_in(p: &str, f: Form, cx: &App) -> AnyElement {
    let fields = h_flex()
        .w_full()
        .items_start()
        .gap(rems(GAP))
        .child(rest(FormField::new("User").child(input(key(p, "user"), f.user, cx))))
        .child(column(PORT + GAP + THIRD, FormField::new("Password").child(password(p, f, cx))));
    let sysdba = (f.db == Db::Oracle).then(|| Checkbox::new(key(p, "sysdba")).label("Connect as SYSDBA").checked(false).h(rems(1.6)));
    let checks = h_flex()
        .w_full()
        .h(rems(1.6))
        .items_center()
        .gap(rems(GAP))
        .child(div().flex_1().min_w_0().children(sysdba))
        .child(column(PORT + GAP + THIRD, Checkbox::new(key(p, "keep")).label("Keep in Keychain").checked(true).h(rems(1.6))));
    v_flex().w_full().gap(rems(2. / 15.)).child(fields).child(checks).into_any_element()
}

/// Ranks 2 to 4: what Jnana keeps about it.
fn in_jnana(p: &str, f: Form, cx: &App) -> AnyElement {
    let environment = FormField::new("Environment").child(
        SegmentedChoice::new(key(p, "environment"), f.environment, |_, _, _| {})
            .option("None")
            .option("Local")
            .option("Development")
            .option("Staging")
            .option("Production"),
    );
    let first = h_flex()
        .w_full()
        .items_start()
        .gap(rems(GAP))
        .child(rest(FormField::new("Name").child(input(key(p, "name"), f.name, cx))))
        .child(div().flex_none().child(environment));
    let second = h_flex()
        .w_full()
        .items_end()
        .gap(rems(GAP))
        .child(rest(Switch::new(key(p, "read-only")).checked(f.read_only).label("Read-only").h(rems(2.))))
        .child(column(GROUP, FormField::new("Group").quiet().child(select(key(p, "group"), f.group, None, cx))))
        .child(column(COLOUR, FormField::new("Colour").quiet().child(colour(p, f.colour, cx))));
    v_flex().w_full().gap(rems(NEAR)).child(first).child(second).into_any_element()
}

/// What stands under the fields.
enum Outcome {
    Nothing,
    Production,
    /// A test that worked, its steps hidden: one line on the footer.
    Hidden(&'static str, &'static str),
    /// The steps, in place of what Jnana keeps about the connection.
    Steps(End, StepLog),
}

/// How the steps ended, for the line above them.
enum End {
    /// Under way, for so long.
    Testing(&'static str),
    /// The server, whether the way to it is encrypted, the time in all.
    Connected(&'static str, &'static str, &'static str),
    /// Failed, after so long.
    Failed(&'static str),
}

/// The band's place: always this high, and only the page's bottom air when
/// there is nothing to say.
fn result(p: &str, what: Outcome, cx: &App) -> AnyElement {
    let band = h_flex().w_full().flex_none().h(rems(3.25)).px(rems(1.)).gap_3().items_center();
    match what {
        Outcome::Nothing => band,
        Outcome::Production => band
            .child(StatusDot::environment(Environment::Production))
            .child(Label::new("Commits always wait for your OK").id(key(p, "production")).text_sm()),
        Outcome::Hidden(server, took) => band
            .bg(Tone::Success.faint(cx))
            .child(StatusDot::new(Tone::Success))
            .child(Label::new("Connected").id(key(p, "ok")).text_sm().font_weight(FontWeight::MEDIUM))
            .child(Caption::new(key(p, "server"), server))
            .child(Caption::new(key(p, "took"), took))
            .child(div().flex_1())
            .child(Caption::new(key(p, "unsaved"), "Nothing is saved yet"))
            .child(small(key(p, "show"), "Show steps")),
        Outcome::Steps(end, steps) => return log(p, end, steps, cx),
    }
    .into_any_element()
}

/// A quiet button on a line of words.
pub(crate) fn small(id: SharedString, label: &'static str) -> Button {
    Button::new(id).ghost().xsmall().h(rems(1.6)).label(label)
}

/// The steps with the outcome above them. It fills the page from where Name
/// stands down to the footer, whatever it says.
fn log(p: &str, end: End, steps: StepLog, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let head = h_flex().w_full().flex_none().h(rems(1.8)).px(rems(1.)).gap_3().items_center();
    let title = |words: &'static str| Label::new(words).id(key(p, "end")).text_sm().font_weight(FontWeight::MEDIUM);
    let fact = |part: &str, words: &'static str| Caption::new(key(p, part), words);
    let after = || {
        h_flex()
            .flex_none()
            .gap_1()
            .items_center()
            .child(small(key(p, "copy-details"), "Copy details"))
            .child(IconButton::in_bar(key(p, "hide"), AppIcon::Expanded, "Hide steps"))
    };
    let head = match end {
        // The time is said from the first second on.
        End::Testing(so_far) => head.child(title("Testing")).children((!so_far.is_empty()).then(|| fact("so-far", so_far))).child(div().flex_1()).child(small(key(p, "stop"), "Stop")),
        End::Connected(server, secure, took) => head
            .bg(Tone::Success.faint(cx))
            .child(StatusDot::new(Tone::Success))
            .child(title("Connected"))
            .child(fact("server", server))
            .child(fact("secure", secure))
            .child(fact("took", took))
            .child(div().flex_1())
            .child(after()),
        End::Failed(took) => head
            .bg(Tone::Danger.faint(cx))
            .child(StatusDot::new(Tone::Danger))
            .child(title("Couldn’t connect"))
            .child(fact("took", took))
            .child(div().flex_1())
            .child(after()),
    };
    v_flex()
        .id(key(p, "log"))
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .border_t_1()
        .border_color(theme.border)
        .child(head)
        .child(div().w_full().px(rems(1.)).pt(rems(4. / 15.)).child(steps))
        .into_any_element()
}

/// What one page holds, and whether that is more than its defaults.
type Held = (&'static str, bool);

/// The page the last try failed on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Failed {
    No,
    Connection,
    Ssh,
    Tls,
}

struct Pages {
    safety: Held,
    ssh: Held,
    tls: Held,
    session: (&'static str, Held),
    connections: Held,
    /// The Connection page has an unsaved change.
    changed: bool,
    failed: Failed,
}

const UNTOUCHED: Pages = Pages {
    safety: ("Defaults", false),
    ssh: ("Off", false),
    tls: ("Preferred", false),
    session: ("PostgreSQL session", ("Default", false)),
    connections: ("Up to 4 for queries", false),
    changed: false,
    failed: Failed::No,
};

fn list(p: &str, pages: Pages, cx: &App) -> AnyElement {
    let theme = cx.theme();
    // In ink when it holds something, muted at its defaults.
    let failed = |row: ListRow| row.tone(Tone::Danger).trailing(StatusDot::new(Tone::Danger).label("Failed").id(key(p, "page-failed")));
    let row = |id: &str, title: &'static str, held: Held, at: Failed| {
        let tone = if held.1 { Tone::Normal } else { Tone::Muted };
        let row = ListRow::new(key(p, id), title).tone(tone).summary(tone, held.0);
        if at != Failed::No && pages.failed == at { failed(row) } else { row }
    };
    // The Address line says what this page holds: only its marks are here.
    let first = ListRow::new(key(p, "page-connection"), "Connection").selected(true);
    let first = if pages.failed == Failed::Connection {
        failed(first)
    } else if pages.changed {
        first.trailing(StatusDot::accent().label("Changed").id(key(p, "page-changed")))
    } else {
        first
    };
    v_flex()
        .flex_none()
        .w(rems(NAV))
        .h_full()
        .p_2()
        .gap_0p5()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(first)
        .child(row("page-safety", "Safety", pages.safety, Failed::No))
        .child(row("page-ssh", "SSH tunnel", pages.ssh, Failed::Ssh))
        .child(row("page-tls", "TLS", pages.tls, Failed::Tls))
        .child(row("page-session", pages.session.0, pages.session.1, Failed::No))
        .child(row("page-connections", "Connections", pages.connections, Failed::No))
        .into_any_element()
}

pub(crate) enum Foot {
    /// New: whether "Save without connecting" is offered (unreachable).
    New(bool),
    /// New while a test runs: nothing else to start.
    Testing,
    /// Edit: whether the connection is open, what saving does, the button.
    Edit(bool, &'static str, &'static str),
}

pub(crate) fn header(p: &str, foot: &Foot, cx: &App) -> AnyElement {
    let title = if matches!(foot, Foot::Edit(..)) { "Edit connection" } else { "New connection" };
    let mut band = Band::header(key(p, "header")).child(Label::new(title).id(key(p, "title")).font_weight(FontWeight::SEMIBOLD));
    if let Foot::Edit(open, _, _) = foot {
        let dot = if *open { StatusDot::new(Tone::Success) } else { StatusDot::new(Tone::Muted).ring() };
        let words = if *open { "Open" } else { "Not open" };
        band = band.child(h_flex().gap_1p5().items_center().child(dot).child(Label::new(words).id(key(p, "open")).text_xs().text_color(cx.theme().muted_foreground)));
    }
    band.child(div().flex_1())
        .child(IconButton::in_bar(key(p, "more"), AppIcon::More, "More"))
        .child(IconButton::in_bar(key(p, "close"), AppIcon::Close, "Close"))
        .into_any_element()
}

pub(crate) fn footer(p: &str, foot: &Foot, cx: &App) -> AnyElement {
    let cancel = Button::new(key(p, "cancel")).outline().label("Cancel");
    let testing = matches!(foot, Foot::Testing);
    let test = Button::new(key(p, "test")).outline().label("Test").disabled(testing);
    let band = Band::footer(key(p, "footer"));
    match foot {
        Foot::New(_) | Foot::Testing => {
            let mut band = band.child(Button::new(key(p, "find")).ghost().label("Find on this computer…"));
            if matches!(foot, Foot::New(true)) {
                band = band.child(Button::new(key(p, "save-anyway")).ghost().label("Save without connecting"));
            }
            band.child(div().flex_1()).child(cancel).child(test).child(Button::new(key(p, "connect")).primary().label("Connect").disabled(testing))
        }
        Foot::Edit(_, does, label) => band
            .child(div().flex_1().min_w_0().child(Label::new(*does).id(key(p, "does")).truncate().text_xs().text_color(cx.theme().muted_foreground)))
            .child(cancel)
            .child(test)
            .child(Button::new(key(p, "save")).primary().label(*label)),
    }
    .into_any_element()
}

/// The dialog's surface, named `p` (every part's ids are under it).
pub(crate) fn surface(p: &str, width: f32, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = cx.theme();
    v_flex()
        .id(SharedString::from(p.to_string()))
        .flex_none()
        .w(rems(width))
        .overflow_hidden()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_sm()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
}

/// The three groups under the Address line.
fn groups(p: &str, f: Form, address: AddressLine, cx: &App) -> gpui_kit::Div {
    v_flex().w_full().px(rems(1.)).pt(rems(8. / 15.)).gap(rems(APART)).child(address).child(server(p, f, cx)).child(sign_in(p, f, cx))
}

fn dialog(p: &'static str, f: Form, address: AddressLine, pages: Pages, under: Outcome, foot: Foot, cx: &App) -> AnyElement {
    let page = v_flex().flex_1().min_w_0().h_full().overflow_hidden();
    let fields = groups(p, f, address, cx);
    let page = match under {
        // From where Name stands to the footer.
        Outcome::Steps(..) => page.child(fields).child(div().flex_none().h(rems(APART))),
        _ => page.child(fields.child(in_jnana(p, f, cx))).child(div().flex_1()),
    };
    let page = page.child(result(p, under, cx));
    let body = h_flex().w_full().h(rems(BODY)).items_start().child(list(p, pages, cx)).child(page);
    surface(p, WIDE, cx).child(header(p, &foot, cx)).child(body).child(footer(p, &foot, cx)).into_any_element()
}

fn address(p: &str) -> AddressLine {
    AddressLine::new(key(p, "address")).on_copy(|_, _, _| {})
}

fn new_empty(cx: &App) -> AnyElement {
    let p = "cf-new";
    dialog(p, EMPTY, address(p).placeholder("Paste a connection string, or fill in the details"), UNTOUCHED, Outcome::Nothing, Foot::New(false), cx)
}

const FILLED: Form = Form {
    host: ("db.example.com", Look::Typed),
    port: ("5432", Look::Typed),
    database: ("shop", Look::Typed),
    user: ("app", Look::Typed),
    password: ("••••••••", Look::Typed),
    environment: 3,
    name: ("Shop", Look::Typed),
    group: ("Store", Look::Typed),
    colour: 1,
    ..EMPTY
};

const SHOP: &str = "postgres://app:••••@db.example.com:5432/shop";
const REACH: &str = "Reach db.example.com:5432";
const SIGN_IN: &str = "Sign in as app";
const OPEN: &str = "Open shop";

fn hidden(cx: &App) -> AnyElement {
    let p = "cf-hidden";
    dialog(p, FILLED, address(p).part(SHOP), UNTOUCHED, Outcome::Hidden("PostgreSQL 17.2", "42 ms"), Foot::New(false), cx)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn steps(p: &str) -> StepLog {
    StepLog::chain(key(p, "steps"), "Steps of the connection")
}

fn testing(cx: &App) -> AnyElement {
    let p = "cf-testing";
    let steps = steps(p)
        .step(LogStep::passed(REACH).time(ms(12)))
        .step(LogStep::running("TLS"))
        .step(LogStep::waiting(SIGN_IN))
        .step(LogStep::waiting(OPEN));
    dialog(p, FILLED, address(p).part(SHOP), UNTOUCHED, Outcome::Steps(End::Testing(""), steps), Foot::Testing, cx)
}

fn slow(cx: &App) -> AnyElement {
    let p = "cf-slow";
    let steps = steps(p)
        .step(LogStep::passed(REACH).detail("looking up the name took 1.9 s").time(ms(2100)))
        .step(LogStep::passed("TLS").detail("Encrypted").time(ms(212)))
        .step(LogStep::running(SIGN_IN).detail("nothing back yet, Jnana stops waiting at 30 s").time(ms(6200)))
        .step(LogStep::waiting(OPEN));
    dialog(p, FILLED, address(p).part(SHOP), UNTOUCHED, Outcome::Steps(End::Testing("8 s so far"), steps), Foot::Testing, cx)
}

fn connected(cx: &App) -> AnyElement {
    let p = "cf-test";
    let steps = steps(p)
        .step(LogStep::passed(REACH).time(ms(12)))
        .step(LogStep::passed("TLS").detail("Encrypted").time(ms(9)))
        .step(LogStep::passed(SIGN_IN).time(ms(14)))
        .step(LogStep::passed(OPEN).detail("PostgreSQL 17.2").time(ms(7)));
    dialog(p, FILLED, address(p).part(SHOP), UNTOUCHED, Outcome::Steps(End::Connected("PostgreSQL 17.2", "Encrypted", "42 ms in all"), steps), Foot::New(false), cx)
}

/// The way through two SSH hosts: the most steps drawn, for the dialog and
/// the smallest window.
fn tunnel(p: &'static str, cx: &App) -> AnyElement {
    let steps = steps(p)
        .step(LogStep::passed("Reach jump.example.com:22").time(ms(18)))
        .step(LogStep::passed("SSH app@jump.example.com:22").time(ms(240)))
        .step(LogStep::passed("SSH app@bastion.example.com:22").time(ms(310)))
        .step(LogStep::passed("Tunnel to db.example.com:5432").time(ms(22)))
        .step(LogStep::passed("TLS").detail("Encrypted, certificate checked").time(ms(35)))
        .step(LogStep::passed(SIGN_IN).time(ms(41)))
        .step(LogStep::passed(OPEN).detail("PostgreSQL 17.2").time(ms(19)));
    let pages = Pages { ssh: ("Through 2 hosts", true), tls: ("Required, verify full", true), ..UNTOUCHED };
    dialog(p, FILLED, address(p).part(SHOP), pages, Outcome::Steps(End::Connected("PostgreSQL 17.2", "Encrypted", "685 ms in all"), steps), Foot::New(false), cx)
}

fn no_answer(cx: &App) -> AnyElement {
    let p = "cf-away";
    let f = Form { host: ("reporting-db.eu-central.example.com", Look::Wrong), port: ("5432", Look::Wrong), ..FILLED };
    let steps = steps(p)
        .step(
            LogStep::failed("Reach reporting-db.eu-central.example.com:5432")
                .detail("No answer")
                .time(ms(5000))
                .help("Are you on the VPN, and is the server running?")
                .fix("Try again", |_, _, _| {}),
        )
        .step(LogStep::waiting("TLS"))
        .step(LogStep::waiting(SIGN_IN))
        .step(LogStep::waiting(OPEN));
    let pages = Pages { failed: Failed::Connection, ..UNTOUCHED };
    let url = "postgres://app:••••@reporting-db.eu-central.example.com:5432/shop";
    dialog(p, f, address(p).part(url), pages, Outcome::Steps(End::Failed("after 5.00 s"), steps), Foot::New(true), cx)
}

fn wrong_port(cx: &App) -> AnyElement {
    let p = "cf-port";
    let f = Form { host: ("db.example.com", Look::Wrong), port: ("6543", Look::Wrong), ..FILLED };
    let steps = steps(p)
        .step(
            LogStep::failed("Reach db.example.com:6543")
                .detail("Nothing listening")
                .time(ms(11))
                .help("Is the server running? PostgreSQL answers on port 5432.")
                .said("This computer said", "Connection refused")
                .fix("Use port 5432 and retry", |_, _, _| {}),
        )
        .step(LogStep::waiting("TLS"))
        .step(LogStep::waiting(SIGN_IN))
        .step(LogStep::waiting(OPEN));
    let pages = Pages { failed: Failed::Connection, ..UNTOUCHED };
    let url = "postgres://app:••••@db.example.com:6543/shop";
    dialog(p, f, address(p).part(url), pages, Outcome::Steps(End::Failed("after 11 ms"), steps), Foot::New(false), cx)
}

fn tls_required(cx: &App) -> AnyElement {
    let p = "cf-tls";
    let steps = steps(p)
        .step(LogStep::passed(REACH).time(ms(12)))
        .step(
            LogStep::failed("TLS")
                .detail("Encryption required")
                .time(ms(8))
                .help("The server only accepts encrypted connections, and TLS is off.")
                .said("The server said", "FATAL: no pg_hba.conf entry for host \"10.0.0.5\", user \"app\", database \"shop\", no encryption")
                .fix("Turn on TLS and retry", |_, _, _| {}),
        )
        .step(LogStep::waiting(SIGN_IN))
        .step(LogStep::waiting(OPEN));
    let pages = Pages { tls: ("Off", true), failed: Failed::Tls, ..UNTOUCHED };
    dialog(p, FILLED, address(p).part("postgres://app:••••@db.example.com:5432/shop?sslmode=disable"), pages, Outcome::Steps(End::Failed("after 20 ms"), steps), Foot::New(false), cx)
}

fn no_database(cx: &App) -> AnyElement {
    let p = "cf-nodb";
    let f = Form { database: ("shopp", Look::Wrong), ..FILLED };
    let steps = steps(p)
        .step(LogStep::passed(REACH).time(ms(12)))
        .step(LogStep::left_out("TLS").detail("Off, so not encrypted"))
        .step(LogStep::passed(SIGN_IN))
        .step(
            LogStep::failed("Open shopp")
                .detail("Not found")
                .time(ms(22))
                .help("Check the name, or leave it empty and pick one after connecting.")
                .said("The server said", "FATAL: database \"shopp\" does not exist")
                .fix("Leave it empty and retry", |_, _, _| {}),
        );
    let pages = Pages { tls: ("Off", true), failed: Failed::Connection, ..UNTOUCHED };
    dialog(p, f, address(p).part("postgres://app:••••@db.example.com:5432/shopp?sslmode=disable"), pages, Outcome::Steps(End::Failed("after 34 ms"), steps), Foot::New(false), cx)
}

fn ssh_refused(cx: &App) -> AnyElement {
    let p = "cf-ssh";
    let steps = steps(p)
        .step(LogStep::passed("Reach jump.example.com:22").time(ms(18)))
        .step(LogStep::passed("SSH app@jump.example.com:22").time(ms(240)))
        .step(
            LogStep::failed("SSH app@bastion.example.com:22")
                .detail("Key refused")
                .time(ms(190))
                .help("Check the user and the key for this host.")
                .said("SSH said", "bastion.example.com refused the key for app.")
                .fix("Edit SSH…", |_, _, _| {}),
        )
        .step(LogStep::waiting("Tunnel to db.example.com:5432"))
        .step(LogStep::waiting("TLS"))
        .step(LogStep::waiting(SIGN_IN))
        .step(LogStep::waiting(OPEN));
    let pages = Pages { ssh: ("Through 2 hosts", true), failed: Failed::Ssh, ..UNTOUCHED };
    dialog(p, FILLED, address(p).part(SHOP), pages, Outcome::Steps(End::Failed("after 448 ms"), steps), Foot::New(false), cx)
}

const EDITED: Form = Form { edit: true, environment: 4, colour: 4, host_was: "db-1.example.com", read_only: true, ..FILLED };

const EDITED_PAGES: Pages = Pages {
    safety: ("Read-only, manual reconnect", true),
    ssh: ("Via bastion.example.com", true),
    tls: ("Required, verify full", true),
    session: ("PostgreSQL session", ("Opens in sales", true)),
    connections: ("Up to 8 for queries", true),
    changed: true,
    failed: Failed::No,
};

/// Edit, with one value changed; `p` keeps the ids of each place it is drawn
/// apart.
fn edit(p: &'static str, cx: &App) -> AnyElement {
    dialog(
        p,
        EDITED,
        address(p).part("postgres://app:••••@").changed("db.example.com").part(":5432/shop?sslmode=verify-full"),
        EDITED_PAGES,
        Outcome::Production,
        Foot::Edit(true, "Shop reconnects. An open transaction is rolled back.", "Save and reconnect"),
        cx,
    )
}

const ORACLE: Form = Form {
    db: Db::Oracle,
    host: ("oracle.example.com", Look::Typed),
    port: ("1521", Look::Typed),
    database: ("shoppdb.example.com", Look::Typed),
    environment: 2,
    read_only: true,
    name: ("Shop ledger", Look::Typed),
    ..FILLED
};

fn oracle(cx: &App) -> AnyElement {
    let p = "cf-ora";
    let pages = Pages { safety: ("Read-only, checked by Jnana", true), session: ("Oracle session", ("No wallet, default NLS", false)), ..UNTOUCHED };
    dialog(p, ORACLE, address(p).part("oracle://app:••••@oracle.example.com:1521/shoppdb.example.com"), pages, Outcome::Nothing, Foot::New(false), cx)
}

/// Oracle by a TNS alias: the groups that differ. Host and port are the
/// alias's, shown where they always stand.
fn oracle_tns(cx: &App) -> AnyElement {
    let p = "cf-tns";
    let f = Form { by: 2, host: ("oracle.example.com", Look::Fixed), port: ("1521", Look::Fixed), database: ("SHOPPROD", Look::Typed), ..ORACLE };
    surface(p, WIDE - NAV, cx).pb(rems(0.75)).child(groups(p, f, address(p).part("oracle://app:••••@SHOPPROD"), cx)).into_any_element()
}

fn maria(cx: &App) -> AnyElement {
    let p = "cf-my";
    let f = Form {
        db: Db::MariaDb,
        edit: true,
        host: typed("mariadb.example.com"),
        port: typed("3306"),
        user: typed("reports"),
        environment: 2,
        name: typed("Shop reports"),
        colour: 2,
        group: ghost("No group"),
        ..FILLED
    };
    let pages = Pages { session: ("MySQL session", ("utf8mb4", false)), ..UNTOUCHED };
    dialog(
        p,
        f,
        address(p).part("mysql://reports:••••@mariadb.example.com:3306/shop"),
        pages,
        Outcome::Nothing,
        Foot::Edit(false, "Not open, so changes apply the next time you connect.", "Save"),
        cx,
    )
}

fn refused(cx: &App) -> AnyElement {
    let p = "cf-refused";
    let f = Form { password: ("••••••••", Look::Wrong), ..FILLED };
    let steps = steps(p)
        .step(LogStep::passed(REACH).time(ms(12)))
        .step(LogStep::passed("TLS").detail("Encrypted").time(ms(9)))
        .step(
            // The fix is the marked field above, where the keyboard is.
            LogStep::failed(SIGN_IN)
                .detail("Password refused")
                .time(ms(31))
                .help("Check the password and the user. If they’re right, the server may not let app sign in from this computer.")
                .said("The server said", "FATAL: password authentication failed for user \"app\""),
        )
        .step(LogStep::waiting(OPEN));
    let pages = Pages { failed: Failed::Connection, ..UNTOUCHED };
    dialog(p, f, address(p).part(SHOP), pages, Outcome::Steps(End::Failed("after 52 ms"), steps), Foot::New(false), cx)
}

/// The smallest window Jnana allows, with `dialog` over it.
fn smallest(id: &'static str, dialog: AnyElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(id)
        .flex_none()
        .w(rems(880. / 15.))
        .h(rems(560. / 15.))
        .overflow_hidden()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(v_flex().size_full().items_center().pt(rems(16. / 15.)).bg(theme.overlay).child(dialog))
        .into_any_element()
}

/// One headed state.
pub(crate) fn part(id: &'static str, title: &'static str, body: AnyElement) -> AnyElement {
    v_flex().flex_none().gap_1().child(SectionHeader::new(id, title).large()).child(body).into_any_element()
}

pub(crate) fn line(parts: Vec<AnyElement>) -> AnyElement {
    h_flex().items_start().gap(rems(1.6)).children(parts).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(CONNECTION_FORM.root)
        .w_full()
        .items_start()
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(line(vec![part("cf-h-new", "New", new_empty(cx)), part("cf-h-testing", "Testing", testing(cx))]))
        .child(line(vec![part("cf-h-test", "Connected", connected(cx)), part("cf-h-refused", "Password refused", refused(cx))]))
        .child(line(vec![part("cf-h-slow", "A slow step", slow(cx)), part("cf-h-away", "No answer", no_answer(cx))]))
        .child(line(vec![part("cf-h-port", "Wrong port", wrong_port(cx)), part("cf-h-tls", "TLS required", tls_required(cx))]))
        .child(line(vec![part("cf-h-nodb", "Database missing, TLS off", no_database(cx)), part("cf-h-ssh", "Second SSH host refused", ssh_refused(cx))]))
        .child(line(vec![part("cf-h-tunnel", "Through two SSH hosts", tunnel("cf-tunnel", cx)), part("cf-h-hidden", "Steps hidden", hidden(cx))]))
        .child(line(vec![part("cf-h-edit", "Edit", edit("cf-edit", cx)), part("cf-h-my", "MariaDB", maria(cx))]))
        .child(line(vec![part("cf-h-ora", "Oracle, service name", oracle(cx)), part("cf-h-tns", "Oracle, TNS alias", oracle_tns(cx))]))
        .child(part("cf-h-min", "Smallest window, 880 × 560", smallest("cf-window", edit("cf-min", cx), cx)))
        .child(part("cf-h-min-steps", "Smallest window, through two SSH hosts", smallest("cf-window-steps", tunnel("cf-min-steps", cx), cx)))
        .test_support()
        .into_any_element()
}
