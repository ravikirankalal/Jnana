//! The steps of a connection (board `connection-form`): the last try's rows as
//! a `StepLog`, the line above them, the footer's line while they are hidden,
//! and how each reads in Copy details.
//!
//! Not here: the component (`jnana_ui::system::StepLog`), running a connect
//! (`super`), the words of a failure (`logic.rs`), or the fields they stand
//! among (`connection_page.rs`).

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use jnana_db::Engine;
use jnana_db::fmt::duration;
use jnana_ui::AppIcon;
use jnana_ui::system::{Caption, IconButton, LogStep, StatusDot, StepLog, Tone};

use super::connection_page::Said;
use super::style::cv;
use super::{Attempt, ConnectionDialog, Kind, Row, RowState};
use crate::core_api::Stage;

/// From here on a step under way says when Jnana gives up on it.
const SLOW: Duration = Duration::from_secs(5);

/// One step as Copy details says it.
pub(super) fn step_line(row: &Row, engine: Engine) -> String {
    let timed = |mut words: String, took: Duration| {
        if !took.is_zero() {
            words.push_str(", ");
            words.push_str(&duration(took));
        }
        words
    };
    let state = match &row.state {
        None | Some(RowState::Skipped) => "not tried".to_string(),
        Some(RowState::Off) => "off, so not encrypted".to_string(),
        Some(RowState::Running(_, waits)) => waits.clone().unwrap_or_else(|| "under way".to_string()),
        Some(RowState::Done { took, detail }) => {
            let words = timed("done".to_string(), *took);
            if detail.is_empty() { words } else { format!("{words}, {detail}") }
        }
        Some(RowState::Failed { took, detail }) => timed(format!("failed: {detail}"), *took),
    };
    format!("{}: {state}", row.stage.label(engine))
}

/// Whether the way to the server is encrypted, as far as the steps say.
fn secure(rows: &[Row]) -> Option<&'static str> {
    let tls = rows.iter().find(|r| r.stage == Stage::Tls)?;
    match &tls.state {
        Some(RowState::Off) => Some("Not encrypted"),
        Some(RowState::Done { detail, .. }) if detail == "Not encrypted" => Some("Not encrypted"),
        Some(RowState::Done { detail, .. }) if !detail.is_empty() => Some("Encrypted"),
        _ => None,
    }
}

impl ConnectionDialog {
    /// Whether the steps stand where Name, Environment, Group and Colour are.
    pub(super) fn log_shown(&self) -> bool {
        !self.log_hidden && !matches!(self.attempt, Attempt::Idle)
    }

    fn set_log_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.log_hidden = hidden;
        cx.notify();
    }

    /// The last try's steps, the failed one opened with its reason and fix.
    pub(super) fn render_steps(&self, id: &'static str, cx: &mut Context<Self>) -> Option<StepLog> {
        let rows = self.attempt.rows()?;
        let (engine, failure) = match &self.attempt {
            Attempt::Failed { profile, copy, .. } => (profile.engine, Some(copy.clone())),
            Attempt::Tested { profile, .. } => (profile.engine, None),
            _ => (self.profile.engine, None),
        };
        let mut log = StepLog::chain(id, "Steps of the connection");
        for row in rows {
            let label = row.stage.label(engine);
            let step = match &row.state {
                None | Some(RowState::Skipped) => LogStep::waiting(label),
                Some(RowState::Off) => LogStep::left_out(label).detail("Off, so not encrypted"),
                Some(RowState::Running(since, waits)) => {
                    let so_far = since.elapsed();
                    let step = LogStep::running(label).time(so_far);
                    // Queued, it is on no limit: what it waits for instead.
                    match (waits, row.stage.limit().filter(|_| so_far >= SLOW)) {
                        (Some(waits), _) => step.detail(waits.clone()),
                        (None, Some(limit)) => step.detail(format!("nothing back yet, Jnana stops waiting at {} s", limit.as_secs())),
                        (None, None) => step,
                    }
                }
                Some(RowState::Done { took, detail }) => {
                    let detail = if detail == "Verified" { "Encrypted, certificate checked".to_string() } else { detail.clone() };
                    let step = LogStep::passed(label).detail(detail);
                    if took.is_zero() { step } else { step.time(*took) }
                }
                Some(RowState::Failed { took, detail }) => {
                    let mut step = LogStep::failed(label).detail(detail.clone());
                    if !took.is_zero() {
                        step = step.time(*took);
                    }
                    if let Some(copy) = &failure {
                        // A changed key: what it means, and nothing to press.
                        let refused = matches!(row.stage, Stage::Tunnel { .. }) && self.changed_key(cx).is_some();
                        step = step.help(if refused { crate::ssh_asks::refusal::MEANS.to_string() } else { copy.body.clone() });
                        if let Some((who, message)) = &copy.said {
                            step = step.said(*who, message.clone());
                        } else if matches!(row.stage, Stage::Tunnel { .. })
                            && let Some(words) = jnana_db::ssh_program_said(self.profile.id)
                        {
                            // A program's words are not in the error: kept apart.
                            step = step.said("The program said", jnana_db::without_secrets(&words, &self.preview_profile(cx)));
                        }
                        if let Some((fix, text)) = copy.fix.as_ref().filter(|_| !refused) {
                            let fix = *fix;
                            step = step.fix(text.clone(), cx.listener(move |this, _, window, cx| this.apply_fix(fix, window, cx)));
                        }
                    }
                    step
                }
            };
            log = log.step(step);
        }
        Some(log)
    }

    /// The log in the form: how the try stands, then its steps.
    pub(super) fn render_log(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let copied = self.copied_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        let head = h_flex().w_full().flex_none().h(cv(27.)).px(cv(15.)).gap_3().items_center();
        let title = |words: &'static str| div().id("log-title").test_support().font_weight(FontWeight::MEDIUM).child(words);
        let after = |cx: &mut Context<Self>| {
            h_flex()
                .flex_none()
                .gap_1()
                .items_center()
                .child(
                    Button::new("copy-details")
                        .ghost()
                        .xsmall()
                        .h(cv(24.))
                        .label(if copied { "Copied" } else { "Copy details" })
                        .on_click(cx.listener(|this, _, _, cx| this.copy_details_and_flash(cx))),
                )
                .child(
                    IconButton::in_bar("hide-steps", AppIcon::Expanded, "Hide steps")
                        .on_click(cx.listener(|this, _, _, cx| this.set_log_hidden(true, cx))),
                )
        };
        let (head, said, alert) = match &self.attempt {
            Attempt::Idle => return div().into_any_element(),
            Attempt::Running { rows, test_only, started } => {
                let doing = if *test_only { "Testing" } else { "Connecting" };
                let at = rows.iter().find(|r| matches!(r.state, Some(RowState::Running(..)))).map(|r| r.stage.label(self.profile.engine));
                let said = at.map_or_else(|| doing.to_string(), |at| format!("{doing}: {at}"));
                let so_far = started.elapsed().as_secs();
                let head = head
                    .child(title(doing))
                    .children((so_far > 0).then(|| Caption::new("log-so-far", format!("{so_far} s so far"))))
                    .child(div().flex_1())
                    .child(Button::new("stop").ghost().xsmall().h(cv(24.)).label("Stop").on_click(cx.listener(|this, _, _, cx| this.cancel_connect(cx))));
                (head, said, false)
            }
            Attempt::Tested { rows, server, took, .. } => {
                let took = duration(*took);
                let said = format!("Connected to {server} in {took}");
                let head = head
                    .bg(Tone::Success.faint(cx))
                    .child(StatusDot::new(Tone::Success))
                    .child(title("Connected"))
                    .child(Caption::new("log-server", server.clone()))
                    .children(secure(rows).map(|words| Caption::new("log-secure", words)))
                    .child(Caption::new("log-took", format!("{took} in all")))
                    .child(div().flex_1())
                    .child(after(cx));
                (head, said, false)
            }
            Attempt::Failed { copy, took, .. } => {
                let said = format!("Couldn’t connect: {} {}", copy.title, copy.body);
                let head = head
                    .bg(Tone::Danger.faint(cx))
                    .child(StatusDot::new(Tone::Danger))
                    .child(title("Couldn’t connect"))
                    .child(Caption::new("log-took", format!("after {}", duration(*took))))
                    .child(div().flex_1())
                    .child(after(cx));
                (head, said, true)
            }
        };
        let steps = self.render_steps("steps", cx);
        // A good try of a new connection has saved nothing.
        let unsaved = (matches!(self.attempt, Attempt::Tested { .. }) && !matches!(self.kind, Kind::Edit { .. }))
            .then(|| div().pt(cv(6.)).child(Caption::new("log-unsaved", "Nothing is saved yet: Connect saves it.")));
        let refused = matches!(self.attempt, Attempt::Failed { .. }).then(|| self.changed_key(cx)).flatten();
        let refused = refused.map(|key| crate::ssh_asks::refusal::changed_key_facts(&key));
        v_flex()
            .id("connection-log")
            .test_support()
            .role(if alert { Role::Alert } else { Role::Status })
            .aria_label(SharedString::from(said))
            .w_full()
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_color(theme.border)
            .child(head)
            // Seven steps fit; a longer way through more SSH hosts scrolls.
            .child(div().id("log-body").flex_1().min_h_0().overflow_y_scroll().px(cv(15.)).pt(cv(4.)).children(steps).children(refused).children(unsaved))
            .into_any_element()
    }

    /// The footer's line while a finished try's steps are hidden.
    pub(super) fn band_hidden(&self, cx: &mut Context<Self>) -> Option<Said> {
        if !self.log_hidden {
            return None;
        }
        let new = !matches!(self.kind, Kind::Edit { .. });
        let line = h_flex().id("hidden-try").test_support().w_full().gap_3().items_center();
        let show = Button::new("show-steps")
            .ghost()
            .xsmall()
            .h(cv(24.))
            .label("Show steps")
            .on_click(cx.listener(|this, _, _, cx| this.set_log_hidden(false, cx)));
        let word = |words: &'static str| div().flex_none().font_weight(FontWeight::MEDIUM).child(words);
        match &self.attempt {
            Attempt::Tested { server, took, .. } => {
                let took = duration(*took);
                let words = format!("Connected to {server} in {took}");
                let element = line
                    .child(StatusDot::new(Tone::Success))
                    .child(word("Connected"))
                    .child(Caption::new("hidden-server", server.clone()))
                    .child(Caption::new("hidden-took", took))
                    .child(div().flex_1())
                    .children(new.then(|| Caption::new("hidden-unsaved", "Nothing is saved yet")))
                    .child(show)
                    .into_any_element();
                Some(Said { element, words, tone: Some(Tone::Success) })
            }
            Attempt::Failed { copy, took, .. } => {
                let words = format!("Couldn’t connect: {}", copy.title);
                let element = line
                    .child(StatusDot::new(Tone::Danger))
                    .child(word("Couldn’t connect"))
                    .child(Caption::new("hidden-took", format!("after {}", duration(*took))))
                    .child(div().flex_1())
                    .child(show)
                    .into_any_element();
                Some(Said { element, words, tone: Some(Tone::Danger) })
            }
            _ => None,
        }
    }
}
