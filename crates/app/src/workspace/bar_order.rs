//! One order for a connection's tab bar (the user, 16 Dec: "the terminal
//! tabs are sticking to the right. Make them behave like regular tabs").
//!
//! After the pinned scratch tab, query, file, table and terminal tabs share
//! one list, in the order they opened: a new tab goes after the bar's last
//! tab, whatever its kind. The bar, its clicks, ⌘⇧[ ⌘⇧], the tab list,
//! Close tabs to the right and session.txt all read this order.
//!
//! The tabs themselves stay where they are kept (`ConnTabs` for query tabs,
//! `terminals`); this keeps only their order, by entity id. A
//! tab it hasn't seen (none should be) goes last, in the old order.

use gpui_kit::{Entity, EntityId};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;

/// One tab of a connection's bar after its scratch tab, by kind.
#[derive(Clone, PartialEq)]
pub(crate) enum BarTab {
    Query(Entity<QueryTab>),
    Terminal(Entity<jnana_terminal::TerminalTab>),
}

impl BarTab {
    pub(crate) fn entity_id(&self) -> EntityId {
        match self {
            BarTab::Query(t) => t.entity_id(),
            BarTab::Terminal(t) => t.entity_id(),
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

impl Workspace {
    /// Moves tab `id` of `connection`'s bar to place `to` (0-based after the
    /// pinned scratch tab, which never moves and is never a place; past the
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

    /// Tab `id` back at place `at` of `connection`'s bar (after its scratch
    /// tab, 0-based; past the end: last), as ⌘⇧T reopens a closed tab where
    /// it stood (board TB).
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

    /// `connection`'s tabs after its scratch tab, in bar order.
    pub(crate) fn bar_tabs(&self, connection: Uuid) -> Vec<BarTab> {
        let mut items: Vec<(EntityId, BarTab)> = Vec::new();
        if let Some(conn) = self.conns.get(connection) {
            items.extend(conn.queries.iter().map(|q| (q.entity_id(), BarTab::Query(q.clone()))));
        }
        items.extend(self.terminals_of(connection).into_iter().map(|t| (t.entity_id(), BarTab::Terminal(t))));
        let order = self.bar_order.get(&connection).map(Vec::as_slice).unwrap_or_default();
        in_order(items, order)
    }

    /// The current connection's bar after its scratch tab, by entity id
    /// (what the bar draws, its clicks and ⌘⇧[ ⌘⇧] follow).
    pub fn bar_order_ids(&self) -> Vec<EntityId> {
        self.conns.active_id().map(|c| self.bar_tabs(c).iter().map(BarTab::entity_id).collect()).unwrap_or_default()
    }

    /// The tab in front of `connection` among [`Self::bar_tabs`]; `None`
    /// while its scratch tab is (or it has none).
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
    /// (`Some(None)`: the scratch tab). `None`: it isn't in front, and the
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
        match next {
            Some(Some(tab)) => self.select_bar_tab(&tab, window, cx),
            Some(None) if self.conns.active().is_some_and(|c| c.scratch.is_some()) => self.select_query_tab(0, window, cx),
            _ => {}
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
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{in_order, moved, place_at};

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
