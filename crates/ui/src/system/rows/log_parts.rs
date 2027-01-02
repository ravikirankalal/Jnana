//! The parts a logged statement's block is drawn from, shared by the
//! Terminal tab's blocks and a tab's Activity ([`super::LogBlock`]): the
//! block's frame, its head line and second line, the statement, the grid's
//! box, the result's last line (its "Show all" or "Show less", its row count
//! and Grid | Raw), the client's output surface, the quiet status lines, with
//! the type they share (SQL's size among it) and the rule for how many rows a
//! result shows. Everything is on rows of [`UNIT_ROW`].
//!
//! The screen says every id, so its accessibility tree is its own.
//!
//! Not here: what a block says (the screen's), when a long statement folds
//! and what stays in sight (`statement_fold`), the transaction line down the
//! left edge and the client's line formatting (`crates/terminal`), and the
//! grid itself (the query crate's, given as content).

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::{InteractiveElementExt as _, TestSupportExt as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, StyledText, Window, div, prelude::FluentBuilder as _, px, rems,
};

use crate::system::{Caption, MarkKind, SegmentedChoice, Sight, StateMark, StatementFold, Tone, tabular_figures};
use crate::{Accent, AppIcon, AppPrefs};

/// The faces of a block's head and result (both bundled): Inter for the name
/// and reason, JetBrains Mono for the times and the result.
pub const UI_FACE: &str = "Inter";
pub const MONO_FACE: &str = "JetBrains Mono";

// Type and spacing (canvas Tokens board), in the root rem.
pub const META_SIZE: f32 = 0.8;
pub const META_LEADING: f32 = 1.2;
pub const PROSE_SIZE: f32 = 0.8667;
pub const PROSE_LEADING: f32 = 1.3333;
const NAME_SIZE: f32 = 0.875;
const REASON_SIZE: f32 = 0.8125;
const TIME_SIZE: f32 = 0.6875;
/// Result rows: JetBrains Mono at 12.5 on the code font's 13, leading 20.
pub const RESULT_SCALE: f32 = 12.5 / 13.;
const RESULT_LEADING: f32 = 20. / 13.;
/// The row a block is laid on (22 px at the 15 px rem), the height of a
/// statement's line and of a compact result row (board `statement-unit`).
pub const UNIT_ROW: f32 = 22. / 15.;
/// The space above and below a block, up to its hairlines.
pub const UNIT_EDGE: f32 = 0.4;
/// What a result with columns and no rows says under its grid's header.
pub const NO_RESULTS: &str = "No results found";
/// The mark before a statement's first line.
const PROMPT: &str = "❯";
/// The rows the line that failed takes at most in a folded statement.
const FAILED_ROWS: usize = 3;

/// The result's size and line height (they scale with each other).
pub fn result_type(theme: &Theme) -> (Pixels, Pixels) {
    let size = theme.mono_font_size * RESULT_SCALE;
    (size, size * RESULT_LEADING)
}

/// SQL's size and line height, everywhere it shows: the user's editor size
/// (12.5 px unless changed) on a 22 px line, which grows with a larger size.
pub fn sql_type(cx: &App) -> (Pixels, Pixels) {
    let size = px(cx.try_global::<AppPrefs>().map_or(jnana_db::EDITOR_FONT_SIZE, |p| p.prefs().editor_font_size));
    (size, px(22.).max(size * 1.6))
}

/// Inter 12/18.
pub fn meta_type<E: Styled>(e: E, theme: &Theme) -> E {
    e.font_family(theme.font_family.clone()).text_size(rems(META_SIZE)).line_height(rems(META_LEADING))
}

/// Inter 13/20.
pub fn prose_type<E: Styled>(e: E, theme: &Theme) -> E {
    e.font_family(theme.font_family.clone()).text_size(rems(PROSE_SIZE)).line_height(rems(PROSE_LEADING))
}

/// The editor's line-number grey: the ❯ and the rules.
pub fn rule_color(theme: &Theme) -> Hsla {
    theme.highlight_theme.style.editor_line_number.unwrap_or(theme.muted_foreground)
}

/// How many rows of a result a block shows: the first `limit`, then behind
/// "Show all" every row, the grid drawing at most `cap` of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowReveal {
    pub limit: usize,
    pub cap: usize,
}

impl RowReveal {
    /// The rows drawn, opened out or not.
    pub fn drawn(&self, expanded: bool) -> usize {
        if expanded { self.cap } else { self.limit }
    }

    /// Rows behind the "Show all" line: `None` when there is no line.
    pub fn hidden(&self, total: usize, expanded: bool) -> Option<usize> {
        (total > self.limit && !expanded).then(|| total - self.limit)
    }

    /// What folds an opened result back says (its text, then its accessible
    /// label).
    pub fn show_less_words(&self) -> (String, String) {
        ("Show less".into(), format!("Show less: the first {} rows", self.limit))
    }

    /// Rows an opened grid leaves undrawn.
    pub fn cut(&self, total: usize, expanded: bool) -> Option<usize> {
        (total > self.cap && expanded).then(|| total - self.cap)
    }

    /// What the "Show all" line says (its text, then its accessible label).
    /// A grid draws at most `cap` rows, so a grid of more says exactly that
    /// and names where the rest is (`rest`); printed text says "all".
    pub fn show_all_words(&self, total: usize, hidden: usize, grid: bool, rest: &str) -> (String, String) {
        let cap = self.cap;
        if grid && total > cap {
            let more = cap - self.limit;
            let left = total - cap;
            (format!("Show {cap} of {total} rows"), format!("Show {cap} of {total} rows ({more} more); the other {left} are not shown here, {rest}"))
        } else {
            (format!("Show all {total} rows"), format!("Show all {total} rows ({hidden} more)"))
        }
    }
}

/// The who column's mark, heard as `said`.
#[derive(IntoElement)]
pub struct WhoMark {
    id: ElementId,
    said: SharedString,
    mark: AnyElement,
}

impl WhoMark {
    pub fn new(id: impl Into<ElementId>, said: impl Into<SharedString>, mark: impl IntoElement) -> Self {
        Self { id: id.into(), said: said.into(), mark: mark.into_any_element() }
    }
}

impl RenderOnce for WhoMark {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().id(self.id).test_support().role(Role::Image).aria_label(self.said).flex_none().child(self.mark)
    }
}

/// A time at the head's right: when it finished, or the time taken.
#[derive(IntoElement)]
pub struct BlockTime {
    id: ElementId,
    shown: SharedString,
    said: SharedString,
    tip: Option<SharedString>,
    taken: bool,
}

impl BlockTime {
    /// When it finished ("14:30:21").
    pub fn finished(id: impl Into<ElementId>, at: impl Into<SharedString>) -> Self {
        let at = at.into();
        Self { id: id.into(), said: format!("finished at {at}").into(), shown: at, tip: None, taken: false }
    }

    /// How long it took (or the ticking clock), steel blue.
    pub fn taken(id: impl Into<ElementId>, shown: impl Into<SharedString>) -> Self {
        let shown = shown.into();
        Self { id: id.into(), said: format!("took {shown}").into(), shown, tip: None, taken: true }
    }

    /// Heard as this.
    pub fn said(mut self, said: impl Into<SharedString>) -> Self {
        self.said = said.into();
        self
    }

    /// Its hover words.
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }
}

impl RenderOnce for BlockTime {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = if self.taken { Accent::RunTime.color(cx) } else { cx.theme().muted_foreground };
        let d = div()
            .id(self.id)
            .test_support()
            .role(Role::Label)
            .aria_label(self.said)
            .flex_none()
            .font_family(MONO_FACE)
            .text_size(rems(TIME_SIZE))
            .font_features(tabular_figures())
            .text_color(color)
            .child(self.shown);
        match self.tip {
            Some(tip) => d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)).into_any_element(),
            None => d.into_any_element(),
        }
    }
}

/// How a block ended: the icon alone, its word on hover and said aloud.
#[derive(IntoElement)]
pub struct BlockOutcome {
    state: Option<(ElementId, MarkKind, SharedString, SharedString)>,
}

impl BlockOutcome {
    pub fn new(id: impl Into<ElementId>, kind: MarkKind, tip: impl Into<SharedString>, said: impl Into<SharedString>) -> Self {
        Self { state: Some((id.into(), kind, tip.into(), said.into())) }
    }

    /// Nothing to say yet: a filler keeps the head's last item an icon.
    pub fn none() -> Self {
        Self { state: None }
    }
}

impl RenderOnce for BlockOutcome {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match self.state {
            Some((id, kind, tip, said)) => div()
                .id(id)
                .test_support()
                .role(Role::Image)
                .aria_label(said)
                .flex_none()
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(StateMark::new(kind).tight())
                .into_any_element(),
            None => StateMark::new(MarkKind::Filler).tight().into_any_element(),
        }
    }
}

/// A block's head: the who mark, the name and reason, the times and the
/// outcome packed right; under it the second line, when there is one.
#[derive(IntoElement)]
pub struct BlockHead {
    id: ElementId,
    who: Option<AnyElement>,
    name: Option<(ElementId, SharedString)>,
    reason: Option<(Option<ElementId>, SharedString)>,
    middle: Option<AnyElement>,
    extra: Vec<AnyElement>,
    times: Vec<AnyElement>,
    outcome: Option<AnyElement>,
    second: Vec<AnyElement>,
}

impl BlockHead {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), who: None, name: None, reason: None, middle: None, extra: Vec::new(), times: Vec::new(), outcome: None, second: Vec::new() }
    }

    pub fn who(mut self, mark: impl IntoElement) -> Self {
        self.who = Some(mark.into_any_element());
        self
    }

    /// The query's name, in semibold.
    pub fn name(mut self, id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        self.name = Some((id.into(), name.into()));
        self
    }

    /// Why it ran; it gives way before the name.
    pub fn reason(mut self, id: Option<ElementId>, reason: impl Into<SharedString>) -> Self {
        self.reason = Some((id, reason.into()));
        self
    }

    /// What stands where the name and reason do (a rename field).
    pub fn editing(mut self, field: impl IntoElement) -> Self {
        self.middle = Some(field.into_any_element());
        self
    }

    /// A command beside the times.
    pub fn command(mut self, command: impl IntoElement) -> Self {
        self.extra.push(command.into_any_element());
        self
    }

    /// A time at the right ([`BlockTime`]).
    pub fn time(mut self, time: impl IntoElement) -> Self {
        self.times.push(time.into_any_element());
        self
    }

    /// The outcome icon ([`BlockOutcome`]).
    pub fn outcome(mut self, outcome: BlockOutcome) -> Self {
        self.outcome = Some(outcome.into_any_element());
        self
    }

    /// An item of the second line.
    pub fn second(mut self, item: impl IntoElement) -> Self {
        self.second.push(item.into_any_element());
        self
    }
}

impl RenderOnce for BlockHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (name, reason) = (self.name, self.reason);
        let middle = match self.middle {
            Some(field) => field,
            None => {
                let name = name.map(|(id, t)| {
                    div()
                        .id(id)
                        .test_support()
                        .role(Role::Label)
                        .aria_label(t.clone())
                        .flex_none()
                        .max_w_full()
                        .truncate()
                        .text_color(theme.foreground)
                        .font_family(UI_FACE)
                        .text_size(rems(NAME_SIZE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t)
                });
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(rems(0.8))
                    .whitespace_nowrap()
                    .children(name)
                    .children(reason.map(|(id, r)| {
                        let d = div().min_w_0().truncate().font_family(UI_FACE).text_size(rems(REASON_SIZE)).text_color(theme.muted_foreground);
                        match id {
                            Some(id) => d.id(id).test_support().role(Role::Label).aria_label(r.clone()).child(r).into_any_element(),
                            None => d.child(r).into_any_element(),
                        }
                    }))
                    .into_any_element()
            }
        };
        let first = prose_type(h_flex(), theme)
            .id(self.id)
            .test_support()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .h(rems(UNIT_ROW))
            .line_height(rems(UNIT_ROW))
            // The icon line: the who mark, the statement's ❯ and the result's
            // left edge stand on it. The column is kept without a mark, so
            // the name always starts on the text line.
            .child(div().flex_none().min_w(rems(1.)).flex().justify_center().children(self.who))
            .child(middle)
            .children(self.extra)
            .children(self.times)
            .children(self.outcome);
        let second = (!self.second.is_empty()).then(|| {
            meta_type(h_flex(), theme)
                .w_full()
                .min_w_0()
                .items_center()
                .gap(rems(0.8))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(theme.muted_foreground)
                // Starts on the text line: the 1 rem column and its gap.
                .pl(rems(1.25))
                .h(rems(UNIT_ROW))
                .children(self.second)
        });
        v_flex().w_full().min_w_0().child(first).children(second)
    }
}

/// A word of the second line: what was decided, or news of the statement.
#[derive(IntoElement)]
pub struct StatusWord {
    id: ElementId,
    words: SharedString,
    tone: Tone,
}

impl StatusWord {
    /// `tone`: `Danger` for a refusal, else muted.
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>, tone: Tone) -> Self {
        Self { id: id.into(), words: words.into(), tone }
    }
}

impl RenderOnce for StatusWord {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let ink = if self.tone == Tone::Danger { theme.danger } else { theme.muted_foreground };
        div().id(self.id).test_support().role(Role::Label).aria_label(self.words.clone()).flex_none().text_color(ink).font_weight(FontWeight::MEDIUM).child(self.words)
    }
}

/// A quiet line in the meta face: how to stop a run, why one wasn't sent.
#[derive(IntoElement)]
pub struct BlockLine {
    id: ElementId,
    words: SharedString,
    indented: bool,
    labelled: bool,
}

impl BlockLine {
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Self {
        Self { id: id.into(), words: words.into(), indented: false, labelled: false }
    }

    /// Starts on the text line, and wraps.
    pub fn indented(mut self) -> Self {
        self.indented = true;
        self
    }

    /// A label of its own, not only words with a name.
    pub fn labelled(mut self) -> Self {
        self.labelled = true;
        self
    }
}

impl RenderOnce for BlockLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let line = h_flex().id(self.id).test_support().aria_label(self.words.clone());
        let line = if self.labelled { line.role(Role::Label) } else { line };
        let line = meta_type(line, theme).when(self.indented, |d| d.w_full().pl(rems(1.25))).text_color(theme.muted_foreground);
        // On rows of the block's: one, or more when it wraps.
        let line = line.min_h(rems(UNIT_ROW)).line_height(rems(UNIT_ROW));
        if self.indented { line.child(div().min_w_0().whitespace_normal().child(self.words)) } else { line.child(self.words) }
    }
}

/// One line of a statement.
pub enum StatementRow {
    /// As typed, in its syntax colours.
    Typed { text: String, highlights: Vec<(Range<usize>, HighlightStyle)> },
    /// Denied, never sent: muted and struck through.
    Struck(String),
    /// Not typed by anyone: faded.
    Faded(String),
    /// A faded comment of Jnana's after the statement.
    Comment { id: ElementId, said: Option<SharedString>, text: SharedString },
}

/// A statement behind a faint `❯`.
#[derive(IntoElement)]
pub struct StatementLines {
    label: Option<(ElementId, SharedString)>,
    rows: Vec<StatementRow>,
    /// How a long one folds, whether it is open, and the line that changes it.
    fold: Option<(StatementFold, bool, ShowAllLine)>,
    sight: Option<Sight>,
}

impl StatementLines {
    pub fn new(rows: Vec<StatementRow>) -> Self {
        Self { label: None, rows, fold: None, sight: None }
    }

    /// A very long statement shown whole: the runs out of sight only hold
    /// their place. The screen gives an empty row for each line
    /// [`Sight::skips`].
    pub fn in_sight(mut self, sight: Sight) -> Self {
        self.sight = Some(sight);
        self
    }

    /// A long statement behind its first lines. `line` opens it
    /// ([`StatementFold::show_all_words`]) and stands right under them, on the
    /// text line: it is the statement's, where a result's own stands at the
    /// block's left edge. Rows past the statement's own lines (a joined
    /// COMMIT, a comment of Jnana's) stay in sight after it, and so does the
    /// line that failed, with its number.
    pub fn folded(mut self, fold: StatementFold, line: ShowAllLine) -> Self {
        self.fold = Some((fold, false, line));
        self
    }

    /// The same statement opened: every line, then `line`, which folds it
    /// back ([`StatementFold::show_less_words`]).
    pub fn opened(mut self, fold: StatementFold, line: ShowAllLine) -> Self {
        self.fold = Some((fold, true, line));
        self
    }

    /// The statement read as one label.
    pub fn labelled(mut self, id: impl Into<ElementId>, said: impl Into<SharedString>) -> Self {
        self.label = Some((id.into(), said.into()));
        self
    }
}

impl RenderOnce for StatementLines {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, height) = sql_type(cx);
        let theme = cx.theme();
        let rule = rule_color(theme);
        // The ❯ is centred in the same 1 rem column as the head's who mark;
        // further lines keep an empty box, so every line's text starts on
        // the text line.
        let lead = move |li: usize| div().flex_none().w(rems(1.)).flex().justify_center().whitespace_nowrap().text_color(rule).child(if li == 0 { PROMPT } else { "" });
        // `most`: the drawn rows a wrapped line may take, cut with "…" past it.
        let draw = |li: usize, row: StatementRow, most: Option<usize>| {
            // Each line wraps at the body's edge, hanging under its own text
            // after its lead.
            let line = |ink: Hsla| h_flex().w_full().items_start().gap_1().text_color(ink);
            let short = || h_flex().h(height).gap_1().whitespace_nowrap().text_color(rule);
            let body = || div().flex_1().min_w_0().whitespace_normal().when_some(most, |d, most| d.line_clamp(most).text_ellipsis());
            match row {
                StatementRow::Typed { text, highlights } => {
                    line(theme.foreground).child(lead(li)).child(body().child(StyledText::new(text).with_highlights(highlights))).into_any_element()
                }
                StatementRow::Struck(text) => line(theme.muted_foreground).child(lead(li)).child(body().line_through().child(text)).into_any_element(),
                StatementRow::Faded(text) => short().child(lead(li)).child(text).into_any_element(),
                StatementRow::Comment { id, said, text } => {
                    let d = short().id(id).test_support().child(lead(li)).child(text);
                    match said {
                        Some(said) => d.aria_label(said).into_any_element(),
                        None => d.into_any_element(),
                    }
                }
            }
        };
        let (fold, toggle) = match self.fold {
            Some((fold, open, line)) => (Some((fold, open)), Some(line)),
            None => (None, None),
        };
        // The fold's line, in the interface's face on the text line.
        let mut toggle = toggle.map(|line| h_flex().pl(rems(1.25)).font_family(theme.font_family.clone()).child(line).into_any_element());
        let mut rows = Vec::new();
        let sight = self.sight;
        // The run being gathered, and a whole line of the statement: into its
        // run when it is in one.
        let mut run = Vec::new();
        let whole = |li: usize, row: StatementRow, run: &mut Vec<AnyElement>, rows: &mut Vec<AnyElement>| {
            let Some((sight, (ix, ends))) = sight.as_ref().and_then(|s| Some((s, s.run_of(li)?))) else {
                rows.push(draw(li, row, None));
                return;
            };
            if !sight.skips(li) {
                run.push(draw(li, row, None));
            }
            if ends {
                rows.push(sight.place(ix, std::mem::take(run)));
            }
        };
        for (li, row) in self.rows.into_iter().enumerate() {
            let Some((fold, open)) = fold else {
                whole(li, row, &mut run, &mut rows);
                continue;
            };
            if li == fold.lines() {
                rows.extend(toggle.take());
            }
            if open || li >= fold.lines() {
                whole(li, row, &mut run, &mut rows);
            } else if li < fold.shown() {
                rows.push(draw(li, row, fold.last_shown_rows().filter(|_| li + 1 == fold.shown())));
            } else if fold.failed() == Some(li) {
                // Where it is, then the line itself.
                let number = format!("line {}", li + 1);
                rows.push(
                    h_flex()
                        .h(height)
                        .gap_1()
                        .whitespace_nowrap()
                        .child(div().flex_none().w(rems(1.)).flex().justify_center().text_color(rule).child("⋯"))
                        .child(div().id("failed-line").test_support().role(Role::Label).aria_label(number.clone()).text_color(theme.danger).child(number))
                        .into_any_element(),
                );
                rows.push(draw(li, row, Some(FAILED_ROWS)));
            }
        }
        // With nothing after the statement's own lines.
        rows.extend(toggle.take());
        let lines = v_flex().flex_none().text_size(size).line_height(height).children(rows).w_full();
        let outer = div().w_full().font_family(theme.mono_font_family.clone()).child(lines);
        match self.label {
            Some((id, said)) => outer.id(id).test_support().role(Role::Label).aria_label(said).into_any_element(),
            None => outer.into_any_element(),
        }
    }
}

type OnView = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The last line of a result with rows, one [`UNIT_ROW`]: at its left the
/// "Show all" or "Show less" line when there is one, at its right end the row
/// count and Grid | Raw. Narrow, the count gives way, never the switch.
#[derive(IntoElement)]
pub struct ResultBar {
    id: ElementId,
    count_id: Option<ElementId>,
    switch_id: SharedString,
    count: SharedString,
    raw: bool,
    on_view: OnView,
    left: Option<AnyElement>,
    quiet: bool,
}

type OnPress = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

impl ResultBar {
    /// `count` as said ("8 rows"); `on_view` is given 0 for Grid, 1 for Raw.
    pub fn new(id: impl Into<ElementId>, switch_id: impl Into<SharedString>, count: impl Into<SharedString>, raw: bool, on_view: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), count_id: None, switch_id: switch_id.into(), count: count.into(), raw, on_view: Rc::new(on_view), left: None, quiet: false }
    }

    /// The line at the left that opens or folds the result ([`ShowAllLine`]).
    pub fn left(mut self, line: impl IntoElement) -> Self {
        self.left = Some(line.into_any_element());
        self
    }

    /// The count is said elsewhere (no rows: "No results found"), so it is
    /// not shown a second time.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// The count as its own label.
    pub fn count_id(mut self, id: impl Into<ElementId>) -> Self {
        self.count_id = Some(id.into());
        self
    }
}

impl RenderOnce for ResultBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (count, raw, on_view) = (self.count, self.raw, self.on_view);
        let text = div().flex_1().min_w_0().truncate().text_right().text_xs().text_color(theme.muted_foreground);
        let shown = match self.count_id {
            _ if self.quiet => text.into_any_element(),
            Some(id) => text.id(id).test_support().role(Role::Label).aria_label(count.clone()).child(count.clone()).into_any_element(),
            None => text.child(count.clone()).into_any_element(),
        };
        let switch = SegmentedChoice::new(self.switch_id.clone(), if raw { 1 } else { 0 }, move |ix, window, cx| on_view(ix, window, cx)).option("Grid").option("Raw").in_row();
        h_flex()
            .id(self.id)
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Result bar: {count}, shown as {}", if raw { "Raw" } else { "Grid" }))
            .w_full()
            .h(rems(UNIT_ROW))
            .gap_3()
            .items_center()
            .children(self.left)
            .child(shown)
            .child(div().flex_none().child(switch))
    }
}

/// A result's grid across the block, as tall as the rows it shows.
#[derive(IntoElement)]
pub struct GridBox {
    id: ElementId,
    said: SharedString,
    height: Pixels,
    grid: AnyElement,
}

impl GridBox {
    pub fn new(id: impl Into<ElementId>, said: impl Into<SharedString>, height: Pixels, grid: impl IntoElement) -> Self {
        Self { id: id.into(), said: said.into(), height, grid: grid.into_any_element() }
    }
}

impl RenderOnce for GridBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().id(self.id).test_support().role(Role::Label).aria_label(self.said).relative().ml(rems(-1.)).mr(rems(-1.)).h(self.height).overflow_hidden().child(self.grid)
    }
}

/// The line under a grid with columns and no rows.
#[derive(IntoElement)]
pub struct NoRows {
    id: SharedString,
}

impl NoRows {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into() }
    }
}

impl RenderOnce for NoRows {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        h_flex().ml(rems(-1.)).mr(rems(-1.)).h(rems(UNIT_ROW)).items_center().justify_center().child(Caption::new(self.id, NO_RESULTS))
    }
}

/// The line of a result that opens and folds, one [`UNIT_ROW`]: a button that
/// shows every row, or goes back to the first ones. It stands at the left of
/// the result's last line ([`ResultBar`]), or alone under printed rows.
#[derive(IntoElement)]
pub struct ShowAllLine {
    id: ElementId,
    text: SharedString,
    said: SharedString,
    folds: bool,
    focus: Option<FocusHandle>,
    on_click: OnPress,
}

impl ShowAllLine {
    /// `words`: [`RowReveal::show_all_words`].
    pub fn new(id: impl Into<ElementId>, words: (String, String), on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), text: words.0.into(), said: words.1.into(), folds: false, focus: None, on_click: Rc::new(on_click) }
    }

    /// The same line under an opened result: it folds it back.
    /// `words`: [`RowReveal::show_less_words`], or the screen's for text.
    pub fn less(id: impl Into<ElementId>, words: (String, String), on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { folds: true, ..Self::new(id, words, on_click) }
    }

    /// Makes the line a tab stop on `focus`, which the screen can give it;
    /// Enter and Space then press it.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

impl RenderOnce for ShowAllLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let on_click = self.on_click;
        h_flex()
            .id(self.id)
            .test_support()
            .role(Role::Button)
            .aria_label(self.said)
            .aria_expanded(self.folds)
            .flex_none()
            .h(rems(UNIT_ROW))
            .items_center()
            .gap_1p5()
            .cursor_pointer()
            .text_xs()
            .text_color(theme.muted_foreground)
            .hover(|s| s.text_color(theme.foreground))
            .child(Icon::new(if self.folds { AppIcon::Up } else { AppIcon::Expanded }).small())
            .child(self.text)
            .when_some(self.focus, |d, focus| {
                d.track_focus(&focus.tab_stop(true)).focus_visible(|s| s.text_color(theme.foreground).bg(theme.accent))
            })
            .on_click(move |e, window, cx| on_click(e, window, cx))
    }
}

/// The line under an opened result the grid cannot draw whole.
#[derive(IntoElement)]
pub struct CappedLine {
    id: ElementId,
    words: SharedString,
}

impl CappedLine {
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Self {
        Self { id: id.into(), words: words.into() }
    }
}

impl RenderOnce for CappedLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .id(self.id)
            .test_support()
            .role(Role::Label)
            .aria_label(self.words.clone())
            .min_h(rems(UNIT_ROW))
            .line_height(rems(UNIT_ROW))
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(self.words)
    }
}

type OnScroll = Box<dyn Fn(&gpui_kit::ScrollEvent, &mut Window, &mut App)>;

/// The client's output under a statement: plain text, or a tinted surface
/// for an error or a refusal (dashed for a cancelled run). Wide output
/// scrolls sideways on its own, with the scrollbar and a fade at the edge.
#[derive(IntoElement)]
pub struct OutputSurface {
    content_id: ElementId,
    scroll_id: ElementId,
    bar_id: ElementId,
    group: SharedString,
    scroll: ScrollHandle,
    lines: Vec<AnyElement>,
    more: Option<AnyElement>,
    copy: Option<AnyElement>,
    tone: Option<Tone>,
    dashed: bool,
    wide: bool,
    prose: bool,
    on_scroll: Option<OnScroll>,
}

impl OutputSurface {
    /// Three ids: the content's, its scroller's and the scrollbar's.
    pub fn new(content_id: impl Into<ElementId>, scroll_id: impl Into<ElementId>, bar_id: impl Into<ElementId>, group: impl Into<SharedString>, scroll: &ScrollHandle) -> Self {
        Self {
            content_id: content_id.into(),
            scroll_id: scroll_id.into(),
            bar_id: bar_id.into(),
            group: group.into(),
            scroll: scroll.clone(),
            lines: Vec::new(),
            more: None,
            copy: None,
            tone: None,
            dashed: false,
            wide: false,
            prose: false,
            on_scroll: None,
        }
    }

    /// The printed lines, or what stands in their place.
    pub fn lines(mut self, lines: impl IntoIterator<Item = AnyElement>) -> Self {
        self.lines.extend(lines);
        self
    }

    /// What follows the lines ("Show more").
    pub fn more(mut self, more: Option<AnyElement>) -> Self {
        self.more = more;
        self
    }

    /// The command over the surface's corner (Copy).
    pub fn copy(mut self, copy: Option<AnyElement>) -> Self {
        self.copy = copy;
        self
    }

    /// The server's error (`Danger`) or a refusal (`Warning`).
    pub fn said_as(mut self, tone: Option<Tone>) -> Self {
        self.tone = tone;
        self
    }

    /// A cancelled run.
    pub fn cancelled(mut self, cancelled: bool) -> Self {
        self.dashed = cancelled;
        self
    }

    /// Wider than the block: the scrollbar stays in sight, the edge fades.
    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    /// Sentences, which wrap at the surface's edge.
    pub fn prose(mut self, prose: bool) -> Self {
        self.prose = prose;
        self
    }

    /// One axis per gesture over a wide result.
    pub fn on_scroll(mut self, on_scroll: impl Fn(&gpui_kit::ScrollEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_scroll = Some(Box::new(on_scroll));
        self
    }
}

impl RenderOnce for OutputSurface {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (result_size, result_h) = result_type(theme);
        let (tone, dashed, prose) = (self.tone, self.dashed, self.prose);
        let wide = self.wide && !prose;
        let (bg, line) = match tone {
            Some(t) => (t.faint(cx), t.line(cx)),
            None => (theme.title_bar, theme.border),
        };
        // A plain result is text with no background, border, radius or
        // margin: only a surface that says what happened is kept.
        let plain = tone.is_none() && !dashed;
        let bg = if plain { theme.background } else { bg };
        let content = v_flex()
            .id(self.content_id)
            .map(|d| if prose { d.flex_1().min_w_0().w_full() } else { d.flex_none().w_auto().min_w_full() })
            .items_start()
            // The result's text starts on the text line: the 1 rem column and
            // its gap, less the surface's 1 px border.
            // One printed line is one row of the block's.
            .when(plain, |d| d.pl(rems(1.25)).py(rems(0.0933)))
            .when(!plain, |d| d.pl(rems(1.1833)).pr_3().py(rems(0.025)))
            // A wide result's scrollbar gets its own lane, never over text.
            .when(wide, |d| d.pb(rems(1.2)))
            .font_family(MONO_FACE)
            .text_size(result_size)
            .line_height(result_h)
            .children(self.lines)
            .children(self.more);
        let x = self.scroll;
        let on_scroll = self.on_scroll;
        let bar_id = self.bar_id;
        div()
            .group(self.group)
            .relative()
            .flex()
            .flex_row()
            .w_full()
            .when(!plain, |d| d.rounded(rems(0.4)).border_1().border_color(line).when(dashed, |d| d.border_dashed()).bg(bg))
            .overflow_hidden()
            .children(self.copy)
            .child(div().id(self.scroll_id).size_full().flex().flex_row().track_scroll(&x).overflow_x_scroll().lock_scroll_axis().child(content).test_support())
            .when_some(on_scroll.filter(|_| wide), |d, f| d.on_scroll(move |e, window, cx| f(e, window, cx)))
            .when(wide, |d| d.child(div().absolute().inset_0().child(Scrollbar::horizontal(&x).id(bar_id).mode(ScrollbarMode::Always).viewport_from_layout())))
            .when(wide, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(rems(3.))
                        .bg(gpui_kit::linear_gradient(90., gpui_kit::linear_color_stop(bg.opacity(0.), 0.), gpui_kit::linear_color_stop(bg, 1.))),
                )
            })
    }
}

type BlockMenu = Box<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// One block: a hairline above, the head over its content, the fill when
/// chosen.
#[derive(IntoElement)]
pub struct BlockFrame {
    id: ElementId,
    first: bool,
    selected: bool,
    on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    menu: Option<BlockMenu>,
    under: Vec<AnyElement>,
    head: Option<AnyElement>,
    content: Vec<AnyElement>,
    faded: bool,
    after: Vec<AnyElement>,
}

impl BlockFrame {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), first: false, selected: false, on_click: None, menu: None, under: Vec::new(), head: None, content: Vec::new(), faded: false, after: Vec::new() }
    }

    /// The first under a bar: that bar's own line is above it, so its
    /// hairline isn't drawn (its room stays, so nothing moves).
    pub fn first(mut self, first: bool) -> Self {
        self.first = first;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_select(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    /// The right-click menu.
    pub fn menu(mut self, menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Box::new(menu));
        self
    }

    /// What lies under or beside the block: a highlight, the transaction
    /// line.
    pub fn beside(mut self, element: impl IntoElement) -> Self {
        self.under.push(element.into_any_element());
        self
    }

    pub fn head(mut self, head: impl IntoElement) -> Self {
        self.head = Some(head.into_any_element());
        self
    }

    /// The statement and what came back.
    pub fn content(mut self, element: impl IntoElement) -> Self {
        self.content.push(element.into_any_element());
        self
    }

    /// The content greyed (rolled back); the head stays at full strength.
    pub fn faded(mut self, faded: bool) -> Self {
        self.faded = faded;
        self
    }

    /// What follows the content and is never greyed.
    pub fn after(mut self, element: impl IntoElement) -> Self {
        self.after.push(element.into_any_element());
        self
    }
}

impl RenderOnce for BlockFrame {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let shown = v_flex().when(self.faded, |d| d.opacity(0.6)).children(self.content);
        // Head, statement and result against each other: one unit.
        let body = v_flex().flex_1().min_w_0().children(self.head).child(shown).children(self.after);
        let frame = h_flex()
            .id(self.id)
            .test_support()
            .relative()
            .items_start()
            .gap_3()
            .px_4()
            .py(rems(UNIT_EDGE))
            .border_t_1()
            .border_color(if self.first { gpui_kit::transparent_black() } else { theme.border })
            .when(self.selected, |d| d.bg(theme.muted))
            .when_some(self.on_click, |d, f| d.on_click(move |e, window, cx| f(e, window, cx)))
            .children(self.under)
            .child(body);
        match self.menu {
            Some(menu) => frame.context_menu(move |m, window, cx| menu(m, window, cx)).into_any_element(),
            None => frame.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// The size SQL has with nothing chosen: 12.5 px on 22.
    #[gpui_kit::test]
    fn sql_is_twelve_and_a_half_on_a_row_of_22(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| assert_eq!(sql_type(cx), (px(12.5), px(22.))));
    }

    /// A statement follows the editor's size: its line stays 22 px until the
    /// text needs more.
    #[gpui_kit::test]
    fn a_statement_follows_the_editor_size(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 400., |_, _| {
            StatementLines::new(vec![StatementRow::Faded("SELECT 1;".into())]).labelled("sql", "SELECT 1;").into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(window.find("sql").bounds().size.height, px(22.)));
        cx.update(|cx| AppPrefs::update(cx, |p| p.editor_font_size = 20.));
        cx.update(|cx| assert_eq!(sql_type(cx), (px(20.), px(32.))));
        harness::look(cx, window, |window, _| assert_eq!(window.find("sql").bounds().size.height, px(32.)));
    }

    #[test]
    fn rows_are_held_behind_the_limit_and_the_cap() {
        let five = RowReveal { limit: 5, cap: 500 };
        assert_eq!(five.hidden(8, false), Some(3));
        assert_eq!(five.hidden(8, true), None);
        assert_eq!(five.cut(8, true), None);
        assert_eq!(five.cut(600, true), Some(100));
        assert_eq!(five.drawn(false), 5);
        assert_eq!(five.show_all_words(8, 3, true, "").1, "Show all 8 rows (3 more)");
        assert_eq!(five.show_all_words(600, 595, true, "Open it").0, "Show 500 of 600 rows");
    }

    /// A result's last line: the fold at its left, the count and Grid | Raw at
    /// its right end, on one row; each does its own thing. Without a fold the
    /// right part keeps its place, under Raw too.
    #[gpui_kit::test]
    fn a_results_last_line_keeps_its_right_end(cx: &mut TestAppContext) {
        use std::cell::Cell;
        let folded = Rc::new(Cell::new(0));
        for (fold, raw) in [(true, false), (false, false), (false, true)] {
            let seen = folded.clone();
            let window = harness::mount_sized(cx, 760., 400., move |_, _| {
                let seen = seen.clone();
                let bar = ResultBar::new("b-bar", "b-view", "128 rows", raw, |_, _, _| {}).count_id("b-count");
                let bar = match fold {
                    true => bar.left(ShowAllLine::less("b-less", RowReveal { limit: 10, cap: 500 }.show_less_words(), move |_, _, _| seen.set(seen.get() + 1))),
                    false => bar,
                };
                BlockFrame::new("b").content(bar).into_any_element()
            });
            harness::look(cx, window, move |window, _| {
                let (line, count, switch) = (window.find("b-bar").bounds(), window.find("b-count").bounds(), window.find("b-view-value").bounds());
                let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.);
                assert!(near(line.size.height, window.rem_size() * UNIT_ROW), "one row: {line:?}");
                assert!(near(switch.right(), line.right()), "{fold} {raw}: the switch ends the line: {switch:?} in {line:?}");
                assert!(count.right() <= switch.left() && near(count.center().y, switch.center().y), "the count beside it");
                if fold {
                    let less = window.find("b-less").bounds();
                    assert!(near(less.left(), line.left()) && less.right() < count.right(), "the fold at the left: {less:?}");
                }
            });
            harness::act(cx, window, move |window, cx| {
                window.render_frame(cx);
                if fold {
                    window.click("b-count", cx);
                    window.click("b-less", cx);
                }
            });
        }
        assert_eq!(folded.get(), 1, "the right part doesn't fold");
    }

    /// Each part is heard by the ids the screen gives it.
    #[gpui_kit::test]
    fn a_block_of_parts_says_what_happened(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 400., |_, _| {
            BlockFrame::new("b")
                .head(
                    BlockHead::new("b-head")
                        .who(WhoMark::new("b-who", "You", div()))
                        .name("b-name", "Orders")
                        .time(BlockTime::finished("b-at", "14:30:21"))
                        .time(BlockTime::taken("b-took", "4 ms"))
                        .outcome(BlockOutcome::new("b-state", MarkKind::Read, "Read", "Read"))
                        .second(StatusWord::new("b-decided", "Denied", Tone::Danger)),
                )
                .content(StatementLines::new(vec![StatementRow::Faded("COMMIT;".into())]).labelled("b-sql", "COMMIT;"))
                .content(BlockLine::new("b-line", "Still running").indented())
                .content(ResultBar::new("b-bar", "b-view", "8 rows", false, |_, _, _| {}).count_id("b-count"))
                .content(ShowAllLine::new("b-all", ("Show all 8 rows".into(), "Show all 8 rows (3 more)".into()), |_, _, _| {}))
                .content(CappedLine::new("b-capped", "Showing the first 500"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("b-who").label(), Some("You"));
            assert_eq!(window.find("b-at").label(), Some("finished at 14:30:21"));
            assert_eq!(window.find("b-took").label(), Some("took 4 ms"));
            assert_eq!(window.find("b-state").label(), Some("Read"));
            assert_eq!(window.find("b-decided").label(), Some("Denied"));
            assert_eq!(window.find("b-sql").label(), Some("COMMIT;"));
            assert_eq!(window.find("b-line").label(), Some("Still running"));
            assert_eq!(window.find("b-bar").label(), Some("Result bar: 8 rows, shown as Grid"));
            assert_eq!(window.find("b-count").label(), Some("8 rows"));
            assert_eq!(window.find("b-all").label(), Some("Show all 8 rows (3 more)"));
            assert_eq!(window.find("b-capped").label(), Some("Showing the first 500"));
        });
    }
}
