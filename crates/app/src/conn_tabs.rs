//! Which connections are open as tabs, which query tabs each one holds, and
//! which of them is in front. Plain bookkeeping, free of UI, so the rules for
//! opening, switching and closing are tested on their own.
//!
//! Closing the tab in front brings its right-hand neighbour forward (the left
//! one when it was last), as browsers and editors do; closing a tab behind
//! leaves the front one where it is. The same rule holds for connection tabs
//! and for the query tabs inside one.
//!
//! Each connection has at most one scratch tab, held apart from its other
//! query tabs so a second can't exist: first in the strip, never closed on
//! its own (only with its connection), never moved.

use uuid::Uuid;

/// One open connection and the query tabs that run on it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnTab<Q> {
    pub id: Uuid,
    /// The connection's scratch tab, first in its strip.
    pub scratch: Option<Q>,
    /// The other query tabs (query, file and table tabs), after it.
    pub queries: Vec<Q>,
    /// Index of the query tab in front, in strip order (the scratch tab
    /// first), remembered while another connection is.
    pub front: usize,
    /// Another kind of tab is in front instead (a terminal tab, by its
    /// entity id; the shell keeps those tabs). Bringing any query tab
    /// forward clears it.
    pub other_front: Option<u64>,
}

impl<Q: PartialEq> ConnTab<Q> {
    fn new(id: Uuid) -> Self {
        Self { id, scratch: None, queries: Vec::new(), front: 0, other_front: None }
    }

    /// Every query tab in strip order: the scratch tab, then the others.
    pub fn all(&self) -> impl Iterator<Item = &Q> {
        self.scratch.iter().chain(self.queries.iter())
    }

    /// How many tabs the strip shows.
    pub fn len(&self) -> usize {
        self.queries.len() + usize::from(self.scratch.is_some())
    }

    /// The tab at `ix` in strip order.
    pub fn at(&self, ix: usize) -> Option<&Q> {
        self.all().nth(ix)
    }

    /// Where `query` is in strip order.
    pub fn index_of(&self, query: &Q) -> Option<usize> {
        self.all().position(|q| q == query)
    }

    pub fn contains(&self, query: &Q) -> bool {
        self.index_of(query).is_some()
    }

    pub fn is_scratch(&self, query: &Q) -> bool {
        self.scratch.as_ref() == Some(query)
    }

    /// Where the closable tabs start in strip order.
    fn offset(&self) -> usize {
        usize::from(self.scratch.is_some())
    }

    /// The query tab in front; none while another kind of tab is.
    pub fn front_query(&self) -> Option<&Q> {
        if self.other_front.is_some() {
            return None;
        }
        self.at(self.front)
    }
}

impl<Q: PartialEq + Clone> ConnTab<Q> {
    /// Every query tab in strip order, owned.
    pub fn strip(&self) -> Vec<Q> {
        self.all().cloned().collect()
    }
}

impl<Q: PartialEq> ConnTab<Q> {
    /// The tab that was in front, found in `moving` (the strip taken out
    /// of this tab, in order): `front` indexes it.
    fn front_query_of<'a>(&self, moving: &'a [Q]) -> Option<&'a Q> {
        moving.get(self.front)
    }
}

/// What [`ConnTabs::merge_into`] moved.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedTabs<Q> {
    /// The tabs that moved, in strip order (the scratch first).
    pub moved: Vec<Q>,
    /// The merged-away connection's scratch tab, now an ordinary tab.
    pub scratch: Option<Q>,
}

/// The connection tabs of a window, in strip order.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnTabs<Q> {
    tabs: Vec<ConnTab<Q>>,
    active: usize,
}

impl<Q> Default for ConnTabs<Q> {
    fn default() -> Self {
        Self { tabs: Vec::new(), active: 0 }
    }
}

/// Where the front index goes after removing `removed` from `len + 1` items.
fn front_after_remove(front: usize, removed: usize, len: usize) -> usize {
    if front > removed {
        front - 1
    } else {
        front.min(len.saturating_sub(1))
    }
}

/// The index one step before (or after) `ix` among `len` tabs, wrapping
/// around at the ends; `None` when there is no other tab to go to.
pub fn wrap_step(ix: usize, len: usize, forward: bool) -> Option<usize> {
    if len < 2 {
        return None;
    }
    Some(if forward { (ix + 1) % len } else { (ix + len - 1) % len })
}

impl<Q: PartialEq> ConnTabs<Q> {
    /// Only the tests ask since phase 21 (the connection strip is gone).
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn tabs(&self) -> &[ConnTab<Q>] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn position(&self, id: Uuid) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn get(&self, id: Uuid) -> Option<&ConnTab<Q>> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active(&self) -> Option<&ConnTab<Q>> {
        self.tabs.get(self.active)
    }

    pub fn active_id(&self) -> Option<Uuid> {
        self.active().map(|t| t.id)
    }

    /// The query tab in front of the connection in front.
    pub fn front_query(&self) -> Option<&Q> {
        self.active().and_then(ConnTab::front_query)
    }

    /// Brings `id` to the front, adding its tab at the end when it has none.
    /// Returns whether a tab was added.
    pub fn open(&mut self, id: Uuid) -> bool {
        match self.position(id) {
            Some(ix) => {
                self.active = ix;
                false
            }
            None => {
                self.tabs.push(ConnTab::new(id));
                self.active = self.tabs.len() - 1;
                true
            }
        }
    }

    /// Brings the open connection `id` to the front; false when it has no tab.
    pub fn activate(&mut self, id: Uuid) -> bool {
        match self.position(id) {
            Some(ix) => {
                self.active = ix;
                true
            }
            None => false,
        }
    }

    /// Removes the tab of `id` with its query tabs, and returns it.
    pub fn close(&mut self, id: Uuid) -> Option<ConnTab<Q>> {
        let ix = self.position(id)?;
        let tab = self.tabs.remove(ix);
        self.active = front_after_remove(self.active, ix, self.tabs.len());
        Some(tab)
    }

    /// Adds a query tab to connection `id` (which must be open) and puts it
    /// in front of that connection. Returns false when `id` has no tab.
    pub fn add_query(&mut self, id: Uuid, query: Q) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return false };
        tab.queries.push(query);
        tab.front = tab.len() - 1;
        tab.other_front = None;
        true
    }

    /// Puts another kind of tab (`other`, a terminal) in front of the open
    /// connection `id`, and that connection in front. False when `id` has
    /// no tab.
    pub fn show_other(&mut self, id: Uuid, other: u64) -> bool {
        let Some(ix) = self.position(id) else { return false };
        self.active = ix;
        self.tabs[ix].other_front = Some(other);
        true
    }

    /// Puts `other` in front within `id`'s own tabs without bringing `id`
    /// forward (QA Run 12, item 4: an agent's terminal opens behind; the
    /// user's front connection stays). False when `id` has no tab.
    pub fn set_other_front(&mut self, id: Uuid, other: u64) -> bool {
        let Some(ix) = self.position(id) else { return false };
        self.tabs[ix].other_front = Some(other);
        true
    }

    /// `other` is no longer in front of its connection (it closed): the
    /// connection's front query tab is again.
    pub fn clear_other(&mut self, other: u64) {
        for tab in &mut self.tabs {
            if tab.other_front == Some(other) {
                tab.other_front = None;
            }
        }
    }

    /// The other kind of tab in front of the connection in front, if any.
    pub fn front_other(&self) -> Option<u64> {
        self.active().and_then(|t| t.other_front)
    }

    /// Gives connection `id` (which must be open) its scratch tab, first in
    /// its strip and in front. False when it has no tab or already has a
    /// scratch tab: there is never a second.
    pub fn set_scratch(&mut self, id: Uuid, query: Q) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return false };
        if tab.scratch.is_some() {
            return false;
        }
        tab.scratch = Some(query);
        tab.front = 0;
        tab.other_front = None;
        true
    }

    /// Connection `id`'s scratch tab, if it is open and has one.
    pub fn scratch(&self, id: Uuid) -> Option<&Q> {
        self.get(id).and_then(|t| t.scratch.as_ref())
    }

    /// Puts query tab `ix` of the connection in front in front.
    pub fn select_query(&mut self, ix: usize) -> bool {
        match self.tabs.get_mut(self.active) {
            Some(tab) if ix < tab.len() => {
                tab.front = ix;
                tab.other_front = None;
                true
            }
            _ => false,
        }
    }

    /// Removes a query tab from whichever connection holds it. A scratch
    /// tab is never removed: it closes only with its connection.
    pub fn remove_query(&mut self, query: &Q) -> Option<Q> {
        let tab = self.tabs.iter_mut().find(|t| t.queries.contains(query))?;
        let ix = tab.queries.iter().position(|q| q == query)?;
        let removed = tab.queries.remove(ix);
        tab.front = front_after_remove(tab.front, ix + tab.offset(), tab.len());
        Some(removed)
    }

    /// The connection holding `query`, and its index there in strip order.
    pub fn locate(&self, query: &Q) -> Option<(Uuid, usize)> {
        self.tabs.iter().find_map(|t| t.index_of(query).map(|ix| (t.id, ix)))
    }

    /// Whether `query` is a connection's scratch tab.
    pub fn is_scratch(&self, query: &Q) -> bool {
        self.tabs.iter().any(|t| t.is_scratch(query))
    }

    /// Brings `query` to the front, with its connection. False when no
    /// connection holds it.
    pub fn show_query(&mut self, query: &Q) -> bool {
        let Some((id, ix)) = self.locate(query) else { return false };
        self.activate(id);
        self.select_query(ix)
    }

    /// Moves `query` to the open connection `to`, in front there. False when
    /// `to` is not open or already holds it.
    pub fn move_query(&mut self, query: &Q, to: Uuid) -> bool {
        match self.locate(query) {
            Some((from, _)) if from != to && self.position(to).is_some() => {}
            _ => return false,
        }
        let Some(moved) = self.remove_query(query) else { return false };
        self.add_query(to, moved)
    }

    /// Removes every query tab of `query`'s connection but `query` and the
    /// scratch tab, and returns them.
    pub fn remove_others(&mut self, query: &Q) -> Vec<Q> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.contains(query)) else { return Vec::new() };
        let all = std::mem::take(&mut tab.queries);
        let (keep, removed): (Vec<Q>, Vec<Q>) = all.into_iter().partition(|q| q == query);
        tab.queries = keep;
        tab.front = tab.index_of(query).unwrap_or(0);
        tab.other_front = None;
        removed
    }

    /// Phase 15c: the merged-away connection `from`'s tabs join `to`, in
    /// order, after `to`'s own. When `to` has no tab, `from`'s tab takes its
    /// id in place (same position, same front tab). `from`'s scratch tab
    /// becomes an ordinary tab, first of those that moved: `to`'s own
    /// scratch is never replaced. When `from` was in front, `to` is, with
    /// the same query tab in front. Returns the tabs that moved, scratch
    /// first, and which of them was the scratch; `None` when `from` has no
    /// tab.
    pub fn merge_into(&mut self, from: Uuid, to: Uuid) -> Option<MergedTabs<Q>>
    where
        Q: Clone,
    {
        let from_ix = self.position(from)?;
        if from == to {
            return None;
        }
        let was_active = self.active == from_ix;
        let mut moving = self.tabs[from_ix].scratch.take().into_iter().collect::<Vec<Q>>();
        let scratch = moving.first().cloned();
        moving.extend(std::mem::take(&mut self.tabs[from_ix].queries));
        let front_q = self.tabs[from_ix].front_query_of(&moving).cloned();
        let other_front = self.tabs[from_ix].other_front;
        match self.position(to) {
            None => {
                let tab = &mut self.tabs[from_ix];
                tab.id = to;
                tab.queries = moving.clone();
                tab.front = front_q.as_ref().and_then(|q| tab.index_of(q)).unwrap_or(0);
            }
            Some(_) => {
                self.close(from);
                let to_ix = self.position(to).expect("still open");
                let tab = &mut self.tabs[to_ix];
                tab.queries.extend(moving.iter().cloned());
                if was_active {
                    if let Some(ix) = front_q.as_ref().and_then(|q| tab.index_of(q)) {
                        tab.front = ix;
                    }
                    tab.other_front = other_front;
                    self.active = to_ix;
                }
            }
        }
        Some(MergedTabs { moved: moving, scratch })
    }

    /// Drops the tabs of connections `keep` rejects (deleted profiles) and
    /// returns them.
    pub fn retain(&mut self, mut keep: impl FnMut(Uuid) -> bool) -> Vec<ConnTab<Q>> {
        let mut removed = Vec::new();
        let ids: Vec<Uuid> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            if !keep(id)
                && let Some(tab) = self.close(id)
            {
                removed.push(tab);
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<Uuid> {
        (0..n).map(|_| Uuid::new_v4()).collect()
    }

    fn order(tabs: &ConnTabs<u32>) -> Vec<Uuid> {
        tabs.tabs().iter().map(|t| t.id).collect()
    }

    #[test]
    fn opening_appends_once_and_brings_to_front() {
        let id = ids(2);
        let mut tabs = ConnTabs::<u32>::default();
        assert!(tabs.open(id[0]));
        assert!(tabs.open(id[1]));
        assert_eq!(tabs.active_id(), Some(id[1]));
        // Opening an open connection switches to it; no second tab.
        assert!(!tabs.open(id[0]));
        assert_eq!(tabs.active_id(), Some(id[0]));
        assert_eq!(order(&tabs), vec![id[0], id[1]]);
        assert!(!tabs.activate(Uuid::new_v4()));
    }

    #[test]
    fn each_connection_remembers_its_front_query() {
        let id = ids(2);
        let mut tabs = ConnTabs::default();
        tabs.open(id[0]);
        tabs.add_query(id[0], 1);
        tabs.add_query(id[0], 2);
        tabs.select_query(0);
        tabs.open(id[1]);
        tabs.add_query(id[1], 3);
        assert_eq!(tabs.front_query(), Some(&3));
        tabs.activate(id[0]);
        assert_eq!(tabs.front_query(), Some(&1));
        assert_eq!(tabs.get(id[1]).unwrap().queries, vec![3]);
        assert!(!tabs.add_query(Uuid::new_v4(), 9));
        assert!(!tabs.select_query(5));
    }

    #[test]
    fn closing_the_front_connection_brings_its_right_neighbour() {
        let id = ids(3);
        let mut tabs = ConnTabs::<u32>::default();
        for i in &id {
            tabs.open(*i);
        }
        tabs.activate(id[1]);
        tabs.close(id[1]);
        assert_eq!(tabs.active_id(), Some(id[2]));
        // The last one closing falls back to its left neighbour.
        tabs.close(id[2]);
        assert_eq!(tabs.active_id(), Some(id[0]));
        tabs.close(id[0]);
        assert_eq!(tabs.active_id(), None);
        assert!(tabs.is_empty());
        assert!(tabs.close(id[0]).is_none());
    }

    #[test]
    fn closing_a_connection_behind_keeps_the_front_one() {
        let id = ids(3);
        let mut tabs = ConnTabs::<u32>::default();
        for i in &id {
            tabs.open(*i);
        }
        tabs.close(id[0]);
        assert_eq!(tabs.active_id(), Some(id[2]));
        tabs.activate(id[1]);
        tabs.close(id[2]);
        assert_eq!(tabs.active_id(), Some(id[1]));
    }

    #[test]
    fn closing_a_connection_takes_its_queries() {
        let id = ids(2);
        let mut tabs = ConnTabs::default();
        tabs.open(id[0]);
        tabs.add_query(id[0], 1);
        tabs.add_query(id[0], 2);
        tabs.open(id[1]);
        tabs.add_query(id[1], 3);
        let closed = tabs.close(id[0]).unwrap();
        assert_eq!(closed.queries, vec![1, 2]);
        assert_eq!(tabs.remove_query(&1), None);
        assert_eq!(tabs.front_query(), Some(&3));
    }

    #[test]
    fn removing_queries_follows_the_same_rule() {
        let id = ids(1)[0];
        let mut tabs = ConnTabs::default();
        tabs.open(id);
        for q in 1..=4 {
            tabs.add_query(id, q);
        }
        tabs.select_query(1);
        // Front closes: its right neighbour comes forward.
        assert_eq!(tabs.remove_query(&2), Some(2));
        assert_eq!(tabs.front_query(), Some(&3));
        // A query behind closes: the front one stays.
        tabs.remove_query(&1);
        assert_eq!(tabs.front_query(), Some(&3));
        // The last one in front closes: the left one comes forward.
        tabs.select_query(1);
        assert_eq!(tabs.front_query(), Some(&4));
        tabs.remove_query(&4);
        assert_eq!(tabs.front_query(), Some(&3));
        tabs.remove_query(&3);
        assert_eq!(tabs.front_query(), None);
        // The connection stays open with no query tabs.
        assert_eq!(tabs.active_id(), Some(id));
        assert_eq!(tabs.remove_query(&3), None);
    }

    #[test]
    fn queries_of_a_connection_behind_close_without_switching() {
        let id = ids(2);
        let mut tabs = ConnTabs::default();
        tabs.open(id[0]);
        tabs.add_query(id[0], 1);
        tabs.add_query(id[0], 2);
        tabs.open(id[1]);
        tabs.add_query(id[1], 3);
        tabs.remove_query(&2);
        assert_eq!(tabs.active_id(), Some(id[1]));
        assert_eq!(tabs.get(id[0]).unwrap().front_query(), Some(&1));
    }

    #[test]
    fn retain_drops_deleted_connections() {
        let id = ids(3);
        let mut tabs = ConnTabs::<u32>::default();
        for i in &id {
            tabs.open(*i);
        }
        let removed = tabs.retain(|i| i != id[2]);
        assert_eq!(removed.len(), 1);
        assert_eq!(order(&tabs), vec![id[0], id[1]]);
        assert_eq!(tabs.active_id(), Some(id[1]));
    }

    #[test]
    fn queries_move_between_connections_and_can_be_shown() {
        let id = ids(2);
        let mut tabs = ConnTabs::default();
        tabs.open(id[0]);
        tabs.add_query(id[0], 1);
        tabs.add_query(id[0], 2);
        tabs.open(id[1]);
        tabs.add_query(id[1], 3);
        assert_eq!(tabs.locate(&2), Some((id[0], 1)));
        assert!(tabs.show_query(&1));
        assert_eq!(tabs.active_id(), Some(id[0]));
        assert_eq!(tabs.front_query(), Some(&1));
        assert!(tabs.move_query(&1, id[1]));
        assert_eq!(tabs.get(id[1]).unwrap().queries, vec![3, 1]);
        assert_eq!(tabs.get(id[1]).unwrap().front_query(), Some(&1));
        assert_eq!(tabs.get(id[0]).unwrap().queries, vec![2]);
        // Not to itself, not to a connection that is not open.
        assert!(!tabs.move_query(&1, id[1]));
        assert!(!tabs.move_query(&2, Uuid::new_v4()));
        assert!(!tabs.show_query(&9));
    }

    #[test]
    fn closing_other_tabs_keeps_only_the_one() {
        let id = ids(1)[0];
        let mut tabs = ConnTabs::default();
        tabs.open(id);
        for q in 1..=4 {
            tabs.add_query(id, q);
        }
        assert_eq!(tabs.remove_others(&3), vec![1, 2, 4]);
        assert_eq!(tabs.front_query(), Some(&3));
        assert!(tabs.remove_others(&9).is_empty());
    }

    #[test]
    fn a_connection_has_one_scratch_tab_first_that_never_closes_alone() {
        let id = ids(1)[0];
        let mut tabs = ConnTabs::default();
        tabs.open(id);
        tabs.add_query(id, 1);
        assert!(tabs.set_scratch(id, 0));
        assert!(!tabs.set_scratch(id, 9), "never a second");
        assert!(!tabs.set_scratch(Uuid::new_v4(), 9));
        tabs.add_query(id, 2);
        let conn = tabs.get(id).unwrap();
        assert_eq!(conn.strip(), vec![0, 1, 2], "scratch first");
        assert_eq!(conn.front_query(), Some(&2));
        assert_eq!(tabs.scratch(id), Some(&0));
        assert!(tabs.is_scratch(&0) && !tabs.is_scratch(&1));
        assert_eq!(tabs.locate(&1), Some((id, 1)));
        // Not closed, moved or closed as one of the others.
        assert_eq!(tabs.remove_query(&0), None);
        assert!(!tabs.move_query(&0, Uuid::new_v4()));
        assert_eq!(tabs.remove_others(&2), vec![1]);
        assert_eq!(tabs.get(id).unwrap().strip(), vec![0, 2]);
        assert_eq!(tabs.front_query(), Some(&2));
        // Closing the last other tab brings the scratch tab forward.
        tabs.remove_query(&2);
        assert_eq!(tabs.front_query(), Some(&0));
        assert!(tabs.select_query(0) && !tabs.select_query(1));
        // It goes with its connection.
        assert_eq!(tabs.close(id).unwrap().scratch, Some(0));
    }

    #[test]
    fn tab_steps_wrap_around() {
        assert_eq!(wrap_step(0, 3, true), Some(1));
        assert_eq!(wrap_step(2, 3, true), Some(0));
        assert_eq!(wrap_step(0, 3, false), Some(2));
        assert_eq!(wrap_step(1, 3, false), Some(0));
        assert_eq!(wrap_step(0, 1, true), None);
        assert_eq!(wrap_step(0, 0, false), None);
    }

    #[test]
    fn a_terminal_in_front_hides_the_front_query_until_one_is_chosen() {
        let id = ids(2);
        let mut tabs = ConnTabs::default();
        tabs.open(id[0]);
        tabs.add_query(id[0], 1);
        tabs.open(id[1]);
        tabs.add_query(id[1], 2);
        assert!(tabs.show_other(id[0], 77));
        assert_eq!(tabs.active_id(), Some(id[0]));
        assert_eq!(tabs.front_other(), Some(77));
        assert_eq!(tabs.front_query(), None);
        // The other connection keeps its own front.
        tabs.activate(id[1]);
        assert_eq!((tabs.front_other(), tabs.front_query()), (None, Some(&2)));
        // Choosing a query tab brings it back; so does closing the terminal.
        tabs.show_other(id[0], 77);
        assert!(tabs.select_query(0));
        assert_eq!((tabs.front_other(), tabs.front_query()), (None, Some(&1)));
        tabs.show_other(id[0], 77);
        tabs.clear_other(77);
        assert_eq!(tabs.front_query(), Some(&1));
        assert!(!tabs.show_other(Uuid::new_v4(), 1));
    }

    #[test]
    fn a_merged_connection_with_no_kept_tab_takes_its_id_in_place() {
        let [a, dropped, kept] = ids(3)[..] else { unreachable!() };
        let mut tabs: ConnTabs<u32> = ConnTabs::default();
        tabs.open(a);
        tabs.open(dropped);
        tabs.set_scratch(dropped, 10);
        tabs.add_query(dropped, 11);
        tabs.add_query(dropped, 12);
        tabs.select_query(1);
        let merged = tabs.merge_into(dropped, kept).expect("moved");
        assert_eq!(merged.moved, vec![10, 11, 12]);
        assert_eq!(merged.scratch, Some(10));
        assert_eq!(order(&tabs), vec![a, kept], "same position");
        assert_eq!(tabs.active_id(), Some(kept));
        assert_eq!(tabs.front_query(), Some(&11), "the same tab in front");
        assert!(tabs.scratch(kept).is_none(), "the dropped scratch is an ordinary tab now");
    }

    #[test]
    fn a_merged_connection_joins_the_kept_one_after_its_tabs() {
        let [dropped, kept] = ids(2)[..] else { unreachable!() };
        let mut tabs: ConnTabs<u32> = ConnTabs::default();
        tabs.open(kept);
        tabs.set_scratch(kept, 1);
        tabs.add_query(kept, 2);
        tabs.open(dropped);
        tabs.add_query(dropped, 20);
        tabs.add_query(dropped, 21);
        tabs.select_query(0);
        let merged = tabs.merge_into(dropped, kept).expect("moved");
        assert_eq!(merged.moved, vec![20, 21]);
        assert_eq!(order(&tabs), vec![kept]);
        assert_eq!(tabs.get(kept).expect("open").strip(), vec![1, 2, 20, 21]);
        assert_eq!(tabs.scratch(kept), Some(&1), "the kept scratch stays");
        assert_eq!(tabs.front_query(), Some(&20), "the front tab stays in front");
        assert!(tabs.merge_into(dropped, kept).is_none(), "nothing left to move");
    }
}
