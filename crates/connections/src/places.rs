//! The places Jnana reads, in words: what a scan's title says and what came
//! of each place, the one source for the start view's log and for the Where
//! Jnana looks dialog (board ConnFindSources), which is here too: every place,
//! its switches, the scan's progress and Stop, and Scan again.
//!
//! Not here: the start view's log as drawn (`crate::start_view`).

use std::time::SystemTime;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Theme, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress as KitProgress,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};

use jnana_ui::system::SectionHeader;

use crate::discovery::{Discovery, PlaceState, PlaceStatus, Progress};

/// "just now", "4 min ago", "3 hours ago", "yesterday", "3 days ago".
pub fn ago(at: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(at).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..7200 => "1 hour ago".into(),
        7200..86400 => format!("{} hours ago", secs / 3600),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86400),
    }
}

/// The dialog's head while it scans: "Looking in 17 places  5 of 17 · Stop" while a scan
/// runs, else "Looked in 17 places  3 days ago"; then the bar.
pub fn header(progress: &Progress, discovery: &Entity<Discovery>, theme: &Theme, cx: &App) -> impl IntoElement + use<> {
    let total = progress.total;
    // A scan ran, this run or before (its end time may not be kept), as the
    // Connections page and the palette read it (QA 11e).
    let scanned = discovery.read(cx).has_scanned() || progress.done > 0 || progress.finished_at.is_some();
    let title = scan_title(progress, scanned);
    let right: AnyElement = if progress.running {
        let discovery = discovery.clone();
        h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(format!("{} of {total} ·", progress.done))
            .child(
                Button::new("places-stop")
                    .ghost()
                    .xsmall()
                    .label("Stop")
                    .on_click(move |_, _, cx| discovery.update(cx, |d, cx| d.stop(cx))),
            )
            .into_any_element()
    } else {
        div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .children(progress.finished_at.map(ago))
            .into_any_element()
    };
    let value = if progress.running { progress.fraction() * 100. } else if progress.finished_at.is_some() { 100. } else { 0. };
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .justify_between()
                .min_h(rems(1.5))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(right),
        )
        .child(KitProgress::new("places-progress").xsmall().value(value).accessibility_label("Places read"))
}

/// The line that heads a scan: looking, looked, stopped part way, never
/// looked, or looking switched off with no earlier result to show.
pub(crate) fn scan_title(progress: &Progress, scanned: bool) -> String {
    if progress.running {
        return header_title(true, scanned, progress.total);
    }
    if crate::discovery::scanning_off() && progress.finished_at.is_none() {
        return OFF_TITLE.to_string();
    }
    // Stopped now, or (read back at a later start) finished with places unread.
    let stopped = progress.places.iter().any(|p| p.state == PlaceState::Stopped)
        || (progress.finished_at.is_some() && progress.done > 0 && progress.done < progress.total);
    if stopped {
        format!("Stopped after {} of {}", progress.done, progress.total)
    } else {
        header_title(false, scanned, progress.total)
    }
}

/// How one place stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Came {
    Found,
    Nothing,
    Unread,
    Off,
    Reading,
    Waiting,
    NotRead,
}

/// What came of a place: its state, the few words at its line's end and,
/// where they don't say it all, the reader's own note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub came: Came,
    pub words: String,
    pub detail: Option<String>,
}

/// A note longer than this would squeeze the place's name out of a column.
const SHORT_NOTE: usize = 18;

/// Whether a reader's note says it failed (the readers word their errors so).
fn says_unreadable(note: &str) -> bool {
    let note = note.to_lowercase();
    ["couldn't", "couldn’t", "too large", "isn't valid"].iter().any(|sign| note.contains(sign))
}

/// What came of `place`; `running`: the scan is still under way.
pub(crate) fn outcome(place: &PlaceStatus, running: bool) -> Outcome {
    let say = |came, words: &str, detail: Option<String>| Outcome { came, words: words.to_string(), detail };
    match place.state {
        PlaceState::Looking if running => say(Came::Reading, "reading…", None),
        PlaceState::Waiting if running => say(Came::Waiting, "", None),
        PlaceState::Looking | PlaceState::Waiting | PlaceState::Stopped => say(Came::NotRead, "not read", None),
        PlaceState::Done => match (place.found, place.note.as_deref()) {
            (0, None) => say(Came::Nothing, "none", None),
            (0, Some("Switched off")) => say(Came::Off, "Switched off", None),
            (0, Some(note)) if place.timed_out || says_unreadable(note) => say(Came::Unread, "Couldn’t be read", Some(note.to_string())),
            (0, Some(note)) if note.chars().count() <= SHORT_NOTE => say(Came::Nothing, note, None),
            (0, Some(note)) => say(Came::Nothing, "none", Some(note.to_string())),
            // Ports says how many are open.
            (_, Some(note)) if note.ends_with(" open") => say(Came::Found, note, None),
            (n, note) => say(Came::Found, &n.to_string(), note.map(str::to_string)),
        },
    }
}

/// The places header while looking is switched off for this run
/// (`JNANA_NO_DISCOVERY`; last QA: it said "17 places to look in").
pub(crate) const OFF_TITLE: &str = "Looking is off for this run";

/// "Looking in 17 places", "Looked in 17 places", or before any scan
/// "17 places to look in".
pub(crate) fn header_title(running: bool, scanned: bool, total: usize) -> String {
    if running {
        format!("Looking in {total} places")
    } else if scanned {
        format!("Looked in {total} places")
    } else {
        format!("{total} places to look in")
    }
}

/// `text` cut to `max` characters by dropping its middle:
/// "~/Library/…/DBeaverData/workspace6".
pub fn middle_ellipsis(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max || max < 5 {
        return text.to_string();
    }
    let tail = (max - 1) * 3 / 5;
    let head = max - 1 - tail;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// `~/…` for a path under the home folder.
fn tilde(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// What a place's Found column says: the log's words, with the reader's note
/// in full ("9 · 7 with passwords", "Couldn’t be read: …").
fn found_text(place: &PlaceStatus, running: bool) -> String {
    let said = outcome(place, running);
    match (said.came, said.detail) {
        (Came::Waiting, _) => "waiting".into(),
        (Came::Found, Some(detail)) => format!("{} · {detail}", said.words),
        (Came::Unread, Some(detail)) => format!("{}: {detail}", said.words),
        (Came::Nothing, Some(detail)) => detail,
        _ => said.words,
    }
}

/// A place as a screen reader says it: its name, its state, what came of it
/// and where it reads.
fn spoken(place: &PlaceStatus, running: bool, paths: &str) -> String {
    let state = match outcome(place, running).came {
        Came::Found => "done",
        Came::Nothing => "nothing there",
        Came::Unread => "failed",
        Came::Off => "left out",
        Came::Reading => "under way",
        Came::Waiting => "waiting",
        Came::NotRead => "not tried",
    };
    let reads = if paths.is_empty() { "no files".to_string() } else { paths.to_string() };
    format!("{}, {state}, {}, reads {reads}", place.label, found_text(place, running))
}

/// What a scan does, as the dialog says it.
const WHAT_HAPPENS: &str = "These places are only read. Jnana signs in once to databases on this computer to see whether it can, and changes nothing. Switch off what you’d rather Jnana didn’t read.";

/// The Where Jnana looks dialog (board ConnFindSources): the two switches,
/// then every place with where it reads and what it found or why not.
struct WhereJnanaLooks {
    _discovery: Subscription,
}

impl WhereJnanaLooks {
    fn switch_card(
        id: &'static str,
        title: &'static str,
        text: String,
        on: bool,
        set: fn(&mut Discovery, bool, &mut Context<Discovery>),
        theme: &Theme,
    ) -> impl IntoElement + use<> {
        h_flex()
            .id(id)
            .test_support()
            .flex_1()
            .min_w_0()
            .gap_3()
            .px_3()
            .py_2p5()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(text)),
            )
            .child(
                gpui_kit::component::switch::Switch::new(SharedString::from(format!("{id}-switch")))
                    .checked(on)
                    .accessibility_label(title)
                    .on_click(move |checked: &bool, _, cx| {
                        let checked = *checked;
                        Discovery::global(cx).update(cx, |d, cx| set(d, checked, cx));
                    }),
            )
    }
}

impl Render for WhereJnanaLooks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let discovery = Discovery::global(cx);
        let d = discovery.read(cx);
        let progress = d.progress().clone();
        let unread = d.dbeaver_unread();
        let missing = d.scripts_missing() > 0;
        let count = |id: &str| progress.places.iter().find(|p| p.id == id).map(|p| p.found).unwrap_or(0);
        let dirs: Vec<String> = d.project_dirs().iter().filter(|p| p.is_dir()).map(|p| tilde(p)).collect();
        let dirs = if dirs.is_empty() { "none of the usual project folders is here".to_string() } else { dirs.join(", ") };
        let shell = Self::switch_card(
            "where-shell-history",
            "Shell history",
            format!("psql, mysql, sqlplus commands: hosts and users, never passwords · found {}", count("shell_history")),
            d.is_shell_history(),
            |d, on, cx| d.set_shell_history(on, cx),
            &theme,
        );
        let projects = Self::switch_card(
            "where-project-folders",
            "Project folders",
            format!(".env files, .envrc, compose files and database.yml in {dirs} · found {}", count("projects")),
            d.is_project_folders(),
            |d, on, cx| d.set_project_folders(on, cx),
            &theme,
        );
        let mut table: Vec<AnyElement> = Vec::new();
        let mut group = None;
        for place in &progress.places {
            if group != Some(place.group) {
                group = Some(place.group);
                table.push(SectionHeader::new(format!("where-group-{}", place.group.label()), place.group.label()).band().into_any_element());
            }
            // Every path it reads is listed. Long ones lose their middle,
            // never the file name; the full paths show on hover (QA #7).
            let paths: Vec<String> = place.paths.iter().map(|p| tilde(p)).collect();
            let full: SharedString = paths.join(", ").into();
            let said = spoken(place, progress.running, &full);
            let found: AnyElement = if place.id == "dbeaver" && (unread || missing) {
                // The words about missing scripts are long: whole, with the
                // button under them.
                let row = if missing { v_flex().items_start().gap_1() } else { h_flex().gap_2() };
                row.child(div().text_color(theme.muted_foreground).child(found_text(place, progress.running)))
                    .child(
                        Button::new("where-import-dbeaver")
                            .outline()
                            .xsmall()
                            .label("Import from DBeaver…")
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                                // Once this dialog is gone, so the import opens at once (QA #4).
                                window.defer(cx, |window, cx| crate::doors::open_import_dbeaver(window, cx));
                            }),
                    )
                    .into_any_element()
            } else {
                div()
                    .truncate()
                    .when(place.found == 0, |d| d.text_color(theme.muted_foreground))
                    .child(found_text(place, progress.running))
                    .into_any_element()
            };
            table.push(
                h_flex()
                    .id(SharedString::from(format!("where-{}", place.id))).test_support()
                    .role(Role::ListItem)
                    .aria_label(said)
                    .px_3()
                    .py_1p5()
                    .gap_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_sm()
                    .child(div().w(rems(15.)).flex_none().truncate().child(place.label))
                    .child(
                        div()
                            .id(SharedString::from(format!("where-path-{}", place.id)))
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .when(!full.is_empty(), |d| {
                                let tip = full.clone();
                                d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                            })
                            .children(paths.iter().map(|p| div().truncate().child(middle_ellipsis(p, 44)))),
                    )
                    .child(div().w(rems(14.)).flex_none().min_w_0().child(found))
                    .into_any_element(),
            );
        }
        v_flex()
            .id("where-jnana-looks").test_support()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Every place Jnana reads for connections"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(WHAT_HAPPENS),
                    ),
            )
            .child(h_flex().gap_3().child(shell).child(projects))
            .when(progress.running, |col| col.child(header(&progress, &discovery, &theme, cx)))
            .child(
                v_flex()
                    .id("where-table")
                    .max_h(rems(20.))
                    .overflow_y_scroll()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .px_3()
                            .py_1p5()
                            .gap_3()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(div().w(rems(15.)).flex_none().child("Source"))
                            .child(div().flex_1().child("Where"))
                            .child(div().w(rems(14.)).flex_none().child("Found")),
                    )
                    .children(table),
            )
    }
}

/// Opens Where Jnana looks… over the window.
pub fn open_where_jnana_looks(window: &mut Window, cx: &mut App) {
    let discovery = Discovery::global(cx);
    let view = cx.new(|cx| WhereJnanaLooks { _discovery: cx.observe(&discovery, |_, _, cx| cx.notify()) });
    let width = rems(58.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, cx| {
        let progress = Discovery::global(cx).read(cx).progress().clone();
        let running = progress.running;
        let total: usize = progress.places.iter().map(|p| p.found).sum();
        let with = progress.places.iter().filter(|p| p.found > 0).count();
        let theme = cx.theme().clone();
        let scan = Discovery::global(cx);
        dialog
            .w(width)
            .title(
                h_flex()
                    .gap_3()
                    .child("Where Jnana looks")
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(format!("{total} databases in {with} places")),
                    ),
            )
            .child(view.clone())
            .footer(jnana_ui::system::Answers::new(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Looks when Jnana starts for the first time and when you choose Look again."),
                    )
                    .when(!running, |row| {
                        row.child(
                            Button::new("where-scan-again")
                                .outline()
                                .label("Look again")
                                .disabled(crate::discovery::scanning_off())
                                .on_click(move |_, _, cx| scan.update(cx, |d, cx| d.scan_again(cx))),
                        )
                    })
                    .child(
                        Button::new("where-done")
                            .primary()
                            .label("Done")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            ))
    });
}

#[cfg(test)]
mod tests {
    use jnana_db::found::PlaceGroup;

    use super::{Came, PlaceState, PlaceStatus, header_title, middle_ellipsis, open_where_jnana_looks, outcome};

    /// Every row of Where Jnana looks is in the tree with its state, what
    /// came of it and all the paths it reads.
    #[gpui_kit::test]
    fn where_jnana_looks_reads_out_each_place(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            crate::model::init_for_test(cx);
            cx.set_reduce_motion(true);
        });
        let (window, _) = cx.update(|cx| {
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1200.), px(900.))))), ..Default::default() };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Blank)).expect("open the test window")
        });
        cx.update(|cx| {
            crate::Discovery::global(cx).update(cx, |d, cx| {
                d.begin_simulated(cx);
                d.apply(jnana_db::found::ScanEvent::PlaceDone { place: "dbeaver", found: 2, note: None }, cx);
                d.stop(cx);
            })
        });
        cx.update_window(window, |_, window, cx| open_where_jnana_looks(window, cx)).unwrap();
        cx.run_until_parked();
        let places = cx.update(|cx| crate::Discovery::global(cx).read(cx).progress().places.clone());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for place in &places {
                let row = window.find(gpui_kit::SharedString::from(format!("where-{}", place.id)));
                let said = row.label().unwrap_or_default();
                let state = if place.id == "dbeaver" { "done, 2" } else { "not tried, not read" };
                assert!(said.starts_with(&format!("{}, {state}, reads ", place.label)), "{said}");
                for path in &place.paths {
                    assert!(said.contains(&super::tilde(path)), "every path it reads: {said}");
                }
            }
        })
        .unwrap();
    }

    struct Blank;

    impl gpui_kit::Render for Blank {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            gpui_kit::Styled::size_full(gpui_kit::div())
        }
    }

    #[test]
    fn what_came_of_a_place_in_words() {
        let place = |state, found, note: Option<&str>| PlaceStatus { id: "x", label: "X", group: PlaceGroup::SqlClients, state, found, note: note.map(str::to_string), paths: Vec::new(), timed_out: false };
        // A place not read to its end, by its state and not by its words.
        let slow = PlaceStatus { timed_out: true, ..place(PlaceState::Done, 0, Some("stopped after 10 s")) };
        assert_eq!(outcome(&slow, false).came, Came::Unread);
        let said = |state, found, note, running| {
            let o = outcome(&place(state, found, note), running);
            (o.came, o.words)
        };
        let done = |found, note| said(PlaceState::Done, found, note, false);
        assert_eq!(done(2, Some("2 with passwords")), (Came::Found, "2".into()));
        assert_eq!(done(3, Some("3 open")), (Came::Found, "3 open".into()));
        assert_eq!(done(0, Some("Not installed")), (Came::Nothing, "Not installed".into()));
        assert_eq!(done(0, Some("No forwards to a database port")), (Came::Nothing, "none".into()));
        assert_eq!(done(0, Some("couldn't read ~/.pgpass (denied)")), (Came::Unread, "Couldn’t be read".into()));
        assert_eq!(done(0, Some("Switched off")), (Came::Off, "Switched off".into()));
        assert_eq!(said(PlaceState::Looking, 0, None, true), (Came::Reading, "reading…".into()));
        assert_eq!(said(PlaceState::Waiting, 0, None, true), (Came::Waiting, String::new()));
        assert_eq!(said(PlaceState::Stopped, 0, None, false), (Came::NotRead, "not read".into()));
        assert_eq!(said(PlaceState::Waiting, 0, None, false), (Came::NotRead, "not read".into()), "no turn to wait for");
    }

    #[test]
    fn the_header_says_looked_only_once_a_scan_ran() {
        assert_eq!(header_title(true, false, 17), "Looking in 17 places");
        assert_eq!(header_title(false, true, 17), "Looked in 17 places");
        assert_eq!(header_title(false, false, 17), "17 places to look in");
    }

    #[test]
    fn long_paths_keep_their_ends() {
        assert_eq!(middle_ellipsis("~/short", 20), "~/short");
        let cut = middle_ellipsis("~/Library/Application Support/DBeaverData/workspace6", 24);
        assert_eq!(cut.chars().count(), 24);
        assert!(cut.starts_with("~/Lib") && cut.ends_with("workspace6") && cut.contains('…'));
    }
}
