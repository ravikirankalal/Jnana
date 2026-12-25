//! Phase 14g: short handles. Each agent session numbers the terminals and
//! files it works with, `t1`, `t2`… and `f1`, `f2`…, in the order it first
//! had them (opened, adopted, resumed, or a user's tab it was shown). A
//! handle is never reused within the session, so `t1` never silently means
//! another terminal after the first one closes.
//!
//! Every tool that takes `terminal` or `file` accepts a handle, the numeric
//! id (kept in answers for one release) or the title.

use std::collections::HashMap;

/// Terminal or file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Terminal,
    File,
}

impl Kind {
    fn prefix(self) -> char {
        match self {
            Kind::Terminal => 't',
            Kind::File => 'f',
        }
    }
}

/// One session's handles: tab id (the entity id) ↔ number.
#[derive(Default, Debug, Clone)]
pub struct HandleBook {
    next: HashMap<Kind, u32>,
    by_id: HashMap<(Kind, u64), u32>,
}

impl HandleBook {
    /// The handle of tab `id`, numbered now when it has none.
    pub fn assign(&mut self, kind: Kind, id: u64) -> String {
        let n = match self.by_id.get(&(kind, id)) {
            Some(n) => *n,
            None => {
                let next = self.next.entry(kind).or_insert(0);
                *next += 1;
                self.by_id.insert((kind, id), *next);
                *next
            }
        };
        format!("{}{n}", kind.prefix())
    }

    /// Tab `old`'s handle names tab `new` from now on (the same file, opened
    /// again), whatever `new` had.
    pub fn rebind(&mut self, kind: Kind, old: u64, new: u64) {
        if let Some(n) = self.by_id.remove(&(kind, old)) {
            self.by_id.insert((kind, new), n);
        }
    }

    /// The handle tab `id` has, if any.
    pub fn get(&self, kind: Kind, id: u64) -> Option<String> {
        self.by_id.get(&(kind, id)).map(|n| format!("{}{n}", kind.prefix()))
    }

    /// The tab id handle `key` (like `t2`, any case) names.
    pub fn resolve(&self, kind: Kind, key: &str) -> Option<u64> {
        let n: u32 = parse(kind, key)?;
        self.by_id.iter().find(|((k, _), v)| *k == kind && **v == n).map(|((_, id), _)| *id)
    }

    /// Takes `other`'s tabs over (resume): the ones this book lacks get the
    /// next numbers here, in their old order.
    pub fn absorb(&mut self, other: &HandleBook) {
        let mut old: Vec<(&(Kind, u64), &u32)> = other.by_id.iter().collect();
        old.sort_by_key(|((k, _), n)| (*k == Kind::File, **n));
        for ((kind, id), _) in old {
            self.assign(*kind, *id);
        }
    }
}

/// `t7` → 7 for terminals (`f7` for files); anything else `None`.
pub fn parse(kind: Kind, key: &str) -> Option<u32> {
    let key = key.trim();
    let mut chars = key.chars();
    let first = chars.next()?;
    if first.to_ascii_lowercase() != kind.prefix() {
        return None;
    }
    let rest = chars.as_str();
    (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())).then(|| rest.parse().ok()).flatten().filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_count_per_kind_in_order() {
        let mut b = HandleBook::default();
        assert_eq!(b.assign(Kind::Terminal, 900), "t1");
        assert_eq!(b.assign(Kind::File, 901), "f1");
        assert_eq!(b.assign(Kind::Terminal, 905), "t2");
        assert_eq!(b.assign(Kind::Terminal, 900), "t1", "the same tab keeps its handle");
        assert_eq!(b.get(Kind::Terminal, 905).as_deref(), Some("t2"));
        assert_eq!(b.get(Kind::File, 905), None);
        assert_eq!(b.resolve(Kind::Terminal, "t2"), Some(905));
        assert_eq!(b.resolve(Kind::Terminal, " T1 "), Some(900));
        assert_eq!(b.resolve(Kind::File, "f1"), Some(901));
        assert_eq!(b.resolve(Kind::Terminal, "f1"), None, "a file handle never names a terminal");
        assert_eq!(b.resolve(Kind::Terminal, "t3"), None);
    }

    #[test]
    fn only_short_handles_parse() {
        assert_eq!(parse(Kind::Terminal, "t12"), Some(12));
        for not in ["t", "t0", "terminal 2", "Terminal 2", "t1a", "12", ""] {
            assert_eq!(parse(Kind::Terminal, not), None, "{not}");
        }
    }

    #[test]
    fn a_resumed_session_keeps_numbering_on() {
        let mut old = HandleBook::default();
        old.assign(Kind::Terminal, 1);
        old.assign(Kind::Terminal, 2);
        old.assign(Kind::File, 3);
        let mut new = HandleBook::default();
        new.assign(Kind::Terminal, 2);
        new.absorb(&old);
        assert_eq!(new.get(Kind::Terminal, 2).as_deref(), Some("t1"), "kept");
        assert_eq!(new.get(Kind::Terminal, 1).as_deref(), Some("t2"));
        assert_eq!(new.get(Kind::File, 3).as_deref(), Some("f1"));
    }

    /// Live retest 3: the user's terminal (t1 for the agent now) and the
    /// resumed session's terminal (t1 there) never share a handle, and the
    /// one the agent has keeps it.
    #[test]
    fn resuming_never_renumbers_what_the_agent_has() {
        let mut now = HandleBook::default();
        now.assign(Kind::Terminal, 439);
        let mut resumed = HandleBook::default();
        resumed.assign(Kind::Terminal, 442);
        now.absorb(&resumed);
        assert_eq!(now.get(Kind::Terminal, 439).as_deref(), Some("t1"));
        assert_eq!(now.get(Kind::Terminal, 442).as_deref(), Some("t2"));
        assert_eq!(now.resolve(Kind::Terminal, "t1"), Some(439));
    }
}
