//! The order of the start view's rows, and when it is taken.
//!
//! Found just now and used last first, then those that answer, those with
//! trouble last. The order is taken when the page is shown. It is taken once
//! more when the checks, the scan and the sign-in tries running then have all
//! ended, and only if the user has not touched the page. Otherwise it stands:
//! a row that comes in lands under the last one, so nothing moves under the
//! pointer or the selection.
//!
//! Not here: what counts as trouble (`rows.rs`).

use std::cmp::Reverse;
use std::time::SystemTime;

use uuid::Uuid;

/// What a row's place in the order follows from.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Standing {
    pub trouble: bool,
    pub new: bool,
    pub used: Option<SystemTime>,
}

/// The order as taken.
#[derive(Debug, Default)]
pub(super) struct Order {
    ids: Vec<Uuid>,
    /// Taken with nothing still running: it is not taken again.
    settled: bool,
    touched: bool,
}

/// `rows` (in the saved order) ranked.
fn ranked(rows: &[(Uuid, Standing)]) -> Vec<Uuid> {
    let mut sorted = rows.to_vec();
    // Stable: equals keep the saved order.
    sorted.sort_by_key(|(_, s)| (s.trouble, !s.new, Reverse(s.used)));
    sorted.into_iter().map(|(id, _)| id).collect()
}

impl Order {
    /// The page is shown again: the order is taken afresh.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The user did something on the page: the order stands.
    pub fn touch(&mut self) {
        self.touched = true;
    }

    /// Where `id` stands; a row not yet arranged is last.
    pub fn place(&self, id: Uuid) -> usize {
        self.ids.iter().position(|i| *i == id).unwrap_or(usize::MAX)
    }

    /// Brings the order up to the rows there are now. `busy`: states are
    /// still arriving.
    pub fn arrange(&mut self, rows: &[(Uuid, Standing)], busy: bool) {
        self.ids.retain(|id| rows.iter().any(|(r, _)| r == id));
        if self.ids.is_empty() || (!self.settled && !busy && !self.touched) {
            self.ids = ranked(rows);
            self.settled = !busy;
            return;
        }
        for (id, _) in rows {
            if !self.ids.contains(id) {
                self.ids.push(*id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn standing(trouble: bool, new: bool, used: u64) -> Standing {
        Standing { trouble, new, used: (used > 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(used)) }
    }

    #[test]
    fn new_and_used_first_trouble_last() {
        let ids: Vec<Uuid> = (0..5).map(|_| Uuid::new_v4()).collect();
        let rows = [
            (ids[0], standing(true, false, 900)),
            (ids[1], standing(false, false, 0)),
            (ids[2], standing(false, false, 100)),
            (ids[3], standing(false, false, 500)),
            (ids[4], standing(false, true, 0)),
        ];
        assert_eq!(ranked(&rows), [ids[4], ids[3], ids[2], ids[1], ids[0]]);
    }

    #[test]
    fn taken_once_more_when_the_states_are_in_and_then_it_stands() {
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let fine = standing(false, false, 0);
        let bad = standing(true, false, 0);
        let mut order = Order::default();
        order.arrange(&[(a, fine), (b, fine)], true);
        order.arrange(&[(a, bad), (b, fine), (c, fine)], true);
        assert_eq!((order.place(a), order.place(c)), (0, 2), "while states arrive nothing moves; a new row lands last");
        order.arrange(&[(a, bad), (b, fine), (c, fine)], false);
        assert_eq!(order.place(a), 2, "all in: trouble goes last");
        order.arrange(&[(a, fine), (b, bad), (c, fine)], false);
        assert_eq!(order.place(b), 0, "and it stands");

        let mut touched = Order::default();
        touched.arrange(&[(a, fine), (b, fine)], true);
        touched.touch();
        touched.arrange(&[(a, bad), (b, fine)], false);
        assert_eq!(touched.place(a), 0, "never under the user's selection or pointer");
        touched.reset();
        touched.arrange(&[(a, bad), (b, fine)], false);
        assert_eq!(touched.place(a), 1, "shown again, taken again");
    }
}
