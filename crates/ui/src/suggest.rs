//! The pieces of suggestions while you type (phase 13, boards Scene, Keys,
//! HintVariants and Terminal): the keycaps in the grey text and their
//! shortened marks, and the suggestion list with its rows, group rule and
//! footer.
//!
//! Everything here only draws. The query tab and the terminal place the
//! pieces (over the editor at the caret, above the prompt) and own the
//! suggestions, the selection and the keys.
//!
//! ```text
//!  select * from ord▏ers [Tab]
//! ┌──────────────────────────────────────────────────────────────────────┐
//! │ orders                                  table · often used           │  word rows
//! │ order_items                             table                        │
//! ├──────────────────────────────────────────────────────────────────────┤  group rule
//! │ select * from orders where status = …   month_end.sql:4       07:12 │  continuation rows
//! │ Orders still open, by status            month_end.sql:12        Mon │  a whole query
//! │ select status, count(*) from orders …                                │  (QueryRow::suggestion)
//! ├──────────────────────────────────────────────────────────────────────┤
//! │ History from shop-pg             [Tab] One word [→] All of it [Esc] … │  footer
//! └──────────────────────────────────────────────────────────────────────┘
//! ```

use std::ops::Range;

use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, UnderlineStyle, Window, div,
    prelude::FluentBuilder as _, px, rems,
};

use crate::sql_hl;

/// A key a suggestion names, spelled for this platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestKey {
    /// Takes one grey word; inserts the chosen row.
    Tab,
    /// Takes all the grey text: ⌘→ on macOS, Ctrl+→ elsewhere (the keycap in
    /// the grey text; → at a line's end does the same).
    TakeAll,
    /// → at a line's end, as the footer names it.
    Right,
    /// ↓: choose in a list under the line.
    Down,
    /// ↑: choose in a list above the prompt (the terminal).
    Up,
    /// Inserts or replaces with the chosen row: ↵ on macOS, Enter elsewhere.
    Enter,
    /// Hides the list and the grey text.
    Esc,
}

impl SuggestKey {
    /// The keycap text: "Tab", "⌘→" / "Ctrl+→", "↵" / "Enter", "Esc".
    pub fn label(self) -> &'static str {
        let mac = cfg!(target_os = "macos");
        match self {
            Self::Tab => "Tab",
            Self::TakeAll => {
                if mac {
                    "⌘→"
                } else {
                    "Ctrl+→"
                }
            }
            Self::Right => "→",
            Self::Down => "↓",
            Self::Up => "↑",
            Self::Enter => {
                if mac {
                    "↵"
                } else {
                    "Enter"
                }
            }
            Self::Esc => "Esc",
        }
    }
}

/// The grey text's colours (board Scene, variant C). Read them with
/// [`GhostColors::first`], [`GhostColors::rest`] and [`GhostColors::line`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostColors {
    /// The first word, what Tab takes: the comment grey, one step darker.
    first: Hsla,
    /// The rest of the suggestion, the keycap text and the hint labels: the
    /// line-number grey.
    rest: Hsla,
    /// A keycap's outline and the shortened mark: the line-number grey, faded.
    line: Hsla,
}

/// The grey text's colours from the theme.
pub fn ghost_colors(cx: &App) -> GhostColors {
    let theme = cx.theme();
    let rest = theme.highlight_theme.style.editor_line_number.unwrap_or(theme.muted_foreground);
    let first = theme.highlight_theme.style("comment").and_then(|s| s.color).unwrap_or(theme.muted_foreground);
    GhostColors { first, rest, line: rest.opacity(if theme.is_dark() { 0.75 } else { 0.7 }) }
}

impl GhostColors {
    /// The first word, what Tab takes.
    pub fn first(&self) -> Hsla {
        self.first
    }

    /// The rest of the suggestion, keycap text and hint labels.
    pub fn rest(&self) -> Hsla {
        self.rest
    }

    /// Keycap outlines and the shortened mark.
    pub fn line(&self) -> Hsla {
        self.line
    }
}

/// A key in the grey text at the point its key stops: Inter 11 in a hairline
/// outline with no fill, in the line-number grey. Shortened (after ten uses
/// of its key, `jnana_db::HintUses::shortened`), it is a [`HintMark`] at the
/// same stop.
///
/// ```ignore
/// line.child(GhostKey::new(SuggestKey::Tab).shortened(uses.shortened(HintKey::Tab)))
/// ```
#[derive(IntoElement)]
pub struct GhostKey {
    label: SharedString,
    shortened: bool,
}

impl GhostKey {
    pub fn new(key: SuggestKey) -> Self {
        Self::text(key.label())
    }

    /// A keycap with any text.
    pub fn text(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), shortened: false }
    }

    /// Draw the shortened mark instead.
    pub fn shortened(mut self, shortened: bool) -> Self {
        self.shortened = shortened;
        self
    }
}

impl RenderOnce for GhostKey {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.shortened {
            return HintMark.into_any_element();
        }
        let colors = ghost_colors(cx);
        // 15 px tall, 4 px inside, 5 px either side, 3 px corners; the 1 px
        // outline is the documented hairline.
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(rems(1.))
            .px(rems(0.2667))
            .mx(rems(0.3333))
            .border_1()
            .border_color(colors.line)
            .rounded(rems(0.2))
            .font_family(cx.theme().font_family.clone())
            .text_size(rems(0.7333))
            .line_height(rems(0.7333))
            .text_color(colors.rest)
            .whitespace_nowrap()
            .child(self.label)
            .into_any_element()
    }
}

/// A keycap's shortened form: a hairline 11 px tall at the same stop.
#[derive(IntoElement)]
pub struct HintMark;

impl RenderOnce for HintMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // The 1 px width is the documented hairline.
        div().flex_none().w(px(1.)).h(rems(0.7333)).mx(rems(0.2667)).bg(ghost_colors(cx).line)
    }
}

/// A quiet word after a keycap in the grey text: "insert", "replaces".
#[derive(IntoElement)]
pub struct HintLabel(SharedString);

impl HintLabel {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self(text.into())
    }
}

impl RenderOnce for HintLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex_none()
            .mr(rems(0.4))
            .font_family(cx.theme().font_family.clone())
            .text_size(rems(0.7333))
            .text_color(ghost_colors(cx).rest)
            .whitespace_nowrap()
            .child(self.0)
    }
}

/// The suggestion list's box: the popover surface with the rows, then the
/// footer. The caller sizes and places it (rows in register with the typed
/// text: their SQL starts where the typed text starts, so the list's left
/// edge is the text's minus [`ROW_INSET`]).
///
/// ```ignore
/// SuggestionList::new()
///     .children(words.map(|w| SuggestionRow::word(id, typed, w.rest, w.kind)))
///     .child(SuggestionRule)
///     .children(lines.map(|l| SuggestionRow::continuation(id, typed, l.rest).place(..).time(..)))
///     .footer(SuggestionFooter::new("History from shop-pg").keys(SuggestionFooter::IDLE))
/// ```
#[derive(IntoElement)]
pub struct SuggestionList {
    rows: Vec<AnyElement>,
    footer: Option<SuggestionFooter>,
}

/// A row's inset from the list's edge (12 px).
pub const ROW_INSET: gpui_kit::Rems = gpui_kit::Rems(0.8);

impl SuggestionList {
    pub fn new() -> Self {
        Self { rows: Vec::new(), footer: None }
    }

    pub fn footer(mut self, footer: impl Into<Option<SuggestionFooter>>) -> Self {
        self.footer = footer.into();
        self
    }
}

impl Default for SuggestionList {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for SuggestionList {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

impl RenderOnce for SuggestionList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        v_flex()
            .w_full()
            .popover_style(cx)
            .overflow_hidden()
            .pt(rems(0.2667))
            .when(self.footer.is_none(), |d| d.pb(rems(0.2667)))
            .children(self.rows)
            .children(self.footer)
    }
}

/// The hairline between the list's groups (words, then lines and queries).
#[derive(IntoElement)]
pub struct SuggestionRule;

impl RenderOnce for SuggestionRule {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // The 1 px height is the documented hairline.
        div().flex_none().w_full().h(px(1.)).my(rems(0.2667)).bg(cx.theme().border)
    }
}

/// The two right columns every suggestion row shares: where (140 px) and
/// when (64 px).
const WHERE_W: f32 = 9.3333;
const WHEN_W: f32 = 4.2667;
/// 13 px mono on a 20 px line; the columns' 12 px on 18 px.
const CODE_SIZE: f32 = 0.8667;
const CODE_LINE: f32 = 1.3333;
const SIDE_SIZE: f32 = 0.8;
const SIDE_LINE: f32 = 1.2;
/// The least width a row's SQL keeps (150 px): in a narrow list the where
/// and when columns give way first, down to nothing, so a row never shows
/// only its side columns.
pub(crate) const SQL_MIN_W: f32 = 10.;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Word,
    Continuation,
}

/// One line of the list: a word (keyword, table, column) with a quiet kind
/// word, or a continuation from history (the rest of the line or clause)
/// with where and when it was written. The typed part is dimmed and the
/// inserted part is in full ink, highlighted as SQL. Whole queries use
/// [`QueryRow::suggestion`](crate::QueryRow::suggestion).
#[derive(IntoElement)]
pub struct SuggestionRow {
    id: ElementId,
    kind: RowKind,
    typed: SharedString,
    inserted: SharedString,
    place: Option<SharedString>,
    time: Option<SharedString>,
    matches: Vec<Range<usize>>,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl SuggestionRow {
    /// A word: `typed` (dimmed) then `inserted`, with its kind ("table",
    /// "table · often used", "column", "keyword") in the where column.
    pub fn word(
        id: impl Into<ElementId>,
        typed: impl Into<SharedString>,
        inserted: impl Into<SharedString>,
        kind: impl Into<SharedString>,
    ) -> Self {
        Self::new(id.into(), RowKind::Word, typed.into(), inserted.into()).place(Some(kind.into()))
    }

    /// A continuation from history: the typed part of the line (dimmed),
    /// then what choosing it inserts.
    pub fn continuation(id: impl Into<ElementId>, typed: impl Into<SharedString>, inserted: impl Into<SharedString>) -> Self {
        Self::new(id.into(), RowKind::Continuation, typed.into(), inserted.into())
    }

    fn new(id: ElementId, kind: RowKind, typed: SharedString, inserted: SharedString) -> Self {
        Self { id, kind, typed, inserted, place: None, time: None, matches: Vec::new(), selected: false, on_click: None }
    }

    /// Where it was written ("month_end.sql:4", "Terminal", "Query 3"); a
    /// word's kind.
    pub fn place(mut self, place: Option<SharedString>) -> Self {
        self.place = place;
        self
    }

    /// When ("07:12", "Yesterday", "Mon").
    pub fn time(mut self, time: Option<SharedString>) -> Self {
        self.time = time;
        self
    }

    /// Fuzzy hits, byte ranges in `typed + inserted`: the primary colour,
    /// underlined.
    pub fn matches(mut self, matches: Vec<Range<usize>>) -> Self {
        self.matches = matches;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

/// `typed + inserted` on one line with its styles: the typed part muted,
/// the inserted part highlighted as SQL, hits in the primary colour.
pub(crate) fn row_text(typed: &str, inserted: &str, matches: &[Range<usize>], cx: &App) -> StyledText {
    let theme = cx.theme();
    // Newlines become spaces: the same byte length, so the styles line up.
    let text: String = format!("{typed}{inserted}").chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let hl = sql_hl::highlights(&text, theme);
    let cut = typed.len();
    let mut styles: sql_hl::Styles = Vec::new();
    if cut > 0 {
        styles.push((0..cut, HighlightStyle { color: Some(theme.muted_foreground), ..Default::default() }));
    }
    styles.extend(
        hl.full_styles
            .iter()
            .filter(|(r, _)| r.end > cut && r.end <= text.len())
            .map(|(r, s)| (r.start.max(cut)..r.end, *s)),
    );
    let styles = hits(&styles, matches, text.len(), theme.primary);
    StyledText::new(SharedString::from(text)).with_highlights(styles)
}

/// `base` with `matches` in `color`, underlined with a hairline (the
/// suggestion list's fuzzy hits; not bold, unlike the palette's).
pub(crate) fn hits(base: &[(Range<usize>, HighlightStyle)], matches: &[Range<usize>], len: usize, color: Hsla) -> sql_hl::Styles {
    if matches.is_empty() {
        return base.to_vec();
    }
    sql_hl::emphasize_with(base, matches, len, |s| HighlightStyle {
        color: Some(color),
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
        ..s
    })
}

impl RenderOnce for SuggestionRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let text = row_text(&self.typed, &self.inserted, &self.matches, cx);
        let content = div()
            .flex_1()
            .min_w(rems(SQL_MIN_W))
            .truncate()
            .font_family(theme.mono_font_family.clone())
            .text_size(rems(CODE_SIZE))
            .line_height(rems(CODE_LINE))
            .text_color(theme.foreground)
            .child(text);
        suggestion_grid(self.id, false, self.selected, self.on_click, cx)
            .child(content)
            .child(side(self.place, false, cx))
            .child(side(if self.kind == RowKind::Word { None } else { self.time }, true, cx))
    }
}

/// The grid every suggestion row shares: content, where, when; 12 px apart
/// and 12 px in. A whole query's row is 6 px tall-padded and top-aligned.
pub(crate) fn suggestion_grid(
    id: ElementId,
    query: bool,
    selected: bool,
    on_click: Option<ClickHandler>,
    cx: &App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .gap(rems(0.8))
        .px(ROW_INSET)
        .py(rems(if query { 0.4 } else { 0.2667 }))
        .when(query, |d| d.items_start())
        // Phase 18 item 12: a neutral selection, never blue (blue is the
        // agent's in the transcript), a step past the hover grey in both
        // themes. Only here: the theme's list selection stays for lists.
        .when(selected, |d| d.bg(theme.secondary_active))
        .when(!selected, |d| d.hover(|s| s.bg(theme.list_hover)))
        .when_some(on_click, |d, f| d.on_click(f))
}

/// The where (`right` false) or when column.
pub(crate) fn side(text: Option<SharedString>, right: bool, cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    div()
        // Shrinks (to nothing) before the SQL does: see [`SQL_MIN_W`].
        .flex_shrink(1.)
        .min_w_0()
        .w(rems(if right { WHEN_W } else { WHERE_W }))
        .when(right, |d| d.text_right())
        .truncate()
        .font_family(theme.font_family.clone())
        .text_size(rems(SIDE_SIZE))
        .line_height(rems(SIDE_LINE))
        .text_color(theme.muted_foreground)
        .children(text)
}

/// The list's last line: where the suggestions come from, then the keys
/// that act on them.
///
/// ```ignore
/// SuggestionFooter::new("History from shop-pg").keys(SuggestionFooter::IDLE)
/// SuggestionFooter::new("⌃R searches all your history").keys(SuggestionFooter::TERMINAL)
/// ```
#[derive(IntoElement)]
pub struct SuggestionFooter {
    source: SharedString,
    keys: Vec<(SharedString, SharedString)>,
}

impl SuggestionFooter {
    /// Typing, nothing chosen: Tab One word, → All of it, ↓ Choose, Esc Hide.
    pub const IDLE: &'static [(SuggestKey, &'static str)] = &[
        (SuggestKey::Tab, "One word"),
        (SuggestKey::Right, "All of it"),
        (SuggestKey::Down, "Choose"),
        (SuggestKey::Esc, "Hide"),
    ];
    /// A row chosen: ↵ Insert, Tab Insert, Esc Hide.
    pub const CHOSEN: &'static [(SuggestKey, &'static str)] =
        &[(SuggestKey::Enter, "Insert"), (SuggestKey::Tab, "Insert"), (SuggestKey::Esc, "Hide")];
    /// Only whole queries (fuzzy): ↓ Choose, Esc Hide.
    pub const QUERIES: &'static [(SuggestKey, &'static str)] = &[(SuggestKey::Down, "Choose"), (SuggestKey::Esc, "Hide")];
    /// A whole query chosen: Enter Replace, Esc Hide.
    pub const REPLACE: &'static [(SuggestKey, &'static str)] = &[(SuggestKey::Enter, "Replace"), (SuggestKey::Esc, "Hide")];
    /// The terminal, the list above the prompt: Tab One word, → All of it, ↑ Choose.
    pub const TERMINAL: &'static [(SuggestKey, &'static str)] =
        &[(SuggestKey::Tab, "One word"), (SuggestKey::Right, "All of it"), (SuggestKey::Up, "Choose")];
    /// The terminal, the list below the prompt (no room above): Tab One
    /// word, → All of it, ↓ Choose.
    pub const TERMINAL_BELOW: &'static [(SuggestKey, &'static str)] =
        &[(SuggestKey::Tab, "One word"), (SuggestKey::Right, "All of it"), (SuggestKey::Down, "Choose")];
    /// Grey text off (Tab and → take nothing), the list above the prompt.
    pub const CHOOSE_UP: &'static [(SuggestKey, &'static str)] = &[(SuggestKey::Up, "Choose"), (SuggestKey::Esc, "Hide")];
    /// Grey text off, the list below the line or prompt (also [`Self::QUERIES`]).
    pub const CHOOSE_DOWN: &'static [(SuggestKey, &'static str)] = &[(SuggestKey::Down, "Choose"), (SuggestKey::Esc, "Hide")];

    pub fn new(source: impl Into<SharedString>) -> Self {
        Self { source: source.into(), keys: Vec::new() }
    }

    /// The keys, in order.
    pub fn keys(mut self, keys: &[(SuggestKey, &'static str)]) -> Self {
        self.keys.extend(keys.iter().map(|(k, t)| (SharedString::from(k.label()), SharedString::from(*t))));
        self
    }

    /// One key with any cap text.
    pub fn key(mut self, cap: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        self.keys.push((cap.into(), label.into()));
        self
    }
}

impl RenderOnce for SuggestionFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.))
            .mt(rems(0.2667))
            .px(ROW_INSET)
            .gap(rems(0.9333))
            .border_t_1()
            .border_color(theme.border)
            .font_family(theme.font_family.clone())
            .text_size(rems(SIDE_SIZE))
            .text_color(theme.muted_foreground)
            .child(div().min_w_0().flex_1().truncate().child(self.source))
            .children(self.keys.into_iter().map(|(cap, label)| {
                h_flex()
                    .flex_none()
                    .gap(rems(0.3333))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(rems(1.2))
                            .px(rems(0.3333))
                            .rounded(rems(0.2667))
                            .border_1()
                            .border_color(theme.border)
                            .text_size(rems(0.7333))
                            .text_color(theme.foreground)
                            .child(cap),
                    )
                    .child(label)
            }))
    }
}

/// The name line of a whole query in the list: 12.5 px, medium.
pub(crate) fn query_name(name: SharedString, matches: &[Range<usize>], cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    let styles = hits(&[], matches, name.len(), theme.primary);
    div()
        .min_w_0()
        .truncate()
        .font_family(theme.font_family.clone())
        .text_size(rems(0.8333))
        .line_height(rems(SIDE_LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.foreground)
        .child(StyledText::new(name).with_highlights(styles))
}

/// The SQL line of a whole query in the list: mono 13 px, highlighted, on
/// one line.
pub(crate) fn query_sql(sql: &str, matches: &[Range<usize>], cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    let hl = sql_hl::highlights(sql, theme);
    let styles = hits(&hl.line_styles, matches, hl.line.len(), theme.primary);
    div()
        .min_w_0()
        .truncate()
        .font_family(theme.mono_font_family.clone())
        .text_size(rems(CODE_SIZE))
        .line_height(rems(CODE_LINE))
        .text_color(theme.foreground)
        .child(StyledText::new(SharedString::from(hl.line.clone())).with_highlights(styles))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_spelled_for_the_platform() {
        assert_eq!(SuggestKey::Tab.label(), "Tab");
        assert_eq!(SuggestKey::Esc.label(), "Esc");
        if cfg!(target_os = "macos") {
            assert_eq!(SuggestKey::TakeAll.label(), "⌘→");
            assert_eq!(SuggestKey::Enter.label(), "↵");
        } else {
            assert_eq!(SuggestKey::TakeAll.label(), "Ctrl+→");
            assert_eq!(SuggestKey::Enter.label(), "Enter");
        }
    }

    #[test]
    fn footer_keys_keep_their_order() {
        let footer = SuggestionFooter::new("History from shop-pg").keys(SuggestionFooter::IDLE);
        let labels: Vec<&str> = footer.keys.iter().map(|(_, t)| t.as_ref()).collect();
        assert_eq!(labels, ["One word", "All of it", "Choose", "Hide"]);
    }

    #[test]
    fn terminal_footers_choose_toward_the_list() {
        let keys = |preset: &[(SuggestKey, &str)]| preset.iter().map(|(k, _)| *k).collect::<Vec<_>>();
        assert!(keys(SuggestionFooter::TERMINAL).contains(&SuggestKey::Up));
        assert!(keys(SuggestionFooter::TERMINAL_BELOW).contains(&SuggestKey::Down));
        // Grey text off: nothing for Tab or → to take, so they aren't offered.
        for preset in [SuggestionFooter::CHOOSE_UP, SuggestionFooter::CHOOSE_DOWN] {
            assert!(!keys(preset).iter().any(|k| matches!(k, SuggestKey::Tab | SuggestKey::Right | SuggestKey::TakeAll)));
        }
    }

    #[test]
    fn hits_colour_and_underline_without_bold() {
        let styles = hits(&[], &[0..3], 6, Hsla::default());
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].0, 0..3);
        assert!(styles[0].1.underline.is_some());
        assert!(styles[0].1.font_weight.is_none());
    }
}
