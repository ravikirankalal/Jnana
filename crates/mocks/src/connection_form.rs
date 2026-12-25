//! Board `connection-form`: the first page of New connection and Edit
//! connection, one form for both, with every detail of the connection in sight
//! and nothing to scroll, down to the smallest window (880 x 560).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Ink for values, muted ink for labels' quiet words and
//!   placeholders, the accent for the one primary button and for what Edit
//!   changed, danger for a failed try.
//! - Type: 12 px medium labels, 13 px values, the connection string in the
//!   code face.
//! - Layout: two label columns, so every control starts on one of two edges
//!   (all but Oracle's Service / SID / TNS, which needs its label's room too);
//!   one row height (a control's) and one gap; host beside port, user beside
//!   password; the other pages keep their list at the left, one line each
//!   saying what is set there; a place of one height under the form for the
//!   result of Test or an error, so nothing moves.
//! - One idea: the Address line. The connection spelled out whole at the top,
//!   where a string is pasted and where the changed part is lit, as the mark
//!   lights the part a query found. Everything under it is quiet.
//!
//! Checked against the defaults it could fall into: labels above each field
//! (eight rows of them do not fit the smallest window), cards around groups
//! (they add height and say nothing), a help line under each field (that is
//! today's page), a single sheet with the other pages as rows below (with
//! five more rows it does not fit the smallest window).
//!
//! The text boxes and swatches are flat stand-ins for the kit's inputs, which
//! need state a board has none of.
//!
//! Not here: the components (`jnana_ui::system`), the live dialog
//! (`jnana_connections::dialog`), the other pages and the Start step.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_db::EngineMark;
use jnana_ui::system::{AddressLine, Band, Caption, ErrorNote, FormField, IconButton, ListRow, SectionHeader, SegmentedChoice, StatusDot, Tone};
use jnana_ui::{AppIcon, engine_icon};

use crate::{Board, EntryPoint};

/// The dialog: as wide as the smallest window allows (848 of 880 px).
const WIDE: f32 = 848. / 15.;
/// The body between header and footer: the same for every state.
const BODY: f32 = 28.;
/// The other pages' list, and the form's second column.
const NAV: f32 = 12.;
const SIDE: f32 = 14.;

pub const CONNECTION_FORM: Board = Board {
    id: "connection-form",
    phase: "34",
    title: "New connection and Edit connection: the first page",
    note: "One page for both dialogs. Every detail at once, no scrolling, in the smallest window too; the other pages say in one line what they hold.",
    entry_points: &[
        EntryPoint { place: "⌘N: the palette at Connections, then ⌘N again or its \"+ New connection…\"", opens: "New connection, on this page", new: false },
        EntryPoint { place: "macOS menu File, \"New Connection…\"; the switcher's \"New connection…\"; ⌘K; a tab's \"New connection\"", opens: "the same, by way of the palette", new: false },
        EntryPoint { place: "start view: New connection, an engine tile, a pasted string", opens: "this page, the engine chosen or the string read (no Start step first)", new: false },
        EntryPoint { place: "Connections panel +, a group's \"New connection in …\"", opens: "this page, Group filled for a group", new: false },
        EntryPoint { place: "footer of New: \"Find on this computer…\"", opens: "the local scan, whose pick fills this page (today on the Start step)", new: true },
        EntryPoint { place: "Edit connection… (panel row menu, start view's Edit…, palette ⌘↵, switcher's \"Edit {name}…\", found connections)", opens: "Edit connection, on this page", new: false },
        EntryPoint { place: "Connections panel's failure card, \"Edit connection…\" after a refused password", opens: "this page, the password focused", new: false },
        EntryPoint { place: "\"Enter password…\" (start view, palette, panel, status bar)", opens: "the small password prompt, not this dialog (unchanged)", new: false },
        EntryPoint { place: "\"Edit SSH…\", \"Edit TLS…\" on an error; \"Change the limit in Edit connection…\"", opens: "Edit on that page, not this one (unchanged)", new: false },
        EntryPoint { place: "Duplicate…", opens: "this page as a copy", new: false },
    ],
    size: (1760., 2960.),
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
enum Look {
    Typed,
    Placeholder,
    /// Read from elsewhere (a TNS alias), not typed here.
    Fixed,
    /// The last try says this value is wrong.
    Wrong,
}

type Val = (&'static str, Look);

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
    name: Val,
    group: Val,
    /// 0 none, then blue, green, amber, red.
    colour: usize,
    /// None, Local, Development, Staging, Production.
    environment: usize,
    host: Val,
    /// The host was changed from this.
    host_was: &'static str,
    port: Val,
    /// Oracle: Service name, SID, TNS alias.
    by: usize,
    database: Val,
    user: Val,
    password: Val,
    read_only: bool,
}

const EMPTY: Form = Form {
    db: Db::Postgres,
    edit: false,
    name: ("localhost", Look::Placeholder),
    group: ("No group", Look::Placeholder),
    colour: 0,
    environment: 0,
    host: ("localhost", Look::Placeholder),
    host_was: "",
    port: ("5432", Look::Placeholder),
    by: 0,
    database: ("Leave empty to choose after connecting", Look::Placeholder),
    user: ("postgres", Look::Placeholder),
    password: ("", Look::Typed),
    read_only: false,
};

fn key(p: &str, part: &str) -> SharedString {
    format!("{p}-{part}").into()
}

/// A text box.
fn input(id: SharedString, value: Val, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (text, look) = value;
    let ink = match look {
        Look::Typed | Look::Wrong => theme.foreground,
        Look::Placeholder | Look::Fixed => theme.muted_foreground,
    };
    let edge = if look == Look::Wrong { Tone::Danger.fg(cx) } else { theme.input };
    let fill = if look == Look::Fixed { theme.muted } else { theme.transparent };
    h_flex()
        .w_full()
        .min_w_0()
        .h(rems(2.))
        .px(rems(0.6))
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(edge)
        .bg(fill)
        .child(Label::new(text).id(id).min_w_0().truncate().text_sm().text_color(ink))
        .into_any_element()
}

/// A box that opens a list (the group, a TNS alias).
fn select(id: SharedString, value: Val, cx: &App) -> AnyElement {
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
        .child(div().flex_1().min_w_0().child(Label::new(value.0).id(id).truncate().text_sm().text_color(ink)))
        .child(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground))
        .into_any_element()
}

fn swatches(chosen: usize, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let fills = [None, Some(theme.primary), Some(theme.success), Some(theme.warning), Some(theme.danger)];
    h_flex()
        .gap(rems(0.5))
        .items_center()
        .children(fills.into_iter().enumerate().map(|(ix, fill)| {
            let on = ix == chosen;
            let dot = div().flex_none().size(rems(1.1)).rounded_full();
            let dot = match fill {
                Some(color) => dot.bg(color),
                None => dot.border_1().border_dashed().border_color(theme.muted_foreground),
            };
            if on { dot.border_2().border_color(theme.foreground) } else { dot }
        }))
        .into_any_element()
}

/// A row of two fields: the first takes what is left, the second the side
/// column (empty when this engine has nothing there).
fn pair(main: impl IntoElement, side: Option<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(rems(0.75))
        .child(div().flex_1().min_w_0().child(main))
        .child(div().flex_none().w(rems(SIDE)).children(side))
        .into_any_element()
}

fn mark(db: Db) -> (EngineMark, &'static str) {
    match db {
        Db::Postgres => (EngineMark::Postgres, "PostgreSQL 17.2"),
        Db::MariaDb => (EngineMark::MariaDb, "MariaDB 11.4"),
        Db::Oracle => (EngineMark::Oracle, "Oracle 23ai"),
    }
}

/// The engine: chosen in New, fixed once saved.
fn engine(p: &str, f: Form, cx: &App) -> FormField {
    let field = FormField::new("Engine").beside();
    if f.edit {
        let (brand, words) = mark(f.db);
        return field.child(h_flex().gap_2().items_center().child(engine_icon(brand, cx).small()).child(Label::new(words).id(key(p, "engine-words")).text_sm()));
    }
    let chosen = match f.db {
        Db::Postgres => 0,
        Db::MariaDb => 1,
        Db::Oracle => 2,
    };
    field.child(SegmentedChoice::new(key(p, "engine"), chosen, |_, _, _| {}).option("PostgreSQL").option("MySQL/MariaDB").option("Oracle").fill())
}

fn name_row(p: &str, f: Form, cx: &App) -> AnyElement {
    pair(
        FormField::new("Name").beside().child(input(key(p, "name"), f.name, cx)),
        Some(FormField::new("Group").second().child(select(key(p, "group"), f.group, cx)).into_any_element()),
    )
}

fn environment(p: &str, f: Form) -> FormField {
    FormField::new("Environment").beside().child(
        SegmentedChoice::new(key(p, "environment"), f.environment, |_, _, _| {})
            .option("None")
            .option("Local")
            .option("Development")
            .option("Staging")
            .option("Production")
            .fill(),
    )
}

fn host_row(p: &str, f: Form, cx: &App) -> AnyElement {
    pair(
        FormField::new("Host").beside().was(f.host_was).child(input(key(p, "host"), f.host, cx)),
        Some(FormField::new("Port").second().child(input(key(p, "port"), f.port, cx)).into_any_element()),
    )
}

/// Database; on Oracle the service name, SID or TNS alias, with the choice
/// of which beside it, across the whole side column: with a label of its own
/// ("By") the three options do not fit.
fn database_row(p: &str, f: Form, cx: &App) -> AnyElement {
    if f.db != Db::Oracle {
        return pair(FormField::new("Database").beside().child(input(key(p, "database"), f.database, cx)), None);
    }
    let field = match f.by {
        0 => FormField::new("Service name").beside().child(input(key(p, "database"), f.database, cx)),
        1 => FormField::new("SID").beside().child(input(key(p, "database"), f.database, cx)),
        _ => FormField::new("TNS alias").beside().child(select(key(p, "database"), f.database, cx)),
    };
    let by = SegmentedChoice::new(key(p, "by"), f.by, |_, _, _| {}).option("Service").option("SID").option("TNS").fill();
    pair(field, Some(v_flex().min_h(rems(2.)).justify_center().child(by).into_any_element()))
}

fn user_row(p: &str, f: Form, cx: &App) -> AnyElement {
    pair(
        FormField::new("User").beside().child(input(key(p, "user"), f.user, cx)),
        Some(FormField::new("Password").second().child(input(key(p, "password"), f.password, cx)).into_any_element()),
    )
}

/// Where the password is kept, read-only, and on Oracle SYSDBA.
fn keep_row(p: &str, f: Form) -> AnyElement {
    let switches = h_flex()
        .gap_2()
        .items_center()
        .child(Switch::new(key(p, "read-only")).checked(f.read_only).accessibility_label("Read-only"))
        .children((f.db == Db::Oracle).then(|| Checkbox::new(key(p, "sysdba")).label("SYSDBA").checked(false)));
    pair(
        FormField::new("Keep password")
            .beside()
            .child(SegmentedChoice::new(key(p, "keep"), 0, |_, _, _| {}).option("Keychain").option("Ask each time")),
        Some(FormField::new("Read-only").second().child(switches).into_any_element()),
    )
}

/// What stands under the form, in a place of one height.
fn slot(content: AnyElement) -> AnyElement {
    div().w_full().h(rems(5.5)).flex_none().overflow_hidden().pl(rems(6.25 + 8. / 15.)).child(content).into_any_element()
}

fn nothing() -> AnyElement {
    div().into_any_element()
}

fn said(p: &str, words: &'static str) -> AnyElement {
    Caption::new(key(p, "said"), words).into_any_element()
}

fn connected(p: &str, words: &'static str, then: &'static str) -> AnyElement {
    v_flex()
        .gap_1()
        .child(h_flex().gap_2().items_center().child(StatusDot::new(Tone::Success)).child(Label::new(words).id(key(p, "ok")).text_sm()))
        .child(Caption::new(key(p, "ok-then"), then))
        .into_any_element()
}

/// What each page holds, in the list at the left.
struct Pages {
    connection: &'static str,
    safety: &'static str,
    ssh: &'static str,
    tls: &'static str,
    session: (&'static str, &'static str),
    connections: &'static str,
    /// The Connection page has an unsaved change.
    changed: bool,
    /// The last try failed on this page.
    wrong: bool,
}

const UNTOUCHED: Pages = Pages {
    connection: "postgres@localhost:5432",
    safety: "Defaults",
    ssh: "Off",
    tls: "Preferred",
    session: ("PostgreSQL session", "Default"),
    connections: "Up to 4 for queries",
    changed: false,
    wrong: false,
};

fn list(p: &str, pages: Pages, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let row = |id: &str, title: &'static str, words: &'static str| ListRow::new(key(p, id), title).summary(Tone::Muted, words);
    let first = if pages.wrong {
        ListRow::new(key(p, "page-connection"), "Connection").summary(Tone::Danger, pages.connection).selected(true)
    } else {
        row("page-connection", "Connection", pages.connection).selected(true)
    };
    let first = if pages.changed { first.trailing(StatusDot::accent().label("Changed").id(key(p, "page-changed"))) } else { first };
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
        .child(row("page-safety", "Safety", pages.safety))
        .child(row("page-ssh", "SSH tunnel", pages.ssh))
        .child(row("page-tls", "TLS", pages.tls))
        .child(row("page-session", pages.session.0, pages.session.1))
        .child(row("page-connections", "Connections", pages.connections))
        .into_any_element()
}

enum Foot {
    /// New: whether "Save without connecting" is offered (unreachable).
    New(bool),
    /// Edit: whether the connection is open, what saving does, the button.
    Edit(bool, &'static str, &'static str),
}

fn header(p: &str, foot: &Foot, cx: &App) -> AnyElement {
    let title = if matches!(foot, Foot::New(_)) { "New connection" } else { "Edit connection" };
    let mut band = Band::header(key(p, "header")).child(Label::new(title).id(key(p, "title")).font_weight(FontWeight::SEMIBOLD));
    if let Foot::Edit(open, _, _) = foot {
        let dot = if *open { StatusDot::new(Tone::Success) } else { StatusDot::new(Tone::Muted).ring() };
        let words = if *open { "Open" } else { "Not open" };
        band = band.child(h_flex().gap_1p5().items_center().child(dot).child(Label::new(words).id(key(p, "open")).text_xs().text_color(cx.theme().muted_foreground)));
    }
    band.child(div().flex_1())
        .child(IconButton::in_header(key(p, "more"), AppIcon::More, "More"))
        .child(IconButton::new(key(p, "close"), AppIcon::Close, "Close"))
        .into_any_element()
}

fn footer(p: &str, foot: &Foot, cx: &App) -> AnyElement {
    let cancel = Button::new(key(p, "cancel")).outline().label("Cancel");
    let test = Button::new(key(p, "test")).outline().label("Test");
    let band = Band::footer(key(p, "footer"));
    match foot {
        Foot::New(offer_save) => {
            let mut band = band.child(Button::new(key(p, "find")).ghost().label("Find on this computer…"));
            if *offer_save {
                band = band.child(Button::new(key(p, "save-anyway")).ghost().label("Save without connecting"));
            }
            band.child(div().flex_1()).child(cancel).child(test).child(Button::new(key(p, "connect")).primary().label("Connect"))
        }
        Foot::Edit(_, does, label) => band
            .child(div().flex_1().min_w_0().child(Label::new(*does).id(key(p, "does")).truncate().text_xs().text_color(cx.theme().muted_foreground)))
            .child(cancel)
            .child(test)
            .child(Button::new(key(p, "save")).primary().label(*label)),
    }
    .into_any_element()
}

/// The dialog's surface around `body`.
fn surface(p: &str, head: AnyElement, body: AnyElement, foot: AnyElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(SharedString::from(p.to_string()))
        .flex_none()
        .w(rems(WIDE))
        .overflow_hidden()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_sm()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .child(head)
        .child(body)
        .child(foot)
        .into_any_element()
}

/// The form's rows, under the Address line.
fn rows(p: &str, f: Form, address: AddressLine, under: AnyElement, cx: &App) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .px(rems(1.))
        .py(rems(0.75))
        .gap(rems(8. / 15.))
        .child(FormField::new("Address").beside().child(address))
        .child(pair(engine(p, f, cx), Some(FormField::new("Colour").second().child(swatches(f.colour, cx)).into_any_element())))
        .child(name_row(p, f, cx))
        .child(environment(p, f))
        .child(host_row(p, f, cx))
        .child(database_row(p, f, cx))
        .child(user_row(p, f, cx))
        .child(keep_row(p, f))
        .child(slot(under))
        .into_any_element()
}

fn dialog(p: &'static str, f: Form, address: AddressLine, pages: Pages, under: AnyElement, foot: Foot, cx: &App) -> AnyElement {
    let body = h_flex().w_full().h(rems(BODY)).items_start().child(list(p, pages, cx)).child(rows(p, f, address, under, cx));
    surface(p, header(p, &foot, cx), body.into_any_element(), footer(p, &foot, cx), cx)
}

fn address(p: &str) -> AddressLine {
    AddressLine::new(key(p, "address")).on_copy(|_, _, _| {})
}

fn new_empty(cx: &App) -> AnyElement {
    let p = "cf-new";
    dialog(p, EMPTY, address(p).placeholder("Paste a connection string, or fill in the fields below"), UNTOUCHED, nothing(), Foot::New(false), cx)
}

const FILLED: Form = Form {
    name: ("Shop", Look::Typed),
    group: ("Store", Look::Typed),
    colour: 1,
    environment: 3,
    host: ("db.example.com", Look::Typed),
    port: ("5432", Look::Typed),
    database: ("shop", Look::Typed),
    user: ("app", Look::Typed),
    password: ("••••••••", Look::Typed),
    ..EMPTY
};

const FILLED_PAGES: Pages = Pages { connection: "app@db.example.com:5432/shop", ..UNTOUCHED };

fn new_tested(cx: &App) -> AnyElement {
    let p = "cf-test";
    dialog(
        p,
        FILLED,
        address(p).part("postgres://app:••••@db.example.com:5432/shop"),
        FILLED_PAGES,
        connected(p, "Connected · PostgreSQL 17.2 · 14 ms", "A test only: nothing is saved until you choose Connect."),
        Foot::New(false),
        cx,
    )
}

const EDITED: Form = Form { edit: true, environment: 4, colour: 4, host_was: "db-1.example.com", read_only: true, ..FILLED };

const EDITED_PAGES: Pages = Pages {
    connection: "app@db.example.com:5432/shop",
    safety: "Read-only · Manual reconnect",
    ssh: "Via bastion.example.com",
    tls: "Required · verify full",
    session: ("PostgreSQL session", "Opens in sales"),
    connections: "Up to 8 for queries",
    changed: true,
    wrong: false,
};

/// Edit, with one value changed; `p` keeps the ids of each place it is drawn
/// apart.
fn edit(p: &'static str, cx: &App) -> AnyElement {
    dialog(
        p,
        EDITED,
        address(p).part("postgres://app:••••@").changed("db.example.com").part(":5432/shop?sslmode=verify-full"),
        EDITED_PAGES,
        said(p, "Production: commits always wait for your OK. Host was db-1.example.com."),
        Foot::Edit(true, "Shop reconnects; an open transaction is rolled back.", "Save and reconnect"),
        cx,
    )
}

const ORACLE: Form = Form {
    db: Db::Oracle,
    name: ("Shop ledger", Look::Typed),
    environment: 2,
    host: ("oracle.example.com", Look::Typed),
    port: ("1521", Look::Typed),
    database: ("shoppdb.example.com", Look::Typed),
    read_only: true,
    ..FILLED
};

fn oracle(cx: &App) -> AnyElement {
    let p = "cf-ora";
    let pages = Pages {
        connection: "app@oracle.example.com:1521/…",
        safety: "Read-only, checked by Jnana",
        session: ("Oracle session", "No wallet · NLS default"),
        ..UNTOUCHED
    };
    dialog(p, ORACLE, address(p).part("oracle://app:••••@oracle.example.com:1521/shoppdb.example.com"), pages, nothing(), Foot::New(false), cx)
}

/// Oracle by a TNS alias: the rows that differ. Host and port are the
/// alias's, shown where they always stand.
fn oracle_tns(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let p = "cf-tns";
    let f = Form {
        by: 2,
        host: ("oracle.example.com", Look::Fixed),
        port: ("1521", Look::Fixed),
        database: ("SHOPPROD · shoppdb.example.com", Look::Typed),
        ..ORACLE
    };
    v_flex()
        .id(p)
        .flex_none()
        .w(rems(WIDE - NAV))
        .px(rems(1.))
        .py(rems(0.75))
        .gap(rems(8. / 15.))
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_sm()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .child(FormField::new("Address").beside().child(address(p).part("oracle://app:••••@SHOPPROD")))
        .child(host_row(p, f, cx))
        .child(database_row(p, f, cx))
        .child(user_row(p, f, cx))
        .child(keep_row(p, f))
        .into_any_element()
}

fn maria(cx: &App) -> AnyElement {
    let p = "cf-my";
    let f = Form {
        db: Db::MariaDb,
        edit: true,
        name: ("Shop reports", Look::Typed),
        colour: 2,
        environment: 2,
        host: ("mariadb.example.com", Look::Typed),
        port: ("3306", Look::Typed),
        user: ("reports", Look::Typed),
        ..FILLED
    };
    let pages = Pages { connection: "reports@mariadb.example.com:3306/shop", session: ("MySQL session", "utf8mb4"), ..UNTOUCHED };
    dialog(
        p,
        f,
        address(p).part("mysql://reports:••••@mariadb.example.com:3306/shop"),
        pages,
        nothing(),
        Foot::Edit(false, "Not open, so changes apply the next time you connect.", "Save"),
        cx,
    )
}

fn refused(cx: &App) -> AnyElement {
    let p = "cf-refused";
    let f = Form { password: ("••••••••", Look::Wrong), ..FILLED };
    let pages = Pages { connection: "Password refused", wrong: true, ..UNTOUCHED };
    let error = ErrorNote::new(key(p, "password"), "The server refused the password for app.")
        .body("Check the password, or the user name, then choose Connect again. Your details are kept.")
        .clamped()
        .quiet_action("Copy details", |_, _, _| {});
    dialog(p, f, address(p).part("postgres://app:••••@db.example.com:5432/shop"), pages, error.into_any_element(), Foot::New(false), cx)
}

fn unreachable(cx: &App) -> AnyElement {
    let p = "cf-away";
    let f = Form { host: ("reporting-db.eu-central.example.com", Look::Wrong), port: ("6543", Look::Wrong), ..FILLED };
    let pages = Pages { connection: "Can’t reach the server", wrong: true, ..UNTOUCHED };
    let error = ErrorNote::new(key(p, "host"), "Can’t reach reporting-db.eu-central.example.com:6543.")
        .body("Nothing answers on port 6543; PostgreSQL answers on port 5432. Are you on the VPN, and is the server running? Your details are kept, and you can save them without connecting.")
        .clamped()
        .fix("Use port 5432 and retry", |_, _, _| {})
        .quiet_action("Copy details", |_, _, _| {});
    dialog(p, f, address(p).part("postgres://app:••••@reporting-db.eu-central.example.com:6543/shop"), pages, error.into_any_element(), Foot::New(true), cx)
}

/// The smallest window Jnana allows, with the dialog over it.
fn smallest(cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id("cf-window")
        .flex_none()
        .w(rems(880. / 15.))
        .h(rems(560. / 15.))
        .overflow_hidden()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(v_flex().size_full().items_center().pt(rems(16. / 15.)).bg(theme.overlay).child(edit("cf-min", cx)))
        .into_any_element()
}

/// One headed state.
fn part(id: &'static str, title: &'static str, body: AnyElement) -> AnyElement {
    v_flex().flex_none().gap_1().child(SectionHeader::new(id, title).large()).child(body).into_any_element()
}

fn line(parts: Vec<AnyElement>) -> AnyElement {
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
        .child(line(vec![part("cf-h-new", "New", new_empty(cx)), part("cf-h-test", "Tested", new_tested(cx))]))
        .child(line(vec![part("cf-h-edit", "Edit", edit("cf-edit", cx)), part("cf-h-my", "MariaDB", maria(cx))]))
        .child(line(vec![part("cf-h-ora", "Oracle, service name", oracle(cx)), part("cf-h-tns", "Oracle, TNS alias", oracle_tns(cx))]))
        .child(line(vec![part("cf-h-refused", "Password refused", refused(cx)), part("cf-h-away", "Can’t reach the host", unreachable(cx))]))
        .child(part("cf-h-min", "Smallest window, 880 × 560", smallest(cx)))
        .test_support()
        .into_any_element()
}
