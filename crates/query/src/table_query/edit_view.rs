//! Drawing edit mode over the grid (board `edit-flow`): the strip with what
//! can be done, the line under it while a transaction is open, and the band
//! that says what went wrong, in words.
//!
//! Not here: what the buttons do (`edit_driver`, `edit_mode`), the parts
//! themselves (`jnana_ui::system`), the marks over the cells (`crate::grid`).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use jnana_ui::system::{Band, CommitGuard, EditStrip, OpenLine};

use super::edit_rows::{Told, row_of};
use super::journal::{Change, Counts, Stop, StopCause, Target};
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

/// What the band's button does.
#[derive(Clone, Copy)]
enum BandAct {
    AddAnyway(usize),
    DropWrong,
    /// Stop the slow statement: everything rolls back, the values kept.
    Stop,
    /// Read the rows again after a lost COMMIT, to see what is there.
    Reload,
}

/// What the guard at Commit asks, and what else commits with a delete.
fn guard_words(counts: Counts, target: &str) -> (String, Option<String>) {
    use jnana_ui::system::ChangeCounts;
    let Counts { edits, inserts, deletes } = counts;
    if deletes == 0 {
        return (format!("{} to {target}?", ChangeCounts::action(edits, inserts, deletes)), None);
    }
    let rows = if deletes == 1 { "1 row".to_string() } else { format!("{} rows", jnana_db::fmt::count(deletes as u64)) };
    let others = ChangeCounts::text(edits, inserts, 0);
    let also = (!others.is_empty()).then(|| {
        let verb = if edits + inserts == 1 { "commits" } else { "commit" };
        format!("{} {verb} with {}.", others.replace(" · ", " and "), if deletes == 1 { "it" } else { "them" })
    });
    (format!("Delete {rows} from {target} for good?"), also)
}

impl ResultsControls {
    /// The strip, the open line and the band.
    pub(super) fn render_edits(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.editing && self.edits.journal.is_empty() {
            return Vec::new();
        }
        [self.render_strip(cx), self.render_open_line(cx), self.render_band(cx)].into_iter().flatten().collect()
    }

    /// For the line under the rows, in edit mode: what the cell typed into
    /// held and the keys that matter, or how to open the selected one.
    pub(super) fn edit_hint(&self, cx: &App) -> Option<String> {
        let grid = self.grid().filter(|_| self.editing)?;
        let table = grid.read(cx);
        let Some(cell) = table.delegate().typing(cx) else {
            return table.selected_cell().map(|_| "↵ edit · type to replace · arrows move".to_string());
        };
        let null = if cfg!(target_os = "macos") { "⌘⇧N" } else { "Ctrl+Shift+N" };
        let was: String = cell.was.as_deref().unwrap_or("NULL").chars().take(40).collect();
        const KEYS: &str = "Tab right · ↵ below · Esc undo";
        // In several lines Enter still moves on; a break is typed with Alt.
        if cell.lines {
            let alt = if cfg!(target_os = "macos") { "⌥↵" } else { "Alt+↵" };
            let was = if cell.changed && !cell.new { "changed · " } else { "" };
            return Some(format!("{was}{alt} new line · ↵ below · Esc undo"));
        }
        Some(match cell.misfit {
            Some(why) => format!("{why} · was {was} · Esc undo"),
            None if cell.new && !cell.given && cell.empty => format!("default: the database fills it · {KEYS}"),
            None if !cell.new && cell.empty && !cell.changed && cell.was.is_none() => format!("NULL now; typing nothing keeps it · {null} NULL · Esc undo"),
            None if !cell.new && cell.changed => format!("was {was} · {KEYS}"),
            None => KEYS.to_string(),
        })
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
        let ticked = if self.editing { self.grid().map_or(0, |g| g.read(cx).delegate().ticked_count()) } else { 0 };
        if ticked > 0 {
            strip = strip
                .selected(ticked)
                .on_delete(act(|this, _, cx| this.delete_selected(cx)))
                .on_clear(act(|this, _, cx| this.clear_ticks(cx)));
        }
        if self.edits.journal.kept() > 0 && self.edits.journal.stop().is_some() {
            strip = strip
                .not_run(self.edits.journal.kept())
                .on_again(act(|this, window, cx| this.run_edits_again(window, cx)))
                .on_forget(act(|this, _, cx| this.forget_kept_edits(cx)));
            if self.edits.journal.stop().is_some_and(|s| s.cause == StopCause::ConnectionLost) {
                strip = strip.reconnects();
            }
            // A statement never sent left what ran in the transaction.
            if self.edits.txn.is_some() {
                strip = strip.on_rollback(act(|this, _, cx| this.roll_back_edits(cx)));
            }
        } else if !self.edits.journal.is_empty() {
            strip = strip
                .changes(counts.edits, counts.inserts, counts.deletes)
                .on_commit(act(|this, _, cx| this.commit_edits(cx)))
                .on_rollback(act(|this, _, cx| this.roll_back_edits(cx)));
            let hidden = self.hidden_edits(cx);
            if hidden > 0 {
                strip = strip.hidden_changes(hidden).on_hidden(act(|this, window, cx| this.show_hidden_columns(window, cx)));
            }
            let running = self.edits.journal.on_their_way();
            if self.edits.journal.is_committing() {
                strip = strip.committing();
            } else if let Some(agent) = &self.edits.waiter {
                strip = strip.note(Tone::Warning, format!("{agent} waits for your Commit"));
            } else if running > 0 {
                strip = strip.note(Tone::Muted, format!("{running} running"));
            } else if let Some(said) = self.agents_share() {
                strip = strip.note(Tone::Muted, said);
            }
            // Asked once at Commit where a slip costs most: a delete, or
            // Production.
            let production = self.edit_profile(cx).filter(|p| p.environment == Some(jnana_db::Environment::Production));
            if counts.deletes > 0 || production.is_some() {
                let guarded = me.clone();
                let (question, also) = guard_words(counts, &target);
                strip = strip
                    .guard(CommitGuard {
                        question: question.into(),
                        strong: production.map(|profile| format!("On {} (Production).", profile.display_name()).into()),
                        also: also.map(SharedString::from),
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
        // "Table | Diff table" (the strip offers it only with changes open).
        let chosen = me.clone();
        strip = strip.views(usize::from(self.edits.diff), move |view, _, cx| {
            _ = chosen.update(cx, |this, cx| {
                // What is typed goes in first: the table lists it.
                this.close_cell(cx);
                this.edits.diff = view == 1;
                cx.notify();
                this.tab_changed(cx);
            });
        });
        Some(strip.into_any_element())
    }

    /// "2 by RaviBot": the changed rows that agents have a change in.
    fn agents_share(&self) -> Option<String> {
        let (mut rows, mut names) = (BTreeSet::new(), BTreeSet::new());
        for action in self.edits.journal.actions() {
            let Some(by) = &action.by else { continue };
            names.insert(by.note.agent_name.as_deref().unwrap_or(&by.note.name));
            rows.extend(action.changes.iter().map(|change| match change {
                Change::Cell { row, .. } | Change::Delete { row } => *row,
                Change::Insert { new_id } => Target::New(*new_id),
            }));
        }
        let who = match names.len() {
            0 => return None,
            1 => names.pop_first().unwrap_or_default(),
            _ => "agents",
        };
        Some(format!("{} by {who}", jnana_db::fmt::count(rows.len() as u64)))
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

    /// What the band says and in which tone: why the transaction stopped,
    /// else why a row was left out.
    fn band_words(&self, cx: &App) -> Option<(String, Tone, Option<BandAct>)> {
        // Run again is bringing the connection back.
        let down = self.connection.is_some_and(|id| ConnectionRegistry::global(cx).read(cx).connection(id).is_none());
        if self.edits.reconnecting && down && self.edits.journal.stop().is_some() {
            return Some(("Reconnecting. Run again once connected.".to_string(), Tone::Warning, None));
        }
        if let Some(stop) = self.edits.journal.stop() {
            let limit = self.edit_profile(cx).and_then(|p| p.auto_rollback);
            let tone = if stop.cause == StopCause::Refused || stop.cause == StopCause::CommitRefused { Tone::Danger } else { Tone::Warning };
            let act = (stop.cause == StopCause::CommitUnknown).then_some(BandAct::Reload);
            return Some((stop_words(stop, self.edits.refused.as_deref(), self.edits.journal.kept(), limit), tone, act));
        }
        if let Some(locked) = self.edits.slow {
            let words = if locked { "Waiting for a lock held by another session." } else { "This change is still running on the server." };
            return Some((words.to_string(), Tone::Warning, Some(BandAct::Stop)));
        }
        let (words, act) = match self.edits.told? {
            // Only while the row is still waiting.
            Told::Missing(id) => {
                let (words, anyway) = self.edits.journal.open_rows().contains(&id).then(|| self.held_back(id, cx)).flatten()?;
                (words, anyway.then_some(BandAct::AddAnyway(id)))
            }
            Told::Wrong => (self.wrong_words(cx)?, Some(BandAct::DropWrong)),
            Told::Unkeyed(1) => ("1 row can’t be deleted: the server didn’t say its key. Run the query again first.".to_string(), None),
            Told::Unkeyed(n) => (format!("{n} rows can’t be deleted: the server didn’t say their keys. Run the query again first."), None),
            Told::NotUndone => ("Not undone: nothing was sent, and the change is still there, not committed.".to_string(), None),
            Told::Committing => ("Nothing was undone: the Commit is under way.".to_string(), None),
            Told::OtherColumns => ("These results have other columns, so your changes aren’t marked in them. They are in the Diff table.".to_string(), None),
        };
        Some((words, Tone::Warning, act))
    }

    /// Why Commit was not sent: "Row 5003: qty is a whole number…".
    fn wrong_words(&self, cx: &App) -> Option<String> {
        let (target, column, value) = self.edits.journal.wrong()?;
        let grid = self.edits.grid.as_ref()?.read(cx).delegate();
        let row = row_of(grid, target)?;
        let key: Vec<String> = grid.key_columns().iter().map(|&k| grid.committed_value(row, k).unwrap_or_else(|| "NULL".into())).collect();
        let why = grid.misfit(column, value.as_deref())?;
        Some(format!("Not committed. Row {}: {why}. Change it, or drop it.", key.join(", ")))
    }

    fn render_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (words, tone, act) = self.band_words(cx)?;
        let words = SharedString::from(words);
        let button = act.map(|act| {
            let label = match act {
                BandAct::AddAnyway(_) => "Add it anyway",
                BandAct::DropWrong => "Drop it",
                BandAct::Stop => "Stop and roll back",
                BandAct::Reload => "Reload",
            };
            Button::new("edit-band-act").outline().xsmall().flex_none().label(label).on_click(cx.listener(move |this, _, window, cx| match act {
                BandAct::AddAnyway(id) => this.add_anyway(id, cx),
                BandAct::DropWrong => this.drop_wrong(cx),
                BandAct::Stop => this.stop_slow(cx),
                BandAct::Reload => this.run_table(window, cx),
            }))
        });
        Some(
            Band::sub_header("edit-band")
                .tone(tone)
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .px_1()
                        .py_1()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .id("edit-band-words")
                                .test_support()
                                .role(gpui_kit::Role::Alert)
                                .aria_label(words.clone())
                                .min_w_0()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(words),
                        )
                        .children(button),
                )
                .into_any_element(),
        )
    }
}
