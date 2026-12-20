//! Phase 24, connection dialog: the last two shapes the dialog still draws
//! with its own helpers (`dialog/style.rs`) because the library could not say
//! them. `FormField` gains an error that carries its way out (a fix, Copy
//! details), and `ListRow` gains a summary line, so the dialog's page list is
//! the same row as every other list. One board: the field in each state it has,
//! the page list in each state it has, then the shapes that already fit
//! `FormField` as they are. Nothing here moves a screen; the user approves the
//! board first.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The error's title is the danger tone, what to do is ink,
//!   the fix is the kit's outline button and Copy details the link-coloured
//!   ghost one, as today; a page's summary is muted, and the danger tone when
//!   something on that page is wrong; the changed dot is the accent.
//! - Type: 12 px for a field's label, error, body and hints; 13 px for a page's
//!   name, 12 px for its summary; nothing else.
//! - Layout: a field is label, control, message, error, hints, 6 px apart; the
//!   error's own lines 2 px apart with its buttons 10 px apart; a page row is
//!   two lines in a 220 px list, name over summary, the dot at the end.
//! - Principles: one bold idea, that an error sits where the value is and says
//!   what to do about it, with the one button that does it, so a screen never
//!   draws an error of its own; restraint elsewhere (the field's danger border
//!   stays the control's, the connect attempt stays the dialog's).
//!
//! Reviewed against the defaults it could fall into and revised: (1) the error
//! as a free-standing element the screen puts under a `FormField`: that is what
//! `inline_error` is today, and it is why four fields stay on the old helpers;
//! (2) a `Vec` of arbitrary buttons for the actions: a field has one fix and
//! quiet follow-ups, so the API says `fix` and `quiet_action`, and the look
//! stays the library's; (3) a `PageRow` beside `ListRow`: it would differ from
//! it by a second line, so `ListRow::summary` extends the row instead; (4) a
//! `meta` tone on `ListRow`: the meta sits on the title's line and would take
//! the page's name from the room it needs in a 220 px list, so the summary has
//! a line of its own.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{FormField, IconButton, ListRow, SectionHeader, StatusDot, Tone};

use crate::{Board, EntryPoint};

/// Where each piece is reached today. All exist: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "⌘N (new connection), Connection page, Test or Connect with the server not reachable: the error under Host", opens: "the Host field with its error, \"Use port N and retry\" when the server answers on another, and Copy details", new: false },
    EntryPoint { place: "the same, a sign-in the server refuses (a wrong password)", opens: "the Password field with its error and Copy details", new: false },
    EntryPoint { place: "the same, a database the server does not have (PostgreSQL, MySQL and MariaDB)", opens: "the Database field with its error and Copy details", new: false },
    EntryPoint { place: "the same on Oracle with a service name or a SID the listener does not know", opens: "the Service name or SID field with its error and Copy details (the error is in the same place for both)", new: false },
    EntryPoint { place: "editing a saved connection (its menu, Edit connection): a changed value", opens: "the field's \"Was: ...\" hint, which an error replaces while it is there", new: false },
    EntryPoint { place: "the dialog's left list, in every step of the form: Connection, Safety, SSH, TLS, Session, Agent", opens: "page rows: name, what is set there, a dot when Edit changed it, danger words when something is wrong", new: false },
    EntryPoint { place: "clicking a page row, or the keyboard in the list", opens: "that page on the right (unchanged)", new: false },
];

pub const DIALOG_FIELDS_PAGES: Board = Board {
    id: "dialog-fields-pages",
    phase: "24",
    title: "Connection dialog: a field's error with its actions, and the page list",
    note: "Two extensions of existing library components, so the dialog's last hand-built shapes become the same components as the rest of its form. \
           FormField gains `error(title, body)` (the title in danger, what to do in ink), `fix(label, on_click)` (the one button that corrects it and tries again) and `quiet_action(label, on_click)` (Copy details, then Copied). The actions are drawn only while there is an error; the owner passes the error or the \"Was: ...\" hint, not both. ListRow gains `summary(tone, text)`: one line under the title, muted, or danger when something is wrong; the row is two lines tall and takes no meta. The changed dot is the existing StatusDot as the row's trailing content. \
           Inline-error sites (4, all in connections/dialog/render.rs, today `field(label(..), control)` plus `error_at(..)`, which draws `inline_error` from style.rs): Host (:748, error place Host: server unreachable, port closed, timeout reaching it; actions: the fix \"Use port {n} and retry\" when the server answers there, always Copy details); Password (:764, place Password: sign-in refused; actions: Copy details); Database (:769, place Database for PostgreSQL, MySQL and MariaDB: unknown database; actions: Copy details; its label carries \"(optional)\" on MySQL and MariaDB: `suffix`); Service name or SID (:800, the same Database error on Oracle; actions: Copy details). The fix button also exists for \"Turn on TLS and retry\" and \"Edit SSH and retry\", which belong to the checklist's error (:861, under the connection checklist and not under a field): it can use the same words through a `FormField` with no control, or stay as it is; the board shows only the four fields and asks. \
           Page list (render.rs:549, `render_nav`): ListRow fits with the new summary. Old to new: the row's id, name, selection fill (`list_active`) and click stay; the summary stays 12 px and muted, danger when the page has a problem (the one line a Problem's `short` gives); the changed dot goes from a 6 px filled circle to the library's 7.5 px accent StatusDot, and gains a tooltip and an accessible name (\"Changed\"); the hover fill is drawn on every row (before, only while the step is the form); the gap between the name and the dot goes from 0.5 rem to the row's 0.375 rem, and the row's inset from 0.667 rem to 0.5 rem each side (about 2 px); a row's height is its two lines plus the same 7 px above and below, so it does not move. \
           What shifts visibly (old to new), the four fields: the error's lines, 2 px apart, its title in danger and medium weight, its buttons (outline fix, link-coloured ghost Copy details, both extra-small, 10 px apart) are the same; the Input's danger border stays the screen's (the control is the screen's), and the gap between the control and the error is the field's 6 px where it was the helper's 6 px; the error is now part of the field, so its ids move from `error-Host`, `error-Password`, `error-Database`, `fix-and-retry` and `copy-details` to `Host-error`, `Host-error-body`, `Host-fix`, `Host-action-0` (and the same for Password, Database, Service name and SID; the dialog's UI test at ui_tests.rs:305 and anything that clicks them follow); the label is drawn by the field (12 px, medium, 12 px line height as every FormField) where it was a div. \
           Not moved, and why: (1) rows of controls under one label fit `FormField` as it is, with the row as its `child`: Tab colour (:896, `suffix(\"(optional)\")`, its swatches as the child, the Was line as `hint`), Key file (:1060, the input and Choose), CA certificate (:1162), Wallet folder (:1384), Connection string (:934), Or start with an engine (start.rs:163) and the pool size (:1318, the free-standing `pool-hint` becomes the field's hint); the board shows the first three; (2) a section's title over its fields (:588, \"Jump hosts\" :1119) fits as a `FormField` whose child is the section's body, the board shows it, but its 8 px gap becomes the field's 6 px, which is why it is listed here and not moved yet; (3) \"Route\" with Test tunnel at its far end (:1433) stays: a label with a button beside it is a header, not a field; (4) `inline_error`, `field`, `label`, `label_with` and `hint` in style.rs go away when the last of those moves, and not before.",
    entry_points: OPENS,
    size: (900., 1380.),
    root: "dialog-fields-pages",
    render: dialog_fields_pages,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).p_3().child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

/// Stands in for the kit's input (a board has no state to hold one): a box
/// with the value in it, bordered in danger when the error is about it.
fn input(id: &'static str, value: &'static str, wrong: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let border = if wrong { Tone::Danger.fg(cx) } else { theme.border };
    h_flex()
        .w_full()
        .h(rems(1.6))
        .px_2()
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .text_sm()
        .child(Label::new(value).id(id))
        .into_any_element()
}

fn fields(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "dfp-host",
            26.,
            "Host: unreachable, the server answers on another port; the fix, then Copy details",
            FormField::new("Host")
                .child(input("dfp-host-value", "db.prod.internal", true, cx))
                .error("Can’t reach db.prod.internal:5432.", "Are you on the VPN, and is the server running? Your details are kept.")
                .fix("Use port 5433 and retry", |_, _, _| {})
                .quiet_action("Copy details", |_, _, _| {}),
            cx,
        ),
        cell(
            "dfp-password",
            26.,
            "Password: sign-in refused; only Copy details (no fix)",
            FormField::new("Password")
                .child(input("dfp-password-value", "••••••••", true, cx))
                .error("The server refused this password for jnana.", "Check the password, or the user on the Connection page.")
                .quiet_action("Copy details", |_, _, _| {}),
            cx,
        ),
        cell(
            "dfp-database",
            26.,
            "Database (optional, MySQL): the label's suffix; the error takes the Was hint's place",
            FormField::new("Database")
                .suffix("(optional)")
                .child(input("dfp-database-value", "shopp", true, cx))
                .error("There is no database shopp.", "Pick one the server has, or leave it empty.")
                .quiet_action("Copied", |_, _, _| {}),
            cx,
        ),
        cell(
            "dfp-service",
            26.,
            "Service name (Oracle): the same error in the same place",
            FormField::new("Service name")
                .child(input("dfp-service-value", "FREEPDB2", true, cx))
                .error("The listener doesn’t know FREEPDB2.", "Check the service name, or choose SID.")
                .quiet_action("Copy details", |_, _, _| {}),
            cx,
        ),
        cell(
            "dfp-hint",
            26.,
            "Edit, no error: a hint, then what the value was",
            FormField::new("User").child(input("dfp-hint-value", "jnana", false, cx)).hint("Used on the next connect.").hint("Was: postgres"),
            cx,
        ),
        cell(
            "dfp-message",
            26.,
            "No attempt yet, a value that cannot work: a message, not an error with actions",
            FormField::new("Port").child(input("dfp-message-value", "70000", true, cx)).message(Tone::Danger, "Enter a port from 1 to 65535."),
            cx,
        ),
    ]
}

/// The dialog's page list as it stands: a name, what is set there, a dot when
/// Edit changed it, danger words when something is wrong.
fn pages(prefix: &'static str, quiet: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let selected_row = |row: ListRow| if quiet { row.selected(true).quiet_selection() } else { row.selected(true) };
    let changed = |id: String| StatusDot::accent().label("Changed").id(SharedString::from(id));
    v_flex()
        .w(rems(220. / 15.))
        .p_2()
        .gap_0p5()
        .bg(theme.sidebar)
        .rounded(theme.radius)
        .child(selected_row(ListRow::new(SharedString::from(format!("{prefix}-connection")), "Connection").summary(Tone::Muted, "jnana@localhost:5432/shop")))
        .child(ListRow::new(SharedString::from(format!("{prefix}-safety")), "Safety").summary(Tone::Muted, "Read-only"))
        .child(ListRow::new(SharedString::from(format!("{prefix}-ssh")), "SSH tunnel").summary(Tone::Danger, "Key file missing"))
        .child(
            ListRow::new(SharedString::from(format!("{prefix}-tls")), "TLS")
                .summary(Tone::Muted, "Required · verify CA")
                .trailing(changed(format!("{prefix}-tls-dot"))),
        )
        .child(ListRow::new(SharedString::from(format!("{prefix}-session")), "Session").summary(Tone::Muted, "search_path"))
        .child(
            ListRow::new(SharedString::from(format!("{prefix}-agent")), "Agent")
                .summary(Tone::Muted, "Default")
                .trailing(changed(format!("{prefix}-agent-dot"))),
        )
        .into_any_element()
}

fn page_lists(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("dfp-pages", 16., "The list as the form shows it: Connection selected, SSH wrong, TLS and Agent changed", pages("dfp-pages", false, cx), cx),
        cell("dfp-pages-quiet", 16., "A field has the keyboard: the selection is quieter", pages("dfp-pages-quiet", true, cx), cx),
        cell(
            "dfp-pages-long",
            16.,
            "A long summary is cut with an ellipsis, a long name too",
            v_flex()
                .w(rems(220. / 15.))
                .child(ListRow::new("dfp-pages-long-row", "Connection").summary(Tone::Muted, "reporting_user@reporting.internal.example.com:5432/customer_orders")),
            cx,
        ),
    ]
}

/// A colour swatch row, as the Tab colour field draws it.
fn swatches(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let dot = |color: gpui_kit::Hsla, on: bool| {
        div().size(rems(1.2)).rounded_full().border_1().border_color(if on { theme.foreground } else { theme.border }).bg(color)
    };
    h_flex()
        .gap_1()
        .child(dot(theme.muted, true))
        .child(dot(theme.primary, false))
        .child(dot(theme.success, false))
        .child(dot(theme.warning, false))
        .child(dot(theme.danger, false))
        .into_any_element()
}

fn fits(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "dfp-fit-colour",
            26.,
            "Tab colour: a row of controls under one label, with the suffix and the Was hint",
            FormField::new("Tab colour").suffix("(optional)").child(swatches(cx)).hint("Was: Blue"),
            cx,
        ),
        cell(
            "dfp-fit-key",
            26.,
            "Key file: the input and its button in one row",
            FormField::new("Key file").child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(input("dfp-fit-key-value", "~/.ssh/id_ed25519", false, cx)))
                    .child(IconButton::labelled("dfp-fit-key-choose", AppIcon::Add, "Choose…").outline()),
            ),
            cx,
        ),
        cell(
            "dfp-fit-section",
            26.,
            "A section's title over its fields: a field whose child is the body",
            FormField::new("Jump hosts").child(
                v_flex()
                    .gap_1p5()
                    .child(input("dfp-fit-jump-1", "bastion.internal", false, cx))
                    .child(input("dfp-fit-jump-2", "gateway.internal", false, cx)),
            ),
            cx,
        ),
    ]
}

fn dialog_fields_pages(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(DIALOG_FIELDS_PAGES.root)
        .w_full()
        .child(SectionHeader::new("dfp-fields-header", "Field with an error").meta("Host, Password, Database, Service name; and the states beside it"))
        .child(line(fields(cx)))
        .child(SectionHeader::new("dfp-pages-header", "Page list").meta("name, summary, changed dot"))
        .child(line(page_lists(cx)))
        .child(SectionHeader::new("dfp-fits-header", "Already fits FormField").meta("the field as it is, a row of controls or a section as its child"))
        .child(line(fits(cx)))
        .test_support()
        .into_any_element()
}
