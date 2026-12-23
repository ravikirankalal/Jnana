//! Drawing edit mode over the grid (board `edit-flow`): the strip with what
//! can be done, the line under it while a transaction is open, and the band
//! that says what went wrong, in words.
//!
//! Not here: what the buttons do (`edit_driver`, `edit_mode`), the parts
//! themselves (`jnana_ui::system`), the marks over the cells (`crate::grid`).

use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;
use jnana_ui::system::{Band, CommitGuard, EditStrip, OpenLine};

use super::journal::{Stop, StopCause};
use super::*;
use crate::txn::Transactions;

/// What the band says after a stop. `refused`: "Row 5003, total". `kept`: the
/// changes kept and not run. `limit`: the idle limit.
fn stop_words(stop: &Stop, refused: Option<&str>, kept: usize, limit: Option<Duration>) -> String {
    let words = stop.words.trim().trim_end_matches('.');
    let yours = match kept {
        0 => String::new(),
        1 => " Your 1 change is kept here, not run.".to_string(),
        n => format!(" Your {} changes are kept here, not run.", jnana_db::fmt::count(n as u64)),
    };
    let said = match stop.cause {
        StopCause::Refused => match refused {
            Some(row) => format!("Rolled back: nothing in this table is changed. {row}: {words}."),
            None => format!("Rolled back: nothing in this table is changed. {words}."),
        },
        StopCause::Idle => match limit.map(|l| l.as_secs() / 60) {
            Some(1) => "Rolled back after 1 minute without activity.".to_string(),
            Some(n) if n > 1 => format!("Rolled back after {n} minutes without activity."),
            _ => "Rolled back: left open too long.".to_string(),
        },
        StopCause::ConnectionLost => "The connection dropped, so the server rolled back.".to_string(),
        StopCause::Deadlock => "The server ended a deadlock by rolling this back.".to_string(),
        StopCause::LockTimeout => format!("Rolled back: another session held the row for too long. {words}."),
        StopCause::Stopped => "Stopped and rolled back.".to_string(),
        StopCause::Ended => "The transaction these changes ran in has ended, so nothing of it is changed.".to_string(),
        StopCause::NotSent => format!("Not run: {words}."),
        StopCause::CommitRefused => format!("Commit refused and rolled back: {words}."),
        StopCause::CommitUnknown => {
            return "The connection dropped during COMMIT. It may or may not have committed. Check the data before you run these again.".to_string();
        }
    };
    format!("{said}{yours}")
}

impl ResultsControls {
    /// The strip, the open line and the band.
    pub(super) fn render_edits(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.editing && self.edits.journal.is_empty() {
            return Vec::new();
        }
        [self.render_strip(cx), self.render_open_line(cx), self.render_band(cx)].into_iter().flatten().collect()
    }

    /// The profile of the connection whose rows are edited.
    fn edit_profile(&self, cx: &App) -> Option<jnana_db::ConnectionProfile> {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection?).cloned()
    }

    fn render_strip(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.table.as_ref()?.target.display();
        let me = cx.entity().downgrade();
        let counts = self.edits.journal.counts();
        let act = |act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let me = me.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| _ = me.update(cx, |this, cx| act(this, window, cx))
        };
        let mut strip = EditStrip::new("edit", target.clone()).on_done(act(|this, window, cx| this.done(window, cx)));
        if self.edits.journal.kept() > 0 && self.edits.journal.stop().is_some() {
            strip = strip
                .not_run(self.edits.journal.kept())
                .on_again(act(|this, window, cx| this.run_edits_again(window, cx)))
                .on_forget(act(|this, _, cx| this.forget_kept_edits(cx)));
        } else if !self.edits.journal.is_empty() {
            strip = strip
                .changes(counts.edits, counts.inserts, counts.deletes)
                .on_commit(act(|this, _, cx| this.commit_edits(cx)))
                .on_rollback(act(|this, _, cx| this.roll_back_edits(cx)));
            let running = self.edits.journal.on_their_way();
            if self.edits.journal.is_committing() {
                strip = strip.committing();
            } else if let Some(agent) = &self.edits.waiter {
                strip = strip.note(Tone::Warning, format!("{agent} waits for your Commit"));
            } else if running > 0 {
                strip = strip.note(Tone::Muted, format!("{running} running"));
            }
            // Asked once at Commit where a slip costs most.
            let production = self.edit_profile(cx).filter(|p| p.environment == Some(jnana_db::Environment::Production));
            if let Some(profile) = production {
                let guarded = me.clone();
                let action = jnana_ui::system::ChangeCounts::action(counts.edits, counts.inserts, counts.deletes);
                strip = strip
                    .guard(CommitGuard {
                        question: format!("{action} to {target}?").into(),
                        strong: Some(format!("On {} (Production).", profile.display_name()).into()),
                        also: None,
                        open: self.edits.guard_open,
                    })
                    .on_guard(move |open, _, cx| {
                        _ = guarded.update(cx, |this, cx| {
                            this.edits.guard_open = open;
                            cx.notify();
                        });
                    });
            }
        }
        Some(strip.into_any_element())
    }

    /// Who waits, and for how long, while the transaction is open.
    fn render_open_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.edits.txn?;
        let transactions = Transactions::try_global(cx);
        let left = open.key.zip(transactions.as_ref()).and_then(|(key, t)| {
            t.read(cx).open(key).filter(|p| p.id() == open.id).and_then(|p| p.remaining(Instant::now()))
        });
        let mut line = OpenLine::new("edit-open", left);
        let limit = self.edit_profile(cx).and_then(|p| p.auto_rollback);
        if let (Some(limit), Some(key), Some(transactions)) = (limit, open.key, transactions) {
            line = line.keeps(limit, move |_, _, cx| transactions.update(cx, |t, cx| t.keep_open(key, open.id, cx)));
        }
        Some(line.into_any_element())
    }

    fn render_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stop = self.edits.journal.stop()?;
        let limit = self.edit_profile(cx).and_then(|p| p.auto_rollback);
        let words = SharedString::from(stop_words(stop, self.edits.refused.as_deref(), self.edits.journal.kept(), limit));
        let tone = if stop.cause == StopCause::Refused || stop.cause == StopCause::CommitRefused { Tone::Danger } else { Tone::Warning };
        Some(
            Band::sub_header("edit-band")
                .tone(tone)
                .child(
                    div()
                        .id("edit-band-words")
                        .test_support()
                        .role(gpui_kit::Role::Alert)
                        .aria_label(words.clone())
                        .w_full()
                        .px_1()
                        .py_1()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(words),
                )
                .into_any_element(),
        )
    }
}
