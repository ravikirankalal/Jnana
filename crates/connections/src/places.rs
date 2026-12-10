//! The places column (boards `ConnStart*`): where Jnana looks, with the
//! scan's progress and Stop, and the small Where Jnana looks dialog that
//! shows the same list with Scan again.

use std::time::SystemTime;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Theme, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress as ProgressBar,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};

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

/// The mark before a place: ✓ read and found some, ○ being read, · waiting,
/// – nothing there.
fn mark(place: &PlaceStatus) -> &'static str {
    match place.state {
        PlaceState::Done if place.found > 0 => "✓",
        PlaceState::Done | PlaceState::Stopped => "–",
        PlaceState::Looking => "○",
        PlaceState::Waiting => "·",
    }
}

/// What a place's row says at its right: the count, the note, "reading…".
fn trailing(place: &PlaceStatus) -> SharedString {
    match place.state {
        PlaceState::Looking => "reading…".into(),
        PlaceState::Waiting => "".into(),
        PlaceState::Stopped => "stopped".into(),
        // The narrow column shows how many were found; a note ("Not
        // installed", "password from the container") only when none were.
        // Where Jnana looks shows the notes in full.
        PlaceState::Done => match (&place.note, place.found) {
            (Some(note), 0) => note.clone().into(),
            (None, 0) => "none".into(),
            (_, n) => n.to_string().into(),
        },
    }
}

/// The column's head: "Looking in 17 places  5 of 17 · Stop" while a scan
/// runs, else "Looked in 17 places  3 days ago"; then the bar.
pub fn header(progress: &Progress, discovery: &Entity<Discovery>, theme: &Theme, cx: &App) -> impl IntoElement + use<> {
    let total = progress.total;
    // A scan ran, this run or before (its end time may not be kept), as the
    // Connections page and the palette read it (QA 11e).
    let scanned = discovery.read(cx).has_scanned() || progress.done > 0 || progress.finished_at.is_some();
    let title = if crate::discovery::scanning_off() && !progress.running { OFF_TITLE.to_string() } else { header_title(progress.running, scanned, total) };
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
        .child(ProgressBar::new("places-progress").xsmall().value(value).accessibility_label("Places read"))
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

/// The list of places, one row each.
pub fn rows(progress: &Progress, theme: &Theme) -> impl IntoElement + use<> {
    v_flex().gap_0p5().children(progress.places.iter().map(|place| {
        let quiet = matches!(place.state, PlaceState::Waiting | PlaceState::Stopped)
            || (place.state == PlaceState::Done && place.found == 0);
        let looking = place.state == PlaceState::Looking;
        let mark_color = match place.state {
            PlaceState::Done if place.found > 0 => theme.success,
            _ => theme.muted_foreground,
        };
        h_flex()
            .id(SharedString::from(format!("place-{}", place.id)))
            .h(rems(1.375))
            .gap_2()
            .text_sm()
            .child(div().w(rems(0.75)).flex_none().text_color(mark_color).child(mark(place)))
            .child(
                div()
                    .flex_1()
                    .min_w(rems(6.))
                    .truncate()
                    .when(quiet, |d| d.text_color(theme.muted_foreground))
                    .when(looking, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(place.label),
            )
            // The note gives way before the place's name does.
            .child(div().flex_shrink_0().min_w_0().max_w(rems(7.5)).truncate().text_xs().text_color(theme.muted_foreground).child(trailing(place)))
    }))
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

/// What a place's Found column says: "9 · 7 with passwords", "Not installed".
fn found_text(place: &PlaceStatus) -> String {
    match (place.state, place.found, &place.note) {
        (PlaceState::Done, 0, Some(note)) => note.clone(),
        (PlaceState::Done, 0, None) => "None".into(),
        (PlaceState::Done, n, Some(note)) => format!("{n} · {note}"),
        (PlaceState::Done, n, None) => n.to_string(),
        (PlaceState::Looking, ..) => "Reading…".into(),
        (PlaceState::Stopped, ..) => "Stopped".into(),
        (PlaceState::Waiting, ..) => "Not read yet".into(),
    }
}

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
        let count = |id: &str| progress.places.iter().find(|p| p.id == id).map(|p| p.found).unwrap_or(0);
        let dirs: Vec<String> = d.project_dirs().iter().filter(|p| p.is_dir()).map(|p| tilde(p)).collect();
        let dirs = if dirs.is_empty() { "~/code, ~/src, ~/projects, ~/dev".to_string() } else { dirs.join(", ") };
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
            format!(".env, docker-compose.yml, database.yml in {dirs} · found {}", count("projects")),
            d.is_project_folders(),
            |d, on, cx| d.set_project_folders(on, cx),
            &theme,
        );
        let mut table: Vec<AnyElement> = Vec::new();
        let mut group = None;
        for place in &progress.places {
            if group != Some(place.group) {
                group = Some(place.group);
                table.push(
                    div()
                        .px_3()
                        .py_1()
                        .bg(theme.muted)
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(place.group.label())
                        .into_any_element(),
                );
            }
            let full: SharedString = place.paths.iter().take(2).map(|p| tilde(p)).collect::<Vec<_>>().join(", ").into();
            // Long paths lose their middle, never the file name; the full
            // path shows on hover (QA #7).
            let where_ = place.paths.iter().take(2).map(|p| middle_ellipsis(&tilde(p), 44)).collect::<Vec<_>>().join(", ");
            let found: AnyElement = if place.id == "dbeaver" && unread {
                h_flex()
                    .gap_2()
                    .child(div().text_color(theme.muted_foreground).child(found_text(place)))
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
                    .child(found_text(place))
                    .into_any_element()
            };
            table.push(
                h_flex()
                    .id(SharedString::from(format!("where-{}", place.id))).test_support()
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
                            .truncate()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .when(!full.is_empty(), |d| {
                                let tip = full.clone();
                                d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                            })
                            .child(where_),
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
                            .child("Only read, on this computer; nothing is changed there and nothing leaves it. Switch off what you’d rather Jnana didn’t read."),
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
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Scans when Jnana starts for the first time and when you choose Scan again."),
                    )
                    .when(!running, |row| {
                        row.child(
                            Button::new("where-scan-again")
                                .outline()
                                .label("Scan again")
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
            )
    });
}

#[cfg(test)]
mod tests {
    use super::{header_title, middle_ellipsis};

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
