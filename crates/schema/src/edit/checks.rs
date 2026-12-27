//! The reads that tell what a change would run into, run when the change is
//! made. An answer is kept by its check (line, kind and query), so one of an
//! older draft never lands on a newer one; a check no longer called for is
//! dropped with its read.
//!
//! Not here: which checks a draft calls for (`jnana_db::alter`), their words
//! (`words`).

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{Context, Task};
use jnana_db::Engine;
use jnana_db::alter::{CheckAnswer, CheckWhat, DraftCheck, DraftLine, LineState};

use super::tab::EditSchemaTab;
use super::words;

struct Held {
    answer: Option<Arc<CheckAnswer>>,
    _task: Task<()>,
}

#[derive(Default)]
pub(super) struct Checks {
    /// Those the draft calls for, in its order.
    wanted: Vec<DraftCheck>,
    held: HashMap<DraftCheck, Held>,
}

impl Checks {
    pub(super) fn clear(&mut self) {
        self.wanted.clear();
        self.held.clear();
    }
}

/// Something a check found in the way of a line.
pub(super) struct Found {
    pub line: DraftLine,
    pub words: String,
    /// The rows in the way, where they can be shown.
    pub filter: Option<String>,
    /// It will be refused, lose something or break: said in amber. Else it is
    /// only worth knowing.
    pub serious: bool,
    /// The statement will be refused.
    pub refuses: bool,
    pub what: CheckWhat,
}

impl EditSchemaTab {
    pub(super) fn check(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let wanted = draft.checks();
        self.checks.held.retain(|check, _| wanted.contains(check));
        self.checks.wanted = wanted.clone();
        for check in wanted {
            if !self.checks.held.contains_key(&check) {
                self.ask(check, None, cx);
            }
        }
    }

    /// The rows may have changed since (fixed in another tab): every check is
    /// asked again, its last answer standing until the new one comes.
    pub(super) fn check_again(&mut self, cx: &mut Context<Self>) {
        for check in self.checks.wanted.clone() {
            let last = self.checks.held.get(&check).and_then(|held| held.answer.clone());
            self.ask(check, last, cx);
        }
    }

    fn ask(&mut self, check: DraftCheck, last: Option<Arc<CheckAnswer>>, cx: &mut Context<Self>) {
        let Some(asked) = self.server.check(self.connection, &check, cx) else { return };
        let key = check.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = asked.await;
            _ = this.update(cx, |this, cx| {
                if let (Ok(answer), Some(held)) = (answer, this.checks.held.get_mut(&key)) {
                    held.answer = Some(answer);
                    cx.notify();
                }
            });
        });
        self.checks.held.insert(check, Held { answer: last, _task: task });
    }

    /// What the checks answered so far stands in the way.
    pub(super) fn found_in_the_way(&self) -> Vec<Found> {
        let Some(draft) = &self.draft else { return Vec::new() };
        let mut found: Vec<Found> = self
            .checks
            .wanted
            .iter()
            .filter_map(|check| {
                let answer = self.checks.held.get(check)?.answer.as_ref()?;
                let refused = self.reading.offer.is_some_and(|offer| offer.shorter_text_refused);
                let dropped = self.state(check.line) == LineState::Dropped;
                let words = words::check(draft, check, answer, dropped, refused)?;
                let serious = match (&**answer, &check.what) {
                    (CheckAnswer::TooSlow | CheckAnswer::Failed(_), _) => false,
                    // PostgreSQL follows a rename into its views.
                    (_, CheckWhat::ViewsUsing { .. }) => dropped || draft.base().engine != Engine::Postgres,
                    // Refused, or filled with values nobody typed: both count.
                    _ => true,
                };
                let refuses = match (&**answer, &check.what) {
                    (CheckAnswer::TooSlow | CheckAnswer::Failed(_), _) => false,
                    (_, CheckWhat::ViewsUsing { .. }) => dropped && draft.base().engine == Engine::Postgres,
                    (_, CheckWhat::NewNotNull { refused, .. }) => *refused,
                    (_, CheckWhat::TooLong { .. }) => refused,
                    _ => true,
                };
                Some(Found { line: check.line, words, filter: check.filter.clone(), serious, refuses, what: check.what.clone() })
            })
            .collect();
        found.dedup_by(|a, b| a.line == b.line && a.words == b.words);
        found
    }
}
