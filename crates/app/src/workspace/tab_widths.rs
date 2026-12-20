//! The tab row's one width policy, for every kind of tab (query, file, table
//! and terminal): from each tab's name and the room the strip really has, it
//! says what each tab's label shows and whether the strip scrolls.
//!
//! - A name is shortened (in the middle, so its start and end stay readable)
//!   only when the row does not fit; while it fits every name is whole.
//! - The tab in front always keeps its whole name (cut only past a very
//!   generous cap, against absurd names).
//! - The others share what is left, down to a minimum width; a short one
//!   keeps its name and leaves its unused room to the longer ones.
//! - A tab with its whole name has a slot for its close button after it; a
//!   shortened one has none (the button lies over the end of the cut name),
//!   so its name gets the slot's room.
//! - When even the minimums do not fit, the row scrolls.
//!
//! Not here: measuring text (the caller passes `measure`), the room itself
//! (tab_chrome.rs reads it from the layout), drawing the tabs.

use gpui_kit::{Pixels, SharedString, px};

/// One tab as the policy sees it.
pub(crate) struct TabSpec {
    /// The whole name.
    pub title: SharedString,
    /// Its width besides the label (icon, state slot, close, padding).
    pub chrome: Pixels,
    /// What it adds while in front (the tab menu's chevron).
    pub front_extra: Pixels,
    /// The part of `chrome` that is the slot for its close button, which a
    /// shortened tab (one whose name is cut) gives to its name: there the
    /// button lies over the end of the cut name instead.
    pub slot: Pixels,
}

/// What the row has to work with.
pub(crate) struct Limits {
    /// The strip's width for tabs (without the pinned scratch tab and the
    /// "+ ▾" buttons).
    pub room: Pixels,
    /// No tab behind the front one shrinks below this width.
    pub min_tab: Pixels,
    /// The most text the tab in front shows before it is cut.
    pub front_cap: Pixels,
}

/// The answer: a label per tab, and whether the strip scrolls.
pub(crate) struct RowPlan {
    pub labels: Vec<SharedString>,
    pub scrolls: bool,
}

/// Labels for `tabs` (`front`: the tab in front, if it is among them).
pub(crate) fn plan(tabs: &[TabSpec], front: Option<usize>, limits: &Limits, measure: &dyn Fn(&str) -> Pixels) -> RowPlan {
    let front = front.filter(|ix| *ix < tabs.len());
    let chrome = |ix: usize| tabs[ix].chrome + if front == Some(ix) { tabs[ix].front_extra } else { px(0.) };
    let mut labels: Vec<SharedString> = tabs.iter().map(|t| t.title.clone()).collect();
    let mut width: Vec<Pixels> = (0..tabs.len()).map(|ix| chrome(ix) + measure(&tabs[ix].title)).collect();
    if let Some(ix) = front
        && measure(&tabs[ix].title) > limits.front_cap
    {
        let label = fit_middle(&tabs[ix].title, limits.front_cap, measure);
        width[ix] = chrome(ix) + measure(&label);
        labels[ix] = label.into();
    }
    let natural = width.clone();
    let total = width.iter().fold(px(0.), |sum, w| sum + *w);
    if total <= limits.room {
        return RowPlan { labels, scrolls: false };
    }
    // The front tab keeps its width; the others share the rest, a short
    // one first keeping what it needs, the longer ones what is left.
    let mut free = limits.room - front.map(|ix| natural[ix]).unwrap_or_default();
    let mut open: Vec<usize> = (0..tabs.len()).filter(|ix| Some(*ix) != front).collect();
    while !open.is_empty() {
        let share = (free / open.len() as f32).max(limits.min_tab);
        let (small, big): (Vec<usize>, Vec<usize>) = open.iter().partition(|ix| natural[**ix] <= share);
        if small.is_empty() {
            for ix in big {
                width[ix] = share;
            }
            break;
        }
        for ix in small {
            free -= natural[ix];
        }
        open = big;
    }
    let slack = px(0.5);
    for ix in 0..tabs.len() {
        if Some(ix) != front && width[ix] + slack < natural[ix] {
            // A shortened tab has no slot of its own for its close button:
            // the button lies over the end of the cut name (the "…" tail),
            // so the name gets the slot's room too.
            let bare = chrome(ix) - tabs[ix].slot;
            let mut label = fit_middle(&tabs[ix].title, (width[ix] - bare).max(px(0.)), measure);
            if label == *tabs[ix].title {
                // Whole only thanks to the freed slot: keep the slot, cut as
                // if it were there.
                label = fit_middle(&tabs[ix].title, (width[ix] - chrome(ix)).max(px(0.)), measure);
                width[ix] = chrome(ix) + measure(&label);
            } else {
                width[ix] = bare + measure(&label);
            }
            labels[ix] = label.into();
        }
    }
    let total = width.iter().fold(px(0.), |sum, w| sum + *w);
    RowPlan { labels, scrolls: total > limits.room + slack }
}

/// `name` cut to at most `max` characters in the middle ("nfs_acq…pute_txn"),
/// so its start and end stay readable.
fn middle_ellipsis(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max {
        return name.to_string();
    }
    let keep = max.saturating_sub(1);
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// `name` shortened in the middle to the widest form that `measure` says
/// fits in `max` (a lone "…" when none does).
pub(crate) fn fit_middle(name: &str, max: Pixels, measure: &dyn Fn(&str) -> Pixels) -> String {
    if measure(name) <= max {
        return name.to_string();
    }
    // The widest character count that fits: shorter is narrower.
    let (mut fits, mut over) = (0, name.chars().count());
    while fits + 1 < over {
        let mid = (fits + over) / 2;
        if measure(&middle_ellipsis(name, mid)) <= max {
            fits = mid;
        } else {
            over = mid;
        }
    }
    middle_ellipsis(name, fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character 7px wide, so widths are easy to read.
    fn measure(s: &str) -> Pixels {
        px(s.chars().count() as f32 * 7.)
    }

    fn tab(title: &str) -> TabSpec {
        TabSpec { title: title.to_string().into(), chrome: px(96.), front_extra: px(20.), slot: px(0.) }
    }

    fn limits(room: f32) -> Limits {
        Limits { room: px(room), min_tab: px(120.), front_cap: px(600.) }
    }

    fn shown(plan: &RowPlan) -> Vec<String> {
        plan.labels.iter().map(|l| l.to_string()).collect()
    }

    fn run(tabs: &[TabSpec], front: usize, room: f32) -> RowPlan {
        plan(tabs, Some(front), &limits(room), &measure)
    }

    #[test]
    fn names_stay_whole_while_the_row_fits() {
        let tabs = [tab("orders"), tab("nfs_acquirer_fm_dispute_txn"), tab("customers")];
        // 96 + 20 + 42, 96 + 189, 96 + 63 = 602.
        let planned = run(&tabs, 0, 602.);
        assert_eq!(shown(&planned), ["orders", "nfs_acquirer_fm_dispute_txn", "customers"]);
        assert!(!planned.scrolls);
    }

    #[test]
    fn the_front_tab_keeps_its_whole_name_when_the_row_overflows() {
        let tabs = [tab("nfs_acquirer_fm_dispute_txn"), tab("nfs_pre_arbitration_acceptance"), tab("customers_archive_2024")];
        let planned = run(&tabs, 1, 570.);
        assert_eq!(planned.labels[1].as_ref(), "nfs_pre_arbitration_acceptance");
        assert!(planned.labels[0].contains('…') && planned.labels[2].contains('…'), "the others shorten: {:?}", shown(&planned));
        assert!(!planned.scrolls, "they fit once shortened");
    }

    #[test]
    fn a_short_name_leaves_its_room_to_the_long_ones() {
        let tabs = [tab("a_very_long_table_name_indeed"), tab("a"), tab("another_very_long_table_name"), tab("yet_another_long_table_name")];
        let planned = run(&tabs, 0, 900.);
        assert_eq!(planned.labels[1].as_ref(), "a");
        assert!(planned.labels[2].contains('…') && planned.labels[3].contains('…'));
        // What the short one left is used: more than the equal share (13 characters).
        assert!(planned.labels[2].chars().count() >= 18, "{:?}", shown(&planned));
    }

    #[test]
    fn the_row_scrolls_only_when_even_the_minimums_do_not_fit() {
        let titles: Vec<String> = (0..30).map(|i| format!("a_table_with_a_long_name_{i}")).collect();
        let tabs: Vec<TabSpec> = titles.iter().map(|t| tab(t)).collect();
        let planned = run(&tabs, 3, 900.);
        assert!(planned.scrolls);
        assert_eq!(planned.labels[3].as_ref(), "a_table_with_a_long_name_3", "the front tab is whole");
        let few: Vec<TabSpec> = tabs.into_iter().take(4).collect();
        assert!(!run(&few, 0, 900.).scrolls, "four tabs of the same names fit 900px once shortened");
    }

    #[test]
    fn a_shortened_tab_gives_its_close_slot_to_its_name() {
        let with_slot = |title: &str| TabSpec { slot: px(20.), ..tab(title) };
        let (front, long) = (with_slot("customers"), with_slot("nfs_acquirer_fm_dispute_txn"));
        let plain = run(&[tab("customers"), tab("nfs_acquirer_fm_dispute_txn")], 0, 330.);
        let planned = run(&[front, long], 0, 330.);
        assert!(
            planned.labels[1].chars().count() > plain.labels[1].chars().count(),
            "20px more for the name: {:?} against {:?}",
            shown(&planned),
            shown(&plain)
        );
    }

    #[test]
    fn an_absurd_front_name_is_cut_in_the_middle() {
        let long = "x".repeat(200);
        let tabs = [tab(&long)];
        let plan = run(&tabs, 0, 2000.);
        assert!(plan.labels[0].contains('…'));
        assert!(measure(&plan.labels[0]) <= px(600.));
    }

    #[test]
    fn a_name_is_cut_to_the_widest_form_that_fits() {
        assert_eq!(fit_middle("orders", px(70.), &measure), "orders");
        assert_eq!(fit_middle("nfs_pre_arbitration_acceptance", px(70.), &measure), "nfs_p…ance");
        assert_eq!(fit_middle("nfs_acquirer_fm_dispute_txn", px(3.), &measure), "…");
    }
}
