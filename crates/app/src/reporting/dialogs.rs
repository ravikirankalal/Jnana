//! The report dialogs (board "crash-reports"): the question asked until it
//! is answered, Report a problem with its outcomes, and a report's text.
//!
//! Not here: the reporting state (`reporting.rs`) or the Preferences group
//! (`preferences/privacy.rs`).

use chrono::Local;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, TestSupportExt as _,
    Window, div, rems, transparent_black,
};
use jnana_report::{Kind, Sent};
use jnana_ui::AppIcon;
use jnana_ui::system::{ActionCard, ExactText, IconTiles, Tone};

use super::{Reporting, reporting};

/// A dialog that is one card: the card is its own frame.
fn open_card(window: &mut Window, cx: &mut App, card: impl Fn(&mut Window, &mut App) -> gpui_kit::AnyElement + 'static) {
    let width = rems(28.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, window, cx| {
        let card = card(window, cx);
        // Only the answer closes it: a click beside it is not one.
        dialog.w(width).p_0().close_button(false).overlay_closable(false).bg(transparent_black()).border_0().shadow_none().child(card)
    });
}

fn never() -> IconTiles {
    IconTiles::new("report-ask-never")
        .caption("Never sent")
        .tile(AppIcon::Query, "SQL")
        .tile(AppIcon::Table, "Results")
        .tile(AppIcon::Lock, "Passwords")
        .tile(AppIcon::Database, "Servers")
        .tile(AppIcon::Scripts, "Your files")
        .never()
}

/// The question, while it is unanswered. After a crash it says so.
pub fn ask(window: &mut Window, cx: &mut App) {
    let state = reporting(cx).read(cx);
    let Ok(reporter) = state.reporter.clone() else { return };
    if reporter.consent().is_some() {
        return;
    }
    let crash: Option<SharedString> = reporter.crash().map(Into::into);
    let example: SharedString = reporter.example().into();
    open_card(window, cx, move |_, _| {
        let card = match &crash {
            Some(_) => ActionCard::dialog("report-ask", "Jnana closed unexpectedly")
                .hero(AppIcon::Warning, Tone::Warning)
                .line("Send this report, and later ones by itself?")
                .more("See the report"),
            None => ActionCard::dialog("report-ask", "Send crash reports?")
                .hero(AppIcon::Bug, Tone::Normal)
                .line("After a crash or a Jnana error.")
                .more("See what a report holds"),
        };
        let (crash, example) = (crash.clone(), example.clone());
        card.tiles(never())
            .on_more(move |_, window, cx| match &crash {
                Some(text) => show_text(("This crash report".into(), "Not sent yet.".into()), AppIcon::Bug, text.clone(), window, cx),
                None => {
                    let head = ("Example report".into(), "Made-up values, to show what a report holds. Nothing is sent.".into());
                    show_text(head, AppIcon::Bug, example.clone(), window, cx)
                }
            })
            .quiet("Don't send")
            .on_quiet(|_, window, cx| answer(false, window, cx))
            .primary("Send reports")
            .on_primary(|_, window, cx| answer(true, window, cx))
            .into_any_element()
    });
}

fn answer(yes: bool, window: &mut Window, cx: &mut App) {
    window.close_dialog(cx);
    reporting(cx).update(cx, |r, cx| r.set_consent(yes, cx));
}

/// A report's text, over whatever asked for it.
fn show_text(head: (SharedString, SharedString), icon: AppIcon, text: SharedString, window: &mut Window, cx: &mut App) {
    open_card(window, cx, move |_, _| {
        ActionCard::dialog("report-text", head.0.clone())
            .hero(icon, Tone::Normal)
            .line(head.1.clone())
            .field(ExactText::new("report-text-exact", text.clone()))
            .quiet("Close")
            .on_quiet(|_, window, cx| window.close_dialog(cx))
            .into_any_element()
    });
}

/// The glyph and the name of a kind of report.
pub(crate) fn kind_glyph(kind: Kind) -> (AppIcon, &'static str) {
    match kind {
        Kind::Crash => (AppIcon::Bug, "Crash"),
        Kind::Internal => (AppIcon::Warning, "Jnana error"),
        Kind::Problem => (AppIcon::Write, "Your report"),
    }
}

/// A sent report, exactly as it was sent.
pub(crate) fn show_sent(sent: &Sent, window: &mut Window, cx: &mut App) {
    let title = match sent.kind {
        Kind::Crash => "Crash report",
        Kind::Internal => "Jnana error report",
        Kind::Problem => "Your report",
    };
    let line = format!("Sent {}.", crate::update::when(sent.sent_at, Local::now()));
    show_text((title.into(), line.into()), kind_glyph(sent.kind).0, sent.text.clone().into(), window, cx);
}

/// Report a problem. Where reporting is off, Preferences says so.
pub fn report_problem(window: &mut Window, cx: &mut App) {
    if reporting(cx).read(cx).off().is_some() {
        crate::preferences::open_about(window, cx);
        return;
    }
    let state = reporting(cx);
    let view = cx.new(|cx| Problem::new(state, window, cx));
    let words = view.read(cx).words.clone();
    let shown = view.clone();
    open_card(window, cx, move |_, _| shown.clone().into_any_element());
    // After the dialog took the focus.
    window.defer(cx, move |window, cx| {
        window.defer(cx, move |window, cx| words.update(cx, |words, cx| words.focus(window, cx)));
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Writing,
    Sending,
    Sent,
    Failed,
}

struct Problem {
    reporting: Entity<Reporting>,
    words: Entity<TextareaState>,
    step: Step,
    _changes: Subscription,
}

impl Problem {
    fn new(reporting: Entity<Reporting>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| TextareaState::new(window, cx).rows(4).placeholder("What went wrong?"));
        let changes = cx.subscribe(&words, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self { reporting, words, step: Step::Writing, _changes: changes }
    }

    fn text(&self, cx: &App) -> String {
        self.words.read(cx).value().trim().to_string()
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let words = self.text(cx);
        if words.is_empty() || self.step == Step::Sending {
            return;
        }
        self.step = Step::Sending;
        cx.notify();
        let send = self.reporting.update(cx, |r, cx| r.send_problem(words, cx));
        cx.spawn(async move |this, cx| {
            let result = send.await;
            _ = this.update(cx, |this, cx| {
                this.step = match result {
                    Ok(()) => Step::Sent,
                    Err(e) => {
                        log::info!("report: not sent: {e}");
                        Step::Failed
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The report as it would be sent now.
    fn preview(&self, window: &mut Window, cx: &mut App) {
        let Ok(reporter) = self.reporting.read(cx).reporter.clone() else { return };
        let text = reporter.problem_text(&self.text(cx)).into();
        show_text(("Your report".into(), "Not sent yet.".into()), AppIcon::Write, text, window, cx);
    }
}

impl Render for Problem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let send = {
            let me = me.clone();
            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| me.update(cx, |this, cx| this.send(cx))
        };
        let close = |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| window.close_dialog(cx);
        match self.step {
            Step::Writing | Step::Sending => {
                let sending = self.step == Step::Sending;
                let see = me.clone();
                let card = ActionCard::dialog("report-problem", "Report a problem")
                    .hero(AppIcon::Bug, Tone::Normal)
                    .field(div().id("report-problem-words").test_support().w_full().child(Textarea::new(&self.words).disabled(sending)))
                    .tiles(
                        IconTiles::new("report-problem-with")
                            .caption("Sent with your words")
                            .tile(AppIcon::Brand, "Jnana")
                            .tile(AppIcon::Computer, "macOS, chip")
                            .tile(AppIcon::Lasts, "Time")
                            .tile(AppIcon::Identity, "Random ID"),
                    )
                    .more("See the report")
                    .on_more(move |_, window, cx| see.update(cx, |this, cx| this.preview(window, cx)))
                    .primary("Send")
                    .ready(!self.text(cx).is_empty())
                    .working(sending)
                    .on_primary(send);
                // Nothing can call a send back, so no Cancel while it runs.
                if sending { card } else { card.quiet("Cancel").on_quiet(close) }
            }
            Step::Sent => ActionCard::dialog("report-sent", "Report sent").hero(AppIcon::Success, Tone::Success).primary("Done").on_primary(close),
            Step::Failed => ActionCard::dialog("report-failed", "Couldn't send")
                .hero(AppIcon::Warning, Tone::Warning)
                .line("Nothing was sent. Your words are still here.")
                .quiet("Close")
                .on_quiet(close)
                .primary("Try again")
                .on_primary(send),
        }
    }
}
