//! Back and forward through the query tabs you looked at, across
//! connections, like a browser's history: visiting a tab after going back
//! drops the forward entries, and closed tabs are skipped. Plain
//! bookkeeping, free of UI, so the rules are tested on their own.

/// The query tabs visited, oldest first, and where in that list you are.
#[derive(Debug, Clone, PartialEq)]
pub struct NavHistory<T> {
    entries: Vec<T>,
    /// Index of the tab in front; meaningless while `entries` is empty.
    current: usize,
}

impl<T> Default for NavHistory<T> {
    fn default() -> Self {
        Self { entries: Vec::new(), current: 0 }
    }
}

/// Entries kept; the oldest go first.
const LIMIT: usize = 100;

impl<T: Copy + PartialEq> NavHistory<T> {
    /// Records that `tab` is now in front. Coming back to the tab you are on
    /// changes nothing; anything else drops what was ahead of you.
    pub fn visit(&mut self, tab: T) {
        if self.entries.get(self.current) == Some(&tab) {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.current + 1);
        }
        // A tab appears once: revisiting it moves it to the end.
        self.entries.retain(|t| *t != tab);
        self.entries.push(tab);
        if self.entries.len() > LIMIT {
            self.entries.remove(0);
        }
        self.current = self.entries.len() - 1;
    }

    /// Forgets a closed tab.
    pub fn remove(&mut self, tab: T) {
        let Some(ix) = self.entries.iter().position(|t| *t == tab) else { return };
        self.entries.remove(ix);
        if ix < self.current || (ix == self.current && self.current > 0 && self.current >= self.entries.len()) {
            self.current -= 1;
        }
        self.current = self.current.min(self.entries.len().saturating_sub(1));
    }

    /// The tab visited before the one in front (what Back goes to).
    pub fn previous(&self) -> Option<T> {
        self.current.checked_sub(1).and_then(|ix| self.entries.get(ix).copied())
    }

    /// The tabs visited, oldest first.
    pub fn visited(&self) -> &[T] {
        &self.entries
    }

    pub fn can_go_back(&self) -> bool {
        !self.entries.is_empty() && self.current > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.current + 1 < self.entries.len()
    }

    /// Steps back and returns the tab to show.
    pub fn back(&mut self) -> Option<T> {
        if !self.can_go_back() {
            return None;
        }
        self.current -= 1;
        self.entries.get(self.current).copied()
    }

    /// Steps forward and returns the tab to show.
    pub fn forward(&mut self) -> Option<T> {
        if !self.can_go_forward() {
            return None;
        }
        self.current += 1;
        self.entries.get(self.current).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_walk_the_visits() {
        let mut nav = NavHistory::default();
        assert!(!nav.can_go_back() && !nav.can_go_forward());
        for t in [1, 2, 3] {
            nav.visit(t);
        }
        assert_eq!(nav.back(), Some(2));
        assert_eq!(nav.back(), Some(1));
        assert_eq!(nav.back(), None);
        assert_eq!(nav.forward(), Some(2));
        // Arriving at the tab you went back to records nothing new.
        nav.visit(2);
        assert_eq!(nav.forward(), Some(3));
        assert_eq!(nav.forward(), None);
    }

    #[test]
    fn the_previous_tab_is_the_one_back_goes_to() {
        let mut nav = NavHistory::default();
        assert_eq!(nav.previous(), None);
        nav.visit(1);
        assert_eq!(nav.previous(), None);
        nav.visit(2);
        nav.visit(3);
        assert_eq!(nav.previous(), Some(2));
        assert_eq!(nav.visited(), &[1, 2, 3]);
        nav.back();
        assert_eq!(nav.previous(), Some(1));
    }

    #[test]
    fn a_new_visit_after_going_back_drops_the_way_forward() {
        let mut nav = NavHistory::default();
        for t in [1, 2, 3] {
            nav.visit(t);
        }
        nav.back();
        nav.visit(4);
        assert!(!nav.can_go_forward());
        assert_eq!(nav.back(), Some(2));
        assert_eq!(nav.back(), Some(1));
    }

    #[test]
    fn revisiting_moves_a_tab_to_the_end() {
        let mut nav = NavHistory::default();
        for t in [1, 2, 3, 1] {
            nav.visit(t);
        }
        assert_eq!(nav.back(), Some(3));
        assert_eq!(nav.back(), Some(2));
        assert_eq!(nav.back(), None);
    }

    #[test]
    fn closed_tabs_are_skipped() {
        let mut nav = NavHistory::default();
        for t in [1, 2, 3] {
            nav.visit(t);
        }
        nav.remove(2);
        assert_eq!(nav.back(), Some(1));
        assert_eq!(nav.forward(), Some(3));
        // Closing the tab in front puts you on the one before it.
        nav.remove(3);
        assert_eq!(nav.back(), None);
        assert!(!nav.can_go_forward());
        nav.remove(1);
        assert!(!nav.can_go_back());
        nav.visit(5);
        assert!(!nav.can_go_back());
    }

    #[test]
    fn history_is_bounded() {
        let mut nav = NavHistory::default();
        for t in 0..(LIMIT as u32 + 10) {
            nav.visit(t);
        }
        let mut steps = 0;
        while nav.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, LIMIT - 1);
    }
}
