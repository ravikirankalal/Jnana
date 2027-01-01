//! CommitBar: an open transaction waiting for Commit or Roll back, with the
//! time left before Jnana rolls it back and the control that restarts that
//! time (board `commit-extend`). The query tab's strip, or the card the
//! terminal shows under a transaction (`prompt`); `RollbackClock` is the time
//! and the control alone, for the terminal's margin.
//!
//! Not here: when a transaction is open or rolled back and what restarts its
//! countdown (`jnana-db`'s session), the sentences (the screens), and the
//! record of how it ended (`ActivityRunRow`, the terminal's note).

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::{ElementExt as _, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, ClickEvent, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Window,
    div, prelude::FluentBuilder as _, px, rems,
};

use crate::system::chrome::room::{keep_width, last_width, words_width};
use crate::system::{AgentMark, Band, OnClick, Tone, words};
use crate::{Accent, AppIcon};

/// Seconds left, rounded up: it reads 0:01 until the rollback, never 0:00.
fn seconds(left: Duration) -> u64 {
    left.as_secs() + u64::from(left.subsec_nanos() > 0)
}

fn clock_text(left: Duration) -> String {
    let s = seconds(left);
    format!("{}:{:02}", s / 60, s % 60)
}

/// "Keep open 5 min": what a press gives, counted from the press. Never
/// "5 more", which would promise the time left plus five.
fn keep_words(limit: Duration) -> String {
    let s = limit.as_secs();
    if s >= 60 && s % 60 == 0 { format!("Keep open {} min", s / 60) } else { format!("Keep open {s} s") }
}

/// The time left before the automatic rollback and, with `keeps`, the control
/// that restarts it. Its words turn rose in the last minute.
#[derive(IntoElement)]
pub struct RollbackClock {
    id: SharedString,
    left: Duration,
    if_left_open: bool,
    margin: bool,
    keep: Option<(Duration, OnClick)>,
}

impl RollbackClock {
    /// `left` is what the session says is left. With Auto-rollback off there
    /// is no time, so there is no clock to make.
    pub fn new(id: impl Into<SharedString>, left: Duration) -> Self {
        Self { id: id.into(), left, if_left_open: false, margin: false, keep: None }
    }

    /// "Undone in 4:12 unless you commit", where Commit is possible; without
    /// it, "Undone in 4:12".
    pub fn if_left_open(mut self) -> Self {
        self.if_left_open = true;
        self
    }

    /// The terminal margin's form: lower case, the control on its own line.
    pub fn margin(mut self) -> Self {
        self.margin = true;
        self
    }

    /// Offers to start the countdown again at `limit`, the connection's
    /// Auto-rollback time.
    pub fn keeps(mut self, limit: Duration, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.keep = Some((limit, Rc::new(handler)));
        self
    }

    /// The id of the keep control of the clock `id`.
    pub fn keep_id(id: &str) -> SharedString {
        format!("{id}-keep").into()
    }

    fn words(&self) -> String {
        let t = clock_text(self.left);
        let undone = if self.margin { "undone" } else { "Undone" };
        let unless = if self.if_left_open { " unless you commit" } else { "" };
        format!("{undone} in {t}{unless}")
    }
}

impl RenderOnce for RollbackClock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let last = seconds(self.left) <= 60;
        // On the bar's tint muted ink is too faint; the margin's other facts
        // are muted, and it stays with them.
        let ink = match (last, self.margin) {
            (true, _) => Accent::RolledBack.color(cx),
            (false, true) => cx.theme().muted_foreground,
            (false, false) => cx.theme().foreground,
        };
        let text = self.words();
        // At 0:00 the rollback is on its way: nothing is left to keep.
        let keep = self.keep.filter(|_| !self.left.is_zero()).map(|(limit, handler)| {
            let label = keep_words(limit);
            let tip = format!(
                "Starts the countdown again at {}. Running any statement in the transaction does the same.",
                clock_text(limit)
            );
            Button::new(Self::keep_id(&self.id))
                .xsmall()
                // It can always be pressed, so it always looks like a button.
                .outline()
                .label(label.clone())
                .accessibility_label(label)
                .tooltip(tip)
                .on_click(move |e, w, cx| handler(e, w, cx))
        });
        div()
            .id(self.id.clone())
            .test_support()
            .aria_label(SharedString::from(text.clone()))
            .flex_none()
            // Where the line is too short for both, the control goes under
            // the words, whole.
            .max_w_full()
            .map(|d| if self.margin { d.flex().flex_col().items_end() } else { d.flex().flex_row().flex_wrap().items_center().gap_x_2().gap_y_1() })
            .child(words(text).text_xs().text_color(ink))
            .children(keep)
    }
}

/// The bar of one open transaction. Roll back and Commit sit together; the
/// time and its control sit apart from both, so reaching for more time never
/// lands on Roll back.
#[derive(IntoElement)]
pub struct CommitBar {
    id: SharedString,
    head: SharedString,
    body: SharedString,
    prompt: bool,
    narrow: bool,
    busy: bool,
    waiting: Option<(SharedString, SharedString)>,
    left: Option<Duration>,
    keep: Option<(Duration, OnClick)>,
    on_roll_back: Option<OnClick>,
    on_commit: Option<OnClick>,
}

impl CommitBar {
    /// `head` in bold ("Not committed yet."), `body` after it. `id` is unique
    /// per bar.
    pub fn new(id: impl Into<SharedString>, head: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            head: head.into(),
            body: body.into(),
            prompt: false,
            narrow: false,
            busy: false,
            waiting: None,
            left: None,
            keep: None,
            on_roll_back: None,
            on_commit: None,
        }
    }

    /// The terminal's card under the transaction: `head` as its title, `body`
    /// under it.
    pub fn prompt(mut self) -> Self {
        self.prompt = true;
        self
    }

    /// The pane is narrow: the buttons and the time go under the words.
    pub fn narrow(mut self, narrow: bool) -> Self {
        self.narrow = narrow;
        self
    }

    /// Its Commit or Roll back is on its way: both wait, and there is
    /// nothing to keep open.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// An agent waits on this transaction: its mark and what it waits to do
    /// (the card only; the strip says it in its words).
    pub fn waiting(mut self, agent: impl Into<SharedString>, what: impl Into<SharedString>) -> Self {
        self.waiting = Some((agent.into(), what.into()));
        self
    }

    /// Time left before the automatic rollback; `None` with Auto-rollback
    /// off, and then nothing about time shows.
    pub fn left(mut self, left: Option<Duration>) -> Self {
        self.left = left;
        self
    }

    /// Offers to start the countdown again at `limit`. Shows only with a time
    /// left and only while Commit is possible.
    pub fn keeps(mut self, limit: Duration, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.keep = Some((limit, Rc::new(handler)));
        self
    }

    pub fn on_roll_back(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_roll_back = Some(Rc::new(handler));
        self
    }

    /// Without it the transaction has failed: Roll back is the only way on.
    pub fn on_commit(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_commit = Some(Rc::new(handler));
        self
    }

    fn part(id: &str, name: &str) -> SharedString {
        format!("{id}-{name}").into()
    }

    /// The id of the clock of the bar `id`.
    pub fn clock_id(id: &str) -> SharedString {
        Self::part(id, "clock")
    }

    pub fn roll_back_id(id: &str) -> SharedString {
        Self::part(id, "rollback")
    }

    pub fn commit_id(id: &str) -> SharedString {
        Self::part(id, "commit")
    }
}

impl CommitBar {
    /// What one line takes: the whole sentence, the buttons, the time and its
    /// control.
    fn line_width(&self, window: &mut Window, cx: &App) -> Pixels {
        let mut said = vec!["Roll back".to_string()];
        if self.on_commit.is_some() {
            said.push("Commit".into());
        }
        if let Some(left) = self.left.filter(|_| !self.busy) {
            let clock = RollbackClock::new("", left);
            said.push(if self.on_commit.is_some() { clock.if_left_open().words() } else { clock.words() });
            said.extend(self.keep.as_ref().map(|(limit, _)| keep_words(*limit)));
        }
        let words = said.iter().fold(px(0.), |sum, w| sum + words_width(w, window, cx));
        // Its head is semibold, a little wider than it is measured.
        let sentence = words_width(&format!("{} {}", self.head, self.body), window, cx) + words_width(&self.head, window, cx) * 0.08;
        // The band's edges, the icon, the buttons' own room and the gaps.
        words + sentence + rems(10.).to_pixels(window.rem_size())
    }
}

impl RenderOnce for CommitBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The strip takes its stacked form by itself, at any width, where one
        // line can't hold the whole sentence; the card does as it is told.
        let need = self.line_width(window, cx);
        let (width, seen) = last_width(Self::part(&self.id, "width"), window, cx);
        let narrow = self.narrow || !self.prompt && seen.is_some_and(|w| w < need);
        let failed = self.on_commit.is_none();
        let spoken: SharedString = format!("{} {}", self.head, self.body).trim().to_string().into();
        // With its Commit or Roll back on the way, nothing is left to undo.
        let clock = self.left.filter(|_| !self.busy).map(|left| {
            let clock = RollbackClock::new(Self::clock_id(&self.id), left);
            // A failed transaction can't be committed.
            let clock = if failed { clock } else { clock.if_left_open() };
            match self.keep.filter(|_| !failed) {
                Some((limit, handler)) => clock.keeps(limit, move |e, w, cx| handler(e, w, cx)),
                None => clock,
            }
        });
        let roll_back = Button::new(Self::roll_back_id(&self.id))
            .small()
            .map(|b| if failed { b.primary() } else { b.outline() })
            .label("Roll back")
            .accessibility_label("Roll back")
            .disabled(self.busy)
            .when_some(self.on_roll_back, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)));
        let busy = self.busy;
        let commit = self.on_commit.map(|f| {
            Button::new(Self::commit_id(&self.id)).warning().small().label("Commit").accessibility_label("Commit").disabled(busy).on_click(move |e, w, cx| f(e, w, cx))
        });
        let buttons = h_flex().flex_none().gap_1p5().child(roll_back).children(commit);
        let tone = if failed { Tone::Danger } else { Tone::Warning };
        let icon = Icon::new(AppIcon::Warning).small().text_color(tone.fg(cx));
        let prompt = self.prompt;
        // The strip appears above the output unasked, so it is an alert; the
        // terminal's card is a line of the transcript.
        let root = div()
            .id(self.id.clone())
            .test_support()
            .on_prepaint(keep_width(width))
            .aria_label(spoken)
            .map(|d| if prompt { d } else { d.role(gpui_kit::Role::Alert) })
            .flex_none()
            .w_full();

        if !self.prompt {
            let head_len = self.head.len();
            let line: SharedString = format!("{} {}", self.head, self.body).trim().to_string().into();
            let sentence = StyledText::new(line).with_highlights([(0..head_len, HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })]);
            let whole: SharedString = format!("{} {}", self.head, self.body).trim().to_string().into();
            let said = div()
                .id(Self::part(&self.id, "sentence"))
                .test_support()
                .min_w_0()
                // Cut on one line, whole on the pointer.
                .when(!narrow, |d| d.truncate().tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx)))
                .child(sentence);
            let words_row = h_flex().min_w_0().gap_2().child(icon).child(said);
            let band = Band::sub_header(Self::part(&self.id, "band")).tone(tone);
            let band = if narrow { band } else { band.as_bar() };
            return root
                .child(if narrow {
                    band.child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(words_row)
                            .child(h_flex().w_full().flex_wrap().items_center().justify_between().gap_2().child(buttons).children(clock)),
                    )
                } else {
                    let band = band.child(words_row).child(buttons).child(div().flex_1());
                    match clock {
                        Some(clock) => band.child(clock),
                        None => band,
                    }
                })
                .into_any_element();
        }

        let theme = cx.theme();
        let (ink, muted, surface) = (theme.foreground, theme.muted_foreground, theme.popover);
        let text = h_flex()
            .items_start()
            .min_w_0()
            .gap_3()
            .child(icon)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap_0p5()
                    .child(words(self.head).text_sm().font_weight(FontWeight::MEDIUM).text_color(ink))
                    .child(words(self.body).text_xs().text_color(muted))
                    .children(clock)
                    .children(self.waiting.map(|(agent, what)| {
                        h_flex()
                            .gap(rems(0.4))
                            .items_center()
                            .child(AgentMark::new(Self::part(&self.id, "agent"), agent))
                            .child(words(what).text_xs().font_weight(FontWeight::MEDIUM).text_color(ink))
                    })),
            );
        let card = if narrow {
            v_flex().gap_2().child(text).child(buttons.w_full().justify_end())
        } else {
            h_flex().items_start().gap_3().child(text.flex_1()).child(buttons)
        };
        root.child(card.w_full().px(rems(0.9333)).py(rems(0.6667)).rounded(rems(0.5333)).border_1().border_color(tone.line(cx)).bg(surface))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    const FIVE: Duration = Duration::from_secs(300);

    #[gpui_kit::test]
    fn the_keep_control_restarts_the_time_and_never_touches_the_transaction(cx: &mut TestAppContext) {
        let (kept, ended) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (k, e) = (kept.clone(), ended.clone());
        let window = harness::mount_sized(cx, 900., 120., move |_, _| {
            let (k, roll, commit) = (k.clone(), e.clone(), e.clone());
            CommitBar::new("bar", "Not committed yet: only you can see this.", "UPDATE changed 1 row in shop.")
                .left(Some(Duration::from_secs(252)))
                .keeps(FIVE, move |_, _, _| k.set(k.get() + 1))
                .on_roll_back(move |_, _, _| roll.set(roll.get() + 1))
                .on_commit(move |_, _, _| commit.set(commit.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("bar").label(), Some("Not committed yet: only you can see this. UPDATE changed 1 row in shop."));
            assert_eq!(window.find("bar-clock").label(), Some("Undone in 4:12 unless you commit"));
            assert_eq!(window.find("bar-clock-keep").label(), Some("Keep open 5 min"));
            assert_eq!(window.find("bar-rollback").label(), Some("Roll back"), "no time on Roll back");
            assert!(window.find("bar-clock-keep").bounds().origin.x > window.find("bar-commit").bounds().origin.x, "apart from the buttons");
        });
        harness::act(cx, window, |window, cx| window.click("bar-clock-keep", cx));
        assert_eq!((kept.get(), ended.get()), (1, 0));
    }

    #[gpui_kit::test]
    fn no_time_means_no_keep_control_and_a_failed_one_cannot_be_kept(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 300., |_, _| {
            v_flex()
                .child(CommitBar::new("off", "Not committed yet.", "x").keeps(FIVE, |_, _, _| {}).on_commit(|_, _, _| {}))
                .child(CommitBar::new("failed", "Transaction failed.", "x").left(Some(FIVE)).keeps(FIVE, |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("off-clock").is_none() && window.try_find("off-clock-keep").is_none());
            assert!(window.try_find("failed-clock-keep").is_none() && window.try_find("failed-commit").is_none());
        });
    }

    #[gpui_kit::test]
    fn an_ending_or_expired_transaction_offers_nothing_to_keep(cx: &mut TestAppContext) {
        let ended = Rc::new(Cell::new(0));
        let e = ended.clone();
        let window = harness::mount_sized(cx, 900., 300., move |_, _| {
            let commit = e.clone();
            v_flex()
                .child(
                    CommitBar::new("busy", "Not committed yet.", "x")
                        .left(Some(FIVE))
                        .keeps(FIVE, |_, _, _| {})
                        .busy(true)
                        .on_commit(move |_, _, _| commit.set(commit.get() + 1)),
                )
                .child(CommitBar::new("due", "Not committed yet.", "x").left(Some(Duration::ZERO)).keeps(FIVE, |_, _, _| {}).on_commit(|_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("busy-clock").is_none() && window.try_find("busy-clock-keep").is_none(), "nothing about undoing");
            assert!(window.try_find("due-clock").is_some() && window.try_find("due-clock-keep").is_none());
        });
        harness::act(cx, window, |window, cx| window.click("busy-commit", cx));
        assert_eq!(ended.get(), 0, "Commit waits for the one on its way");
    }

    #[gpui_kit::test]
    fn the_margin_clock_says_the_time_and_offers_to_keep_it(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| RollbackClock::new("margin", Duration::from_millis(41_200)).margin().keeps(FIVE, |_, _, _| {}).into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("margin").label(), Some("undone in 0:42"));
            assert_eq!(window.find("margin-keep").label(), Some("Keep open 5 min"));
        });
    }

    /// The width of the smallest window's middle pane: everything stands
    /// inside it, unasked.
    #[gpui_kit::test]
    fn in_a_narrow_pane_nothing_of_the_strip_is_cut(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 280., 400., |_, _| {
            CommitBar::new("bar", "Not committed yet: only you can see this.", "UPDATE changed 1,204 rows in shop_production.")
                .left(Some(Duration::from_secs(298)))
                .keeps(FIVE, |_, _, _| {})
                .on_roll_back(|_, _, _| {})
                .on_commit(|_, _, _| {})
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for part in ["bar-rollback", "bar-commit", "bar-clock", "bar-clock-keep", "bar-sentence"] {
                let at = window.find(part).bounds();
                assert!(at.left() >= px(0.) && at.right() <= px(280.5), "{part} inside the pane: {at:?}");
            }
            let (keep, commit) = (window.find("bar-clock-keep").bounds(), window.find("bar-commit").bounds());
            assert!(keep.top() >= commit.bottom(), "the time goes under the buttons: {keep:?} {commit:?}");
        });
    }

    #[gpui_kit::test]
    fn the_strip_stacks_as_soon_as_its_sentence_needs_it_at_any_width(cx: &mut TestAppContext) {
        let bar = |body: &'static str| {
            CommitBar::new("bar", "Not committed yet: only you can see this.", body)
                .left(Some(Duration::from_secs(298)))
                .keeps(FIVE, |_, _, _| {})
                .on_roll_back(|_, _, _| {})
                .on_commit(|_, _, _| {})
                .into_any_element()
        };
        const LONG: &str = "UPDATE changed 1,204 rows in shop_production.orders, UPDATE changed 980 rows in shop_production.order_lines, DELETE removed 17 rows in shop_production.carts, INSERT added 3 rows in shop_production.audit.";
        let window = harness::mount_sized(cx, 900., 300., move |_, _| bar(LONG));
        harness::look(cx, window, |window, _| {
            let (sentence, commit) = (window.find("bar-sentence").bounds(), window.find("bar-commit").bounds());
            assert!(commit.top() >= sentence.bottom(), "the buttons go under the whole sentence: {sentence:?} {commit:?}");
        });
        let window = harness::mount_sized(cx, 2400., 300., move |_, _| bar("UPDATE changed 1 row in shop."));
        harness::look(cx, window, |window, _| {
            let (sentence, commit) = (window.find("bar-sentence").bounds(), window.find("bar-commit").bounds());
            assert!(commit.left() >= sentence.right() && commit.top() < sentence.bottom(), "one line where it fits: {sentence:?} {commit:?}");
        });
    }

    #[test]
    fn the_words_give_the_whole_time_not_an_addition() {
        assert_eq!(keep_words(FIVE), "Keep open 5 min");
        assert_eq!(keep_words(Duration::from_secs(90)), "Keep open 90 s");
    }
}
