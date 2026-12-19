//! Phase 24: the library's three small marks, unified from the hand-built
//! copies the screens drew for themselves: the status dot, the tag and the
//! keycap. One board, every variant side by side, then each as it is used.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A dot, a tag and a key all borrow what the app already
//!   says with colour (green live, ochre waiting, red production, lapis the
//!   agent and what is open). A tag's fill is the tone's one tint and its
//!   outline the tone's one line; the three strengths of `Tone` are the only
//!   opacities, so the terminal card's own 16 %/12 % and 50 % sums go.
//! - Type: Inter 11 px medium for a tag (the terminal's tag, which five
//!   screens already read as "a kind"), the code face for an abbreviation
//!   (PG, MY, OR), 12 px for a keycap.
//! - Layout: one height (1.2 rem) for every tag so a row of them never
//!   jags, one diameter (7.5 px) for every dot so a list of them reads as a
//!   column, and a keycap as wide as its words and no wider.
//! - Principles: one bold idea, that the family is told by form and not by
//!   size (filled, outlined, dashed for a tag; filled or hollow for a dot;
//!   capped or bare for a key); restraint elsewhere.
//!
//! Reviewed against the defaults it could fall into and revised: (1) a size
//! per use (six diameters for a dot is how a column of them went uneven);
//! (2) colour for engines (engine identity is never colour-coded: the
//! badge stays neutral); (3) a count folded into the tag (see the note).

use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_db::{Engine, Environment};
use jnana_ui::system::{Keycap, SectionHeader, StatusDot, Tag, Tone};
use jnana_ui::EngineBadge;

use crate::{Board, EntryPoint};

/// Where each piece is shown. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "⌘K: a connection's row (environment dot) and a table's row (open dot)", opens: "the palette lists, drawn with the dot and keycaps", new: false },
    EntryPoint { place: "the tab bar: a script with an unsaved edit, a query that finished while you were elsewhere", opens: "the tab, with its dot and its tooltip", new: false },
    EntryPoint { place: "the Database tree: a table open in a tab", opens: "the row's open dot", new: false },
    EntryPoint { place: "the Connections list and page: a live connection, one that is not answering", opens: "the row's green or ochre dot", new: false },
    EntryPoint { place: "a terminal tab: an agent's write card, its dry-run question, the Production banner, its key row", opens: "the card's tag and the key row's keycaps", new: false },
    EntryPoint { place: "the terminal's agent strip while a session is lost", opens: "the strip's hollow reconnecting ring", new: false },
    EntryPoint { place: "the Database tree's inspector: an index or a constraint", opens: "the row's kind tag", new: false },
    EntryPoint { place: "any row that names a connection's engine", opens: "the engine badge, long or short", new: false },
    EntryPoint { place: "Preferences › Keyboard shortcuts", opens: "each action's keycap", new: false },
    EntryPoint { place: "a button with a shortcut inside it (the view footer's Previous and Next)", opens: "the keys as bare text", new: false },
];

pub const MARKS: Board = Board {
    id: "marks-dots-keycaps-tags",
    phase: "24",
    title: "Marks: status dots, tags and keycaps, one each",
    note: "Three families the screens hand-built, each now one library component: the status dot (ten sites at six diameters), the tag (five sites at three looks) and the keycap (four sites at three looks). Each section shows every variant, then the real use beside it. \
           Dot: one diameter, 7.5 px, whatever it marks. By tone (success, warning, danger, info, agent, muted, plain), by the accent (what is open or new here) or by a connection's environment; filled, or a ring for what is not live; with a label it is also the tooltip and the accessible name. \
           Tag: one height (1.2 rem), 11 px medium; filled with its tone's tint (the default), outlined, or dashed (a dry run). \"PG\" and the like are in the code face. The engine badge is a neutral tag. \
           Keycap: one look, outlined, small muted text, for a chord (the secondary key is ⌘ on macOS, Ctrl elsewhere) or literal text; bare text inside a button. The palette, the terminal, Preferences and Shortcut all draw the same one. \
           Left out on purpose: (1) the removable chips of the table bar (a sort, a filter, a grouping): a body that acts plus a close button is a control, not a mark, and it comes as its own component when that bar is next touched; (2) the count badge: it is round, accent-filled, placed on a corner by its owner and hidden at zero, which a Tag does none of, so folding it in would need a placement flag, not a meaning. \
           What shifts visibly (old to new): dots: the palette's environment dot 7 to 7.5 px, its open dot 6 to 7.5, the tab's finished-query dot 5.6 to 7.5 and its unsaved dot 6.6 to 7.5, the Database tree's open dot 5.6 to 7.5, Connections' live dot 5.6 to 7.5 (warning dot stays 7.5), the palette connection row's state dot 7 to 7.5, the terminal's two hollow rings 7 and 9.4 to 7.5. \
           Tags: the terminal's outline goes from half-strength ink to the tone's 35 % line, and its dry-run dashes from a grey at half strength to the plain border grey; its tinted fills keep 16 % dark and 12 % light but from the tone, not a typed sum. The inspector's kind tag goes from 10 px semibold plain ink to 11 px medium. The engine badge goes from 11 px regular, about 15 px high, 4 px side padding, to 11 px medium, 18 px high, 6 px side padding. \
           Keycaps: the palette's literal keys (↑↓) go from the code face to the same face as its chords; the terminal's key row goes from plain-ink 11 px medium to the muted 11 px of the other keycaps (same size within a pixel); Preferences' keys go from the kit's filled muted cap to the outlined cap.",
    entry_points: OPENS,
    size: (760., 820.),
    root: "marks-dots-keycaps-tags",
    render: marks,
};

/// A variant with its name beneath it.
fn cell(id: &str, caption: &'static str, mark: impl IntoElement) -> AnyElement {
    v_flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .child(div().h(rems(1.4)).flex().items_center().child(mark))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))))
        .into_any_element()
}

/// A line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_5().items_start().flex_wrap().children(cells).into_any_element()
}

/// One real use: a frame of words and the mark in place.
fn used(row: impl IntoElement) -> AnyElement {
    h_flex().w_full().px_4().py_1p5().gap_2().items_center().child(row).into_any_element()
}

fn dots() -> Vec<AnyElement> {
    let dot = |id: &'static str, caption: &'static str, dot: StatusDot| cell(id, caption, dot.id(id));
    vec![
        dot("dot-success", "Success", StatusDot::new(Tone::Success)),
        dot("dot-warning", "Warning", StatusDot::new(Tone::Warning)),
        dot("dot-danger", "Danger", StatusDot::new(Tone::Danger)),
        dot("dot-info", "Info", StatusDot::new(Tone::Info)),
        dot("dot-agent", "Agent", StatusDot::new(Tone::Agent)),
        dot("dot-muted", "Muted", StatusDot::new(Tone::Muted)),
        dot("dot-plain", "Plain", StatusDot::new(Tone::Normal)),
        dot("dot-accent", "Accent", StatusDot::accent()),
        dot("dot-prod", "Production", StatusDot::environment(Environment::Production)),
        dot("dot-staging", "Staging", StatusDot::environment(Environment::Staging)),
        dot("dot-dev", "Development", StatusDot::environment(Environment::Development)),
    ]
}

fn rings() -> Vec<AnyElement> {
    let ring = |id: &'static str, caption: &'static str, dot: StatusDot| cell(id, caption, dot.ring().id(id));
    vec![
        ring("ring-warning", "Warning ring", StatusDot::new(Tone::Warning)),
        ring("ring-accent", "Accent ring", StatusDot::accent()),
        ring("ring-muted", "Muted ring", StatusDot::new(Tone::Muted)),
        ring("ring-success", "Success ring", StatusDot::new(Tone::Success)),
        cell("dot-labelled", "With a label", StatusDot::new(Tone::Normal).label("Unsaved changes").id("dot-labelled")),
    ]
}

fn tags() -> Vec<AnyElement> {
    vec![
        cell("tag-neutral", "Neutral", Tag::new("Read")),
        cell("tag-plain", "Plain", Tag::new("UNIQUE").tone(Tone::Normal)),
        cell("tag-warning", "Warning", Tag::new("Write").tone(Tone::Warning)),
        cell("tag-danger", "Danger", Tag::new("Production").tone(Tone::Danger)),
        cell("tag-success", "Success", Tag::new("Committed").tone(Tone::Success)),
        cell("tag-info", "Info", Tag::new("Reconnected").tone(Tone::Info)),
        cell("tag-agent", "Agent", Tag::new("LedgerBot").tone(Tone::Agent)),
        cell("tag-mono", "Code face", Tag::new("PG").mono()),
    ]
}

fn tag_forms() -> Vec<AnyElement> {
    vec![
        cell("form-filled", "Filled", Tag::new("Write").tone(Tone::Warning)),
        cell("form-outlined", "Outlined", Tag::new("Write").tone(Tone::Warning).outlined()),
        cell("form-dashed", "Dashed", Tag::new("Dry run").dashed()),
        cell("form-dashed-warning", "Dashed, tone", Tag::new("Dry run").tone(Tone::Warning).dashed()),
    ]
}

fn keycaps() -> Vec<AnyElement> {
    vec![
        cell("cap-run", "Run statement", Keycap::chord("secondary-enter")),
        cell("cap-palette", "Palette", Keycap::chord("secondary-k")),
        cell("cap-script", "Run script", Keycap::chord("secondary-shift-enter")),
        cell("cap-ctrl", "Control", Keycap::chord("ctrl-r")),
        cell("cap-esc", "Escape", Keycap::chord("escape")),
        cell("cap-enter", "Enter", Keycap::chord("enter")),
        cell("cap-arrows", "Literal text", Keycap::text("↑↓")),
        cell("cap-plain", "Bare, in a button", Keycap::chord("secondary-enter").plain()),
    ]
}

fn marks(_: &mut Window, _: &mut App) -> AnyElement {
    v_flex()
        .id(MARKS.root)
        .w_full()
        .child(SectionHeader::new("marks-dots-header", "Status dot").meta("7.5 px, filled or a ring"))
        .child(line(dots()))
        .child(line(rings()))
        .child(used(
            h_flex().gap_2().items_center().child(StatusDot::environment(Environment::Production)).child(Label::new("shop-prod").id("used-palette-name").secondary("localhost:5432")),
        ))
        .child(used(
            h_flex()
                .gap_5()
                .items_center()
                .child(h_flex().gap_1p5().items_center().child(Label::new("late_refunds.sql").id("used-tab-script")).child(StatusDot::new(Tone::Normal).label("Unsaved changes").id("used-unsaved")))
                .child(h_flex().gap_1p5().items_center().child(Label::new("orders").id("used-tab-orders")).child(StatusDot::accent().label("A query finished here").id("used-finished")))
                .child(h_flex().gap_1p5().items_center().child(Label::new("refunds").id("used-open-table")).child(StatusDot::accent().label("Open in a tab").id("used-open")))
                .child(h_flex().gap_1p5().items_center().child(StatusDot::new(Tone::Success).id("used-live")).child(Label::new("shop · live").id("used-live-name")))
                .child(h_flex().gap_1p5().items_center().child(StatusDot::new(Tone::Warning).ring().id("used-reconnect")).child(Label::new("LedgerBot is reconnecting…").id("used-reconnect-words"))),
        ))
        .child(SectionHeader::new("marks-tags-header", "Tag").meta("1.2 rem, 11 px medium"))
        .child(line(tags()))
        .child(line(tag_forms()))
        .child(used(
            h_flex().gap_2().items_center().child(Tag::new("Dry run").dashed()).child(Label::new("LedgerBot wants to try a write first on shop").id("used-dry-run")),
        ))
        .child(used(
            h_flex().gap_2().items_center().child(Tag::new("Write").tone(Tone::Warning)).child(Label::new("LedgerBot wants to write on shop").id("used-write")),
        ))
        .child(used(
            h_flex().gap_2().items_center().child(Tag::new("Production").tone(Tone::Danger)).child(Label::new("shop-prod").id("used-production")),
        ))
        .child(used(
            h_flex()
                .gap_2()
                .items_center()
                .child(Label::new("orders_customer_id_idx").id("used-index"))
                .child(Tag::new("UNIQUE").tone(Tone::Normal))
                .child(Tag::new("BTREE").tone(Tone::Normal)),
        ))
        .child(used(
            h_flex()
                .gap_3()
                .items_center()
                .child(EngineBadge::new(Engine::Postgres))
                .child(EngineBadge::new(Engine::MySql))
                .child(EngineBadge::new(Engine::Oracle))
                .child(EngineBadge::new(Engine::Postgres).short())
                .child(EngineBadge::new(Engine::MySql).short())
                .child(EngineBadge::new(Engine::Oracle).short()),
        ))
        .child(SectionHeader::new("marks-keycaps-header", "Keycap").meta("outlined; ⌘ is Ctrl off macOS"))
        .child(line(keycaps()))
        .child(used(
            h_flex()
                .gap_3()
                .items_center()
                .child(h_flex().gap_1().items_center().child(Keycap::text("↑↓")).child(Label::new("move").id("used-move")))
                .child(h_flex().gap_1().items_center().child(Keycap::chord("enter")).child(Label::new("run").id("used-run")))
                .child(h_flex().gap_1().items_center().child(Keycap::chord("escape")).child(Label::new("close").id("used-close")))
                .child(h_flex().gap_1().items_center().child(Keycap::chord("ctrl-r")).child(Label::new("history").id("used-history")))
                .child(h_flex().gap_1().items_center().child(Keycap::chord("secondary-shift-enter")).child(Label::new("Run script").id("used-script"))),
        ))
        .test_support()
        .into_any_element()
}
