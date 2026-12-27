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
use jnana_db::alter::{CheckAnswer, DraftCheck, DraftLine, LineState};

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
}

impl EditSchemaTab {
    pub(super) fn check(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let wanted = draft.checks();
        self.checks.held.retain(|check, _| wanted.contains(check));
        self.checks.wanted = wanted.clone();
        for check in wanted {
            if self.checks.held.contains_key(&check) {
                continue;
            }
            let Some(asked) = self.server.check(self.connection, &check, cx) else { continue };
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
            self.checks.held.insert(check, Held { answer: None, _task: task });
        }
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
                let words = words::check(draft, check, answer, self.state(check.line) == LineState::Dropped, refused)?;
                Some(Found { line: check.line, words, filter: check.filter.clone() })
            })
            .collect();
        found.dedup_by(|a, b| a.line == b.line && a.words == b.words);
        found
    }
}
