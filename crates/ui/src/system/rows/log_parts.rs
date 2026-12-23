//! The parts a logged statement's block is drawn from, shared by the
//! Terminal tab's blocks and a tab's Activity ([`super::LogBlock`]): the
//! block's frame, its head line and second line, the statement, the result
//! bar, the grid's box and its "Show all" line, the client's output surface,
//! the quiet status lines, with the type they share and the rule for how many
//! rows a result shows.
//!
//! The screen says every id, so its accessibility tree is its own.
//!
//! Not here: what a block says (the screen's), the transaction line down the
//! left edge and the client's line formatting (`crates/terminal`), and the
//! grid itself (the query crate's, given as content).

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::{InteractiveElementExt as _, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, StyledText, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{Caption, MarkKind, SegmentedChoice, StateMark, Tone, tabular_figures};
use crate::{Accent, AppIcon};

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
/// The query: one step above the code font (14 on 13), leading 22.
const QUERY_SCALE: f32 = 14. / 13.;
const QUERY_LEADING: f32 = 22. / 14.;
/// Result rows: JetBrains Mono at 12.5 on the code font's 13, leading 20.
pub const RESULT_SCALE: f32 = 12.5 / 13.;
const RESULT_LEADING: f32 = 20. / 13.;
/// The row a block drawn as one unit is laid on (22 px at the 15 px rem),
/// the height of a statement's line and of a compact result row. Board
/// `statement-unit`, not yet approved: only a part asked with `unit` uses it.
pub const UNIT_ROW: f32 = 22. / 15.;
/// The space above and below a unit, up to its hairlines.
const UNIT_EDGE: f32 = 0.4;
/// The space under a block's last line, down to the next block's hairline.
pub const BLOCK_BOTTOM: f32 = 0.75;
/// What a result with columns and no rows says under its grid's header.
pub const NO_RESULTS: &str = "No results found";
/// The mark before a statement's first line.
const PROMPT: &str = "❯";

/// The result's size and line height (they scale with each other).
pub fn result_type(theme: &Theme) -> (Pixels, Pixels) {
    let size = theme.mono_font_size * RESULT_SCALE;
    (size, size * RESULT_LEADING)
}

/// The query's size and line height.
pub fn query_type(theme: &Theme) -> (Pixels, Pixels) {
    let size = theme.mono_font_size * QUERY_SCALE;
    (size, size * QUERY_LEADING)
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
    unit: bool,
}

impl BlockHead {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), who: None, name: None, reason: None, middle: None, extra: Vec::new(), times: Vec::new(), outcome: None, second: Vec::new(), unit: false }
    }

    /// Its lines each one [`UNIT_ROW`] high, none apart.
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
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
            .when(self.unit, |d| d.h(rems(UNIT_ROW)).line_height(rems(UNIT_ROW)))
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
                .when(self.unit, |d| d.h(rems(UNIT_ROW)))
                .children(self.second)
        });
        v_flex().w_full().min_w_0().when(!self.unit, |d| d.gap(rems(0.1333))).child(first).children(second)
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
    unit: bool,
}

impl BlockLine {
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Self {
        Self { id: id.into(), words: words.into(), indented: false, labelled: false, unit: false }
    }

    /// On [`UNIT_ROW`] rows, with no space of its own above.
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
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
        let line = h_flex().id(self.id).test_support().aria_label(self.words.clone()).when(!self.unit, |d| d.pt(rems(0.2667)));
        let line = if self.labelled { line.role(Role::Label) } else { line };
        let line = meta_type(line, theme).when(self.indented, |d| d.w_full().pl(rems(1.25))).text_color(theme.muted_foreground);
        let line = line.when(self.unit, |d| d.min_h(rems(UNIT_ROW)).line_height(rems(UNIT_ROW)));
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
    unit: bool,
}

impl StatementLines {
    pub fn new(rows: Vec<StatementRow>) -> Self {
        Self { label: None, rows, unit: false }
    }

    /// In the result's size (12.5 px, as a table tab's query), each line one
    /// [`UNIT_ROW`].
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
    }

    /// The statement read as one label.
    pub fn labelled(mut self, id: impl Into<ElementId>, said: impl Into<SharedString>) -> Self {
        self.label = Some((id.into(), said.into()));
        self
    }
}

impl RenderOnce for StatementLines {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (size, height) = if self.unit { (result_type(theme).0, rems(UNIT_ROW).to_pixels(window.rem_size())) } else { query_type(theme) };
        let rule = rule_color(theme);
        // The ❯ is centred in the same 1 rem column as the head's who mark;
        // further lines keep an empty box, so every line's text starts on
        // the text line.
        let lead = move |li: usize| div().flex_none().w(rems(1.)).flex().justify_center().whitespace_nowrap().text_color(rule).child(if li == 0 { PROMPT } else { "" });
        let rows = self.rows.into_iter().enumerate().map(|(li, row)| {
            // Each line wraps at the body's edge, hanging under its own text
            // after its lead.
            let line = |ink: Hsla| h_flex().w_full().items_start().gap_1().text_color(ink);
            let short = || h_flex().h(height).gap_1().whitespace_nowrap().text_color(rule);
            let body = || div().flex_1().min_w_0().whitespace_normal();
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
        });
        let lines = v_flex().flex_none().text_size(size).line_height(height).children(rows).w_full();
        let outer = div().w_full().font_family(theme.mono_font_family.clone()).child(lines);
        match self.label {
            Some((id, said)) => outer.id(id).test_support().role(Role::Label).aria_label(said).into_any_element(),
            None => outer.into_any_element(),
        }
    }
}

type OnView = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The thin bar over a result: the row count and Grid | Raw.
#[derive(IntoElement)]
pub struct ResultBar {
    id: ElementId,
    count_id: Option<ElementId>,
    switch_id: SharedString,
    count: SharedString,
    raw: bool,
    on_view: OnView,
    less: Option<(SharedString, OnPress)>,
    unit: bool,
}

type OnPress = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

impl ResultBar {
    /// `count` as said ("8 rows"); `on_view` is given 0 for Grid, 1 for Raw.
    pub fn new(id: impl Into<ElementId>, switch_id: impl Into<SharedString>, count: impl Into<SharedString>, raw: bool, on_view: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), count_id: None, switch_id: switch_id.into(), count: count.into(), raw, on_view: Rc::new(on_view), less: None, unit: false }
    }

    /// One [`UNIT_ROW`] on the text line: the count, then Grid | Raw beside
    /// it, not across the block.
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
    }

    /// The result is opened out: "Show less" beside Grid | Raw folds it, so
    /// a tall one folds without going to its foot. `said` is what it does
    /// ([`RowReveal::show_less_words`]).
    pub fn less(mut self, said: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.less = Some((said.into(), Rc::new(on_click)));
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
        let text = div().text_xs().text_color(theme.muted_foreground);
        let shown = match self.count_id {
            Some(id) => text.id(id).test_support().role(Role::Label).aria_label(count.clone()).child(count.clone()).into_any_element(),
            None => text.child(count.clone()).into_any_element(),
        };
        h_flex()
            .id(self.id)
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Result bar: {count}, shown as {}", if raw { "Raw" } else { "Grid" }))
            .items_center()
            .map(|d| match self.unit {
                true => d.h(rems(UNIT_ROW)).pl(rems(1.25)).gap_3(),
                false => d.ml(rems(-1.)).mr(rems(-1.)).mt(rems(0.4)).px_4().py_1().justify_between(),
            })
            .child(shown)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .when_some(self.less, |d, (said, on_click)| {
                        d.child(
                            Button::new(SharedString::from(format!("{}-less", self.switch_id)))
                                .ghost()
                                .xsmall()
                                .label("Show less")
                                .tooltip(said)
                                .on_click(move |e, window, cx| on_click(e, window, cx)),
                        )
                    })
                    .child({
                        let switch = SegmentedChoice::new(self.switch_id.clone(), if raw { 1 } else { 0 }, move |ix, window, cx| on_view(ix, window, cx)).option("Grid").option("Raw");
                        if self.unit { switch.in_row() } else { switch }
                    }),
            )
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
    unit: bool,
}

impl NoRows {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), unit: false }
    }

    /// One [`UNIT_ROW`].
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
    }
}

impl RenderOnce for NoRows {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        h_flex()
            .ml(rems(-1.))
            .mr(rems(-1.))
            .map(|d| if self.unit { d.h(rems(UNIT_ROW)).items_center() } else { d.pt(rems(BLOCK_BOTTOM)) })
            .justify_center()
            .child(Caption::new(self.id, NO_RESULTS))
    }
}

/// The last line of a result that opens and folds: a button that shows every
/// row, or goes back to the first ones.
#[derive(IntoElement)]
pub struct ShowAllLine {
    id: ElementId,
    text: SharedString,
    said: SharedString,
    folds: bool,
    focus: Option<FocusHandle>,
    on_click: OnPress,
    unit: bool,
}

impl ShowAllLine {
    /// `words`: [`RowReveal::show_all_words`].
    pub fn new(id: impl Into<ElementId>, words: (String, String), on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), text: words.0.into(), said: words.1.into(), folds: false, focus: None, on_click: Rc::new(on_click), unit: false }
    }

    /// One [`UNIT_ROW`], the whole of it the button.
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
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
            .ml(rems(-1.))
            .mr(rems(-1.))
            .px_4()
            .map(|d| if self.unit { d.h(rems(UNIT_ROW)) } else { d.py(rems(0.3)) })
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
    unit: bool,
}

impl CappedLine {
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Self {
        Self { id: id.into(), words: words.into(), unit: false }
    }

    /// On [`UNIT_ROW`] rows.
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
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
            .ml(rems(-1.))
            .mr(rems(-1.))
            .px_4()
            .map(|d| if self.unit { d.min_h(rems(UNIT_ROW)).line_height(rems(UNIT_ROW)) } else { d.py(rems(0.3)) })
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
    unit: bool,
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
            unit: false,
        }
    }

    /// Against the line above, one printed line a [`UNIT_ROW`].
    pub fn unit(mut self) -> Self {
        self.unit = true;
        self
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
            .when(plain, |d| d.pl(rems(1.25)).py(rems(if self.unit { 0.0933 } else { 0.2 })))
            .when(!plain, |d| d.pl(rems(1.1833)).pr_3().py(rems(if self.unit { 0.025 } else { 0.4 })))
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
            .when(!plain, |d| d.when(!self.unit, |d| d.mt(rems(0.4))).rounded(rems(0.4)).border_1().border_color(line).when(dashed, |d| d.border_dashed()).bg(bg))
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
    selected: bool,
    on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    menu: Option<BlockMenu>,
    under: Vec<AnyElement>,
    head: Option<AnyElement>,
    content: Vec<AnyElement>,
    faded: bool,
    after: Vec<AnyElement>,
    unit: bool,
}

impl BlockFrame {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), selected: false, on_click: None, menu: None, under: Vec::new(), head: None, content: Vec::new(), faded: false, after: Vec::new(), unit: false }
    }

    /// Head, statement and result against each other, with one equal space
    /// above and below up to the hairlines: one unit.
    pub fn unit(mut self) -> Self {
        self.unit = true;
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
        let under_head = if self.unit { 0. } else { 0.2667 };
        let body = v_flex().flex_1().min_w_0().children(self.head.map(|h| div().pb(rems(under_head)).child(h))).child(shown).children(self.after);
        let frame = h_flex()
            .id(self.id)
            .test_support()
            .relative()
            .items_start()
            .gap_3()
            .px_4()
            .map(|d| if self.unit { d.py(rems(UNIT_EDGE)) } else { d.pt(rems(0.6667)).pb(rems(BLOCK_BOTTOM)) })
            .border_t_1()
            .border_color(theme.border)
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

    /// An opened result folds from its bar and from its foot, by the same
    /// words; the foot's line can take the keyboard.
    #[gpui_kit::test]
    fn an_opened_result_folds_from_its_bar_and_its_foot(cx: &mut TestAppContext) {
        use std::cell::Cell;
        let folded = Rc::new(Cell::new(0));
        let seen = folded.clone();
        let window = harness::mount_sized(cx, 760., 400., move |_, _| {
            let (top, foot) = (seen.clone(), seen.clone());
            let words = RowReveal { limit: 10, cap: 500 }.show_less_words();
            BlockFrame::new("b")
                .content(ResultBar::new("b-bar", "b-view", "128 rows", false, |_, _, _| {}).less(words.1.clone(), move |_, _, _| top.set(top.get() + 1)))
                .content(ShowAllLine::less("b-less", words, move |_, _, _| foot.set(foot.get() + 1)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(window.find("b-less").label(), Some("Show less: the first 10 rows")));
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.click("b-view-less", cx);
            window.click("b-less", cx);
        });
        assert_eq!(folded.get(), 2);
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
