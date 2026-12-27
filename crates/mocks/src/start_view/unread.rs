//! Board `unread-connections`: what the user is told when saved connections
//! couldn't be read, or couldn't be saved.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A title in the warning tone where nothing is lost, in
//!   danger where something will be when Jnana quits. The rest is ink.
//! - Type: the note's own, 12 px; the page's title stays the loudest word.
//! - Layout: between the page's title and the list, on the rows' mark line,
//!   because it is about the list: what is under it isn't all there is. With
//!   tabs open, a few words in the status bar, where a failed save of a file
//!   already stands.
//! - One idea: the list never passes for complete. Wherever connections are
//!   counted or listed, what is missing is said in the same place.
//!
//! Reviewed against the defaults it could fall into: a dialog at the start
//! would stop work for what can wait; a toast is gone before it is read; a
//! tinted banner across the page would shout louder than the one filled
//! button, for a file that is safe. So: a note, in place, that stays.
//!
//! Not here: the page, its rows and its log (the parent), the note itself
//! (`jnana_ui::system::ErrorNote`), and which case it is (the store).

use jnana_ui::system::ErrorNote;

use super::*;
use crate::result_activity::grid;

pub const UNREAD_CONNECTIONS: Board = Board {
    id: "unread-connections",
    phase: "39",
    title: "Saved connections that couldn't be read or saved",
    note: "One, several, all of them, all of them after a new one was saved, and a save that failed: on the first page, in the smallest window, and with tabs open.",
    entry_points: &[
        EntryPoint { place: "the first page, with no connection open", opens: "the note over the list, as long as it is true", new: true },
        EntryPoint { place: "the status bar's words, with tabs open", opens: "the first page over the tabs, with the note", new: true },
        EntryPoint { place: "New connection… picked in the palette", opens: "the same page over the tabs, with the note", new: false },
        EntryPoint { place: "the note's Try again", opens: "nothing: reads the file again, or saves again", new: true },
        EntryPoint { place: "the note's Reveal in Finder", opens: "the folder, the file selected", new: true },
        EntryPoint { place: "the note's Hide, where every connection is kept", opens: "nothing: the note and the status bar's words go until the next start", new: true },
    ],
    size: (1470., 5000.),
    root: "unread-connections",
    render,
};

/// Of the later start's connections, those that could be read.
const LEFT: usize = 3;

/// The connection made in this run.
const ADDED: Conn = conn("catalog-new", EngineMark::Postgres, "Catalog", "localhost:5433/catalog");

const LOOKED: Scan = Scan { over: Some(("Looked in 17 places", "3 days ago")), open: false, first: false, ..DONE };

const STILL_THERE: &str = "This saved connection is still in the file connections.json, and stays there.";
const NOT_ALL_READ: &str = "Your saved connections couldn’t be read";
const NOT_SAVED: &str = "Your connections couldn’t be saved";

/// What the note is about.
#[derive(Clone, Copy)]
enum Told {
    One,
    Several,
    /// The whole file, and why.
    Damaged,
    NotAllowed,
    /// The whole file; a new one was saved since.
    KeptBeside,
    DiskFull,
    NotAllowedToSave,
}

fn note(p: &str, told: Told) -> AnyElement {
    let note = |title: &'static str, body: &'static str| ErrorNote::new(key(p, "unread"), title).body(body);
    let note = match told {
        Told::One => note("Billing couldn’t be read", STILL_THERE).tone(Tone::Warning),
        Told::Several => {
            note("3 saved connections couldn’t be read", "Billing, Archive and one without a name. They are still in the file connections.json, and stay there.").tone(Tone::Warning)
        }
        Told::Damaged => {
            note(NOT_ALL_READ, "The file connections.json is damaged at line 12. Jnana hasn’t changed it, and keeps a copy of it before it saves anything new.").tone(Tone::Warning)
        }
        Told::NotAllowed => note(NOT_ALL_READ, "macOS doesn’t let Jnana read the file connections.json. Until it does, nothing new can be saved."),
        Told::KeptBeside => {
            note("Your earlier connections couldn’t be read", "They are kept in the file connections-unreadable.json. New connections are saved as usual.").tone(Tone::Warning)
        }
        Told::DiskFull => note(NOT_SAVED, "The disk is full. What you added or changed is kept only until you quit Jnana."),
        Told::NotAllowedToSave => note(NOT_SAVED, "macOS doesn’t let Jnana write the file connections.json. What you added or changed is kept only until you quit Jnana."),
    };
    // The old file was replaced: there is nothing to read again.
    let note = if matches!(told, Told::KeptBeside) { note } else { note.fix("Try again", |_, _, _| {}) };
    let note = note.quiet_action("Reveal in Finder", |_, _, _| {});
    let note = if matches!(told, Told::One | Told::Several | Told::KeptBeside) { note.quiet_action("Hide", |_, _, _| {}) } else { note };
    // On the rows' mark line.
    div().w_full().px(rems(0.5)).child(note).into_any_element()
}

/// The note over the list.
fn told_list(p: &str, told: Told, conns: &[Conn], cx: &App) -> AnyElement {
    v_flex().w_full().gap(rems(1.)).child(note(p, told)).child(connect(p, conns, 0, false, None, cx)).into_any_element()
}

/// The note where the list would be: no word of nothing found, for there are
/// connections.
fn told_alone(p: &str, told: Told, cx: &App) -> AnyElement {
    let ways = h_flex().w_full().gap_2().items_center().child(field(p, false, true, cx)).child(Button::new(key(p, "new")).outline().label("New connection…"));
    v_flex().w_full().gap(rems(1.)).child(note(p, told)).child(ways).into_any_element()
}

fn full(p: &'static str, conns: &[Conn], meta: &'static str, main: AnyElement, cx: &App) -> AnyElement {
    let panel = panel(p, conns, &flat(conns.len()), meta, cx);
    window(p, WINDOW, 450., panel, page(p, LOOKED, main), cx)
}

fn list(p: &'static str, told: Told, conns: &[Conn], meta: &'static str, cx: &App) -> AnyElement {
    full(p, conns, meta, told_list(p, told, conns, cx), cx)
}

fn alone(p: &'static str, told: Told, cx: &App) -> AnyElement {
    full(p, &[], "not read", told_alone(p, told, cx), cx)
}

fn small_window(p: &'static str, conns: &[Conn], meta: &'static str, main: AnyElement, cx: &App) -> AnyElement {
    let panel = panel(p, conns, &flat(conns.len()), meta, cx);
    window(p, SMALLEST, 470., panel, narrow_page(p, LOOKED, main, cx), cx)
}

const COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")];
const ROWS: &[&[&str]] = &[&["5047", "held", "313.60"], &["5042", "held", "291.00"], &["5034", "paid", "164.10"]];

/// A table tab in front: the window's top and its status bar.
fn working(p: &'static str, grid_id: &'static str, icon: AppIcon, tone: Tone, words: &'static str, window: &mut Window, cx: &mut App) -> AnyElement {
    let (_, table) = grid(grid_id, COLUMNS, ROWS, window, cx);
    let theme = cx.theme();
    let end = h_flex()
        .gap_2()
        .items_center()
        .child(IconButton::labelled(key(p, "status"), icon, words).tone(tone).on_click(|_, _, _| {}))
        .child(Caption::new(key(p, "limit"), "Limit 500 rows"));
    let tab = h_flex()
        .h_full()
        .px_3()
        .items_center()
        .border_b_2()
        .border_color(theme.primary)
        .child(jnana_ui::tab_icon_box(jnana_ui::tab_kind_icon(AppIcon::Table, jnana_ui::TabKind::Table, true, cx)))
        .child(Label::new("orders").id(key(p, "tab")).ml_1().text_sm());
    v_flex()
        .id(p)
        .flex_none()
        .w(rems(WINDOW / 15.))
        .h(rems(14.))
        .overflow_hidden()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .flex_none()
                .w_full()
                .h(jnana_ui::TITLE_BAR_HEIGHT)
                .pl(rems(80. / 15.))
                .bg(theme.title_bar)
                .border_b_1()
                .border_color(theme.title_bar_border)
                .child(tab),
        )
        .child(h_flex().flex_1().min_h_0().w_full().child(rail(p, cx)).child(div().flex_1().min_w_0().h_full().child(table)))
        .child(BottomLine::new().count(Some("Connected".into())).hint(Some("PostgreSQL 16.4 · shop · public".into())).end(Some(end.into_any_element())))
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let unread = working("uc-tab-unread", "uc-grid-unread", AppIcon::Warning, Tone::Warning, "1 connection couldn’t be read", window, cx);
    let unsaved = working("uc-tab-unsaved", "uc-grid-unsaved", AppIcon::Error, Tone::Danger, "Connections couldn’t be saved", window, cx);
    let cx: &App = cx;
    let left = &KEPT[..LEFT];
    let with_added = [KEPT[0], KEPT[1], ADDED];
    v_flex()
        .id(UNREAD_CONNECTIONS.root)
        .w_full()
        .items_start()
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(part("uc-h-one", "One couldn’t be read", list("uc-one", Told::One, left, "3 shown, 1 not read", cx)))
        .child(part("uc-h-several", "Several couldn’t be read", list("uc-several", Told::Several, left, "3 shown, 3 not read", cx)))
        .child(part("uc-h-damaged", "None could be read: the file is damaged", alone("uc-damaged", Told::Damaged, cx)))
        .child(part("uc-h-refused", "None could be read: not allowed", alone("uc-refused", Told::NotAllowed, cx)))
        .child(part("uc-h-kept", "None could be read, a new one saved since", list("uc-kept", Told::KeptBeside, &[ADDED], "1", cx)))
        .child(part("uc-h-full", "Not saved: the disk is full", list("uc-full", Told::DiskFull, &with_added, "3, not saved", cx)))
        .child(part("uc-h-tab-unread", "One couldn’t be read, a tab in front", unread))
        .child(part("uc-h-tab-unsaved", "Not saved, a tab in front", unsaved))
        .child(part("uc-h-min-several", "Smallest window, several couldn’t be read", small_window("uc-min-several", left, "3 shown, 3 not read", told_list("uc-min-several", Told::Several, left, cx), cx)))
        .child(part(
            "uc-h-min-refused",
            "Smallest window, not saved: not allowed",
            small_window("uc-min-refused", &with_added, "3, not saved", told_list("uc-min-refused", Told::NotAllowedToSave, &with_added, cx), cx),
        ))
        .test_support()
        .into_any_element()
}
