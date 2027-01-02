//! One order for a connection's tab bar (the user, 16 Dec: "the terminal
//! tabs are sticking to the right. Make them behave like regular tabs").
//!
//! Query, file, table, terminal and schema tabs share one list, in the order they opened: a new tab goes after the bar's last
//! tab, whatever its kind. The bar, its clicks, ⌘⇧[ ⌘⇧], the tab list,
//! Close tabs to the right and session.txt all read this order.
//!
//! The tabs themselves stay where they are kept (`ConnTabs` for query tabs,
//! `terminals`); this keeps only their order, by entity id, and closes the
//! tabs right of one. A tab it hasn't seen (none should be) goes last, in the
//! old order.
//!
//! Not here: the menus that ask (tab_chrome.rs, terminal_ui.rs), how a tab of
//! each kind closes (files.rs, terminal_ui.rs, schema_ui.rs, edit_ui.rs).

use gpui_kit::{Entity, EntityId};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;

/// One tab of a connection's bar, by kind.
#[derive(Clone, PartialEq)]
pub(crate) enum BarTab {
    Query(Entity<QueryTab>),
    Terminal(Entity<jnana_terminal::TerminalTab>),
    Schema(Entity<jnana_schema::SchemaTab>),
    Edit(Entity<jnana_schema::EditSchemaTab>),
}

impl BarTab {
    pub(crate) fn entity_id(&self) -> EntityId {
        match self {
            BarTab::Query(t) => t.entity_id(),
            BarTab::Terminal(t) => t.entity_id(),
            BarTab::Schema(t) => t.entity_id(),
            BarTab::Edit(t) => t.entity_id(),
        }
    }
}

/// `items` (each with its key) in `order`'s order; those it lacks go last,
/// in their own order.
pub(crate) fn in_order<K: PartialEq, T>(items: Vec<(K, T)>, order: &[K]) -> Vec<T> {
    let mut keyed: Vec<(usize, usize, T)> =
        items.into_iter().enumerate().map(|(ix, (k, t))| (order.iter().position(|o| *o == k).unwrap_or(usize::MAX), ix, t)).collect();
    keyed.sort_by_key(|(at, ix, _)| (*at, *ix));
    keyed.into_iter().map(|(_, _, t)| t).collect()
}

/// `id` into `order` before the tab now shown at `at` (`shown`: the bar
/// without `id`); at the end when `at` is past it.
fn place_at<K: PartialEq + Copy>(order: &mut Vec<K>, shown: &[K], id: K, at: usize) {
    order.retain(|o| *o != id);
    match shown.get(at).and_then(|before| order.iter().position(|o| o == before)) {
        Some(p) => order.insert(p, id),
        None => order.push(id),
    }
}

/// `bar` with `id` taken out and put back so that it stands at place `to`
/// (0-based, in the result; past the end: last). `None` when `id` is not in
/// `bar`. The whole bar is given, never the saved order alone: a tab the
/// order has not seen would otherwise land in the wrong place.
fn moved<K: PartialEq + Copy>(bar: &[K], id: K, to: usize) -> Option<Vec<K>> {
    let from = bar.iter().position(|k| *k == id)?;
    let mut out = bar.to_vec();
    out.remove(from);
    out.insert(to.min(out.len()), id);
    Some(out)
}

/// Where a tab dragged from place `from` lands when dropped with the pointer
/// at `x`: its place in the bar once it has left its old one (what
/// [`Workspace::move_bar_tab`] takes). `mids` are the middles of every tab's
/// box, the dragged one's too, left to right; the tab goes after each of the
/// other tabs whose middle the pointer has passed.
pub(crate) fn drop_place(mids: &[f32], x: f32, from: usize) -> usize {
    mids.iter().enumerate().filter(|(ix, mid)| *ix != from && **mid < x).count()
}

/// While tab `from` is dragged to place `to` (as [`drop_place`] gives it) in
/// a bar of `len` tabs: the bar's index of the tab the gap opens before, or
/// `None` for the gap after the last tab. Outer `None`: no gap, because the
/// tab would stay where it is.
pub(crate) fn gap_before(from: usize, to: usize, len: usize) -> Option<Option<usize>> {
    if to == from || len == 0 {
        return None;
    }
    // The bar without the dragged tab has `len - 1` tabs; place `to` of it is
    // the tab shown there, one further on once the dragged tab's old place
    // lies before it.
    let others = len - 1;
    if to >= others {
        return Some(None);
    }
    Some(Some(if to < from { to } else { to + 1 }))
}

impl Workspace {
    /// Moves the tab in front of the current connection one place to the
    /// left (`-1`) or right (`1`) in its bar (⌘⌥← / ⌘⌥→, Ctrl+Shift+PageUp /
    /// PageDown, the tab menu, the palette). Which tab is in front does not
    /// change. `false`, nothing changed: no tab is in front, or it is
    /// already at that end of the bar.
    pub(super) fn move_front_tab(&mut self, step: isize, cx: &mut gpui_kit::Context<Self>) -> bool {
        let Some(connection) = self.conns.active_id() else { return false };
        let bar = self.bar_tabs(connection);
        let Some(at) = self.bar_front(connection, &bar) else { return false };
        let Some(to) = at.checked_add_signed(step).filter(|to| *to < bar.len()) else { return false };
        let moved = self.move_bar_tab(connection, bar[at].entity_id(), to, cx);
        if moved {
            log::info!("tab moved: place {} to {} of {} (front tab stays)", at + 1, to + 1, bar.len());
        }
        moved
    }

    /// Whether the tab in front can move `(left, right)` now: not past the
    /// bar's ends.
    #[doc(hidden)]
    pub fn front_tab_can_move(&self) -> (bool, bool) {
        let Some(connection) = self.conns.active_id() else { return (false, false) };
        let bar = self.bar_tabs(connection);
        match self.bar_front(connection, &bar) {
            Some(at) => (at > 0, at + 1 < bar.len()),
            None => (false, false),
        }
    }

    /// Moves tab `id` of `connection`'s bar to place `to` (0-based; past the
    /// end: last). Which tab is in front does not change. Saved with the
    /// session. `false`: the tab is not in that bar, or it already stands
    /// there, and nothing changed.
    pub fn move_bar_tab(&mut self, connection: Uuid, id: EntityId, to: usize, cx: &mut gpui_kit::Context<Self>) -> bool {
        let bar: Vec<EntityId> = self.bar_tabs(connection).iter().map(BarTab::entity_id).collect();
        let Some(order) = moved(&bar, id, to) else { return false };
        if order == bar {
            return false;
        }
        self.bar_order.insert(connection, order);
        self.persist_session(cx);
        cx.notify();
        true
    }

    /// Tab `id` opened on (or moved to) `connection`: last in its bar.
    pub(super) fn place_in_bar(&mut self, connection: Uuid, id: EntityId) {
        for order in self.bar_order.values_mut() {
            order.retain(|o| *o != id);
        }
        self.bar_order.entry(connection).or_default().push(id);
    }

    /// Tab `id` back at place `at` of `connection`'s bar (0-based; past the
    /// end: last), as ⌘⇧T reopens a closed tab where it stood (board TB).
    pub(super) fn place_in_bar_at(&mut self, connection: Uuid, id: EntityId, at: usize) {
        let shown: Vec<EntityId> = self.bar_tabs(connection).iter().map(BarTab::entity_id).filter(|x| *x != id).collect();
        let order = self.bar_order.entry(connection).or_default();
        place_at(order, &shown, id, at);
    }

    /// Tab `id` closed: out of every bar's order.
    pub(super) fn forget_in_bar(&mut self, id: EntityId) {
        for order in self.bar_order.values_mut() {
            order.retain(|o| *o != id);
        }
    }

    /// `connection`'s tabs, in bar order.
    pub(crate) fn bar_tabs(&self, connection: Uuid) -> Vec<BarTab> {
        let mut items: Vec<(EntityId, BarTab)> = Vec::new();
        if let Some(conn) = self.conns.get(connection) {
            items.extend(conn.queries.iter().map(|q| (q.entity_id(), BarTab::Query(q.clone()))));
        }
        items.extend(self.terminals_of(connection).into_iter().map(|t| (t.entity_id(), BarTab::Terminal(t))));
        items.extend(self.schemas_of(connection).into_iter().map(|t| (t.entity_id(), BarTab::Schema(t))));
        items.extend(self.edits_of(connection).into_iter().map(|t| (t.entity_id(), BarTab::Edit(t))));
        let order = self.bar_order.get(&connection).map(Vec::as_slice).unwrap_or_default();
        in_order(items, order)
    }

    /// The current connection's bar, by entity id (what the bar draws, its clicks and ⌘⇧[ ⌘⇧] follow).
    pub fn bar_order_ids(&self) -> Vec<EntityId> {
        self.conns.active_id().map(|c| self.bar_tabs(c).iter().map(BarTab::entity_id).collect()).unwrap_or_default()
    }

    /// The tabs right of tab `id` in `connection`'s bar, of every kind.
    pub(super) fn tabs_right_of(&self, connection: Uuid, id: EntityId) -> Vec<BarTab> {
        let mut bar = self.bar_tabs(connection);
        match bar.iter().position(|t| t.entity_id() == id) {
            Some(ix) => bar.split_off(ix + 1),
            None => Vec::new(),
        }
    }

    /// A tab's menu, "Close tabs to the right": each tab after tab `id`, as
    /// its own close (a transaction or unsaved text still asks).
    pub(super) fn close_tabs_right_of(&mut self, id: EntityId, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let right = self.tabs_right_of(connection, id);
        // Edit schema tabs go last: one with a draft asks.
        let edits: Vec<_> = right.iter().filter_map(|t| if let BarTab::Edit(t) = t { Some(t.clone()) } else { None }).collect();
        for tab in right {
            log::info!("tab close asked: Close tabs to the right");
            match tab {
                BarTab::Query(q) => self.request_close_query_tab(&q, window, cx),
                BarTab::Terminal(t) => self.request_close_terminal(&t, window, cx),
                BarTab::Schema(t) => self.close_schema(&t, window, cx),
                BarTab::Edit(_) => {}
            }
        }
        self.close_edit_tabs(edits, window, cx);
    }

    /// The tab in front of `connection` among [`Self::bar_tabs`]; `None`
    /// when it has none.
    pub(crate) fn bar_front(&self, connection: Uuid, tabs: &[BarTab]) -> Option<usize> {
        let conn = self.conns.get(connection)?;
        match conn.other_front {
            Some(other) => tabs.iter().position(|t| t.entity_id().as_u64() == other),
            None => {
                let q = conn.at(conn.front)?;
                tabs.iter().position(|t| matches!(t, BarTab::Query(x) if x == q))
            }
        }
    }

    /// Before tab `closing` goes: when it is in front of the current
    /// connection, the tab that comes forward after it, as browsers do:
    /// its right-hand neighbour in the bar, the left one when it was last
    /// (`Some(None)`: no tab is left). `None`: it isn't in front, and the
    /// front tab stays.
    pub(super) fn next_front_after_close(&self, closing: EntityId) -> Option<Option<BarTab>> {
        let connection = self.conns.active_id()?;
        let tabs = self.bar_tabs(connection);
        let at = self.bar_front(connection, &tabs)?;
        if tabs[at].entity_id() != closing {
            return None;
        }
        Some(tabs.get(at + 1).or_else(|| at.checked_sub(1).and_then(|ix| tabs.get(ix))).cloned())
    }

    /// After a close: `next` (from [`Self::next_front_after_close`]) in
    /// front.
    pub(super) fn bring_forward_after_close(&mut self, next: Option<Option<BarTab>>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) {
        if let Some(Some(tab)) = next {
            self.select_bar_tab(&tab, window, cx);
        }
    }

    /// Brings `tab` forward, whatever its kind.
    pub(crate) fn select_bar_tab(&mut self, tab: &BarTab, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) {
        match tab {
            BarTab::Query(q) => {
                if let Some((_, ix)) = self.conns.locate(q) {
                    self.select_query_tab(ix, window, cx);
                }
            }
            BarTab::Terminal(t) => {
                let t = t.clone();
                self.select_terminal(&t, window, cx);
                self.user_acted(cx);
            }
            BarTab::Schema(t) => {
                let t = t.clone();
                self.select_schema(&t, window, cx);
                self.user_acted(cx);
            }
            BarTab::Edit(t) => {
                let t = t.clone();
                self.select_edit(&t, window, cx);
                self.user_acted(cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{drop_place, gap_before, in_order, moved, place_at};

    /// The place a drag lands at is counted among the other tabs, so a move
    /// to the right has no off-by-one: middles at 50, 150, 250, 350.
    #[test]
    fn a_drop_lands_after_every_other_tab_whose_middle_the_pointer_passed() {
        let mids = [50., 150., 250., 350.];
        assert_eq!(drop_place(&mids, 10., 2), 0, "before the first tab: first place");
        assert_eq!(drop_place(&mids, 100., 2), 1, "between the first and second");
        assert_eq!(drop_place(&mids, 400., 0), 3, "past the last tab: last place (the bar has 3 others)");
        assert_eq!(drop_place(&mids, 260., 1), 2, "right of the third tab's middle, dragging the second: it ends third");
        assert_eq!(drop_place(&mids, 140., 1), 1, "over its own box: stays where it is");
        // The place is what move_bar_tab's `moved` takes.
        assert_eq!(moved(&[1, 2, 3, 4], 2, drop_place(&mids, 260., 1)), Some(vec![1, 3, 2, 4]));
        assert_eq!(moved(&[1, 2, 3, 4], 4, drop_place(&mids, 10., 3)), Some(vec![4, 1, 2, 3]));
        assert_eq!(moved(&[1, 2, 3, 4], 1, drop_place(&mids, 999., 0)), Some(vec![2, 3, 4, 1]));
    }

    /// The gap opens before the tab the dragged one will stand in front of,
    /// by that tab's index in the whole bar; after the last for the end; and
    /// not at all where the tab stays.
    #[test]
    fn the_gap_opens_before_the_tab_it_will_stand_in_front_of() {
        // Bar of 5, dragging the tab at 3.
        assert_eq!(gap_before(3, 0, 5), Some(Some(0)), "first place: before the first tab");
        assert_eq!(gap_before(3, 2, 5), Some(Some(2)), "before a tab left of it: that tab");
        assert_eq!(gap_before(3, 3, 5), None, "its own place: no gap");
        assert_eq!(gap_before(1, 2, 5), Some(Some(3)), "to the right: the tab after the one it passes");
        assert_eq!(gap_before(1, 4, 5), Some(None), "last place: after the last tab");
        assert_eq!(gap_before(4, 4, 5), None, "the last tab stays last");
        assert_eq!(gap_before(0, 0, 0), None, "an empty bar");
    }

    /// Dragging a tab: it leaves its place and stands at the one asked for,
    /// the others keeping their order; the end and past it mean last.
    #[test]
    fn a_moved_tab_stands_at_its_new_place_and_the_others_keep_their_order() {
        let bar = [1, 2, 3, 4];
        assert_eq!(moved(&bar, 1, 2), Some(vec![2, 3, 1, 4]), "right");
        assert_eq!(moved(&bar, 4, 0), Some(vec![4, 1, 2, 3]), "to the front of the bar");
        assert_eq!(moved(&bar, 2, 99), Some(vec![1, 3, 4, 2]), "past the end is last");
        assert_eq!(moved(&bar, 3, 2), Some(bar.to_vec()), "to where it stands: unchanged");
        assert_eq!(moved(&bar, 9, 0), None, "a tab that is not there");
    }

    /// Board TB: ⌘⇧T puts a closed tab back where it stood, not last.
    #[test]
    fn a_reopened_tab_goes_back_to_its_place() {
        // Bar: 1, 2 (closed), 3, 4; reopened as 9 at place 1.
        let mut order = vec![1, 3, 4, 9];
        place_at(&mut order, &[1, 3, 4], 9, 1);
        assert_eq!(order, [1, 9, 3, 4]);
        // First and last places; past the end goes last.
        let mut order = vec![3, 4, 9];
        place_at(&mut order, &[3, 4], 9, 0);
        assert_eq!(order, [9, 3, 4]);
        let mut order = vec![9, 3, 4];
        place_at(&mut order, &[3, 4], 9, usize::MAX);
        assert_eq!(order, [3, 4, 9]);
    }

    #[test]
    fn tabs_follow_the_bar_order_and_unknown_ones_go_last() {
        // Opened: query 1, terminal 7, query 2; terminal 9 never placed.
        let items = vec![(1, "q1"), (2, "q2"), (7, "t7"), (9, "t9")];
        assert_eq!(in_order(items.clone(), &[1, 7, 2]), vec!["q1", "t7", "q2", "t9"]);
        // A closed tab's key in the order changes nothing.
        assert_eq!(in_order(items, &[7, 5, 1, 2]), vec!["t7", "q1", "q2", "t9"]);
    }
}
