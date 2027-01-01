//! EditStrip: the bar over a table tab's grid while its rows are edited (board
//! `edit-flow`): what is edited, the two views, the changes counted by kind,
//! then what can be done with them: Roll back and Commit (which asks first
//! where it is guarded), or, after a rollback, Run again and Forget them.
//! Where the words don't fit it takes its narrow form by itself ("Editing",
//! the changes as a total), and wraps rather than cut anything off.
//! [`OpenLine`] is the line under it while a transaction is open: who waits,
//! and the time left.
//!
//! Not here: when a change runs or a transaction ends (the query crate's
//! journal), the counts' words (`ChangeCounts`), the clock (`RollbackClock`),
//! what went wrong (a `Band` under the strip).

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::{ElementExt as _, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems};

use crate::AppIcon;
use crate::system::chrome::room::{keep_width, last_width, words_width};
use crate::system::{ChangeCounts, ConfirmPopover, OnClick, RollbackClock, SegmentedChoice, Tone, bar_high};

type OnView = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnGuard = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The question a guarded Commit asks at its button.
#[derive(Clone)]
pub struct CommitGuard {
    /// Object and verb: "Delete 2 rows from public.orders for good?".
    pub question: SharedString,
    /// What changes the stakes ("On orders (Production).").
    pub strong: Option<SharedString>,
    /// What else commits with it.
    pub also: Option<SharedString>,
    pub open: bool,
}

#[derive(IntoElement)]
pub struct EditStrip {
    id: SharedString,
    table: SharedString,
    selected: usize,
    changes: (usize, usize, usize),
    note: Option<(SharedString, Tone)>,
    hidden: usize,
    not_run: Option<usize>,
    unknown: bool,
    reconnects: bool,
    committing: bool,
    narrow: bool,
    guard: Option<CommitGuard>,
    views: Option<(usize, OnView)>,
    on_guard: Option<OnGuard>,
    on_commit: Option<OnClick>,
    on_rollback: Option<OnClick>,
    on_done: Option<OnClick>,
    on_delete: Option<OnClick>,
    on_clear: Option<OnClick>,
    on_again: Option<OnClick>,
    on_forget: Option<OnClick>,
    on_hidden: Option<OnClick>,
}

macro_rules! handlers {
    ($($(#[$doc:meta])* $name:ident),*) => {
        $($(#[$doc])*
        pub fn $name(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
            self.$name = Some(Rc::new(handler));
            self
        })*
    };
}

impl EditStrip {
    /// `table`: what is edited ("public.orders"). Parts are `{id}-{part}`.
    pub fn new(id: impl Into<SharedString>, table: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            table: table.into(),
            selected: 0,
            changes: (0, 0, 0),
            note: None,
            hidden: 0,
            not_run: None,
            unknown: false,
            reconnects: false,
            committing: false,
            narrow: false,
            guard: None,
            views: None,
            on_guard: None,
            on_commit: None,
            on_rollback: None,
            on_done: None,
            on_delete: None,
            on_clear: None,
            on_again: None,
            on_forget: None,
            on_hidden: None,
        }
    }

    /// Rows ticked in the grid: "Delete n rows" and "Clear selection".
    pub fn selected(mut self, rows: usize) -> Self {
        self.selected = rows;
        self
    }

    /// Rows with an open change: edited, inserted, deleted.
    pub fn changes(mut self, edits: usize, inserts: usize, deletes: usize) -> Self {
        self.changes = (edits, inserts, deletes);
        self
    }

    /// Words beside the counts ("1 running", "2 by RaviBot").
    pub fn note(mut self, tone: Tone, words: impl Into<SharedString>) -> Self {
        self.note = Some((words.into(), tone));
        self
    }

    /// Changes in columns the user hid, which scrolling can't reach.
    pub fn hidden_changes(mut self, n: usize) -> Self {
        self.hidden = n;
        self
    }

    /// Rolled back: this many typed changes are kept, not run.
    pub fn not_run(mut self, changes: usize) -> Self {
        self.not_run = Some(changes);
        self
    }

    /// The kept changes went with a COMMIT whose answer never came: the count
    /// says they may have committed, never that they did not run.
    pub fn may_have_committed(mut self) -> Self {
        self.unknown = true;
        self
    }

    fn kept_words(&self, changes: usize) -> String {
        let noun = if changes == 1 { "change" } else { "changes" };
        let state = if self.unknown { "may have committed" } else { "not run" };
        format!("{changes} {noun} {state}")
    }

    /// The connection dropped: Run again brings it back first, and says so.
    pub fn reconnects(mut self) -> Self {
        self.reconnects = true;
        self
    }

    /// The COMMIT is on its way.
    pub fn committing(mut self) -> Self {
        self.committing = true;
        self
    }

    /// No room for the words: the counts become a total.
    pub fn narrow(mut self) -> Self {
        self.narrow = true;
        self
    }

    /// Commit asks this first, at its button.
    pub fn guard(mut self, guard: CommitGuard) -> Self {
        self.guard = Some(guard);
        self
    }

    /// "Table | Diff table", `selected` of the two.
    pub fn views(mut self, selected: usize, on_change: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.views = Some((selected, Rc::new(on_change)));
        self
    }

    /// The guarded Commit asks to open or close its question.
    pub fn on_guard(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_guard = Some(Rc::new(handler));
        self
    }

    handlers!(
        /// Commit, after the guard's answer where there is one.
        on_commit,
        on_rollback,
        on_done,
        /// "Delete n rows".
        on_delete,
        /// "Clear selection".
        on_clear,
        /// "Run again".
        on_again,
        /// "Forget them".
        on_forget,
        /// "n in a hidden column".
        on_hidden
    );
}

fn button(id: &SharedString, part: &str, handler: &Option<OnClick>) -> Button {
    let handler = handler.clone();
    Button::new(SharedString::from(format!("{id}-{part}"))).xsmall().on_click(move |e, window, cx| {
        if let Some(handler) = &handler {
            handler(e, window, cx);
        }
    })
}

impl EditStrip {
    /// What the full form takes, near enough: its words, and the room its
    /// buttons, marks and gaps add.
    fn full_width(&self, window: &mut Window, cx: &App) -> Pixels {
        let (edits, inserts, deletes) = self.changes;
        let total = edits + inserts + deletes;
        let mut words = vec![format!("Editing {}", self.table), "Done".to_string()];
        // Buttons and other parts with room of their own around the words.
        let mut buttons = 1;
        if self.views.is_some() && (total > 0 || self.not_run.is_some()) {
            words.push("Table Diff table".into());
            buttons += 2;
        }
        if self.selected > 0 {
            words.extend([format!("Delete {} rows", self.selected), "Clear selection".into()]);
            buttons += 2;
        }
        if let Some(n) = self.not_run {
            words.extend([self.kept_words(n), "Forget them".into(), if self.reconnects { "Reconnect and run again" } else { "Run again" }.into()]);
            buttons += 3;
            if self.on_rollback.is_some() {
                words.push("Roll back".into());
                buttons += 1;
            }
        } else if total > 0 {
            words.extend([ChangeCounts::text(edits, inserts, deletes), "Commit".into(), "Roll back".into()]);
            // The counts' marks take a button's room each.
            buttons += 2 + [edits, inserts, deletes].into_iter().filter(|n| *n > 0).count();
            if let Some((note, _)) = &self.note {
                words.push(note.to_string());
                buttons += 1;
            }
            if self.hidden > 0 {
                words.push(format!("{} in a hidden column", self.hidden));
                buttons += 1;
            }
        }
        let text = words.iter().fold(px(0.), |sum, w| sum + words_width(w, window, cx));
        // Kept lean: a strip that is a little too full wraps, so the full
        // form is given up only where it clearly can't stand.
        text + rems(1.2 * buttons as f32 + 2.).to_pixels(window.rem_size())
    }
}

impl RenderOnce for EditStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let need = self.full_width(window, cx);
        let (width, seen) = last_width(SharedString::from(format!("{}-width", self.id)), window, cx);
        let narrow = self.narrow || seen.is_some_and(|w| w < need);
        let theme = cx.theme().clone();
        let id = self.id.clone();
        // A hairline between the groups (1 px by design).
        let hairline = || div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border);
        let (edits, inserts, deletes) = self.changes;
        let total = edits + inserts + deletes;
        // What can be done, in order. A `None` is a hairline between groups,
        // which one line has and a wrapping strip leaves out.
        let mut end: Vec<Option<AnyElement>> = Vec::new();
        if self.selected > 0 {
            let rows = self.selected;
            end.push(Some(button(&id, "delete", &self.on_delete).danger().label(format!("Delete {rows} {}", if rows == 1 { "row" } else { "rows" })).into_any_element()));
            end.push(Some(button(&id, "clear", &self.on_clear).ghost().label("Clear selection").into_any_element()));
            end.push(None);
        }
        if let Some(n) = self.not_run {
            end.push(Some({
                let words = self.kept_words(n);
                let said = words.clone();
                div().id(SharedString::from(format!("{id}-kept-words"))).test_support().role(Role::Label).aria_label(said).font_weight(FontWeight::MEDIUM).child(words).into_any_element()
            }));
            end.push(Some(button(&id, "forget", &self.on_forget).ghost().label("Forget them").into_any_element()));
            // While what ran before is still open, it can be rolled back.
            end.extend(self.on_rollback.is_some().then(|| Some(button(&id, "rollback", &self.on_rollback).ghost().label("Roll back").into_any_element())));
            end.push(Some(button(&id, "again", &self.on_again).primary().label(if self.reconnects { "Reconnect and run again" } else { "Run again" }).into_any_element()));
            end.push(None);
        } else if total > 0 {
            let counts = ChangeCounts::new(SharedString::from(format!("{id}-counts")), edits, inserts, deletes);
            end.push(Some(div().font_weight(FontWeight::MEDIUM).child(if narrow { counts.brief() } else { counts }).into_any_element()));
            if let Some((words, tone)) = &self.note {
                let said = words.clone();
                end.push(Some(div().id(SharedString::from(format!("{id}-note"))).test_support().role(Role::Label).aria_label(said).text_color(tone.fg(cx)).child(words.clone()).into_any_element()));
            }
            if self.hidden > 0 {
                end.push(Some(button(&id, "hidden", &self.on_hidden).ghost().compact().text_color(Tone::Warning.fg(cx)).label(format!("{} in a hidden column", self.hidden)).into_any_element()));
            }
            let busy = self.committing;
            let commit = Button::new(SharedString::from(format!("{id}-commit")))
                .xsmall()
                .label(if busy { "Committing…" } else { "Commit" })
                .accessibility_label(ChangeCounts::action(edits, inserts, deletes))
                .disabled(busy);
            // Danger while a delete is among them.
            let commit = if deletes > 0 { commit.danger() } else { commit.primary() };
            let on_commit = self.on_commit.clone();
            let commit = match self.guard {
                Some(guard) if !busy => {
                    let on_guard = self.on_guard.clone();
                    let mut popover = ConfirmPopover::with_button(SharedString::from(format!("{id}-guard")), guard.question, commit)
                        .confirm("Commit", AppIcon::Warning)
                        .cancel("Keep editing")
                        .open(guard.open)
                        .on_open_change(move |open, window, cx| {
                            if let Some(handler) = &on_guard {
                                handler(open, window, cx);
                            }
                        })
                        .on_confirm(move |e, window, cx| {
                            if let Some(handler) = &on_commit {
                                handler(e, window, cx);
                            }
                        });
                    if let Some(strong) = guard.strong {
                        popover = popover.strong_line(strong);
                    }
                    if let Some(also) = guard.also {
                        popover = popover.line(also);
                    }
                    popover.into_any_element()
                }
                _ => commit
                    .on_click(move |e, window, cx| {
                        if let Some(handler) = &on_commit {
                            handler(e, window, cx);
                        }
                    })
                    .into_any_element(),
            };
            end.push(Some(button(&id, "rollback", &self.on_rollback).ghost().label("Roll back").disabled(busy).into_any_element()));
            end.push(Some(commit));
            end.push(None);
        }
        let done = button(&id, "done", &self.on_done).outline().label("Done").disabled(self.committing);
        end.push(Some(done.into_any_element()));
        let views = self.views.filter(|_| total > 0 || self.not_run.is_some()).map(|(selected, on_change)| {
            SegmentedChoice::new(SharedString::from(format!("{id}-views")), selected, move |ix, window, cx| on_change(ix, window, cx)).in_row().option("Table").option("Diff table")
        });
        let edited: SharedString = if narrow { "Editing".into() } else { format!("Editing {}", self.table).into() };
        bar_high(h_flex())
            .id(id.clone())
            .test_support()
            .on_prepaint(keep_width(width))
            .flex_none()
            .w_full()
            .flex_wrap()
            .when(narrow, |strip| strip.py_1())
            .gap_2()
            .pl_3()
            .pr(rems(0.4))
            .text_xs()
            .items_center()
            .text_color(theme.foreground)
            .bg(theme.primary.opacity(0.16))
            .border_b_1()
            .border_color(theme.border)
            // The words give way first.
            .child(div().min_w_0().truncate().when(narrow, |words| words.flex_none()).when(!narrow, |words| words.flex_auto()).child(edited))
            .children(views)
            .map(|strip| {
                if narrow {
                    // Words and commands flow as one line that wraps, so no
                    // empty block is left beside the words.
                    strip.children(end.into_iter().flatten())
                } else {
                    strip.child(h_flex().flex_none().gap_1p5().items_center().children(end.into_iter().map(|part| part.unwrap_or_else(|| hairline().into_any_element()))))
                }
            })
    }
}

/// Under the strip while a transaction is open: who waits, and for how long.
#[derive(IntoElement)]
pub struct OpenLine {
    id: SharedString,
    left: Option<Duration>,
    keep: Option<(Duration, OnClick)>,
}

impl OpenLine {
    /// `left` until the idle rollback; `None` when the connection has none.
    pub fn new(id: impl Into<SharedString>, left: Option<Duration>) -> Self {
        Self { id: id.into(), left, keep: None }
    }

    /// Offers to start the time again at `limit`.
    pub fn keeps(mut self, limit: Duration, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.keep = Some((limit, Rc::new(handler)));
        self
    }
}

impl RenderOnce for OpenLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let words = "Not committed: others wait for these rows.";
        let clock = self.left.map(|left| {
            let clock = RollbackClock::new(SharedString::from(format!("{}-clock", self.id)), left).if_left_open();
            match self.keep {
                Some((limit, handler)) => clock.keeps(limit, move |e, window, cx| handler(e, window, cx)),
                None => clock,
            }
        });
        bar_high(h_flex())
            .id(self.id.clone())
            .test_support()
            .flex_none()
            .w_full()
            // Narrow, the clock goes under the words: neither is cut.
            .flex_wrap()
            .gap_x_3()
            .px_3()
            .text_xs()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .id(SharedString::from(format!("{}-words", self.id)))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(words)
                    .min_w_0()
                    .text_color(theme.warning)
                    .child(words),
            )
            .children(clock)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn strip(said: &Rc<RefCell<Vec<&'static str>>>, id: &'static str) -> EditStrip {
        let note = |what: &'static str| {
            let said = said.clone();
            move |_: &ClickEvent, _: &mut Window, _: &mut App| said.borrow_mut().push(what)
        };
        EditStrip::new(id, "public.orders").on_commit(note("commit")).on_rollback(note("rollback")).on_done(note("done")).on_again(note("again")).on_forget(note("forget")).on_delete(note("delete"))
    }

    /// The strip and the line under it are a bar each while one line holds
    /// what they say.
    #[gpui_kit::test]
    fn the_strip_and_its_open_line_are_a_bar_high(cx: &mut TestAppContext) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let window = harness::mount_sized(cx, 900., 200., move |_, _| {
            v_flex()
                .child(strip(&said, "open").changes(3, 1, 2))
                .child(strip(&said, "both").changes(3, 1, 2).views(0, |_, _, _| {}))
                .child(OpenLine::new("line", None))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for id in ["open", "both", "line"] {
                assert_eq!(window.find(id).bounds().size.height, crate::BAR_HEIGHT, "{id}");
            }
        });
    }

    /// What can be done follows what there is: nothing to commit, no Commit;
    /// kept values offer Run again and no Commit.
    #[gpui_kit::test]
    fn the_commands_follow_the_changes(cx: &mut TestAppContext) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let seen = said.clone();
        let window = harness::mount_sized(cx, 900., 200., move |_, _| {
            v_flex()
                .child(strip(&seen, "quiet").selected(2))
                .child(strip(&seen, "open").changes(3, 1, 2))
                .child(strip(&seen, "kept").changes(3, 0, 0).not_run(3))
                .child(strip(&seen, "busy").changes(1, 0, 0).committing())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("quiet-commit").is_none() && window.try_find("quiet-rollback").is_none());
            assert_eq!(window.find("open-commit").label(), Some("Commit 3 edits, 1 insert and 2 deletes"));
            assert!(window.try_find("kept-commit").is_none(), "kept values are not committable");
            assert_eq!(window.find("kept-again").label(), Some("Run again"));
        });
        for click in ["quiet-delete", "quiet-done", "open-rollback", "open-commit", "kept-again", "kept-forget", "kept-rollback", "busy-commit", "busy-rollback", "busy-done"] {
            harness::act(cx, window, |window, cx| window.click(click, cx));
        }
        assert_eq!(*said.borrow(), ["delete", "done", "rollback", "commit", "again", "forget", "rollback"], "nothing answers while it commits");
    }

    /// What a lost COMMIT took is never said to be not run.
    #[gpui_kit::test]
    fn kept_changes_say_whether_they_may_have_committed(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 200., |_, _| {
            v_flex()
                .child(EditStrip::new("kept", "public.orders").not_run(1))
                .child(EditStrip::new("lost", "public.orders").not_run(2).may_have_committed())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("kept-kept-words").label(), Some("1 change not run"));
            assert_eq!(window.find("lost-kept-words").label(), Some("2 changes may have committed"));
        });
    }

    /// Where the words don't fit, the strip goes narrow by itself and keeps
    /// every command inside it.
    #[gpui_kit::test]
    fn in_a_narrow_window_nothing_is_cut_off(cx: &mut TestAppContext) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let seen = said.clone();
        let window = harness::mount_sized(cx, 360., 300., move |_, _| {
            strip(&seen, "thin").changes(3, 1, 2).note(Tone::Muted, "2 by RaviBot").views(0, |_, _, _| {}).into_any_element()
        });
        // The first frame says the width; the next is drawn for it.
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            let strip = window.find("thin").bounds();
            assert_eq!(window.find("thin-counts").label(), Some("6 changes"));
            for part in ["thin-rollback", "thin-commit", "thin-done", "thin-note"] {
                let at = window.find(part).bounds();
                assert!(at.left() >= strip.left() && at.right() <= strip.right() && at.bottom() <= strip.bottom(), "{part}: {at:?} in {strip:?}");
            }
        });
    }

    /// A guarded Commit asks at its button before it commits.
    #[gpui_kit::test]
    fn a_guarded_commit_asks_first(cx: &mut TestAppContext) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (seen, opened) = (said.clone(), asked.clone());
        let window = harness::mount_sized(cx, 900., 400., move |_, _| {
            let opened = opened.clone();
            strip(&seen, "g")
                .changes(0, 0, 2)
                .guard(CommitGuard { question: "Delete 2 rows from public.orders for good?".into(), strong: None, also: None, open: false })
                .on_guard(move |open, _, _| opened.borrow_mut().push(open))
                .into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("g-commit", cx));
        assert_eq!(*asked.borrow(), [true]);
        assert!(said.borrow().is_empty(), "nothing committed yet");
    }

    /// The line names the wait, and shows a clock only where there is a limit.
    #[gpui_kit::test]
    fn the_open_line_has_a_clock_where_there_is_a_limit(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 100., |_, _| {
            v_flex()
                .child(OpenLine::new("a", Some(Duration::from_secs(48))).keeps(Duration::from_secs(300), |_, _, _| {}))
                .child(OpenLine::new("b", None))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("a-words").label(), Some("Not committed: others wait for these rows."));
            assert!(window.try_find("a-clock").is_some() && window.try_find("b-clock").is_none());
        });
    }
}
