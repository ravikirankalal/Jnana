//! Phase 24: three more near-duplicates the screens hand-built. `Chip` (new:
//! the removable pill that states a condition on a view), `FactList` (in the
//! library, with no screen using it yet) and a large `SectionHeader` (the
//! heading of a whole pane). One board: every variant side by side, then each
//! in the place it is used. Nothing here moves a screen; the user approves the
//! board first.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A chip is ink on the neutral tint, on the agent's tint
//!   when an agent set the condition, on the accent fill while its popover is
//!   open; operators and leads are muted ink, a value is ink in the code face.
//!   Facts are muted labels and ink values, a value in a tone's colour only
//!   when it means something (Connected, an error).
//! - Type: 12 px for a chip's words and for facts; 15 px semibold for a pane's
//!   heading, 12 px semibold for a section's (unchanged).
//! - Layout: one chip height (1.4667 rem) with and without its close button;
//!   one label column (6 rem) for every fact list; a pane heading flush with
//!   the pane's own padding, a section header keeping its 0.875 rem inset.
//! - Principles: one bold idea, that a condition on a view is one pill
//!   whatever the condition (a filter, a sort, a grouping, hidden columns), so
//!   what the user can take off always looks the same; restraint elsewhere
//!   (`Tag` still never acts, `CountBadge` stays on a corner, the panels'
//!   13 px titles stay the docked panel's).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a chip
//! per site (filter chip, sort chip, group chip, hidden chip): four hand-built
//! pills differing only in their words, so one `Chip` whose parts (lead, label,
//! detail, value, icon) carry the difference; (2) a `Tag::removable`: a Tag
//! never acts and has no body to click, a chip has both; (3) a pixel
//! `label_width` on `FactList`: the point of the list is one width everywhere,
//! so the two palette lists take its 6 rem rather than keep 8 rem and 5.6 rem;
//! (4) a `Heading` component beside `SectionHeader`: they differ by size
//! and inset only, so `.large()`.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{Caption, Chip, FactList, SectionHeader, Tone};

use crate::{Board, EntryPoint};

/// Where each piece is reached today. All exist: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "a table tab's pill row (⌘⌥T opens the tab): a filter's pill, click to edit it, × to remove it", opens: "the filter chip", new: false },
    EntryPoint { place: "the same pill row, after a sort from a column header's menu (click turns the direction, × removes it)", opens: "the sort chip, with its arrow", new: false },
    EntryPoint { place: "the pill row, after Group by in a column's menu (Q22-4)", opens: "the group chip, with a lead", new: false },
    EntryPoint { place: "the pill row, when columns are hidden from a column's menu (× shows them all again)", opens: "the hidden-columns chip", new: false },
    EntryPoint { place: "the same pills when an agent set the filter, sort or grouping (17l): its tint, until the user changes one", opens: "the agent-tinted chip", new: false },
    EntryPoint { place: "⌘K, a connection row selected: the details under its title", opens: "the fact list (Group, Opens in, Host, Server, Through, Last used)", new: false },
    EntryPoint { place: "⌘K, any other row selected: the preview pane's facts (a table's Rows, a query's Last run, a file's location)", opens: "the fact list, with the Runs strip and the shortcut keycap staying the screen's", new: false },
    EntryPoint { place: "⌘, then a section in Preferences (General, Editor, Results, Scripts, Keyboard shortcuts, About, History, Agents, Terminal)", opens: "the large heading", new: false },
];

pub const CHIPS_FACTS_HEADINGS: Board = Board {
    id: "chips-facts-headings",
    phase: "24",
    title: "Chip, FactList and the pane heading",
    note: "Chip (new, chrome/): the pill that states a condition on a view, with a close button when it can be taken off. Parts: lead (muted, before), label, detail (muted, after: the operator), value (code face), a trailing icon (the sort arrow); tone (neutral, or the agent's tint); selected (the one being edited: the accent fill); tooltip, on_click (the body acts), removable (the close button, named \"Remove {label}\" unless remove_label says better). Tag stays the label that only names a kind and never acts; CountBadge stays on a corner; AllowChip stays the agent's (its own menu and Revoke). \
           FactList (already in the library; used inside the Agent panel's rows, no screen yet): two palette lists move to it, the rest stay. \
           SectionHeader.large(): the title of a whole pane at 15 px with no inset of its own; the section header is unchanged. \
           \
           Chip sites (4 hand-built pills in 1 function, 0 elsewhere): query/table_query/render.rs:208 filter (one per filter), :240 sort, :274 group, :296 hidden. Grepped and not chips: the close buttons of the lost-strip, merge notice, session notice, twin notice, apply notice (a dismiss on a band: IconButton, a later pass), the jump-host rows (a row with a number, a field's own), the terminal settings' remove (a value with its undo), the filter panel's remove-condition (a row of pickers). \
           What shifts, Chip: the close button goes from the kit's ghost xsmall Button (20 px) with an accessible name only to the library's IconButton (the same ghost xsmall 20 px) with the name as its tooltip too, so hovering × now says \"Remove filter on status\"; its accessible names keep their words through remove_label (\"Remove filter on {column}\", \"Remove sort\", \"Stop grouping\", \"Show hidden columns\"), and a chip without one is \"Remove {label}\"; ids move from filter-chip-{ix}, remove-filter-{ix}, sort-chip, remove-sort, group-chip, remove-group, hidden-chip, show-hidden to the chip's id with -body and -remove suffixes (tests and the automation that click them change with the screen); the chip gets a body id and a spoken name (\"status is 'paid'\"; before only its pieces were named); the sort chip's arrow stays muted, now beside the label by the chip's own gap; the hidden chip, which had no body padding on the left, takes the same 0.5 rem as the others (it was pl_2 too, nothing moves); the agent tint is Tone::Agent.tint as today; selected is new (the filter chip being edited shows the accent fill: today no chip says its popover is open, the + Filter button does). Nothing else changes: 22 px tall, 12 px words, 0.5 rem before, the close button's 2 px from the end. \
           \
           FactList sites (4 found, 2 move): app/palette/view/conns.rs:375 (a connection's details: label column 8 rem to 6 rem, words 13 px to 12 px, row gap 0.4 rem to 0.125 rem, values wrap as before) and app/palette/view/preview_pane.rs:264 (the preview's facts: label column 5.6 rem to 6 rem, and a value that is long mono SQL or a path now takes the full width under its label; the screen's rows with the Runs tick strip and the Shortcut keycap are not text, so those two lines stay the screen's under the list, and the list's `truncate` on values is lost: a long value wraps). Not moved: connections/start_view.rs:446 `detail` (6 pairs laid out three across with the label above the value: a stacked grid, not a list; FactList would need a `stacked` form, and nothing else wants it, so it stays), app/preferences/history.rs:256 (one sentence of usage, not facts), explorer/inspector.rs:1018 (a MetaLine of counts), query/tab/waiting.rs:70 (a table of process rows). FactList itself is not changed. \
           \
           Heading sites (SectionHeader.large(), 13 found, 11 move): app/preferences.rs:217 `heading` (General, Editor, Results, Scripts, Keyboard shortcuts, About: 6) and :524 (Where your data lives), preferences/history.rs:347 (History), preferences/agents.rs:59 (Agents: it also holds an info mark and the Let agents connect switch, which a header cannot: it stays the screen's header with the same title words), preferences/terminal.rs:353 (Terminal), merge.rs:363 (Same database saved twice: the sheet's title, in the kit's sheet header), app/workspace/restore_ui.rs:641 (a centred notice's headline: not a pane heading, stays), connections/start_view.rs:499 (Connect to a database: 20 px, the page's one display title, stays), and three 13 px titles in Preferences (suggestions.rs:103, names.rs:102, history.rs:299 Clear history): sub-sections, so they stay SectionHeader plain. The left panels (Database, Scripts, Agent, Activity, Connections) are not hand-built larger: their titles are PanelBar and DockedPanel's, 13 px, and stay. What shifts, heading: the title 15 px as before; a Preferences heading used to have no padding of its own and now has 0.25 rem below it (the gap to what follows grows by that, before only the page's gap); a Label replaces a div, so the title is in the accessibility tree (an id like prefs-history-label). Nothing moves left or right (the large header takes no inset).",
    entry_points: OPENS,
    size: (780., 1120.),
    root: "chips-facts-headings",
    render: chips_facts_headings,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).p_2().child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

/// A chip row as the table tab draws it: the table's name, then the chips.
fn pill_row(chips: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().gap_1p5().items_center().flex_wrap().children(chips).into_any_element()
}

fn chips(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "ch-filter",
            24.,
            "A filter: label, operator, value; click edits, × removes",
            pill_row(vec![
                Chip::new("ch-f1", "status").detail("is").value("'paid'").tooltip("Edit filter").on_click(|_, _, _| {}).removable(|_, _, _| {}).remove_label("Remove filter on status").into_any_element(),
                Chip::new("ch-f2", "shipped_at").detail("is empty").tooltip("Edit filter").on_click(|_, _, _| {}).removable(|_, _, _| {}).remove_label("Remove filter on shipped_at").into_any_element(),
                Chip::new("ch-f3", "total").detail(">").value("100").tooltip("Edit filter").on_click(|_, _, _| {}).removable(|_, _, _| {}).remove_label("Remove filter on total").into_any_element(),
            ]),
            cx,
        ),
        cell(
            "ch-sort-group",
            24.,
            "A sort (its arrow), a grouping (a lead) and hidden columns",
            pill_row(vec![
                Chip::new("ch-s1", "placed_at").icon(AppIcon::SortDown).tooltip("Sorted descending").on_click(|_, _, _| {}).removable(|_, _, _| {}).remove_label("Remove sort").into_any_element(),
                Chip::new("ch-g1", "region").lead("Grouped by").removable(|_, _, _| {}).remove_label("Stop grouping").into_any_element(),
                Chip::new("ch-h1", "3 hidden").removable(|_, _, _| {}).remove_label("Show hidden columns").into_any_element(),
            ]),
            cx,
        ),
        cell(
            "ch-meaning",
            24.,
            "By meaning: set by an agent, the one being edited, and one that cannot be taken off",
            pill_row(vec![
                Chip::new("ch-a1", "status").detail("is").value("'paid'").tone(Tone::Agent).removable(|_, _, _| {}).into_any_element(),
                Chip::new("ch-a2", "region").lead("Grouped by").tone(Tone::Agent).removable(|_, _, _| {}).into_any_element(),
                Chip::new("ch-e1", "total").detail(">").value("100").selected(true).on_click(|_, _, _| {}).removable(|_, _, _| {}).into_any_element(),
                Chip::new("ch-p1", "orders").mono().into_any_element(),
            ]),
            cx,
        ),
    ]
}

fn chips_used(cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    vec![cell(
        "ch-used",
        50.,
        "A table tab's pill row: the table, a filter, a sort, a grouping (the + Filter and Limit buttons after them stay the screen's)",
        h_flex().w_full().gap_1p5().items_center().child(
            Label::new("shop.orders").id("ch-used-name").text_xs().text_color(theme.muted_foreground).px_1().font_family(theme.mono_font_family.clone()),
        )
        .child(Chip::new("ch-used-f", "status").detail("is").value("'paid'").tooltip("Edit filter").on_click(|_, _, _| {}).removable(|_, _, _| {}).remove_label("Remove filter on status"))
        .child(Chip::new("ch-used-s", "placed_at").icon(AppIcon::SortDown).tooltip("Sorted descending").on_click(|_, _, _| {}).removable(|_, _, _| {}).remove_label("Remove sort"))
        .child(Chip::new("ch-used-g", "region").lead("Grouped by").removable(|_, _, _| {}).remove_label("Stop grouping")),
        cx,
    )]
}

fn facts(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "fl-conn",
            24.,
            "The palette's connection details: Group, Opens in, Host, Server, Through, Last used",
            FactList::new("fl-conn-list")
                .fact("Group", "Work / Staging")
                .fact("Opens in", "public")
                .fact_mono("Host", "localhost:5432")
                .fact("Server", "PostgreSQL 16.4")
                .fact("Through", "SSH deploy@bastion:2222")
                .fact("Last used", "yesterday"),
            cx,
        ),
        cell(
            "fl-preview",
            24.,
            "The palette's preview: a table (Kind, Rows) and a failed run",
            v_flex()
                .gap_3()
                .child(FactList::new("fl-preview-table").fact("Kind", "Table").fact("Rows", "12,480"))
                .child(FactList::new("fl-preview-run").fact_tone("Last run", "2 min ago, failed: column \"stat\" does not exist", Tone::Danger).fact_mono("File", "~/queries/orders/by_status.sql")),
            cx,
        ),
    ]
}

fn headings(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "hd-compare",
            24.,
            "A section header (12 px, inset) and a pane heading (15 px, flush)",
            v_flex().child(SectionHeader::new("hd-section", "Agent activity").meta("since 16:39")).child(SectionHeader::new("hd-pane", "History").large()),
            cx,
        ),
        cell(
            "hd-prefs",
            24.,
            "A Preferences pane: the heading, its sentence, then the settings (the pane's padding insets the heading)",
            v_flex().gap_1().px_2().child(SectionHeader::new("hd-prefs-history", "History").large()).child(Caption::new(
                "hd-prefs-note",
                "Every run of every query is kept: its SQL, when it ran and how it ended. Nothing leaves this machine.",
            )),
            cx,
        ),
        cell(
            "hd-meta",
            24.,
            "A large heading with quiet words at its end",
            v_flex().px_2().child(SectionHeader::new("hd-prefs-about", "About").large().meta("0.1.0-alpha.10")),
            cx,
        ),
    ]
}

fn chips_facts_headings(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(CHIPS_FACTS_HEADINGS.root)
        .w_full()
        .child(SectionHeader::new("cfh-chips-header", "Chip").meta("a condition on a view, with its close button"))
        .child(line(chips(cx)))
        .child(SectionHeader::new("cfh-chips-used-header", "Chip, where it is used").meta("table tab"))
        .child(line(chips_used(cx)))
        .child(SectionHeader::new("cfh-facts-header", "FactList").meta("one label width everywhere (6 rem)"))
        .child(line(facts(cx)))
        .child(SectionHeader::new("cfh-headings-header", "Pane heading").meta("SectionHeader.large()"))
        .child(line(headings(cx)))
        .test_support()
        .into_any_element()
}
