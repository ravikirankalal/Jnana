//! The scan's log on the start view (board `start-view`): the scan's line and
//! progress, Stop or Scan again, Where Jnana looks…, every place in its group
//! with what came of it, and on the first start what Jnana does with what it
//! reads. A column beside the list, or across the page's foot where there is
//! no room for both.
//!
//! Not here: the words for a place and a scan (`crate::places`, which the
//! Where Jnana looks dialog shares), or whether it is open (`start_view`).

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, rems,
};
use jnana_db::found::PlaceGroup;
use jnana_ui::AppIcon;
use jnana_ui::system::{Caption, IconButton, LogStep, ScanStrip, StepLog};

use super::{StartView, TARGET, small};
use crate::discovery::{Discovery, Progress};
use crate::places::{self, Came};

/// The log's column (rem): 255 px.
pub(super) const LOG: f32 = 17.;

/// What a scan does, said on the first start.
const PROMISE: &str = "Jnana only reads these places, then signs in once to databases on this computer to see whether it can. It changes nothing.";

/// What the log draws from.
pub(super) struct Shown<'a> {
    pub progress: &'a Progress,
    /// The places are listed (always while a scan runs).
    pub open: bool,
    /// The first start, with a scan to speak of.
    pub first: bool,
    /// A scan has run, this run or before.
    pub scanned: bool,
}

impl Shown<'_> {
    /// "at 10:42", "3 days ago"; nothing before any scan.
    fn when(&self) -> Option<String> {
        let at = self.progress.finished_at?;
        let recent = at.elapsed().is_ok_and(|e| e.as_secs() < 12 * 3600);
        Some(if recent { format!("at {}", jnana_ui::status::clock(at)) } else { places::ago(at) })
    }
}

/// The places of `groups`, each with what came of it.
fn places_of(id: &'static str, groups: &[PlaceGroup], progress: &Progress) -> StepLog {
    let mut log = StepLog::apart(id, "Places Jnana reads");
    let mut group = None;
    for place in progress.places.iter().filter(|p| groups.contains(&p.group)) {
        if group != Some(place.group) {
            group = Some(place.group);
            log = log.heading(place.group.label());
        }
        let said = places::outcome(place, progress.running);
        let label = place.label;
        log = log.step(match said.came {
            Came::Found => LogStep::passed(label).end(said.words),
            Came::Nothing => LogStep::nothing(label).end(said.words),
            Came::Unread => LogStep::failed(label).end(said.words).help(said.detail.unwrap_or_default()),
            Came::Off => LogStep::left_out(label).end(said.words),
            Came::Reading => LogStep::running(label).end(said.words),
            Came::Waiting => LogStep::waiting(label),
            Came::NotRead => LogStep::not_tried(label).end(said.words),
        });
    }
    log
}

/// Stop while a scan runs, else Scan again; then Where Jnana looks….
fn buttons(running: bool) -> AnyElement {
    let off = crate::discovery::scanning_off();
    let first: Button = if running {
        small("start-stop", "Stop").on_click(|_, _, cx| {
            if let Some(d) = Discovery::try_global(cx) {
                d.update(cx, |d, cx| d.stop(cx));
            }
        })
    } else {
        let again = small("start-again", "Look again").disabled(off).on_click(|_, _, cx| {
            if let Some(d) = Discovery::try_global(cx) {
                d.update(cx, |d, cx| d.scan_again(cx));
            }
        });
        if off { again.tooltip("Looking for databases is off for this run (JNANA_NO_DISCOVERY).") } else { again }
    };
    let looks = small("start-where", "Where Jnana looks…").on_click(|_, window, cx| places::open_where_jnana_looks(window, cx));
    h_flex().flex_none().gap_1().items_center().child(first).child(looks).into_any_element()
}

fn fold(open: bool, cx: &mut Context<StartView>) -> IconButton {
    let (icon, label) = if open { (AppIcon::Expanded, "Hide places") } else { (AppIcon::Collapsed, "Show places") };
    IconButton::in_bar("start-fold", icon, label).expanded(open).on_click(cx.listener(move |this, _, _, cx| this.fold_log(!open, cx)))
}

fn promise() -> Caption {
    Caption::new("start-promise", PROMISE)
}

fn strip(progress: &Progress) -> ScanStrip {
    ScanStrip::new("start-scan", places::header_title(true, true, progress.total))
        .count(format!("{} of {}", progress.done, progress.total))
        .progress(progress.fraction())
}

/// The log beside the list. Its first line has one height, running or over,
/// so the places under it stay where they are when the scan ends.
pub(super) fn beside(shown: &Shown, cx: &mut Context<StartView>) -> AnyElement {
    let running = shown.progress.running;
    let first: AnyElement = if running {
        div().w_full().child(strip(shown.progress)).into_any_element()
    } else {
        let title = places::scan_title(shown.progress, shown.scanned);
        h_flex()
            .size_full()
            .px(rems(0.5))
            .gap_2()
            .items_center()
            .child(Label::new(title).id("start-looked").min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM))
            .children(shown.when().map(|when| Caption::new("start-when", when)))
            .child(div().flex_1())
            .child(fold(shown.open, cx))
            .into_any_element()
    };
    let inset = |content: AnyElement| div().w_full().px(rems(0.5)).child(content);
    let all = [PlaceGroup::SqlClients, PlaceGroup::CommandLine, PlaceGroup::YourFiles, PlaceGroup::RunningHere];
    v_flex()
        .id("start-log")
        .test_support()
        .flex_none()
        .w(rems(LOG))
        .gap_2()
        .child(div().id("start-scan-line").test_support().flex_none().w_full().h(rems(3.)).child(first))
        // Before the places it speaks of.
        .children((shown.first && shown.open).then(|| inset(promise().into_any_element())))
        .children(shown.open.then(|| inset(places_of("start-places", &all, shown.progress).into_any_element())))
        // The buttons' own inset brings their words onto the marks' line.
        .child(div().w_full().px(rems(0.25)).child(buttons(running)))
        .into_any_element()
}

/// The log across the page's foot: the places in three columns.
pub(super) fn below(shown: &Shown, cx: &mut Context<StartView>) -> AnyElement {
    let running = shown.progress.running;
    let line = h_flex().id("start-scan-line").test_support().w_full().h(rems(TARGET)).gap_2().items_center();
    let line = if running {
        line.child(strip(shown.progress).compact()).child(div().flex_1()).child(buttons(true))
    } else {
        let title = places::scan_title(shown.progress, shown.scanned);
        let words = shown.when().map_or_else(|| title.clone(), |when| format!("{title} {when}"));
        line.child(Caption::new("start-looked", words)).child(div().flex_1()).child(buttons(false)).child(fold(shown.open, cx))
    };
    let column = |id: &'static str, groups: &[PlaceGroup]| div().flex_1().min_w_0().child(places_of(id, groups, shown.progress));
    let columns = shown.open.then(|| {
        // A short window keeps room for the list: the places scroll.
        div().id("start-columns").w_full().max_h(rems(18.)).overflow_y_scroll().child(
            h_flex()
                .w_full()
                .items_start()
                .gap(rems(1.))
                .child(column("start-places-clients", &[PlaceGroup::SqlClients]))
                .child(column("start-places-commands", &[PlaceGroup::CommandLine]))
                .child(column("start-places-files", &[PlaceGroup::YourFiles, PlaceGroup::RunningHere])),
        )
    });
    v_flex()
        .id("start-log")
        .test_support()
        .flex_none()
        .w_full()
        .px(rems(1.5))
        .py(rems(0.4))
        .gap_1()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(line)
        .children((shown.first && shown.open).then(promise))
        .children(columns)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, App, AppContext as _, Bounds, Entity, Pixels, SharedString, TestAppContext, Window, WindowBounds, WindowOptions, px, size,
    };
    use jnana_db::found::ScanEvent;
    use jnana_db::{ConnectionProfile, Engine};
    use uuid::Uuid;

    use super::*;
    use crate::profiles::ProfileStore;

    fn open(cx: &mut TestAppContext, width: f32, height: f32) -> (AnyWindowHandle, Entity<StartView>) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            // No store and nothing restored: no test reaches a server or the disk.
            crate::model::init_for_test(cx);
            cx.set_reduce_motion(true);
        });
        // One connection, so there is a list that could move.
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = "Shop".into();
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        let (handle, view) = cx.update(|cx| {
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(width), px(height))))), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| StartView::new(window, cx))).expect("open the test window")
        });
        cx.run_until_parked();
        (handle.into(), view)
    }

    /// Draws until the width is known, then acts or looks.
    fn act<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
        let out = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        out
    }

    fn scan(cx: &mut TestAppContext, event: Option<ScanEvent>) {
        cx.update(|cx| {
            Discovery::global(cx).update(cx, |d, cx| match event {
                Some(event) => d.apply(event, cx),
                None => {
                    d.hold_sign_ins(true);
                    d.begin_simulated(cx);
                }
            })
        });
        cx.run_until_parked();
    }

    fn id(text: String) -> SharedString {
        text.into()
    }

    fn there(cx: &mut TestAppContext, window: AnyWindowHandle, what: &'static str) -> bool {
        act(cx, window, |window, _| window.try_find(what).is_some())
    }

    fn bounds(cx: &mut TestAppContext, window: AnyWindowHandle, what: &'static str) -> Bounds<Pixels> {
        act(cx, window, |window, _| window.find(what).bounds())
    }

    /// The line of place `place`, by its number in the one column.
    fn line(cx: &mut TestAppContext, place: &str) -> usize {
        cx.update(|cx| Discovery::global(cx).read(cx).progress().places.iter().position(|p| p.id == place).expect("a place"))
    }

    fn said(cx: &mut TestAppContext, window: AnyWindowHandle, ix: usize) -> Option<String> {
        act(cx, window, |window, _| window.find(id(format!("start-places-{ix}"))).label().map(str::to_string))
    }

    #[gpui_kit::test]
    fn every_place_says_how_it_stands_and_stop_leaves_the_rest_unread(cx: &mut TestAppContext) {
        let (window, _) = open(cx, 1200., 900.);
        scan(cx, None);
        let [dbeaver, jetbrains, pg, shell, pgadmin, ssh] = ["dbeaver", "jetbrains", "pg", "shell_history", "pgadmin", "ssh"].map(|p| line(cx, p));
        assert_eq!(said(cx, window, dbeaver).as_deref(), Some("DBeaver, waiting"));
        scan(cx, Some(ScanEvent::PlaceStarted("pgadmin")));
        scan(cx, Some(ScanEvent::PlaceDone { place: "dbeaver", found: 2, note: None }));
        scan(cx, Some(ScanEvent::PlaceDone { place: "jetbrains", found: 0, note: Some("Not installed".into()) }));
        scan(cx, Some(ScanEvent::PlaceDone { place: "pg", found: 0, note: Some("couldn't read ~/.pgpass (denied)".into()) }));
        scan(cx, Some(ScanEvent::PlaceDone { place: "shell_history", found: 0, note: Some("Switched off".into()) }));
        assert_eq!(said(cx, window, dbeaver).as_deref(), Some("DBeaver, done, 2"));
        assert_eq!(said(cx, window, jetbrains).as_deref(), Some("DataGrip and JetBrains IDEs, nothing there, Not installed"));
        assert_eq!(said(cx, window, pg).as_deref(), Some("psql and pgcli, failed, Couldn’t be read"));
        assert_eq!(said(cx, window, shell).as_deref(), Some("Shell history, left out, Switched off"));
        assert_eq!(said(cx, window, pgadmin).as_deref(), Some("pgAdmin 4, under way, reading…"));
        act(cx, window, |window, _| {
            assert_eq!(window.find(id(format!("start-places-{pg}-help"))).value(), Some("couldn't read ~/.pgpass (denied)"), "with the reason");
        });
        assert!(there(cx, window, "start-stop") && !there(cx, window, "start-again"));
        assert!(!there(cx, window, "start-fold"), "it can't be folded while it runs");

        act(cx, window, |window, cx| window.click("start-stop", cx));
        assert_eq!(said(cx, window, ssh).as_deref(), Some("SSH, not tried, not read"));
        let total = cx.update(|cx| Discovery::global(cx).read(cx).progress().total);
        act(cx, window, |window, _| assert_eq!(window.find("start-looked").value(), Some(format!("Stopped after 4 of {total}").as_str())));
        assert!(there(cx, window, "start-again") && there(cx, window, "start-where") && !there(cx, window, "start-stop"));
    }

    #[gpui_kit::test]
    fn the_fold_is_remembered_and_the_list_never_moves(cx: &mut TestAppContext) {
        let (window, view) = open(cx, 1200., 900.);
        assert!(!there(cx, window, "start-places"), "no scan in this run: folded");
        let list = bounds(cx, window, "start-list");
        act(cx, window, |window, cx| window.click("start-fold", cx));
        assert!(there(cx, window, "start-places"), "one click opens it");
        assert_eq!(bounds(cx, window, "start-list"), list);

        scan(cx, None);
        assert!(there(cx, window, "start-places") && there(cx, window, "start-promise"));
        assert_eq!(bounds(cx, window, "start-list").origin, list.origin, "the log coming moves nothing");
        scan(cx, Some(ScanEvent::Finished));
        assert!(there(cx, window, "start-places"), "the user opened it: it stays");
        assert_eq!(bounds(cx, window, "start-list").origin, list.origin);

        act(cx, window, |window, cx| window.click("start-fold", cx));
        assert!(!there(cx, window, "start-places"));
        assert_eq!(bounds(cx, window, "start-list").origin, list.origin);
        // Shown again, and after another scan: as the user left it.
        act(cx, window, |window, cx| view.update(cx, |v, cx| v.show(window, cx)));
        assert!(!there(cx, window, "start-places"));
        scan(cx, None);
        assert!(there(cx, window, "start-places"), "open while it runs");
        scan(cx, Some(ScanEvent::Finished));
        assert!(!there(cx, window, "start-places"));

        // Over open tabs it is folded unless a scan runs, and a click there
        // is kept apart from the first page's choice.
        cx.update(|cx| view.update(cx, |v, cx| v.set_open(vec![Uuid::new_v4()], cx)));
        assert!(!there(cx, window, "start-places"));
        act(cx, window, |window, cx| window.click("start-fold", cx));
        assert!(there(cx, window, "start-places"));
        act(cx, window, |window, cx| view.update(cx, |v, cx| v.show(window, cx)));
        assert!(there(cx, window, "start-places"));
        cx.update(|cx| view.update(cx, |v, cx| v.set_open(Vec::new(), cx)));
        assert!(!there(cx, window, "start-places"));
    }

    /// Left alone, the log folds to its line when the search ends, unless a
    /// place couldn't be read.
    #[gpui_kit::test]
    fn the_log_folds_when_the_search_ends_unless_a_place_was_unread(cx: &mut TestAppContext) {
        let (window, _) = open(cx, 1200., 900.);
        scan(cx, None);
        assert!(there(cx, window, "start-places"));
        scan(cx, Some(ScanEvent::Finished));
        assert!(!there(cx, window, "start-places"), "nothing went wrong: one line");
        scan(cx, None);
        scan(cx, Some(ScanEvent::PlaceDone { place: "pg", found: 0, note: Some("couldn't read ~/.pgpass (denied)".into()) }));
        scan(cx, Some(ScanEvent::Finished));
        assert!(there(cx, window, "start-places"), "what couldn't be read is shown");
    }

    /// An empty list says where the rows will be; a search that found nothing
    /// says what to do.
    #[gpui_kit::test]
    fn an_empty_list_says_what_is_coming_and_then_what_to_do(cx: &mut TestAppContext) {
        let (window, _) = open(cx, 1200., 900.);
        let saved = cx.update(|cx| ProfileStore::global(cx).read(cx).profiles()[0].id);
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(saved, cx)));
        scan(cx, None);
        assert!(there(cx, window, "start-found-here"));
        scan(cx, Some(ScanEvent::Finished));
        assert!(!there(cx, window, "start-found-here") && there(cx, window, "start-nothing"));
        if !crate::discovery::scanning_off() {
            act(cx, window, |window, _| assert!(window.find("start-none").value().is_some_and(|v| v.contains("Start one and look again"))));
        }
    }

    /// The promise that Jnana only reads stands above the places.
    #[gpui_kit::test]
    fn the_promise_stands_above_the_places(cx: &mut TestAppContext) {
        let (window, _) = open(cx, 1200., 900.);
        scan(cx, None);
        assert!(bounds(cx, window, "start-promise").bottom() <= bounds(cx, window, "start-places").top());
    }

    #[gpui_kit::test]
    fn a_narrow_pane_has_the_log_across_its_foot(cx: &mut TestAppContext) {
        // The pane of the smallest window: 880 less the rail and the panel.
        let (window, _) = open(cx, 632., 500.);
        scan(cx, None);
        let list = bounds(cx, window, "start-list");
        let log = bounds(cx, window, "start-log");
        assert!(log.top() > list.top() && log.bottom() <= px(500.5), "under the list, in the window: {log:?}");
        assert!(log.size.width >= px(631.), "across the pane: {log:?}");
        let (a, b, c) = (bounds(cx, window, "start-places-clients"), bounds(cx, window, "start-places-commands"), bounds(cx, window, "start-places-files"));
        assert!(a.top() == b.top() && b.top() == c.top() && a.right() <= b.left() && b.right() <= c.left() && c.right() <= px(632.5), "three columns: {a:?} {b:?} {c:?}");
        act(cx, window, |window, _| {
            let (name, end) = (window.find("start-places-clients-0-label").bounds(), window.find("start-places-clients").bounds());
            assert!(name.right() <= end.right(), "a long name gives way inside its column");
        });
        assert!(bounds(cx, window, "start-stop").right() <= px(632.5) && bounds(cx, window, "start-where").right() <= px(632.5));

        scan(cx, Some(ScanEvent::Finished));
        assert!(!there(cx, window, "start-places-clients"), "one line after the scan");
        assert!(bounds(cx, window, "start-log").size.height < log.size.height);
        assert!(bounds(cx, window, "start-fold").right() <= px(632.5));
        assert_eq!(bounds(cx, window, "start-list").origin, list.origin, "only the room under the rows changes");
        act(cx, window, |window, cx| window.click("start-fold", cx));
        assert!(there(cx, window, "start-places-clients"));
    }
}
