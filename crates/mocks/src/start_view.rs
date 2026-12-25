//! Board `start-view`: the first page, shown beside the Connections panel
//! when Jnana starts for the first time, whenever no connection is open, and
//! over open tabs when "New connection…" is picked in the palette.
//! It has one job: get to a database with one click.
//!
//! Jnana signs in by itself only to databases on this computer, so a remote
//! connection that was just found says nothing about signing in: its row has
//! Connect. A remote row says so only after the user asked for it. Beside
//! this page the panel leaves out when Jnana last looked.
//!
//! Why it is worth having beside the panel: the panel keeps connections, in
//! the user's own groups and order, and says a name. This page is where one
//! starts: ranked by what is wanted next, and each row says where the
//! connection goes, when it was last used and, if it can't connect, why and
//! what to do.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Ink for names, muted for the second lines and for every
//!   Connect that isn't the lit one, warning and danger only on a line that
//!   says what is wrong. The accent fills one button on the page.
//! - Type: 19 px semibold for the page's name, 13 px names, 11 px second lines,
//!   all in the interface face; an address here is read, not copied.
//! - Layout: one column of 660 px in the middle of the pane, its content left
//!   aligned. The find field's icon and words stand on the rows' mark and name
//!   lines, so the field reads as the head of the list. No box round the list
//!   and no rules between rows.
//! - One idea: the page is the mark, a found row. One row is lit, and the one
//!   filled button stands at its end. A row never opens or changes its height.
//!
//! Order is by importance: what was found just now, what was used last, what
//! answers, then what needs something first. While a scan runs new rows land
//! under the last one, so nothing moves under the pointer. Where another
//! guideline breaks the order: the scan's line stands under the title although
//! it matters least once the scan is over. It is the one thing to watch on the
//! first start, and moving it afterwards would shift every row.
//!
//! The text boxes and the window's frame are flat stand-ins: the kit's inputs
//! need state, and the frame is the shell's.
//!
//! Not here: the components (`jnana_ui::system`), the live page
//! (`jnana_connections::StartView`), the live panel (`jnana_explorer`), and
//! the dialogs the buttons open.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, deferred, div, rems};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{BottomLine, Caption, GroupRow, IconButton, ListRow, MarkColumn, MenuRow, ScanStrip, SectionHeader, StatusDot, Tag, Tone, divider};
use jnana_ui::{AppIcon, engine_icon, environment_color};

use crate::{Board, EntryPoint};

/// The page's column.
const COLUMN: f32 = 44.;
/// The Connections panel, as wide as it is until the user drags it.
const PANEL: f32 = 16.5;
/// A button, and the place of ⋯ at a row's end: 24 px.
const TARGET: f32 = 1.6;
/// The app's window, and the smallest it can be.
const WINDOW: f32 = 1440.;
const SMALLEST: f32 = 880.;

pub const START_VIEW: Board = Board {
    id: "start-view",
    phase: "34",
    title: "The first page: connect to a database",
    note: "One row is lit, and its button is the only filled one. Rows never open; what is wrong stands in a row's second line, with the one fix as its button.",
    entry_points: &[
        EntryPoint { place: "the first start", opens: "this page, scanning by itself", new: false },
        EntryPoint { place: "a later start with no connection open", opens: "this page, the last used first", new: false },
        EntryPoint { place: "closing the last connection", opens: "this page", new: false },
        EntryPoint { place: "New connection… picked in the palette (↵ or a click on that row)", opens: "this page over the tabs, none lit; a connection's own row still connects", new: true },
        EntryPoint { place: "Esc or ⌘W on it, over open tabs", opens: "nothing: back to the tab, focus and panels as before", new: true },
        EntryPoint { place: "Go to tab on an open connection's row", opens: "its tab", new: true },
        EntryPoint { place: "Connect, a double click, or Enter on the lit row", opens: "the connection's tab", new: false },
        EntryPoint { place: "Enter password…", opens: "the password prompt, which then connects", new: false },
        EntryPoint { place: "Check again", opens: "nothing: asks every saved server once whether it answers", new: false },
        EntryPoint { place: "a row's ⋯ or right click: Edit…, Duplicate…; Edit… on a refused password", opens: "the connection form", new: true },
        EntryPoint { place: "the same menu: Copy connection string, Move to group…, Delete…", opens: "copies it; the group dialog; the question before deleting", new: true },
        EntryPoint { place: "New connection… (⌘N, then ⌘N again)", opens: "the connection form, empty", new: false },
        EntryPoint { place: "a connection string pasted in the field", opens: "the connection form filled from it, or the saved connection's row", new: false },
        EntryPoint { place: "Scan again, Stop", opens: "nothing: starts or ends the scan", new: false },
        EntryPoint { place: "Where Jnana looks…", opens: "every place it reads, with its switches", new: false },
        EntryPoint { place: "Compare… on a connection saved twice", opens: "the sheet that compares the two", new: false },
        EntryPoint { place: "Find DBeaver… (only when its connections couldn't be read)", opens: "the import from DBeaver", new: false },
    ],
    size: (1470., 4040.),
    root: "start-view",
    render,
};

fn key(p: &str, part: &str) -> SharedString {
    format!("{p}-{part}").into()
}

/// Whether a connection can be opened, and if not, what is missing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Fine,
    /// Just found: its one sign-in try is running.
    SigningIn,
    Away,
    NoPassword,
    Refused,
}

impl State {
    /// The one thing to do with the row.
    fn action(self) -> Option<&'static str> {
        match self {
            State::Fine => Some("Connect"),
            State::SigningIn => None,
            State::Away => Some("Check again"),
            State::NoPassword => Some("Enter password…"),
            State::Refused => Some("Edit…"),
        }
    }

    fn tone(self) -> Tone {
        match self {
            State::Fine | State::SigningIn => Tone::Muted,
            State::Away | State::NoPassword => Tone::Warning,
            State::Refused => Tone::Danger,
        }
    }
}

/// One connection, as the page and the panel show it.
#[derive(Clone, Copy)]
struct Conn {
    id: &'static str,
    mark: EngineMark,
    name: &'static str,
    /// Said only when it is Production or Staging, as in the panel.
    env: Option<Environment>,
    /// The second line: where it goes and when it was used, or what is wrong.
    line: &'static str,
    state: State,
    /// Found just now, among older ones.
    new: bool,
    /// The same database is saved under another name too.
    twin: bool,
}

const fn conn(id: &'static str, mark: EngineMark, name: &'static str, line: &'static str) -> Conn {
    Conn { id, mark, name, env: None, line, state: State::Fine, new: false, twin: false }
}

/// The first scan, under way.
const ARRIVING: [Conn; 3] = [
    conn("shop", EngineMark::Postgres, "Shop", "localhost/shop"),
    conn("warehouse", EngineMark::MariaDb, "Warehouse", "localhost/warehouse"),
    Conn { state: State::SigningIn, ..conn("ledger", EngineMark::Oracle, "Ledger", "localhost/FREEPDB1") },
];

/// The first scan, done.
const FOUND: [Conn; 6] = [
    conn("shop", EngineMark::Postgres, "Shop", "localhost/shop"),
    conn("warehouse", EngineMark::MariaDb, "Warehouse", "localhost/warehouse"),
    conn("ledger", EngineMark::Oracle, "Ledger", "localhost/FREEPDB1"),
    Conn { env: Some(Environment::Production), ..conn("reports", EngineMark::Postgres, "Reports", "db.example.com/reports") },
    conn("analytics", EngineMark::MySql, "Analytics", "analytics.example.com/events"),
    // Remote: found, never signed in to by itself.
    conn("billing", EngineMark::Postgres, "Billing", "billing.example.com/billing"),
];

/// A later start.
const KEPT: [Conn; 8] = [
    Conn { env: Some(Environment::Production), ..conn("shop", EngineMark::Postgres, "Shop", "db.example.com/shop, used 25 min ago") },
    conn("warehouse", EngineMark::MariaDb, "Warehouse", "localhost/warehouse, used yesterday"),
    conn("analytics", EngineMark::MySql, "Analytics", "analytics.example.com/events"),
    conn("archive", EngineMark::MariaDb, "Archive", "archive.example.com/orders"),
    Conn { env: Some(Environment::Staging), ..conn("billing", EngineMark::Oracle, "Billing", "billing.example.com/BILLPDB") },
    conn("catalog", EngineMark::Postgres, "Catalog", "localhost:5433/catalog"),
    conn("ledger", EngineMark::Oracle, "Ledger", "localhost/FREEPDB1"),
    Conn { env: Some(Environment::Production), ..conn("reports", EngineMark::Postgres, "Reports", "db.example.com/reports over SSH") },
];

/// Things to fix, last; one just found, first.
const TROUBLED: [Conn; 7] = [
    Conn { new: true, ..conn("analytics", EngineMark::MySql, "Analytics", "analytics.example.com/events") },
    Conn { twin: true, env: Some(Environment::Production), ..conn("shop", EngineMark::Postgres, "Shop", "db.example.com/shop, used 10 min ago") },
    Conn { twin: true, ..conn("copy", EngineMark::Postgres, "Shop copy", "db.example.com/shop, used 6 days ago") },
    conn("warehouse", EngineMark::MariaDb, "Warehouse", "localhost/warehouse, used yesterday"),
    Conn { state: State::Away, ..conn("ledger", EngineMark::Oracle, "Ledger", "Nothing answers on localhost:1521. The server is probably stopped.") },
    Conn { state: State::NoPassword, ..conn("reports", EngineMark::Postgres, "Reports", "db.example.com needs a password") },
    Conn { state: State::Refused, env: Some(Environment::Staging), ..conn("billing", EngineMark::Oracle, "Billing", "billing.example.com refused the password") },
];

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn env_word(env: Environment, cx: &App) -> AnyElement {
    div().flex_none().text_xs().text_color(environment_color(env, cx.theme())).child(env.label()).into_any_element()
}

/// A quiet button beside the words it belongs to.
fn small(id: SharedString, label: &'static str) -> Button {
    Button::new(id).ghost().xsmall().h(rems(TARGET)).label(label)
}

/// The lit row's menu, over the rows under it.
fn menu(p: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let list = v_flex()
        .id(key(p, "menu"))
        .absolute()
        // Under ⋯: half a row, half a button and 4 px.
        .top(rems(42. / 15.))
        .right(rems(0.5))
        .w(rems(13.5))
        .p_1()
        .gap_px()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .shadow_md()
        .child(MenuRow::new(key(p, "edit"), "Edit…"))
        .child(MenuRow::new(key(p, "copy-string"), "Copy connection string"))
        .child(MenuRow::new(key(p, "duplicate"), "Duplicate…"))
        .child(MenuRow::new(key(p, "move"), "Move to group…"))
        .child(div().w_full().py_0p5().child(divider("")))
        .child(MenuRow::new(key(p, "delete"), "Delete…").danger());
    deferred(list).into_any_element()
}

/// One connection: its mark, name and second line, then its one button. The
/// lit row's button is filled, and ⋯ stands after it; every other row keeps
/// that place empty, so the buttons end on one line.
fn row(p: &str, c: &Conn, lit: bool, open_menu: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let id = key(p, c.id);
    let mut line = ListRow::new(id.clone(), c.name).selected(lit).leading(MarkColumn::new(engine_icon(c.mark, cx).small())).summary(c.state.tone(), c.line);
    if let Some(env) = c.env {
        line = line.after_title(env_word(env, cx));
    }
    if c.new {
        line = line.trailing(Tag::new("New").tone(Tone::Info));
    }
    line = match c.state.action() {
        Some(label) => {
            let button = Button::new(key(&id, "go")).small().h(rems(TARGET)).label(label).accessibility_label(format!("{}: {label}", c.name));
            line.trailing(match (lit, c.state) {
                (true, _) => button.primary(),
                // Connect is on nearly every row: said quietly until lit.
                (false, State::Fine) => button.ghost().text_color(theme.muted_foreground),
                (false, _) => button.ghost(),
            })
        }
        None => line.trailing(div().px_2().child(Caption::new(key(&id, "trying"), "Signing in…"))),
    };
    let more = lit.then(|| IconButton::in_bar_end(key(&id, "more"), AppIcon::More, "More").pressed(open_menu).expanded(open_menu));
    line = line.trailing(div().flex_none().w(rems(TARGET)).children(more));
    div().relative().w_full().child(line).children(open_menu.then(|| menu(p, cx))).into_any_element()
}

/// The field. Its icon stands on the rows' mark line and its words on their
/// name line, whichever border it has.
fn field(p: &str, finds: bool, focused: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let words = if finds { "Find a connection, or paste a connection string" } else { "Paste a connection string, such as postgres://user@host/db" };
    let icon = finds.then(|| MarkColumn::new(Icon::new(AppIcon::Search).small().text_color(theme.muted_foreground)));
    let edge = if focused { 2. } else { 1. };
    let bare = h_flex()
        .flex_1()
        .min_w_0()
        .h(rems(2.))
        .px(rems((7.5 - edge) / 15.))
        .gap_1p5()
        .items_center()
        .rounded(theme.radius)
        .border_color(if focused { theme.ring } else { theme.input });
    let bare = if focused { bare.border_2() } else { bare.border_1() };
    bare.children(icon).child(Label::new(words).id(key(p, "find")).min_w_0().truncate().text_sm().text_color(theme.muted_foreground)).into_any_element()
}

/// The line under the page's name: the scan while it runs, else when it ran.
#[derive(Clone, Copy)]
enum Scan {
    Running,
    Done(&'static str),
}

fn scan_line(p: &str, scan: Scan) -> AnyElement {
    let line = h_flex().w_full().h(rems(TARGET)).items_center();
    match scan {
        Scan::Running => line
            .gap_2()
            .child(ScanStrip::new(key(p, "scan"), "Looking in DBeaver").count("6 of 17 places").progress(6. / 17.).compact())
            .child(small(key(p, "stop"), "Stop")),
        Scan::Done(words) => line
            .gap_1()
            .child(Caption::new(key(p, "looked"), words))
            .child(small(key(p, "again"), "Scan again"))
            .child(small(key(p, "where"), "Where Jnana looks…")),
    }
    .into_any_element()
}

/// The page's name, the scan's line and, on the first start only, what Jnana
/// does with what it reads: which sign-ins are tried.
fn head(p: &str, scan: Scan, first: bool) -> AnyElement {
    let promise = first.then(|| Caption::new(key(p, "promise"), "Jnana only reads these places, then signs in once to databases on this computer to see whether it can. It changes nothing."));
    v_flex()
        .w_full()
        .gap_1()
        .child(Label::new("Connect to a database").id(key(p, "title")).text_xl().line_height(rems(1.75)).font_weight(FontWeight::SEMIBOLD))
        .child(scan_line(p, scan))
        .children(promise)
        .into_any_element()
}

/// The pane beside the panel, its column in the middle.
fn page(parts: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .items_center()
        .px(rems(1.5))
        .pt(rems(2.5))
        .child(v_flex().w_full().max_w(rems(COLUMN)).gap(rems(1.)).children(parts))
        .into_any_element()
}

/// The field with the second way beside it, then the rows. `after` is one
/// quiet line under them.
fn connect(p: &str, conns: &[Conn], lit: usize, open_menu: bool, after: Option<AnyElement>, cx: &App) -> AnyElement {
    let find = h_flex()
        .w_full()
        .gap_2()
        .items_center()
        // With the menu open the keyboard is in the menu.
        .child(field(p, true, !open_menu, cx))
        .child(Button::new(key(p, "new")).outline().label("New connection…"));
    let rows = conns.iter().enumerate().map(|(ix, c)| row(p, c, ix == lit, open_menu && ix == lit, cx));
    v_flex().w_full().gap(rems(0.75)).child(find).child(v_flex().w_full().gap_px().children(rows)).children(after).into_any_element()
}

/// The same database under two names: said last, with the one thing to do.
fn saved_twice(p: &str) -> AnyElement {
    h_flex()
        .w_full()
        // On the rows' mark line.
        .pl(rems(0.5))
        .gap_1()
        .items_center()
        .child(Caption::new(key(p, "twice"), "Shop and Shop copy are the same database, saved twice."))
        .child(small(key(p, "compare"), "Compare…"))
        .into_any_element()
}

/// Nothing found: the two ways to say where the database is.
fn nothing(p: &str, cx: &App) -> AnyElement {
    let ways = h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .child(field(p, false, true, cx))
        .child(Button::new(key(p, "new")).primary().label("New connection…"));
    let dbeaver = h_flex()
        .gap_1()
        .items_center()
        .child(Caption::new(key(p, "dbeaver"), "Using DBeaver from another folder?"))
        .child(small(key(p, "find-dbeaver"), "Find DBeaver…"));
    v_flex()
        .w_full()
        .gap(rems(0.75))
        .child(Label::new("No databases found on this computer. Paste a connection string, or fill in the details yourself.").id(key(p, "none")).text_sm())
        .child(ways)
        .child(dbeaver)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// The window around it, as the app draws it
// ---------------------------------------------------------------------------

/// A line of the panel's list.
#[derive(Clone, Copy)]
enum Line {
    Group(&'static str, usize),
    NoGroup,
    /// A connection by its place in the state's list, and how far in it is.
    Conn(usize, u8),
}

/// What the panel's right edge says about a connection: a mark, its words in
/// the tooltip.
fn edge(id: &str, state: State, cx: &App) -> MarkColumn {
    let sign = |mark: &'static str| Label::new(mark).id(key(id, "mark")).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(state.tone().fg(cx));
    match state {
        State::Fine | State::SigningIn => MarkColumn::new(div()),
        State::Away => MarkColumn::new(StatusDot::new(Tone::Warning).label("Not answering").id(key(id, "away"))),
        State::NoPassword => MarkColumn::new(sign("!")),
        State::Refused => MarkColumn::new(sign("✕")),
    }
}

fn panel_row(p: &str, line: Line, conns: &[Conn], cx: &App) -> AnyElement {
    let (ix, depth) = match line {
        Line::Group(name, count) => return GroupRow::new(key(p, name), name).count(count).into_any_element(),
        Line::NoGroup => return SectionHeader::new(key(p, "loose"), "No group").into_any_element(),
        Line::Conn(ix, depth) => (ix, depth),
    };
    let c = &conns[ix];
    let id = key(p, &format!("panel-{}", c.id));
    let mut row = ListRow::new(id.clone(), c.name).depth(depth).leading(MarkColumn::new(engine_icon(c.mark, cx).small()));
    if let Some(env) = c.env {
        row = row.after_title(env_word(env, cx));
    }
    if c.twin {
        row = row.trailing(Label::new("⧉").id(key(&id, "twin")).text_sm().text_color(cx.theme().primary));
    }
    row.trailing(edge(&id, c.state, cx)).into_any_element()
}

/// The Connections panel under the connection header.
fn panel(p: &str, conns: &[Conn], lines: &[Line], meta: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let header = ListRow::new(key(p, "current"), "No connection")
        .leading(MarkColumn::new(Icon::new(AppIcon::Connections).small().text_color(theme.muted_foreground)))
        .trailing(MarkColumn::new(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground)));
    let bar = h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .items_center()
        .gap(rems(0.25))
        .pl(rems(1.))
        .pr(rems(0.7))
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.border)
        .child(div().flex_1().min_w_0().child(Label::new("Connections").id(key(p, "panel-name")).truncate().text_size(rems(14. / 15.)).font_weight(FontWeight::SEMIBOLD)))
        .child(IconButton::in_bar_end(key(p, "panel-filter"), AppIcon::Filter, "Filter"))
        .child(IconButton::in_bar_end(key(p, "panel-new"), AppIcon::Add, "New connection"))
        .child(IconButton::in_bar_end(key(p, "panel-group"), AppIcon::NewGroup, "New group"))
        .child(IconButton::in_bar_end(key(p, "panel-look"), AppIcon::Refresh, "Look for databases"));
    let list = v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .px(rems(0.5))
        .pb(rems(0.5))
        .child(SectionHeader::new(key(p, "all"), "All connections").meta(meta))
        .children(lines.iter().map(|line| panel_row(p, *line, conns, cx)));
    let foot = v_flex()
        .flex_none()
        .w_full()
        .px(rems(0.875))
        .py(rems(0.625))
        .border_t_1()
        .border_color(theme.border)
        .child(Label::new("Where Jnana looks…").id(key(p, "panel-where")).text_xs().text_color(theme.link));
    v_flex()
        .flex_none()
        .w(rems(PANEL))
        .h_full()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(div().flex_none().w_full().p(rems(0.5)).border_b_1().border_color(theme.border).child(header))
        .child(bar)
        .child(list)
        .child(foot)
        .into_any_element()
}

fn rail(p: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(jnana_ui::RAIL_WIDTH)
        .h_full()
        .items_center()
        .gap_1()
        .pt(rems(0.375))
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(IconButton::in_rail(key(p, "rail-connections"), AppIcon::Connections, "Connections").pressed(true))
        .child(IconButton::in_rail(key(p, "rail-database"), AppIcon::Database, "Database"))
        .child(IconButton::in_rail(key(p, "rail-scripts"), AppIcon::Scripts, "Scripts"))
        .child(IconButton::in_rail(key(p, "rail-agent"), AppIcon::Agent, "Agent"))
        .into_any_element()
}

/// The whole window, `width` by `height` px.
fn window(p: &'static str, width: f32, height: f32, panel: AnyElement, page: AnyElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let title_bar = h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::TITLE_BAR_HEIGHT)
        // Past the window's own buttons.
        .pl(rems(80. / 15.))
        .items_center()
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.title_bar_border)
        .child(IconButton::in_bar_end(key(p, "pick"), AppIcon::Add, "Pick a connection"));
    v_flex()
        .id(p)
        .flex_none()
        .w(rems(width / 15.))
        .h(rems(height / 15.))
        .overflow_hidden()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(title_bar)
        .child(h_flex().flex_1().min_h_0().w_full().child(rail(p, cx)).child(panel).child(page))
        .child(BottomLine::new().count(Some("No connection".into())))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// The states
// ---------------------------------------------------------------------------

/// Every connection in the panel, in no group, in the list's own order.
fn flat(count: usize) -> Vec<Line> {
    (0..count).map(|ix| Line::Conn(ix, 0)).collect()
}

fn scanning(cx: &App) -> AnyElement {
    let p = "sv-scan";
    let panel = panel(p, &ARRIVING, &flat(ARRIVING.len()), "3", cx);
    let page = page(vec![head(p, Scan::Running, true), connect(p, &ARRIVING, 0, false, None, cx)]);
    window(p, WINDOW, 480., panel, page, cx)
}

/// The scan done, one connection selected; `p` keeps the two windows it is
/// drawn in apart.
fn found(p: &'static str, width: f32, height: f32, cx: &App) -> AnyElement {
    let panel = panel(p, &FOUND, &flat(FOUND.len()), "6", cx);
    let page = page(vec![head(p, Scan::Done("Looked in 17 places at 10:42"), true), connect(p, &FOUND, 1, false, None, cx)]);
    window(p, width, height, panel, page, cx)
}

fn later(cx: &App) -> AnyElement {
    let p = "sv-later";
    let lines = [
        Line::Group("Store", 3),
        Line::Conn(0, 1),
        Line::Conn(5, 1),
        Line::Conn(7, 1),
        Line::Group("Finance", 2),
        Line::Conn(4, 1),
        Line::Conn(6, 1),
        Line::NoGroup,
        Line::Conn(1, 0),
        Line::Conn(2, 0),
        Line::Conn(3, 0),
    ];
    let panel = panel(p, &KEPT, &lines, "8 in 2 groups", cx);
    let page = page(vec![head(p, Scan::Done("Looked in 17 places 3 days ago"), false), connect(p, &KEPT, 0, true, None, cx)]);
    window(p, WINDOW, 690., panel, page, cx)
}

fn to_fix(cx: &App) -> AnyElement {
    let p = "sv-fix";
    let panel = panel(p, &TROUBLED, &flat(TROUBLED.len()), "7", cx);
    let page = page(vec![head(p, Scan::Done("Looked in 17 places at 10:42"), false), connect(p, &TROUBLED, 4, false, Some(saved_twice(p)), cx)]);
    window(p, WINDOW, 690., panel, page, cx)
}

fn none_found(cx: &App) -> AnyElement {
    let p = "sv-none";
    let panel = panel(p, &[], &[], "0", cx);
    let page = page(vec![head(p, Scan::Done("Looked in 17 places at 10:42"), true), nothing(p, cx)]);
    window(p, WINDOW, 420., panel, page, cx)
}

/// One headed state.
fn part(id: &'static str, title: &'static str, body: AnyElement) -> AnyElement {
    v_flex().flex_none().gap_1().child(SectionHeader::new(id, title).large()).child(body).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(START_VIEW.root)
        .w_full()
        .items_start()
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(part("sv-h-scan", "First start, scanning", scanning(cx)))
        .child(part("sv-h-found", "First start, scan done", found("sv-found", WINDOW, 900., cx)))
        .child(part("sv-h-later", "A later start, More open", later(cx)))
        .child(part("sv-h-fix", "Things to fix", to_fix(cx)))
        .child(part("sv-h-none", "Nothing found", none_found(cx)))
        .child(part("sv-h-min", "Smallest window, 880 × 560", found("sv-min", SMALLEST, 560., cx)))
        .test_support()
        .into_any_element()
}
