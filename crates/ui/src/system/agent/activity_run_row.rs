//! ActivityRunRow: one row in a tab's docked Activity (phase 23, lifted
//! from the activity crate's row, so a query tab and a table tab show runs
//! the same way and Messages can go).
//!
//! Two kinds, in one list, never confusable:
//!
//! - **A run** ([`ActivityRunRow::new`]): the run's [`QueryRow`] (who ran
//!   it, the SQL, the outcome in its tone, the time), its ⋯, and what the
//!   server said while it ran folded under it (notices, "UPDATE 41", an
//!   error as the server wrote it) in mono: the first [`SERVER_FOLDED`]
//!   lines until the row is selected. Under those, Jnana's own lines about
//!   it ([`ActivityRunRow::note`]) in sans with their tone's icon ("Ran as:
//!   …", why a session was lost): the server's words are mono, Jnana's are
//!   sans, always.
//! - **Not sent** ([`ActivityRunRow::not_sent`]): something that never
//!   reached a server ("Nothing to run", "Couldn't connect", a refusal,
//!   "Stopped at the confirmation"). Its tone's icon where a run has its
//!   read/write mark, a title in sans, the statement that wasn't sent in
//!   mono and muted, Jnana's sentence in sans and muted with an optional
//!   action at its end, and the fixed word "Not sent" (or "Not run") in the
//!   outcome column. No time, no rows, no read/write mark: it can't be read
//!   as a run that happened.
//!
//! - **A transaction's news** ([`ActivityRunRow::transaction`]):
//!   "Committed", "rolled back by the server". Laid out as a not-sent row,
//!   with the ending's icon, the terminal's own word ("Committed", "Rolled
//!   back") and a time: it really happened. A rollback the user didn't ask
//!   for draws on Danger's faint tint, the only tinted row; the rest stay
//!   quiet. A run row that wrote in that transaction carries its fate after
//!   its facts ([`ActivityRunRow::ended`]: "41 updated · rolled back"), as
//!   the terminal's TransactionLine writes it back onto its blocks.
//!
//! A builder that belongs to another kind of row is ignored in release and
//! fails a debug assertion in tests and debug builds.
//!
//! Selected, the caller's details follow every kind.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, rems,
};

use crate::system::{LinkButton, OnClick, Tone, words};
use crate::query_row::{META_W, TIME_W};
use crate::{AppIcon, QueryRow};

/// What the server said shows this many lines until the row is selected.
pub const SERVER_FOLDED: usize = 3;

/// The outcome word of a row that never reached a server.
pub const NOT_SENT: &str = "Not sent";
/// ... of a statement that was waiting its turn when its run stopped.
pub const NOT_RUN: &str = "Not run";

/// Opens the row's menu at a point (its ⋯, or a right click).
type OnMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

/// What Jnana's own words on a row mean: their icon and colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteTone {
    /// News, no fault ("Nothing to run", "Ran as: …").
    Info,
    /// Stopped or refused, needs the user ("Stopped at the confirmation").
    Warning,
    /// It failed ("Couldn't connect", "The commit was lost").
    Error,
}

impl NoteTone {
    fn icon(self) -> AppIcon {
        match self {
            NoteTone::Info => AppIcon::Info,
            NoteTone::Warning => AppIcon::Warning,
            NoteTone::Error => AppIcon::Error,
        }
    }

    fn tone(self) -> Tone {
        match self {
            NoteTone::Info => Tone::Info,
            NoteTone::Warning => Tone::Warning,
            NoteTone::Error => Tone::Danger,
        }
    }
}

/// A not-sent row's action, at the end of its sentence.
struct Action {
    id: SharedString,
    icon: AppIcon,
    label: SharedString,
    on_click: OnClick,
}

/// How a transaction ended: a transaction row's news, and the fate a run
/// row that wrote in it carries ([`ActivityRunRow::ended`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxnEnding {
    /// Committed: the writes stand.
    Committed,
    /// The user rolled it back: their choice, quiet.
    RolledBackByYou,
    /// Rolled back without the user asking (the server, a timeout, a lost
    /// session): lost work, the one loud row.
    RolledBack,
    /// The session ended with its COMMIT on the wire: it may or may not
    /// have committed. Never drawn as either, least of all as rolled back
    /// (a user told their writes were undone redoes them, and on a COMMIT
    /// that landed that applies every write twice). The user has to check
    /// the data: Warning, not Danger, and not loud (nothing is known lost).
    Unknown,
}

impl TxnEnding {
    fn icon(self) -> AppIcon {
        match self {
            TxnEnding::Committed => AppIcon::Success,
            TxnEnding::RolledBackByYou | TxnEnding::RolledBack => AppIcon::Reset,
            // Not Reset: nothing is known to be undone.
            TxnEnding::Unknown => AppIcon::Warning,
        }
    }

    fn tone(self) -> Tone {
        match self {
            TxnEnding::Committed => Tone::Success,
            TxnEnding::RolledBackByYou => Tone::Muted,
            TxnEnding::RolledBack => Tone::Danger,
            TxnEnding::Unknown => Tone::Warning,
        }
    }

    /// The terminal's own words, in the outcome column.
    pub fn word(self) -> &'static str {
        match self {
            TxnEnding::Committed => "Committed",
            TxnEnding::RolledBackByYou | TxnEnding::RolledBack => "Rolled back",
            TxnEnding::Unknown => "Outcome unknown",
        }
    }

    /// After a run row's facts ("41 updated · rolled back").
    pub fn after(self) -> &'static str {
        match self {
            TxnEnding::Committed => "committed",
            TxnEnding::RolledBackByYou | TxnEnding::RolledBack => "rolled back",
            TxnEnding::Unknown => "outcome unknown",
        }
    }
}

/// Jnana's own row (not sent, or a transaction's news): see the module docs.
struct Own {
    icon: AppIcon,
    tone: Tone,
    title: SharedString,
    statement: Option<SharedString>,
    sentence: Option<SharedString>,
    action: Option<Action>,
    word: &'static str,
    time: Option<SharedString>,
    /// Lost work: the row draws on Danger's faint tint.
    loud: bool,
}

impl Own {
    fn new(icon: AppIcon, tone: Tone, title: SharedString, word: &'static str) -> Self {
        Self { icon, tone, title, statement: None, sentence: None, action: None, word, time: None, loud: false }
    }
}

enum Kind {
    Run(QueryRow),
    NotSent(Own),
    Transaction(Own),
}

#[derive(IntoElement)]
pub struct ActivityRunRow {
    ix: usize,
    kind: Kind,
    server: Vec<SharedString>,
    notes: Vec<(NoteTone, SharedString)>,
    selected: bool,
    on_select: Option<OnClick>,
    on_menu: Option<OnMenu>,
    details: Option<AnyElement>,
}

impl ActivityRunRow {
    /// Row `ix` of the list (its ids derive from it), drawing `query`.
    pub fn new(ix: usize, query: QueryRow) -> Self {
        Self::of(ix, Kind::Run(query))
    }

    /// Row `ix`: something that never reached a server, in Jnana's words
    /// (`title`: "Couldn't connect", "Nothing to run"). Its outcome reads
    /// "Not sent" ([`Self::not_run`] for "Not run").
    pub fn not_sent(ix: usize, tone: NoteTone, title: impl Into<SharedString>) -> Self {
        Self::of(ix, Kind::NotSent(Own::new(tone.icon(), tone.tone(), title.into(), NOT_SENT)))
    }

    /// Row `ix`: a transaction's own news (`title`: "Transaction committed",
    /// "The server rolled back the transaction"). The ending's icon, its
    /// word in the outcome column ("Committed", "Rolled back") and, with
    /// [`Self::time`], when: it really happened. A rollback the user didn't
    /// ask for draws on Danger's faint tint, the only tinted row: lost work
    /// is loud, the rest quiet. Never the server's lines or a note.
    pub fn transaction(ix: usize, ending: TxnEnding, title: impl Into<SharedString>) -> Self {
        let mut own = Own::new(ending.icon(), ending.tone(), title.into(), ending.word());
        own.loud = ending == TxnEnding::RolledBack;
        Self::of(ix, Kind::Transaction(own))
    }

    /// On a run row that wrote in a transaction: how it ended, after the
    /// row's facts in the ending's tone ("41 updated · rolled back"), so the
    /// row never goes on claiming what the server undid.
    pub fn ended(mut self, ending: TxnEnding) -> Self {
        match std::mem::replace(&mut self.kind, Kind::Run(QueryRow::new("activity-ended", ""))) {
            Kind::Run(query) => self.kind = Kind::Run(query.meta_after(Some((ending.after().into(), ending.tone())))),
            other => {
                self.kind = other;
                misused("ended", "only a run row wrote in a transaction");
            }
        }
        self
    }

    /// When a transaction row's ending happened ("15:42").
    pub fn time(mut self, time: impl Into<SharedString>) -> Self {
        match &mut self.kind {
            Kind::Transaction(t) => t.time = Some(time.into()),
            _ => misused("time", "a run's time is its QueryRow's; a not-sent row has none, it never happened"),
        }
        self
    }

    fn of(ix: usize, kind: Kind) -> Self {
        Self { ix, kind, server: Vec::new(), notes: Vec::new(), selected: false, on_select: None, on_menu: None, details: None }
    }

    /// What the server said, one line each, as it said it ("NOTICE: …",
    /// "DETAIL: …", "UPDATE 41", "ERROR: …"). Only on a run.
    pub fn server(mut self, lines: Vec<SharedString>) -> Self {
        if matches!(self.kind, Kind::Run(_)) {
            self.server = lines;
        } else {
            misused("server", "only a run reached a server: Jnana's own row says it in its sentence");
        }
        self
    }

    /// Jnana's own line about the run, under the server's ("Ran as: …",
    /// why its session was lost): sans, with the tone's icon. Each call adds
    /// one. Only on a run (Jnana's own row says it in its sentence).
    pub fn note(mut self, tone: NoteTone, text: impl Into<SharedString>) -> Self {
        if matches!(self.kind, Kind::Run(_)) {
            self.notes.push((tone, text.into()));
        } else {
            misused("note", "Jnana's own row says it in its sentence");
        }
        self
    }

    /// A not-sent row's statement, the one that wasn't sent (mono, muted).
    pub fn statement(mut self, sql: impl Into<SharedString>) -> Self {
        match &mut self.kind {
            Kind::NotSent(n) => n.statement = Some(sql.into()).filter(|s: &SharedString| !s.trim().is_empty()),
            Kind::Run(_) => misused("statement", "a run's SQL is its QueryRow's"),
            Kind::Transaction(_) => misused("statement", "a transaction's news is about the transaction, not one statement"),
        }
        self
    }

    /// Jnana's own row's sentence (not sent, or a transaction's news): what
    /// happened, in Jnana's words.
    pub fn sentence(mut self, text: impl Into<SharedString>) -> Self {
        match &mut self.kind {
            Kind::NotSent(n) | Kind::Transaction(n) => n.sentence = Some(text.into()).filter(|s: &SharedString| !s.is_empty()),
            Kind::Run(_) => misused("sentence", "Jnana's words about a run are its note()"),
        }
        self
    }

    /// Jnana's own row's action, a link at the end of its sentence line
    /// ("Reconnect"): in sight, since on such a row it is the point.
    pub fn action(mut self, id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        match &mut self.kind {
            Kind::NotSent(n) | Kind::Transaction(n) => n.action = Some(Action { id: id.into(), icon, label: label.into(), on_click: Rc::new(handler) }),
            Kind::Run(_) => misused("action", "a run's actions are in its ⋯ (on_menu)"),
        }
        self
    }

    /// A not-sent row whose statement was waiting its turn when its run
    /// stopped: its outcome reads "Not run".
    pub fn not_run(mut self) -> Self {
        match &mut self.kind {
            Kind::NotSent(n) => n.word = NOT_RUN,
            Kind::Run(_) => misused("not_run", "a run's outcome is its QueryRow's"),
            Kind::Transaction(_) => misused("not_run", "a transaction's ending happened: its word is the ending's"),
        }
        self
    }

    /// Selected: every server line, then the details.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Its ⋯ and a right click open the row's menu at that point.
    pub fn on_menu(mut self, handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// Under the row while it is selected.
    pub fn details(mut self, details: Option<AnyElement>) -> Self {
        self.details = details;
        self
    }

    /// The server lines shown, and the fold line after them ("2 more ·
    /// select the row to see them").
    pub fn shown_server(&self) -> (Vec<SharedString>, Option<String>) {
        let folded = self.server.len().saturating_sub(SERVER_FOLDED);
        if self.selected || folded == 0 {
            return (self.server.clone(), None);
        }
        (self.server.iter().take(SERVER_FOLDED).cloned().collect(), Some(format!("{folded} more · select the row to see them")))
    }

    /// The outcome word of a not-sent row ("Not sent", "Not run"); `None`
    /// for a run, whose outcome is its QueryRow's.
    pub fn not_sent_word(&self) -> Option<&'static str> {
        match &self.kind {
            Kind::NotSent(n) => Some(n.word),
            Kind::Run(_) | Kind::Transaction(_) => None,
        }
    }

    /// Whether the row draws on Danger's faint tint: only a rollback the
    /// user didn't ask for.
    pub fn is_loud(&self) -> bool {
        matches!(&self.kind, Kind::Transaction(t) if t.loud)
    }
}

/// A builder called on the wrong kind of row: ignored in release (nothing
/// in the wrong voice is ever drawn), but loud in tests and debug builds,
/// so the call site's mistake never vanishes unseen.
#[track_caller]
fn misused(builder: &str, why: &str) {
    debug_assert!(false, "ActivityRunRow::{builder} on the wrong kind of row, ignored: {why}");
}

/// Jnana's own row (not sent, or a transaction's news): its icon in the
/// mark column, the title (taking the width the runs give their name, place
/// and strip), the statement, the outcome word in the runs' outcome column
/// and the time in theirs (a transaction's only), then the sentence and its
/// action on a full-width line. Lost work draws on Danger's faint tint.
fn render_own(ix: usize, n: Own, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let mark = div().flex_none().w(rems(1.0667)).pt(rems(0.2)).child(Icon::new(n.icon).small().text_color(n.tone.fg(cx)));
    let action = n.action.map(|a| {
        let f = a.on_click;
        LinkButton::new(a.id, a.icon, a.label).on_click(move |e, w, cx| f(e, w, cx))
    });
    // The sentence and its action take the row's whole width under the
    // title line (from the title's left edge), not the title's column: the
    // columns on the right are fixed (about 27 rem), so in a narrow panel
    // that column shrinks to nothing, and the action is the point of the
    // row. QA phase 23: at 370 px the action had no width and couldn't be
    // seen or clicked.
    let sentence = (n.sentence.is_some() || action.is_some()).then(|| {
        h_flex()
            .w_full()
            .min_w_0()
            .pl(rems(SENTENCE_INSET))
            .pr(rems(1.0667))
            .pb(rems(0.5333))
            .gap_2()
            .flex_wrap()
            .children(n.sentence.map(|s| words(s).id(SharedString::from(format!("activity-sentence-{ix}"))).text_xs().text_color(muted).whitespace_normal()))
            .children(action)
    });
    let body = v_flex()
        .min_w_0()
        .flex_1()
        .gap_0p5()
        .child(words(n.title).id(SharedString::from(format!("activity-title-{ix}"))).text_size(rems(0.9)).font_weight(FontWeight::MEDIUM).truncate())
        .children(n.statement.map(|sql| {
            words(sql).id(SharedString::from(format!("activity-statement-{ix}"))).font_family(theme.mono_font_family.clone()).text_xs().text_color(muted).truncate()
        }));
    // The outcome and time columns sit where a run's do (the group is
    // anchored at the row's right end); the place and strip columns a run
    // has before them go to the title, which has no such facts.
    let word_color = if n.loud { n.tone.fg(cx) } else { muted };
    let right = h_flex()
        .flex_none()
        .items_start()
        .gap(rems(0.9333))
        .child(div().w(rems(META_W)).flex().justify_end().child(words(n.word).id(SharedString::from(format!("activity-outcome-{ix}"))).text_sm().text_color(word_color)))
        .child(div().w(rems(TIME_W)).flex().justify_end().children(n.time.map(|t| words(t).id(SharedString::from(format!("activity-time-{ix}"))).text_xs().text_color(muted))));
    let line = h_flex()
        .w_full()
        .items_start()
        .gap(rems(0.9333))
        .px(rems(1.0667))
        .py(rems(0.5333))
        .child(mark)
        .child(body)
        .child(right);
    v_flex().w_full().child(line).children(sentence).into_any_element()
}

/// Where a not-sent row's sentence line starts: under the title (the row's
/// inset, the mark column and the gap after it), as QueryRow indents its
/// full text.
const SENTENCE_INSET: f32 = 1.0667 + 1.0667 + 0.9333;

impl RenderOnce for ActivityRunRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ix = self.ix;
        let (lines, fold) = self.shown_server();
        let server = (!lines.is_empty()).then(|| {
            v_flex()
                .id(("activity-notices", ix))
                .pl(rems(2.4))
                .pr_3()
                .pb_1p5()
                .gap_0p5()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .children(lines.into_iter().enumerate().map(move |(i, line)| words(line).id(SharedString::from(format!("activity-notice-{ix}-{i}"))).whitespace_normal()))
                .children(fold.map(|f| words(f).id(SharedString::from(format!("activity-notices-more-{ix}")))))
        });
        // Jnana's own lines: sans, each with its tone's icon, never the
        // server's mono.
        let notes = (!self.notes.is_empty()).then(|| {
            v_flex().pl(rems(2.4)).pr_3().pb_1p5().gap_0p5().text_xs().children(self.notes.iter().enumerate().map(|(i, (tone, text))| {
                h_flex()
                    .gap_1p5()
                    .items_start()
                    .child(Icon::new(tone.icon()).xsmall().text_color(tone.tone().fg(cx)))
                    .child(words(text.clone()).id(SharedString::from(format!("activity-note-{ix}-{i}"))).text_color(theme.muted_foreground).whitespace_normal())
            }))
        });
        let more = self.on_menu.clone().map(|menu| {
            // Icon-only, so it is named for assistive technology (and for
            // a click by element, which aims by name).
            Button::new(("activity-more", ix)).ghost().xsmall().icon(AppIcon::More).accessibility_label("Row actions").mt_1().on_click(move |e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                menu(e.position(), window, cx);
            })
        });
        let loud = self.is_loud();
        let line = match self.kind {
            Kind::Run(query) => query.into_any_element(),
            Kind::NotSent(n) | Kind::Transaction(n) => render_own(ix, n, cx),
        };
        let on_select = self.on_select;
        let on_menu = self.on_menu;
        v_flex()
            .id(("activity-row", ix))
            .test_support()
            .w_full()
            // Lost work, and only lost work, draws on Danger's faint tint.
            .when(loud, |row| row.bg(Tone::Danger.faint(cx)))
            .border_b_1()
            .border_color(theme.border)
            .when_some(on_select, |row, f| row.on_click(move |e, w, cx| f(e, w, cx)))
            .when_some(on_menu, |row, f| row.on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, w, cx| f(e.position, w, cx)))
            .child(h_flex().w_full().items_start().child(div().flex_1().min_w_0().child(line)).children(more))
            .children(server)
            .children(notes)
            .children(self.details.filter(|_| self.selected))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn lines(n: usize) -> Vec<SharedString> {
        (1..=n).map(|i| SharedString::from(format!("NOTICE: step {i}"))).collect()
    }

    #[test]
    fn the_server_folds_until_the_row_is_selected() {
        let row = |n, selected| ActivityRunRow::new(0, QueryRow::new("q", "select 1")).server(lines(n)).selected(selected).shown_server();
        assert_eq!(row(2, false), (lines(2), None), "few lines: all shown");
        let (shown, fold) = row(5, false);
        assert_eq!((shown.len(), fold.as_deref()), (3, Some("2 more · select the row to see them")));
        assert_eq!(row(5, true), (lines(5), None), "selected: every line");
    }

    #[gpui_kit::test]
    fn it_shows_what_the_server_said_and_selects(cx: &mut TestAppContext) {
        let picked = Rc::new(Cell::new(0));
        let p = picked.clone();
        let window = harness::mount(cx, move |_, _| {
            let p = p.clone();
            ActivityRunRow::new(4, QueryRow::new("q", "update orders set status = 'shipped'"))
                .server(vec!["UPDATE 41".into()])
                .on_select(move |_, _, _| p.set(p.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| assert!(harness::labels(window).contains(&"UPDATE 41".to_string()), "{:?}", harness::labels(window)));
        harness::act(cx, window, |window, cx| window.click(("activity-row", 4usize), cx));
        assert_eq!(picked.get(), 1, "a click on the row selects it");
    }

    /// A not-sent row says Not sent (or Not run); a run's outcome is its
    /// own.
    #[test]
    fn a_not_sent_row_says_not_sent_or_not_run() {
        assert_eq!(ActivityRunRow::not_sent(0, NoteTone::Error, "Couldn't connect").not_sent_word(), Some(NOT_SENT));
        assert_eq!(ActivityRunRow::not_sent(0, NoteTone::Warning, "Stopped at the confirmation").not_run().not_sent_word(), Some(NOT_RUN));
        assert_eq!(ActivityRunRow::new(0, QueryRow::new("q", "select 1")).not_sent_word(), None, "a run's outcome is its own");
    }

    // A builder on the wrong kind of row is ignored in release and fails
    // loudly in tests and debug builds: never the server's words on a row
    // that reached no server, never Jnana's sentence posing as a run's.
    // These three rely on debug assertions, which the default test profile
    // keeps on: run under `--release` (or with debug-assertions off) they
    // fail, because the misuse is then silently ignored, as designed.
    #[test]
    #[should_panic(expected = "ActivityRunRow::server on the wrong kind of row")]
    fn the_servers_words_on_a_not_sent_row_are_a_loud_mistake() {
        let _ = ActivityRunRow::not_sent(0, NoteTone::Error, "Couldn't connect").server(vec!["UPDATE 1".into()]);
    }

    #[test]
    #[should_panic(expected = "ActivityRunRow::note on the wrong kind of row")]
    fn a_note_on_a_not_sent_row_is_a_loud_mistake() {
        let _ = ActivityRunRow::not_sent(0, NoteTone::Error, "Couldn't connect").note(NoteTone::Info, "Ran as: x");
    }

    #[test]
    #[should_panic(expected = "ActivityRunRow::sentence on the wrong kind of row")]
    fn a_sentence_on_a_run_is_a_loud_mistake() {
        let _ = ActivityRunRow::new(0, QueryRow::new("q", "select 1")).sentence("Nothing to run");
    }

    /// The row in a docked panel as wide as the results (900 px): every
    /// part in its place, the action in sight and working.
    #[gpui_kit::test]
    fn a_not_sent_row_shows_jnanas_words_and_its_action(cx: &mut TestAppContext) {
        not_sent_row_at(cx, 900.);
    }

    /// Narrower than the row's fixed columns (370 px, a narrow window with
    /// the sidebar open): the title's column shrinks to nothing, but the
    /// sentence and its action keep the row's whole width, so the action is
    /// still in sight and still works. QA phase 23: it used to have no width.
    #[gpui_kit::test]
    fn a_not_sent_rows_action_stays_in_sight_when_narrow(cx: &mut TestAppContext) {
        not_sent_row_at(cx, 370.);
    }

    fn not_sent_row_at(cx: &mut TestAppContext, width: f32) {
        let clicked = Rc::new(Cell::new(0));
        let c = clicked.clone();
        let window = harness::mount_sized(cx, width, 600., move |_, _| {
            let c = c.clone();
            ActivityRunRow::not_sent(2, NoteTone::Error, "Couldn't connect")
                .statement("select count(*) from orders")
                .sentence("The server refused the connection; nothing was sent.")
                .action("activity-reconnect", AppIcon::Reconnect, "Reconnect", move |_, _, _| c.set(c.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            for w in ["Couldn't connect", "select count(*) from orders", "The server refused the connection; nothing was sent.", NOT_SENT] {
                assert!(words.iter().any(|l| l == w), "{w} in {words:?}");
            }
            let (title, outcome) = (window.find("activity-title-2").bounds(), window.find("activity-outcome-2").bounds());
            assert!(outcome.left() > title.right(), "the word sits in the outcome column, right of the title");
            let (action, sentence) = (window.find("activity-reconnect"), window.find("activity-sentence-2"));
            assert!(action.visible() && sentence.visible(), "Jnana's sentence and its action are in sight at {width} px");
            assert!(action.bounds().top() >= title.top(), "the action follows the title line");
        });
        harness::act(cx, window, |window, cx| window.click("activity-reconnect", cx));
        assert_eq!(clicked.get(), 1, "the action is in sight and works");
    }

    /// A transaction's news: the terminal's words, and only a rollback the
    /// user didn't ask for is loud (tinted). Committed and the user's own
    /// rollback stay quiet.
    #[test]
    fn only_lost_work_is_loud() {
        let row = |e| ActivityRunRow::transaction(0, e, "news");
        assert_eq!((TxnEnding::Committed.word(), TxnEnding::RolledBackByYou.word(), TxnEnding::RolledBack.word()), ("Committed", "Rolled back", "Rolled back"));
        assert!(row(TxnEnding::RolledBack).is_loud());
        assert!(!row(TxnEnding::Committed).is_loud() && !row(TxnEnding::RolledBackByYou).is_loud());
        assert!(!ActivityRunRow::not_sent(0, NoteTone::Error, "Couldn't connect").is_loud(), "a not-sent row is never tinted");
        assert!(!ActivityRunRow::new(0, QueryRow::new("q", "select 1")).is_loud(), "nor a run");
        assert_eq!(row(TxnEnding::Committed).not_sent_word(), None, "the ending happened: never Not sent");
    }

    /// A run that wrote in a transaction carries its fate after its facts,
    /// so it never goes on claiming what the server undid.
    #[test]
    fn a_write_carries_its_transactions_fate() {
        let facts = |e: Option<TxnEnding>| {
            let row = ActivityRunRow::new(0, QueryRow::new("q", "update orders set status = 'shipped'").meta(vec!["41 updated".into()]));
            let row = match e {
                Some(e) => row.ended(e),
                None => row,
            };
            match row.kind {
                Kind::Run(q) => q.meta_text(),
                _ => unreachable!("still a run"),
            }
        };
        assert_eq!(facts(None), "41 updated");
        assert_eq!(facts(Some(TxnEnding::RolledBack)), "41 updated · rolled back");
        assert_eq!(facts(Some(TxnEnding::RolledBackByYou)), "41 updated · rolled back");
        assert_eq!(facts(Some(TxnEnding::Committed)), "41 updated · committed");
        assert_eq!(facts(Some(TxnEnding::Unknown)), "41 updated · outcome unknown", "never \"rolled back\" for a COMMIT that may have landed");
    }

    /// Every ending's words are in sight whole, wide and narrow: on their
    /// own line under the facts, ending at the outcome column's right edge
    /// and inside the window (the q23-transaction-unknown board read
    /// "outcome un…" when the ending wrapped inside the column).
    #[gpui_kit::test]
    fn an_endings_words_are_never_cut_wide(cx: &mut TestAppContext) {
        endings_at(cx, 900.);
    }

    #[gpui_kit::test]
    fn an_endings_words_are_never_cut_narrow(cx: &mut TestAppContext) {
        endings_at(cx, 370.);
    }

    /// Wide enough for its columns, a row without an ending lays out as it
    /// always did: place, strip, facts and time at their full widths, the
    /// facts on up to two lines (so the table tab's Activity and ⌘J don't
    /// move; only a row narrower than its columns gives way).
    #[gpui_kit::test]
    fn a_row_without_an_ending_keeps_its_columns_wide(cx: &mut TestAppContext) {
        use crate::query_row::{PLACE_W, RUNS_W};
        use gpui_kit::ElementId;
        use std::sync::Arc;
        let window = harness::mount_sized(cx, 900., 600., |_, _| {
            let q = QueryRow::new("q", "update orders set status = 'shipped' where id < 42")
                .columns(true)
                .place(Some("shop · public".into()))
                .meta(vec!["41 updated".into(), "12 ms".into()])
                .time(Some("15:42".into()));
            ActivityRunRow::new(0, q).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let rem = window.rem_size();
            let id = |part: &str| ElementId::NamedChild(Arc::new(ElementId::Name("q".into())), part.into());
            let near = |a: Pixels, b: Pixels| (a - b).abs() <= gpui_kit::px(0.5);
            assert!(near(window.find(id("place")).bounds().size.width, rem * PLACE_W), "the place column at its full width");
            assert!(near(window.find(id("runs")).bounds().size.width, rem * RUNS_W), "the strip column at its full width");
            assert!(near(window.find(id("meta")).bounds().size.width, rem * META_W), "the facts column at its full width");
            assert!(window.try_find(id("ended")).is_none(), "no ending line");
        });
    }

    fn endings_at(cx: &mut TestAppContext, width: f32) {
        use gpui_kit::ElementId;
        use std::sync::Arc;
        let all =[TxnEnding::Committed, TxnEnding::RolledBackByYou, TxnEnding::RolledBack, TxnEnding::Unknown];
        let window = harness::mount_sized(cx, width, 600., move |_, _| {
            v_flex()
                .w_full()
                .children(all.iter().enumerate().map(|(i, e)| {
                    let q = QueryRow::new(SharedString::from(format!("q{i}")), "update orders set status = 'shipped' where id < 42")
                        .columns(true)
                        .meta(vec!["41 updated".into()])
                        .time(Some("15:42".into()));
                    ActivityRunRow::new(i, q).ended(*e)
                }))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            for (i, e) in all.iter().enumerate() {
                let id = |part: &str| ElementId::NamedChild(Arc::new(ElementId::Name(format!("q{i}").into())), part.into());
                assert!(words.iter().any(|l| l == e.after()), "{:?}: its words, whole: {words:?}", e);
                let (ended, meta) = (window.find(id("ended")), window.find(id("meta")));
                let (b, m) = (ended.bounds(), meta.bounds());
                assert!(ended.visible() && meta.visible(), "{e:?} at {width} px: the outcome column and the ending are in sight");
                assert!(b.left() >= gpui_kit::px(0.) && b.right() <= gpui_kit::px(width), "{e:?} at {width} px: inside the window, {b:?}");
                assert!((b.right() - m.right()).abs() <= gpui_kit::px(1.), "{e:?} at {width} px: right-aligned with the outcome column");
                assert!(b.top() >= m.bottom() - gpui_kit::px(1.), "{e:?} at {width} px: on its own line under the facts");
            }
        });
    }

    /// A COMMIT in flight when the session ended: neither ending, in its
    /// own words and Warning's look; not loud (nothing is known lost), and
    /// never the rollback's icon or word.
    #[test]
    fn an_unknown_ending_claims_neither() {
        let e = TxnEnding::Unknown;
        assert_eq!((e.word(), e.after(), e.tone(), e.icon()), ("Outcome unknown", "outcome unknown", Tone::Warning, AppIcon::Warning));
        let row = ActivityRunRow::transaction(0, e, "Outcome unknown");
        assert!(!row.is_loud(), "unknown is not lost: no Danger tint");
        assert_eq!(row.not_sent_word(), None, "the COMMIT was sent: never Not sent");
        for other in [TxnEnding::Committed, TxnEnding::RolledBackByYou, TxnEnding::RolledBack] {
            assert_ne!(e.word(), other.word());
            assert_ne!(e.after(), other.after());
        }
    }

    #[gpui_kit::test]
    fn a_transaction_row_says_when_and_offers_its_action(cx: &mut TestAppContext) {
        let clicked = Rc::new(Cell::new(0));
        let c = clicked.clone();
        let window = harness::mount_sized(cx, 900., 600., move |_, _| {
            let c = c.clone();
            ActivityRunRow::transaction(5, TxnEnding::RolledBack, "The server rolled back the transaction")
                .sentence("It was idle for 10 minutes; its 3 writes are undone.")
                .action("activity-txn-rerun", AppIcon::Refresh, "Run them again", move |_, _, _| c.set(c.get() + 1))
                .time("15:42")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            for w in ["The server rolled back the transaction", "Rolled back", "15:42", "It was idle for 10 minutes; its 3 writes are undone."] {
                assert!(words.iter().any(|l| l == w), "{w} in {words:?}");
            }
            let (outcome, time) = (window.find("activity-outcome-5").bounds(), window.find("activity-time-5").bounds());
            assert!(time.left() >= outcome.right(), "the time sits in the time column, after the outcome");
            assert!(window.find("activity-txn-rerun").visible());
        });
        harness::act(cx, window, |window, cx| window.click("activity-txn-rerun", cx));
        assert_eq!(clicked.get(), 1);
    }

    #[test]
    #[should_panic(expected = "ActivityRunRow::server on the wrong kind of row")]
    fn the_servers_words_on_a_transaction_row_are_a_loud_mistake() {
        let _ = ActivityRunRow::transaction(0, TxnEnding::RolledBack, "Rolled back").server(vec!["ROLLBACK".into()]);
    }

    #[test]
    #[should_panic(expected = "ActivityRunRow::time on the wrong kind of row")]
    fn a_time_on_a_not_sent_row_is_a_loud_mistake() {
        let _ = ActivityRunRow::not_sent(0, NoteTone::Error, "Couldn't connect").time("15:42");
    }

    #[test]
    #[should_panic(expected = "ActivityRunRow::ended on the wrong kind of row")]
    fn an_ending_on_a_transaction_row_is_a_loud_mistake() {
        let _ = ActivityRunRow::transaction(0, TxnEnding::Committed, "Committed").ended(TxnEnding::RolledBack);
    }

    /// Jnana's note on a run sits under the server's lines, in its own
    /// element (sans), never among them.
    #[gpui_kit::test]
    fn a_note_follows_the_servers_words_and_is_not_one_of_them(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            ActivityRunRow::new(1, QueryRow::new("q", "select 1"))
                .server(vec!["SELECT 1".into()])
                .note(NoteTone::Info, "Ran as: select 1 limit 500")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (server, note) = (window.find("activity-notice-1-0").bounds(), window.find("activity-note-1-0").bounds());
            assert!(note.top() >= server.bottom(), "the note is under the server's lines");
            assert!(window.try_find("activity-notice-1-1").is_none(), "and not one of them");
        });
    }
}
