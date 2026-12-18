//! Drawing a terminal tab (Terminal canvas, boards 6.1–6.8; the prompt and
//! blocks of variant D, canvas 6.14): the status header with its Settings
//! button, then one scrolling transcript (the client's opening lines with
//! the keys, each block's prompt line and output with the commit gate under
//! the block that opened the transaction, then the live prompt as the next
//! line), and the settings sheet beside it when open.
//!
//! The prompt (D): joined tinted pills (dialect, user@db, the transaction,
//! Production) and one `❯`, then the input in its own column, soft-wrapped
//! under itself; status and timing at the line's right end. Past blocks show
//! the same prompt dim and compact, the statement in SQL colours, and the
//! transaction's rail in the gutter.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::component::input::{Editor, Input, Rope};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, Focusable as _, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Render, SharedString, StatefulInteractiveElement as _, Styled, StyledText, WeakEntity, Window,
    anchored, deferred, div, point, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::Engine;
use jnana_ui::{AgentTrigger, AppIcon};

use super::{TerminalEvent, TerminalTab};
use crate::block::{self, Block, CodeRunStep, CopyFormat, CopyPart, Faint, LabelTone, Line, LineKind, Look, Mark, RunBy, SpanKind, faint_ranges};
use crate::highlight;
use crate::prompt::{self, PillKind, Tone, TxnShown};

/// A statement's colours: byte ranges and their styles.
pub(super) type SqlStyles = Vec<(Range<usize>, HighlightStyle)>;

/// "Show result history", last in a block's menu (phase 7 decision 8, no
/// key; the app answers [`TerminalEvent::ShowHistory`]).
const SHOW_HISTORY: bool = true;

/// The transcript's rows, as a multiple of the code font's size (the
/// editor's own leading, so the input and the output line up).
const LINE_HEIGHT: f32 = 1.5;

/// One transcript line in pixels (the unit `follow()` measures in).
pub(super) fn line_height(cx: &App) -> Pixels {
    cx.theme().mono_font_size * LINE_HEIGHT
}

/// The width of one monospace character, as a share of the font size.
const CHAR_WIDTH: f32 = 0.6;

/// The editor's left padding at its smallest size tier, which the prompt
/// line takes back so the input starts right after the prompt.
const EDITOR_INSET: Pixels = gpui_kit::px(4.);


// Phase 18 type and spacing (canvas Tokens board), in the root rem (the
// theme's font size, 15 px): five text roles in two families.

/// Past this a running block adds its one quiet line: how to stop it.
const STILL_RUNNING_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// Meta (the margin, tags' rows, the running line): Inter 12/18.
const META_SIZE: f32 = 0.8;
const META_LEADING: f32 = 1.2;
/// Prose (Jnana's sentences, titles): Inter 13/20.
const PROSE_SIZE: f32 = 0.8667;
const PROSE_LEADING: f32 = 1.3333;
/// Tags (Dry run, Ran after your OK): Inter 11, weight 500.
const TAG_SIZE: f32 = 0.7333;
/// The margin column (the ledger): 132 px.
const MARGIN_WIDTH: f32 = 8.8;
/// The margin and its gap, in result characters (for the right-edge fade).
const MARGIN_COLUMNS: usize = 19;
/// The query: one step above the code font (14 on 13), leading 22.
const QUERY_SCALE: f32 = 14. / 13.;
const QUERY_LEADING: f32 = 22. / 14.;
/// Result rows: the code font, leading 20 on 13.
const RESULT_LEADING: f32 = 20. / 13.;

/// The query's size and line height.
pub(super) fn query_type(theme: &Theme) -> (Pixels, Pixels) {
    let size = theme.mono_font_size * QUERY_SCALE;
    (size, size * QUERY_LEADING)
}

/// Inter 12/18.
fn meta_text<E: Styled>(e: E, theme: &Theme) -> E {
    e.font_family(theme.font_family.clone()).text_size(rems(META_SIZE)).line_height(rems(META_LEADING))
}

/// Inter 13/20.
fn prose_text<E: Styled>(e: E, theme: &Theme) -> E {
    e.font_family(theme.font_family.clone()).text_size(rems(PROSE_SIZE)).line_height(rems(PROSE_LEADING))
}

/// The margin column: 132 px of muted Inter 12 lines.
pub(super) fn margin_column(theme: &Theme) -> gpui_kit::Div {
    meta_text(v_flex(), theme).flex_none().w(rems(MARGIN_WIDTH)).pt(rems(0.0667)).overflow_hidden().text_color(theme.muted_foreground)
}

/// One margin line, 18 high.
fn margin_line(theme: &Theme) -> gpui_kit::Div {
    meta_text(h_flex(), theme).h(rems(META_LEADING)).gap(rems(0.4)).items_center().whitespace_nowrap().overflow_hidden()
}

/// Under 90 columns: the margin's lines as one meta line above the body,
/// `·` between them.
fn fold_margin(lines: Vec<AnyElement>, theme: &Theme) -> Option<AnyElement> {
    if lines.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(lines.len() * 2);
    for (i, m) in lines.into_iter().enumerate() {
        if i > 0 {
            parts.push(div().flex_none().text_color(rule_color(theme)).child("·").into_any_element());
        }
        parts.push(m);
    }
    Some(meta_text(h_flex(), theme).flex_wrap().gap(rems(0.5)).items_center().text_color(theme.muted_foreground).children(parts).into_any_element())
}

/// A tag (Inter 11, 500, 18 high): outlined, dashed for a dry run, or
/// filled with its tone's tint.
pub(super) fn tag(text: impl Into<SharedString>, color: Hsla, fill: Option<Hsla>, dashed: bool, theme: &Theme) -> AnyElement {
    let text: SharedString = text.into();
    let t = h_flex()
        .flex_none()
        .h(rems(1.2))
        .px(rems(0.4))
        .items_center()
        .rounded(theme.radius)
        .font_family(theme.font_family.clone())
        .text_size(rems(TAG_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(text);
    match fill {
        Some(bg) => t.bg(bg),
        None => t.border_1().border_color(color.opacity(0.5)).when(dashed, |d| d.border_dashed()),
    }
    .into_any_element()
}

/// A hollow ring: the strip's agent-gone mark, recoloured muted (waiting
/// is two bars now, [`waiting_mark`]).
fn hollow_ring(theme: &Theme) -> gpui_kit::Div {
    div().flex_none().size(rems(0.4667)).rounded_full().border_1().border_color(theme.warning)
}

/// Waiting for you (ER5, ST22): two still ochre bars, never a ring, so it
/// never reads as Uncommitted's ○ or the spinner.
fn waiting_mark() -> jnana_ui::StateMark {
    jnana_ui::StateMark::new(jnana_ui::MarkKind::Waiting).tight()
}

/// A transaction state's mark, from the shared map (`StateMark`).
fn txn_mark(state: block::TxnState) -> jnana_ui::MarkKind {
    use block::TxnState;
    match state {
        TxnState::Uncommitted => jnana_ui::MarkKind::Uncommitted,
        TxnState::InTransaction => jnana_ui::MarkKind::InTransaction,
        TxnState::Committed => jnana_ui::MarkKind::Committed,
        TxnState::Autocommitted => jnana_ui::MarkKind::Autocommitted,
        TxnState::RolledBack => jnana_ui::MarkKind::RolledBack,
        TxnState::Failed | TxnState::CantCommit => jnana_ui::MarkKind::Failed,
    }
}

/// The row the Commit bar sits under: the transaction's last block (the one
/// that opened it, `from`, or any after it), else the last block.
pub(crate) fn txn_last_block(from: Option<u64>, blocks: &[Block]) -> Option<u64> {
    // Live QA (13 Dec, option 3): an agent's dry run inside the user's
    // transaction is rolled back to its savepoint, so it is no row of the
    // transaction: the bar stays under the user's own last block.
    let dry = |x: &Block| x.agent.as_ref().is_some_and(|a| a.dry_run);
    from.and_then(|b| blocks.iter().rev().find(|x| x.id >= b && !dry(x)).or_else(|| blocks.iter().rev().find(|x| x.id >= b)))
        .or(blocks.last())
        .map(|b| b.id)
}

fn cursor_mark(color: Hsla, strong: bool) -> gpui_kit::Div {
    div().flex_none().whitespace_nowrap().text_color(color).when(strong, |d| d.font_weight(FontWeight::SEMIBOLD)).child(format!("{} ", prompt::CURSOR))
}

/// The prompt column of an input: the first row's pills and `❯`, then one
/// row per further display row, with a faint `❯` under the first where a
/// line starts (`starts`) and nothing where a long line wrapped. The rows
/// align right, so the pills' width stays blank under them.
fn prompt_column(first: gpui_kit::Div, starts: &[bool], line_h: Pixels, theme: &Theme) -> gpui_kit::Div {
    // The column is as wide as its first row (rows sized to their content,
    // aligned right): no percentage widths, so the pills are never cut.
    v_flex().flex_none().items_end().child(h_flex().flex_none().h(line_h).items_center().child(first)).children(starts.iter().skip(1).map(|&start| {
        h_flex().flex_none().h(line_h).items_center().when(start, |d| d.child(cursor_mark(rule_color(theme), false)))
    }))
}

/// The last run's status at the prompt's right: ✓ green or × red, then
/// its time, muted (Inter 12).
fn last_status(mark: Mark, time: String, theme: &Theme) -> AnyElement {
    let glyph = match mark {
        Mark::Ok => Some(("✓", theme.success)),
        Mark::Error => Some(("×", theme.danger)),
        _ => None,
    };
    margin_line(theme)
        .children(glyph.map(|(g, c)| div().text_color(c).font_weight(FontWeight::SEMIBOLD).child(g)))
        .child(div().text_color(theme.muted_foreground).child(time))
        .into_any_element()
}

/// A syntax colour of the editor's theme, else `fallback`.
fn syntax(theme: &Theme, name: &str, fallback: Hsla) -> Hsla {
    theme.highlight_theme.style(name).and_then(|s| s.color).unwrap_or(fallback)
}

/// How a part of a result line is drawn: headings semibold, rules faint,
/// NULLs muted; with Colour results, values by type (numbers in the
/// number tone, booleans in the keyword tone, dates in the string tone,
/// UUIDs muted; text plain). JSON is split up by [`result_highlights`].
fn span_style(kind: SpanKind, colour: bool, theme: &Theme) -> Option<HighlightStyle> {
    let color = |c: Hsla| Some(HighlightStyle { color: Some(c), ..Default::default() });
    match kind {
        SpanKind::Header => Some(HighlightStyle { color: Some(theme.foreground), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }),
        // Phase 18 (6): NULL in the line-number grey, binary muted.
        SpanKind::Rule | SpanKind::Null => color(rule_color(theme)),
        SpanKind::Binary => color(theme.muted_foreground),
        _ if !colour => None,
        SpanKind::Number => color(syntax(theme, "number", theme.warning)),
        SpanKind::Bool => color(syntax(theme, "keyword", theme.primary)),
        SpanKind::Temporal => color(syntax(theme, "string", theme.success)),
        SpanKind::Uuid => color(theme.muted_foreground),
        SpanKind::Text | SpanKind::Json | SpanKind::Other => None,
    }
}

/// A result line's highlights from its spans (sorted, inside `len`).
fn result_highlights(text: &str, spans: &[block::Span], colour: bool, theme: &Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    let color = |c: Hsla| HighlightStyle { color: Some(c), ..Default::default() };
    let mut out = Vec::new();
    for s in spans.iter().filter(|s| s.range.end <= text.len() && text.is_char_boundary(s.range.start) && text.is_char_boundary(s.range.end)) {
        if s.kind == SpanKind::Json && colour {
            out.extend(highlight::json_parts(&text[s.range.clone()]).into_iter().map(|(r, part)| {
                let style = match part {
                    highlight::JsonPart::Key => color(theme.muted_foreground),
                    highlight::JsonPart::Punct => color(rule_color(theme)),
                    highlight::JsonPart::Number => color(syntax(theme, "number", theme.warning)),
                    highlight::JsonPart::Bool => color(syntax(theme, "keyword", theme.primary)),
                };
                (r.start + s.range.start..r.end + s.range.start, style)
            }));
        } else if let Some(style) = span_style(binary_by_look(s.kind, &text[s.range.clone()]), colour, theme) {
            out.push((s.range.clone(), style));
        }
    }
    out
}

/// A value the console couldn't type (a function's result, `decode(…)`)
/// that is psql's bytea form `\x…` (hex) reads as binary, so it is muted
/// like a typed bytea (Phase 18 QA N6).
fn binary_by_look(kind: SpanKind, value: &str) -> SpanKind {
    let v = value.trim();
    let hex = v.strip_prefix("\\x").is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()));
    if matches!(kind, SpanKind::Text | SpanKind::Other) && hex { SpanKind::Binary } else { kind }
}

/// A statement in the editor's SQL colours, with `:var` / `&var` in the
/// theme's `variable.special` (phase 18: the function rose, so ochre keeps
/// meaning "waits on you").
fn statement_styles(sql: &str, engine: jnana_db::Engine, theme: &Theme) -> SqlStyles {
    let rope = Rope::from(sql);
    let mut highlighter = SyntaxHighlighter::new("sql");
    highlighter.update(None, &rope, None);
    let base = highlighter.styles(&(0..sql.len()), &*theme.highlight_theme);
    // QA Run 5 C8/C10: a COMMIT or ROLLBACK without its BEGIN in the same
    // text (a joined end after Autocommit off) is a keyword too, drawn as
    // the grammar draws one after a BEGIN.
    let base = match theme.highlight_theme.style("keyword") {
        Some(keyword) => highlight::overlay(&base, &highlight::txn_control_words(sql), keyword),
        None => base,
    };
    // Phase 18 QA T10: every double-quoted identifier in ink.
    let ink = HighlightStyle { color: Some(theme.foreground), ..Default::default() };
    let base = highlight::overlay(&base, &highlight::quoted_idents(sql, engine), ink);
    let var = HighlightStyle { color: Some(syntax(theme, "variable.special", syntax(theme, "function", theme.foreground))), ..Default::default() };
    highlight::overlay(&base, &highlight::variables(sql), var)
}

/// "⌘L" on macOS, "Ctrl+L" elsewhere.
fn key(mac: &str, other: &str) -> String {
    if cfg!(target_os = "macos") { mac.to_string() } else { other.to_string() }
}

impl TerminalTab {
    /// Opens the copy menu of block `ix` (⌘C, or the block's menu), under
    /// the block or at `at`.
    pub(super) fn open_copy_menu(&mut self, ix: usize, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.blocks.get(ix) else { return };
        let (format, has_table, has_sql) = (self.copy_format, block.table.is_some(), !block.statements.is_empty());
        let shown = (Some(block.id), Some(block.show_as));
        let rename = block.statements.iter().any(|s| !crate::names::is_command(s));
        let tab = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| copy_menu(menu, tab.clone(), ix, format, has_table, has_sql, shown, rename, window, cx));
        menu.focus_handle(cx).focus(window, cx);
        let sub = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.copy_menu = None;
            this.focus_prompt(window, cx);
            cx.notify();
        });
        let at = at
            .or_else(|| self.scroll.bounds_for_item(ix + FIRST_BLOCK_ITEM).map(|b| point(b.left() + rems(2.).to_pixels(window.rem_size()), b.bottom())))
            .unwrap_or_default();
        self.copy_menu = Some((menu, at, sub));
        cx.notify();
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        // Board CS2: the shared state, mark and words (the switcher's and
        // the status bar's): Session lost red, Reconnecting… an ochre
        // spinner; Production waiting for Connect is the muted ring.
        let (shared, status, word) = self.header_state(cx);
        // D: the version, database and user are in the prompt's pills; the
        // header keeps the host and the session (hidden when narrow).
        let mut items: Vec<String> = Vec::new();
        if self.columns == 0 || self.columns >= NARROW_COLUMNS {
            if let Some(p) = profile {
                items.push(format!("{}:{}", p.host, p.port));
            }
            if let Some(pid) = self.pid(cx) {
                items.push(format!("{} {pid}, own connection", pid_word(self.engine)));
            }
        }
        // The transaction, only while one is open.
        let txn = match self.txn_shown(cx) {
            TxnShown::Idle => None,
            TxnShown::Open { writes, uncounted } => {
                let open = self.txn(cx).map(|t| t.opened_at.elapsed()).unwrap_or_default();
                Some((prompt::txn_header(writes, uncounted, open), theme.warning))
            }
            TxnShown::Failed => Some(("Transaction aborted".to_string(), theme.danger)),
        };
        let production = self.is_production(cx);
        // QA pass 2 (narrow): the switch and the settings icon stay, their
        // words go (tooltips and accessibility labels keep them), and the
        // host and pid clip before the controls do.
        // Phase 18 (1): the same content, quieter: Inter 12 on the title
        // bar, 32 high.
        h_flex()
            .h(rems(2.1333))
            .flex_none()
            .px_4()
            .gap_3()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .font_family(theme.font_family.clone())
            .text_size(rems(META_SIZE))
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .flex_none()
                    .gap_1p5()
                    .child(jnana_ui::status::StatusMark::new(shared))
                    .child(div().whitespace_nowrap().text_color(word).font_weight(FontWeight::MEDIUM).child(status)),
            )
            .child(h_flex().flex_1().min_w_0().overflow_hidden().gap_3().children(items.into_iter().map(|i| div().flex_none().whitespace_nowrap().child(i))))
            .when(self.held, |d| {
                d.child(Button::new("terminal-connect").label("Connect").small().primary().on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))
            })
            .when_some(txn, |d, (text, color)| d.child(div().whitespace_nowrap().text_color(color).child(text)))
            .when(production, |d| d.child(tag("Production", theme.danger, Some(jnana_ui::Tone::Danger.tint(cx)), false, theme)))
            .child(self.render_settings_button(cx))
    }

    /// A statement's colours, made once per text and theme.
    fn sql_styles(&self, sql: &str, theme: &Theme) -> Rc<SqlStyles> {
        let key = Arc::as_ptr(&theme.highlight_theme) as *const () as usize;
        let mut cache = self.sql_styles.borrow_mut();
        if cache.0 != key {
            *cache = (key, Default::default());
        }
        if let Some(s) = cache.1.get(sql) {
            return s.clone();
        }
        let styles = Rc::new(statement_styles(sql, self.engine, theme));
        cache.1.insert(sql.to_string(), styles.clone());
        styles
    }

    /// A line drawn by its look (variant D), or `None` for the plain way.
    fn render_look(&self, l: &Line, text: &str, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let ch = theme.mono_font_size * CHAR_WIDTH;
        let style = |color: Hsla| HighlightStyle { color: Some(color), ..Default::default() };
        let strong = |color: Hsla| HighlightStyle { color: Some(color), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let row = || div().flex_none().whitespace_nowrap();
        Some(match l.look {
            Look::Plain => return None,
            // A 1px hairline right under the headings, as wide as the table;
            // the rule row itself takes no height.
            Look::HeaderRule => row().w(ch * l.text.chars().count() as f32).h_0().border_b_1().border_color(rule_color(theme)).into_any_element(),
            // Half height, the client's characters kept.
            Look::Border => row().h(line_h / 2.).line_height(line_h / 2.).text_color(rule_color(theme)).child(text.to_string()).into_any_element(),
            Look::Label { len, tone } => {
                let color = match tone {
                    // Phase 18: blue is the agent's alone.
                    LabelTone::Notice => theme.muted_foreground,
                    LabelTone::Warning => theme.warning,
                    LabelTone::Error => theme.danger,
                    LabelTone::Detail => theme.muted_foreground,
                };
                let len = len.min(text.len());
                row().text_color(theme.foreground).child(StyledText::new(text.to_string()).with_highlights(vec![(0..len, strong(color))])).into_any_element()
            }
            Look::ServerOutput => row().border_l_2().border_color(rule_color(theme)).pl(rems(0.625)).text_color(theme.foreground).child(text.to_string()).into_any_element(),
            Look::RanAs => {
                let label = if text.starts_with("Ran as: ") { "Ran as: ".len() } else { 0 };
                let italic = HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() };
                row().text_color(theme.muted_foreground).child(StyledText::new(text.to_string()).with_highlights(vec![(label..text.len(), italic)])).into_any_element()
            }
            // Phase 18 QA N1 (board Errors): `LINE 1: ` muted, the echoed
            // statement plain ink, as the server printed it.
            Look::ErrorStatement { prefix } => {
                let prefix = prefix.min(text.len());
                let mut highlights = vec![(0..prefix, style(theme.muted_foreground))];
                highlights.retain(|(r, _)| !r.is_empty());
                row().text_color(theme.foreground).child(StyledText::new(text.to_string()).with_highlights(highlights)).into_any_element()
            }
            Look::Caret => row().text_color(theme.danger).font_weight(FontWeight::SEMIBOLD).child(text.to_string()).into_any_element(),
        })
    }

    /// A past block: its prompt, dim and compact (the pills at `level`,
    /// `❯`), with the statement in SQL colours (a faint `❯` before each
    /// further line), then the client's output exactly as formatted. Nothing
    /// wraps: a block wider than the view scrolls sideways on its own,
    /// across the block's full width. The gutter holds its mark and the
    /// transaction's rail (`rail`: before and after it); status, time and
    /// clock sit over its first line, at the right.
    #[allow(clippy::too_many_arguments)]
    /// One output line of a block: its kind's colour, its look, a file
    /// link, or a result row's spans.
    fn render_line(
        &self,
        block: &Block,
        l: &Line,
        line_h: Pixels,
        tab: &gpui_kit::WeakEntity<Self>,
        faint: &dyn Fn(Faint) -> HighlightStyle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let color = match l.kind {
            LineKind::Out | LineKind::Statement => theme.foreground,
            LineKind::Muted => theme.muted_foreground,
            // QA pass 2 (board Errors): a cancelled block is neutral, never
            // an error.
            LineKind::Error | LineKind::Refused | LineKind::Note if block.mark == Mark::Cancelled => theme.muted_foreground,
            LineKind::Error => theme.danger,
            LineKind::Refused => theme.warning,
            // A labelled note: the label has the tone, the text reads plain.
            LineKind::Note if matches!(l.look, Look::Label { .. }) => theme.foreground,
            LineKind::Note => theme.warning,
        };
        let text = if l.text.is_empty() { " ".to_string() } else { l.text.clone() };
        // Results keep their columns (one line each); a not-connected
        // "Not run · …" line is prose and wraps at the tab's edge (Phase 15
        // QA D4).
        // QA pass 3: so does a block whose output is only Jnana's own
        // sentences (a refusal or Jnana's question, and its "Not run · …"
        // line).
        let wraps = (l.kind == LineKind::Refused && l.text.starts_with(super::offline::NOT_CONNECTED)) || prose_only(block.visible().0);
        let line = div()
            .map(|d| if wraps { d.w_full().min_w_0().whitespace_normal() } else { d.flex_none().whitespace_nowrap() })
            .text_color(color)
            .when(l.kind == LineKind::Statement, |d| d.font_weight(gpui_kit::FontWeight::SEMIBOLD));
        if l.link.is_none()
            && let Some(drawn) = self.render_look(l, &text, line_h, cx)
        {
            return drawn;
        }
        match &l.link {
            Some(path) => {
                let (path, tab) = (path.clone(), tab.clone());
                line.child(
                    div()
                        .id(SharedString::from(format!("link-{}-{}", block.id, path.display())))
                        .cursor_pointer()
                        // Ink with a faint underline (11; GPUI draws no
                        // dotted underline).
                        .text_color(theme.foreground)
                        .underline()
                        .text_decoration_color(rule_color(theme))
                        .child(text)
                        .on_click(move |_, _, cx| {
                            _ = tab.update(cx, |_, cx| cx.emit(TerminalEvent::OpenFile(path.clone())));
                        }),
                )
                .into_any_element()
            }
            // A result line: headings semibold, rules faint, NULLs muted
            // (the console's spans).
            None if !l.spans.is_empty() => {
                let ranges = result_highlights(&text, &l.spans, self.colour_results, theme);
                line.child(StyledText::new(text).with_highlights(ranges)).into_any_element()
            }
            // Other client output (catalog commands, older blocks): NULLs
            // and the table's rules drawn faint.
            None if l.kind == LineKind::Out => {
                let ranges: Vec<_> = faint_ranges(&text).into_iter().map(|(r, f)| (r, faint(f))).collect();
                if ranges.is_empty() {
                    line.child(text).into_any_element()
                } else {
                    line.child(StyledText::new(text).with_highlights(ranges)).into_any_element()
                }
            }
            None => line.child(text).into_any_element(),
        }
    }

    /// Phase 18 (3–7, canvas Anatomy): a past block as a ledger row. The
    /// margin (132 px, Inter 12 muted) says who ran it once an agent has
    /// worked here, the code run's step as a quiet button (ShowStep), the
    /// clock, and the status glyph with the duration. The body: the title ·
    /// reason line, the query (the hero: mono 14/22, a faint `❯` on its first
    /// line), then the client's output on its own surface. One hairline
    /// between blocks; under 90 columns the margin folds into a meta line.
    /// The welcome lines always sit above the first block, so every block
    /// has its hairline.
    fn render_block(&self, ix: usize, block: &Block, gate: Option<AnyElement>, kinds: bool, seg: Option<block::TxnSeg>, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = self.selected == Some(ix);
        let by = block.by();
        let dry_run = block.agent.as_ref().is_some_and(|a| a.dry_run);
        let narrow = self.narrow();
        let margin = self.block_margin(ix, block, by, kinds, gate.is_some(), cx);
        // Phase 19: every write keeps a side bar at the margin's edge.
        let (txn, write_bar) = self.block_txn(ix, block, cx);
        // Canvas P11: every block of a rolled-back transaction fades, not
        // only its writes (BEGIN, reads, the ROLLBACK itself).
        let rolled_back = block::fades(block, write_bar);
        // The query: mono 14/22 in the SQL palette, a faint ❯ before its
        // first line, further lines indented two characters.
        let (query_size, query_h) = query_type(theme);
        // Canvas P8, P12–P14, P25, TX4, WR4: a line that isn't one of the
        // statements as typed (a joined BEGIN or end, a line Jnana added for
        // an agent: the COMMIT after an allowed write, a dry run's BEGIN,
        // preview SELECT and ROLLBACK, its savepoint lines) ends with a
        // `-- who · when` comment. Sent on purpose (typed, the Commit bar,
        // the agent's own): highlighted SQL, the comment italic. Sent by
        // Jnana on its own: the whole line faded.
        let notes: Vec<Option<block::LineNote>> = block.input.split('\n').enumerate().map(|(li, text)| block.line_note(li, text)).collect();
        let shown = block.input_with_notes();
        let lines: Vec<&str> = shown.split('\n').collect();
        let styles = self.sql_styles(&shown, theme);
        let mut offset = 0;
        let lead = |li: usize| div().flex_none().whitespace_nowrap().text_color(rule_color(theme)).child(if li == 0 { format!("{} ", prompt::CURSOR) } else { "  ".to_string() });
        let comment = HighlightStyle { color: Some(syntax(theme, "comment", theme.muted_foreground)), font_style: Some(FontStyle::Italic), ..Default::default() };
        let statement = v_flex().flex_none().text_size(query_size).line_height(query_h).children(lines.iter().enumerate().map(|(li, text)| {
            let range = offset..offset + text.len();
            offset = range.end + 1;
            let note = notes.get(li).cloned().flatten();
            if note.as_ref().is_some_and(block::LineNote::faded) {
                return h_flex().h(query_h).whitespace_nowrap().text_color(rule_color(theme)).child(lead(li)).child(text.to_string()).into_any_element();
            }
            let text = if text.is_empty() { " ".to_string() } else { text.to_string() };
            // A denied statement (never sent): struck through, muted.
            if block.denied {
                return h_flex()
                    .w_full()
                    .items_start()
                    .text_color(theme.muted_foreground)
                    .child(lead(li))
                    .child(div().flex_1().min_w_0().whitespace_normal().line_through().child(text))
                    .into_any_element();
            }
            let mut highlights = highlight::slice(&styles, range);
            if let Some(n) = &note {
                let tail = block::line_comment(&n.note).len();
                let at = text.len().saturating_sub(tail);
                highlights = highlight::overlay(&highlights, &[at..text.len()], comment);
            }
            // Each line wraps at the body's edge, hanging under its own text
            // after its lead (QA pass 2 narrow; pass 4 N2 at every width).
            h_flex()
                .w_full()
                .items_start()
                .text_color(theme.foreground)
                .child(lead(li))
                .child(div().flex_1().min_w_0().whitespace_normal().child(StyledText::new(text).with_highlights(highlights)))
                .into_any_element()
        }));
        // C2 (the user's call): a write the session autocommitted ends with
        // a faded comment-only line where a joined COMMIT would be: no
        // COMMIT was sent, so only the comment shows. Not in its SQL.
        let autocommitted = block.autocommit_note(txn, self.block_writes(block)).map(|note| {
            h_flex()
                .id(("terminal-autocommit-note", block.id as usize))
                .test_support()
                .h(query_h)
                .whitespace_nowrap()
                .text_color(rule_color(theme))
                .child(lead(lines.len()))
                .child(note)
        });
        // Board AN8: a statement the agent asked you to run says so, faded,
        // above its Autocommit line. Not in its SQL either.
        let assisted = block.assisted_note().map(|note| {
            h_flex()
                .id(("terminal-assisted-note", block.id as usize))
                .test_support()
                .aria_label(note.clone())
                .h(query_h)
                .whitespace_nowrap()
                .text_color(rule_color(theme))
                .child(lead(lines.len()))
                .child(note)
        });
        let statement = statement.children(assisted).children(autocommitted).w_full();
        let input_rows = div().w_full().font_family(theme.mono_font_family.clone()).child(statement);
        // Past 1 s a running block adds one quiet line under the query: how
        // to stop it (ER5). The motion stays in the margin: no second
        // spinner here.
        let ran_for = self.running.as_ref().filter(|r| r.block == block.id).map(|r| r.started.elapsed()).unwrap_or_default();
        // Blocked by your open transaction: it says so (it isn't working,
        // it waits for you), and how to stop it all the same.
        let blocked = self.run_blocked(block.id);
        let running = (block.mark == Mark::Running && (blocked || ran_for >= STILL_RUNNING_AFTER)).then(|| {
            let words = if blocked {
                format!("Waits for your open transaction: Commit or Roll back · {} or Esc cancels", key("⌃C", "Ctrl+C"))
            } else {
                format!("Still running · {} or Esc cancels", key("⌃C", "Ctrl+C"))
            };
            meta_text(h_flex().id(("terminal-still-running", block.id as usize)).test_support().aria_label(words.clone()).pt(rems(0.2667)), theme)
                .text_color(theme.muted_foreground)
                .child(words)
        });
        let (visible, hidden) = block.visible();
        let tab = cx.weak_entity();
        // NULLs and the table's rules in the line-number grey (6).
        let faint = |_: Faint| HighlightStyle { color: Some(rule_color(theme)), ..Default::default() };
        let result_h = theme.mono_font_size * RESULT_LEADING;
        // Rows the agent highlighted (phase 9), as indices into `lines`:
        // an ochre wash with ink, semibold text (6).
        // Run 9: the rows are found only when some are highlighted (they
        // were scanned over every line, every frame).
        let marked: std::collections::HashSet<usize> = if block.highlight.is_empty() {
            Default::default()
        } else {
            let rows = block.data_rows();
            block.highlight.iter().filter_map(|r| rows.get(*r).copied()).collect()
        };
        let widest = visible.iter().map(|l| l.text.chars().count()).max().unwrap_or(0);
        let lines: Vec<AnyElement> = visible
            .iter()
            .enumerate()
            .map(|(li, l)| (marked.contains(&li), l))
            .map(|(hl, l)| {
                let drawn = self.render_line(block, l, result_h, &tab, &faint, cx);
                if hl {
                    // Phase 19: the agent's blue: a wash (20 % dark, 12 %
                    // light), a 3 px edge on the left, semibold ink.
                    let wash = theme.primary.opacity(if theme.is_dark() { 0.2 } else { 0.12 });
                    div()
                        .relative()
                        .flex_none()
                        .min_w_full()
                        .bg(wash)
                        .text_color(theme.foreground)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(div().absolute().left_0().top_0().bottom_0().w(rems(0.2)).bg(theme.primary))
                        .child(drawn)
                        .into_any_element()
                } else {
                    drawn
                }
            })
            .collect();
        // Shown as CSV, JSON, a summary… (phase 9b) in place of the lines.
        let shaped = self.render_show_as(block, result_h, cx);
        let hidden = if shaped.is_some() { 0 } else { hidden };
        // Annotate's note (10): a faint agent-tint box with the mark and
        // the name, no rail.
        let note = block.note.as_ref().map(|n| {
            let by = block.note_by.clone().or_else(|| block.agent.as_ref().map(|a| self.block_agent_shown(a))).or_else(|| self.agent_display_name());
            prose_text(h_flex(), theme)
                .items_start()
                .gap(rems(0.4))
                .mt(rems(0.5333))
                .max_w(rems(48.))
                .px(rems(0.6667))
                .py(rems(0.4))
                .rounded(rems(0.4))
                .bg(jnana_ui::tokens::agent_tint(cx))
                .text_color(theme.foreground)
                .whitespace_normal()
                .children(by.map(|by| {
                    h_flex()
                        .flex_none()
                        .gap(rems(0.4))
                        .items_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(jnana_ui::AgentMark::new(format!("terminal-note-mark-{}", block.id), by.clone()))
                        .child(by)
                }))
                .child(div().min_w_0().child(n.clone()))
        });
        // Phase 19 (the user, live QA 13 Dec): no outcome lines under the
        // result ("Changed 1 row …", "Saved · committed … by …", "Ran in …
        // and committed.", "Rolled back. Nothing changed …"): the margin's
        // status says it, and the result shows the count.
        let block_id = block.id;
        let (format, has_table, has_sql) = (self.copy_format, block.table.is_some(), !block.statements.is_empty());
        let menu_block = (Some(block.id), Some(block.show_as));
        let rename = block.statements.iter().any(|s| !crate::names::is_command(s));
        let menu_tab = cx.weak_entity();
        // The selected block's bar (phase 7 board 7.2): Open in grid and ⋯,
        // the block's menu. Phase 19 (the user, live QA 13 Dec): its Copy ▾
        // is gone; the result's own ⎘ ▾ copies, and ⋯ keeps Copy statement
        // and Copy both.
        let bar = selected.then(|| {
            let (grid_tab, more_tab) = (cx.weak_entity(), cx.weak_entity());
            h_flex()
                .absolute()
                .top(rems(0.4))
                .right(rems(0.6667))
                .gap(rems(0.1333))
                .p(rems(0.1333))
                .rounded(theme.radius_lg)
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .font_family(theme.font_family.clone())
                .line_height(rems(1.25))
                .child(
                    Button::new(("terminal-block-grid", block_id as usize))
                        .ghost()
                        .xsmall()
                        .label("Open in grid")
                        .disabled(!has_sql || !has_table)
                        .on_click(move |_, _, cx| {
                            _ = grid_tab.update(cx, |t, cx| t.open_in_grid(ix, cx));
                        }),
                )
                .child(
                    Button::new(("terminal-block-more", block_id as usize))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(AppIcon::More))
                        .accessibility_label("More")
                        .dropdown_menu(move |menu, window, cx| copy_menu(menu, more_tab.clone(), ix, format, has_table, has_sql, menu_block, rename, window, cx)),
                )
        });
        // The result surface (6, style A): the client's output on the
        // title bar's surface with a hairline, radius 6, 12 px in; the row
        // count, Show more and Time: inside it. Errors on a danger tint
        // (mono kept, so the caret lines up), refusals ochre, a cancelled
        // or dry run dashed. A wide result scrolls sideways on its own, with
        // the kit's scrollbar and a fade at the right edge.
        let has_output = shaped.is_some() || !lines.is_empty() || hidden > 0;
        let surface = has_output.then(|| {
            let tone = match block.mark {
                Mark::Error => Some(jnana_ui::Tone::Danger),
                Mark::Refused => Some(jnana_ui::Tone::Warning),
                _ => None,
            };
            let (bg, line) = match tone {
                Some(t) => (t.faint(cx), t.line(cx)),
                None => (theme.title_bar, theme.border),
            };
            let dashed = dry_run || block.mark == Mark::Cancelled;
            // Wider than the body (the margin aside): fade the right edge.
            let room = self.columns.saturating_sub(if narrow { 6 } else { MARGIN_COLUMNS });
            let wide = self.columns > 0 && widest > room;
            let show_more = (hidden > 0).then(|| {
                div().pt(rems(0.2667)).child(
                    Button::new(("terminal-more", block_id as usize))
                        .label(format!("Show more · {hidden} more lines"))
                        .xsmall()
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(b) = this.blocks.iter_mut().find(|b| b.id == block_id) {
                                b.show_more();
                            }
                            cx.notify();
                        })),
                )
            });
            // Phase 18 QA N3 (board ResultStyles): a wide result shows the
            // kit's scrollbar at rest, so it is built from the kit's own
            // parts as its Scrollable builds them, with the bar Always.
            let x = self.result_scroll(block_id);
            // Prose wraps at the surface's edge, so its content is as wide as
            // the surface, not as its longest line.
            let prose = shaped.is_none() && prose_only(visible);
            let wide = wide && !prose;
            let content = v_flex()
                .id(("terminal-block-x-content", block_id as usize))
                .map(|d| if prose { d.flex_1().min_w_0().w_full() } else { d.flex_none().w_auto().min_w_full() })
                .items_start()
                .px_3()
                .py(rems(0.4))
                // A wide result's scrollbar gets its own lane below the
                // row count, never over it (QA build 5, width check).
                .when(wide, |d| d.pb(rems(1.2)))
                .font_family(theme.mono_font_family.clone())
                .text_size(theme.mono_font_size)
                .line_height(result_h)
                .map(|d| match shaped {
                    Some(panel) => d.child(panel),
                    None => d.children(lines),
                })
                .children(show_more);
            let group: SharedString = format!("terminal-result-{block_id}").into();
            let copy = self.result_copy(ix, block, selected, group.clone(), cx);
            div()
                .group(group)
                .relative()
                .flex()
                .flex_row()
                .mt(rems(0.4))
                .w_full()
                .rounded(rems(0.4))
                .border_1()
                .border_color(line)
                .when(dashed, |d| d.border_dashed())
                .bg(bg)
                .overflow_hidden()
                .children(copy)
                .child(
                    div()
                        .id(("terminal-block-x", block_id as usize))
                        .size_full()
                        .flex()
                        .flex_row()
                        .track_scroll(&x)
                        .overflow_x_scroll()
                        .lock_scroll_axis()
                        .child(content)
                        .test_support(),
                )
                // QA P20-10: one axis per gesture. A sideways gesture over a
                // wide result is the grid's alone; an up-and-down one (or a
                // plain wheel) scrolls the transcript; Shift+wheel sideways.
                .when(wide, |d| {
                    let x = x.clone();
                    d.on_scroll(cx.listener(move |this, ev: &gpui_kit::ScrollEvent, window, cx| this.scroll_over_result(block_id, &x, ev, window, cx)))
                })
                .when(wide, |d| {
                    d.child(
                        div().absolute().inset_0().child(
                            Scrollbar::horizontal(&x).id(("terminal-block-x-bar", block_id as usize)).mode(ScrollbarMode::Always).viewport_from_layout(),
                        ),
                    )
                })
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
        });
        // Under 90 columns the margin's lines become one meta line.
        let (margin, folded) = if narrow { (None, Some(fold_margin(margin, theme))) } else { (Some(margin), None) };
        // The transaction line (TL1–TL14): this block's piece of its
        // transaction's one left line, replacing the per-block write bar.
        let side_bar = seg.map(|s| crate::txn_line::piece(format!("terminal-txn-{block_id}"), &s, crate::txn_line::Place::BLOCK, cx));
        let shown = v_flex()
            // Rolled back: the statement and its result greyed.
            .when(rolled_back, |d| d.opacity(0.6))
            .children(folded.flatten())
            .children(self.title_line(block, by, cx))
            .child(input_rows)
            .children(running)
            .children(surface)
            .children(note);
        let body = v_flex()
            .flex_1()
            .min_w_0()
            .child(shown)
            // The commit gate, under the transaction's last block (board
            // 6.2), never greyed with a rolled-back block (live QA 13 Dec).
            .children(gate);
        // Phase 20 (EP6–EP8): arrived at from the Agent panel, the block
        // lights in the agent tint with a 1 px agent outline over its
        // selection fill, fading to the fill alone (steady under reduced
        // motion).
        let arrival = self.arrival_look().filter(|(id, _)| *id == block_id).map(|(_, look)| {
            div()
                .id(("terminal-arrival", block_id as usize))
                .test_support()
                .absolute()
                .inset_0()
                .bg(jnana_ui::tokens::agent_tint(cx).opacity(look.tint))
                .border_1()
                .border_color(jnana_ui::tokens::agent_line(cx).opacity(look.outline))
        });
        h_flex()
            .id(("terminal-block", block_id as usize))
            .relative()
            .items_start()
            .gap_3()
            .px_4()
            .pt(rems(0.6667))
            .pb_3()
            .border_t_1()
            .border_color(theme.border)
            .when(selected, |d| d.bg(theme.muted))
            .on_click(cx.listener(move |this, _, _, cx| this.select_block(Some(ix), cx)))
            .children(arrival)
            .children(side_bar)
            .children(margin.map(|m| margin_column(theme).children(m)))
            .child(body)
            .children(bar)
            .context_menu(move |menu, window, cx| copy_menu(menu, menu_tab.clone(), ix, format, has_table, has_sql, menu_block, rename, window, cx))
            .into_any_element()
    }

    fn render_empty(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        let info = self.server_info(cx);
        let version = info.as_ref().filter(|i| !i.version.is_empty()).map(|i| short_version_line(self.engine, &i.version)).unwrap_or_else(|| self.engine.label().to_string());
        let first = match profile {
            Some(p) => format!("{version} on {}:{} · database {} as {}", p.host, p.port, p.database, p.user),
            None => version,
        };
        // A failed open (canvas "terminal not connected"): its lines of their
        // own, the first in the state's colour, the server's muted; after
        // it connects again they stay, muted, as history. Production waiting
        // for Connect has its own line.
        let failed = self.failure_lines(cx);
        let (pid, held) = match (self.pid(cx), self.held) {
            (Some(p), _) => (format!("Own connection, {} {p}. ", pid_word(self.engine)), None),
            (None, true) if self.held_for_password(cx) => {
                (String::new(), Some("Its own connection opens when you choose Connect and give the password. Nothing runs until then."))
            }
            (None, true) => (String::new(), Some("Its own connection opens when you choose Connect. Production: nothing runs until then.")),
            _ if !failed.is_empty() => (String::new(), None),
            (None, false) if self.is_opening() => ("Opening its own connection… ".to_string(), None),
            (None, false) => ("Its own connection opens when the prompt has focus. ".to_string(), None),
        };
        let after = self.status_lines(cx);
        let help = match self.engine {
            Engine::Postgres => "Type \\? for commands, \\h for SQL help, \\q to close this tab.",
            Engine::MySql => "Type help for commands, \\G for vertical output.",
            Engine::Oracle => "Type HELP for commands; / runs the buffer.",
        };
        // The terminal's own keys, which the key-hint bar used to show, as
        // keycaps (phase 18, 11).
        let keycap = |k: String| {
            div()
                .flex_none()
                .h(rems(1.0667))
                .px(rems(0.2667))
                .flex()
                .items_center()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .text_size(rems(TAG_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .child(k)
        };
        let keys = [
            ("↵".to_string(), "runs a complete statement"),
            (key("⌃R", "Ctrl+R"), "history"),
            (key("⌘↑↓", "Ctrl+↑↓"), "blocks"),
            (key("⌘C", "Ctrl+C"), "copy"),
            (key("⌘L", "Ctrl+L"), "clear"),
        ];
        let keys = meta_text(h_flex(), theme).pt(rems(0.1333)).flex_wrap().gap(rems(0.4)).items_center().children(keys.into_iter().map(|(k, what)| {
            h_flex().flex_none().gap(rems(0.2667)).mr(rems(0.4)).items_center().child(keycap(k)).child(what)
        }));
        // The lines a client prints when it starts, always at the top of the
        // transcript: prose that wraps (phase 18, 11), "Welcome" in the
        // margin.
        h_flex()
            .items_start()
            .gap_3()
            .px_4()
            .pt(rems(0.9333))
            .pb_3()
            .when(!self.narrow(), |d| d.child(margin_column(theme).child(margin_line(theme).child("Welcome"))))
            .child(
                prose_text(v_flex(), theme)
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(theme.muted_foreground)
                    .child(div().text_color(theme.foreground).child(first))
                    // Phase 15 QA D4: the failure, its hint and the
                    // connection lines wrap at the tab's edge (a server's
                    // message can be long).
                    .children(failed.into_iter().map(|(l, c)| div().w_full().text_color(c).child(l)))
                    .children(held.map(|h| div().w_full().child(h)))
                    .child(div().child(format!("{pid}SQL only: it never starts programs.")))
                    .when_some(self.keychain_wait(cx), |d, wait| d.child(div().child(wait)))
                    .child(div().child(help))
                    .child(keys)
                    .children(after.into_iter().map(|(l, c)| div().w_full().text_color(c).child(l))),
            )
    }

    /// The gate in the transcript (board 6.2), with the id of the block it
    /// sits under: the Run-anyway question under the block it holds, the
    /// commit gate (or the failed transaction's) under the block that opened
    /// the transaction, else the last block.
    fn render_gate(&self, cx: &Context<Self>) -> Option<(Option<u64>, AnyElement)> {
        let theme = cx.theme();
        let name = self.connection_name(cx);
        // 14a (canvas CommitWait): the agent waiting on this transaction, a
        // third line in the primary colour with the agent's icon.
        // Phase 19 (option 3): an agent's write held by your transaction
        // says which agent waits, and for what.
        let held = self.held_write_title(cx).zip(self.agent_display_name());
        let waiting = |failed: bool| {
            let text = match (&held, &self.commit_waiter) {
                (Some((title, agent)), _) => Some((agent.to_string(), prompt::held_write_text(agent, title, failed))),
                (None, Some(agent)) => {
                    // Its registered name (Qa19Bot), never its client's.
                    let client = self.agent.as_ref().map(|a| a.name.to_string());
                    let agent = super::waiter_name(agent, client.as_deref(), self.agent_display_name().as_deref());
                    Some((agent.clone(), prompt::commit_wait_text(&agent, failed)))
                }
                (None, None) => None,
            };
            text.map(|(agent, text)| {
                h_flex()
                    .mt_1()
                    .gap(rems(0.4))
                    .items_center()
                    .text_size(rems(META_SIZE))
                    .text_color(theme.foreground)
                    .child(jnana_ui::AgentMark::new("terminal-commit-wait-mark", agent))
                    .child(div().font_weight(FontWeight::MEDIUM).child(text))
            })
        };
        // Roll back is rose (phase 19): an outline on the open bar, filled
        // on the failed one, where it is the only way on.
        let rose = jnana_ui::Accent::RolledBack.color(cx);
        // 13 Dec (canvas fT): Roll back counts down to Jnana's automatic
        // rollback; in its last minute it fills rose. The tab repaints every
        // second while a transaction is open (`ensure_ticking`).
        let left = self.session().and_then(|s| s.auto_rollback_in());
        let (rb_label, last) = rollback_label(left);
        let roll_back = |filled: bool| {
            let b = Button::new("terminal-rollback").label(rb_label.clone()).small();
            let b = match left {
                Some(_) => b.tooltip(rollback_tip(left)),
                None => b,
            };
            let b = if filled || last {
                let ink = if theme.is_dark() { theme.background } else { theme.primary_foreground };
                // Solid at rest (the custom variant rests at a 20 % tint).
                b.custom(ButtonCustomVariant::new(cx).color(rose).foreground(ink).hover(rose.opacity(0.9)).active(rose.opacity(0.8))).bg(rose)
            } else {
                b.outline().text_color(rose).border_color(rose.opacity(0.6))
            };
            b.on_click(cx.listener(|this, _, window, cx| this.end_transaction(false, window, cx))).into_any_element()
        };
        // Phase 18 (8): the popover surface with the tone's hairline
        // (ochre: it waits on you; red: danger), no tinted fill.
        // QA pass 3: narrow, the text wraps and the buttons fold under it
        // (as the agent's card does), right-aligned.
        let narrow = self.narrow();
        let bar = |danger: bool, title: String, note: String, buttons: Vec<AnyElement>| {
            let wait = if self.confirm.is_none() { waiting(danger) } else { None };
            let top = wait.is_some();
            let (glyph, line) = if danger { (theme.danger, jnana_ui::Tone::Danger.line(cx)) } else { (theme.warning, jnana_ui::Tone::Warning.line(cx)) };
            let text = h_flex()
                .when(top || narrow, |d| d.items_start())
                .when(narrow, |d| d.w_full())
                .min_w_0()
                .gap_3()
                .child(Icon::new(AppIcon::Warning).small().text_color(glyph))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(theme.foreground).font_weight(FontWeight::MEDIUM).child(title))
                        .child(div().text_size(rems(META_SIZE)).text_color(theme.muted_foreground).child(note))
                        .children(wait),
                );
            let buttons = h_flex().flex_none().gap_3().when(narrow, |d| d.w_full().justify_end()).children(buttons);
            let surface = if narrow { v_flex().gap_2().child(text).child(buttons) } else { h_flex().when(top, |d| d.items_start()).gap_3().child(text.flex_1()).child(buttons) };
            surface
                .flex_none()
                // QA pass 4 N5: as wide as the result surface above it.
                .w_full()
                .mt(rems(0.5333))
                .mb(rems(0.1333))
                .px(rems(0.9333))
                .py(rems(0.6667))
                .rounded(rems(0.5333))
                .border_1()
                .border_color(line)
                .bg(theme.popover)
                .font_family(theme.font_family.clone())
                .text_size(rems(PROSE_SIZE))
                .line_height(rems(PROSE_LEADING))
                .whitespace_normal()
                .into_any_element()
        };
        if let Some(c) = &self.confirm {
            return Some((
                Some(c.block),
                bar(
                    false,
                    "Jnana asks before running this.".into(),
                    "Run anyway sends it as typed; Esc leaves it.".into(),
                    vec![
                        Button::new("terminal-confirm-cancel").label(super::CONFIRM_CANCEL).small().outline().on_click(cx.listener(|this, e, _, cx| this.dismiss_confirm_by(super::ConfirmBy::of_click(e), cx))).into_any_element(),
                        Button::new("terminal-confirm-run").label(super::CONFIRM_RUN).small().warning().on_click(cx.listener(|this, e, window, cx| this.confirm_run_by(super::ConfirmBy::of_click(e), window, cx))).into_any_element(),
                    ],
                ),
            ));
        }
        // Live QA (12 Dec, the user's call): under the transaction's last
        // row, not the BEGIN that opened it, so none of it sits below the bar
        // (as the auto rollback's line already does).
        let under = txn_last_block(self.txn_block, &self.blocks);
        // Canvas P1, P3, P9, TX1 (the user's call): the Commit bar shows
        // only while an agent waits on your transaction (its held write, or
        // its wait_transaction). Otherwise no bar, Confirm commits on or
        // off, failed too: the prompt's margin says what it holds and you
        // type COMMIT; or ROLLBACK;.
        let waiting_agent = held.is_some() || self.commit_waiter.is_some();
        let failed = self.txn_shown(cx) == TxnShown::Failed;
        let shown = commit_bar(waiting_agent, failed, self.txn(cx).is_some() || self.simulated_txn())?;
        if shown == CommitBar::Failed {
            let txn = self.txn(cx);
            // QA pass 4 N5: "its UPDATE of 3 rows" only when a write is
            // known; otherwise "it" (never "its The transaction of 0 rows").
            let what = failed_txn_what(txn.as_ref().and_then(|t| t.first_write.as_deref().map(jnana_db::sql::first_keyword).filter(|v| !v.is_empty()).map(|v| (v, t.rows))));
            // Phase 19: only Roll back is left (Commit would roll back too).
            return Some((
                under,
                bar(
                    true,
                    format!("Transaction failed, so {what} can’t be committed."),
                    format!("{} stopped it at the error. Roll back undoes it, then carry on, or type ROLLBACK;", self.engine.label()),
                    vec![roll_back(true)],
                ),
            ));
        }
        // An agent waiting (its held write, or its wait_transaction) gets
        // the bar, Confirm commits on or off: Commit or Roll back is what
        // frees it.
        // Headless tests stand in a one-write transaction for the server's.
        let simulated = self.simulated_txn().then(|| super::TxnSummary { writes: 1, uncounted: false, rows: 1, first_write: None, pid: None, opened_at: std::time::Instant::now() });
        let txn = self.txn(cx).or(simulated)?;
        let production = self.is_production(cx);
        // No Always allow here (the user's call): an agent's commits are
        // covered by its Always allow writes, and yours by the prompt's
        // Autocommit checkbox.
        let mut buttons = vec![roll_back(false)];
        buttons.push(Button::new("terminal-commit").label("Commit").small().warning().on_click(cx.listener(|this, _, window, cx| this.end_transaction(true, window, cx))).into_any_element());
        // Phase 19: a standing summary. You keep running reads and writes
        // in it; one Commit commits them all.
        let where_ = if production { format!(" in {name} (Production)") } else { format!(" in {name}") };
        let title = format!("{}{where_}", prompt::open_txn_text(txn.writes, txn.uncounted, txn.rows));
        let note = if held.is_some() {
            // 13 Dec (canvas f5): one prompt; its card comes after.
            "Its write is asked once this transaction ends (or just runs, if you always allow it).".to_string()
        } else {
            "Keep running reads and writes; Commit commits them all. Or type COMMIT; or ROLLBACK;".to_string()
        };
        Some((under, bar(false, title, note, buttons)))
    }

    /// Which of the input's display rows start a line (the others are a
    /// long line wrapped): one entry per row the editor shows.
    fn input_row_starts(&self, cx: &App) -> Vec<bool> {
        let lines = self.input(cx).split('\n').count().max(1);
        let editor = self.editor.read(cx);
        let map = editor.display_map();
        let rows = map.display_row_count();
        // Before the first layout the wrap isn't known: one row per line.
        if rows < lines {
            return vec![true; lines];
        }
        (0..rows).map(|r| r == 0 || map.display_row_to_buffer_line(r) != map.display_row_to_buffer_line(r - 1)).collect()
    }

    /// The prompt's Autocommit checkbox, the one control for your commits
    /// (board AC): ticked when the profile's `confirm_commits` is off.
    /// Ticking it turns that off (saved, from the next statement); a
    /// transaction already open still waits for Commit or Roll back, and
    /// BEGIN still opens one that is yours to end. None on Production
    /// (always confirms, no checkbox) and while there is no profile.
    pub(super) fn render_autocommit(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let profile = ConnectionRegistry::global(cx).read(cx).profile(self.connection)?.clone();
        if profile.read_only {
            return None;
        }
        // db's tick: None on Production (always confirms, no checkbox).
        let on = profile.autocommit_tick()?;
        let id = profile.id;
        Some(
            Checkbox::new("terminal-autocommit")
                .label("Autocommit")
                .checked(on)
                .small()
                .tooltip(autocommit_tip(on))
                .on_change(move |v: &bool, _, cx| {
                    jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.set_confirm_commits(id, !*v, cx));
                })
                .into_any_element(),
        )
    }

    /// The live prompt (variant D): the next line of the transcript after
    /// the last output. Joined tinted pills at collapse `level` and `❯`
    /// (primary, danger once the transaction is aborted), then the input in
    /// its own column: a long line wraps under itself, and each further line
    /// gets a faint `❯` under the first, the pills' width kept blank. The
    /// last run's status and time sit at the right end of the first line;
    /// the input column ends where they begin.
    fn render_prompt_line(&self, open_txn: Option<(usize, block::LineTone)>, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        // TL: the open transaction's line runs on beside "txn 1" and fades.
        let tail = open_txn.filter(|_| self.render_offline_lead(cx).is_none()).map(|(n, tone)| {
            let label = match self.txn(cx) {
                Some(t) => format!(
                    "Transaction {n} open, {}, {}",
                    if t.uncounted { "writes not counted".to_string() } else if t.writes == 1 { "1 write".to_string() } else { format!("{} writes", t.writes) },
                    if t.rows == 1 { "1 row".to_string() } else { format!("{} rows", t.rows) }
                ),
                None => format!("Transaction {n} open"),
            };
            crate::txn_line::tail("terminal-txn-tail", tone, label, cx)
        });
        let w = self.prompt_where(cx);
        // The margin has room for every pill's words (level 0).
        let pills = prompt::pills(&w, 0);
        let (_, line_h) = query_type(theme);
        let cursor = if w.txn == TxnShown::Failed { theme.danger } else { theme.foreground };
        // Only the first line has ❯; further lines sit two characters in.
        let starts: Vec<bool> = self.input_row_starts(cx).into_iter().enumerate().map(|(i, _)| i == 0).collect();
        let rows = starts.len().max(1);
        // While an agent's ask waits, the prompt it filled says so (the
        // ochre ring). While a statement runs, its block shows the time and
        // how to stop it; otherwise the last run's status.
        let right: Option<AnyElement> = if self.ask().is_some() {
            Some(margin_line(theme).child(waiting_mark()).child(div().text_color(theme.warning).child("Waiting for you")).into_any_element())
        } else if let Some(r) = self.running.as_ref() {
            // ER5: the line's end ticks while it runs: the spinner and
            // "running 3.2 s" in run time's steel blue, tabular figures.
            let time = jnana_ui::Accent::RunTime.color(cx);
            Some(
                margin_line(theme)
                    .id("terminal-prompt-running")
                    .test_support()
                    .aria_label(format!("Running · {}", prompt::clock(r.started.elapsed())))
                    .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).tight())
                    .child(div().text_color(time).font_features(jnana_ui::tabular_figures()).child(prompt::running(r.started.elapsed())))
                    .into_any_element(),
            )
        } else {
            self.last_run.map(|(mark, elapsed, _)| last_status(mark, prompt::duration(elapsed), theme))
        };
        // 13 Dec (canvas Permissions, proposal B, the user's pick): the
        // Autocommit checkbox at the line's end, Confirm commits' opposite,
        // from the next statement. Never on Production (it always confirms).
        // While a card waits the tick moves into it (WC, AN7).
        let autocommit = if self.card_waits() { None } else { self.render_autocommit(cx) };
        let right: Option<AnyElement> = match (right, autocommit) {
            (Some(r), Some(a)) => Some(h_flex().items_center().gap_4().child(r).child(a).into_any_element()),
            (r, a) => r.or(a),
        };
        // Phase 18 (9): the engine and user@db as two muted margin lines,
        // the transaction and Production tags under them. Canvas "terminal
        // not connected": while there is no session the margin holds what
        // fixes it, and the caret is faint.
        let mut margin: Vec<AnyElement> = match self.render_offline_lead(cx) {
            Some(lead) => vec![lead],
            None => pills
                .iter()
                .filter(|p| matches!(p.kind, PillKind::Engine | PillKind::Who) && !p.text.is_empty())
                .map(|p| margin_line(theme).child(div().truncate().child(p.text.clone())).into_any_element())
                .collect(),
        };
        let tags: Vec<AnyElement> = pills
            .iter()
            .filter_map(|p| match p.kind {
                PillKind::Txn => {
                    let tone = if p.tone == Tone::Failed { jnana_ui::Tone::Danger } else { jnana_ui::Tone::Warning };
                    let color = if p.tone == Tone::Failed { theme.danger } else { theme.warning };
                    Some(tag(p.text.clone(), color, Some(tone.tint(cx)), false, theme))
                }
                PillKind::Production => Some(tag("prod", theme.danger, Some(jnana_ui::Tone::Danger.tint(cx)), false, theme)),
                _ => None,
            })
            .collect();
        if !tags.is_empty() {
            margin.push(h_flex().h(rems(1.4667)).gap(rems(0.4)).items_center().children(tags).into_any_element());
        }
        // Canvas P1, P3, TX1, TX3 (the user's call): no Commit bar for your
        // own transaction; the margin says what it holds under its tag, and
        // in the automatic rollback's last minute, when it rolls back. You
        // end it by typing COMMIT; or ROLLBACK;.
        if self.render_offline_lead(cx).is_none()
            && let Some(txn) = self.txn(cx)
        {
            let failed = w.txn == TxnShown::Failed;
            let color = if failed { theme.danger } else { theme.muted_foreground };
            margin.push(margin_line(theme).id("terminal-txn-count").text_color(color).child(div().truncate().child(txn_count_line(txn.writes, txn.uncounted, txn.rows, failed))).test_support().into_any_element());
            if let Some(left) = rollback_countdown(self.session().and_then(|s| s.auto_rollback_in())) {
                let rose = jnana_ui::Accent::RolledBack.color(cx);
                margin.push(margin_line(theme).id("terminal-txn-countdown").text_color(rose).child(left).test_support().into_any_element());
            }
        }
        let caret = if self.render_offline_lead(cx).is_some() { rule_color(theme) } else { cursor };
        let first = h_flex().child(cursor_mark(caret, true));
        // Narrow (QA pass 2): the last status goes to the folded meta line's
        // right, so the ❯ row keeps its width for the prompt.
        let narrow = self.narrow();
        let (margin, folded, right) = if narrow {
            let meta = h_flex().w_full().items_center().justify_between().gap_3().children(fold_margin(margin, theme)).children(right).into_any_element();
            (None, Some(meta), None)
        } else {
            (Some(margin), None, right)
        };
        h_flex()
            .id("terminal-prompt-line")
            .test_support()
            .relative()
            .items_start()
            .gap_3()
            .px_4()
            .pt(rems(0.6667))
            .pb(rems(0.9333))
            .border_t_1()
            .border_color(theme.border)
            .children(tail)
            .children(margin.map(|m| margin_column(theme).pt(rems(0.1333)).children(m)))
            .child(v_flex().flex_1().min_w_0().children(folded).child(
                h_flex()
                    .w_full()
                    .items_start()
                    .child(prompt_column(first, &starts, line_h, theme).font_family(theme.mono_font_family.clone()).text_size(query_type(theme).0))
                    .child(
                        div()
                            .key_context(crate::PROMPT_CONTEXT)
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(line_h * rows as f32)
                            // Phase 13c: the grey text at the caret and the
                            // list above the prompt, drawn by the tab.
                            .children(self.render_suggestion_list(cx))
                            .child(
                            Editor::new(&self.editor)
                                .appearance(false)
                                .bordered(false)
                                // No padding above, 4px at the left (the
                                // smallest tier), taken back so the first
                                // character sits right after the prompt.
                                .xsmall()
                                .ml(-EDITOR_INSET)
                                .h(line_h * rows as f32)
                                .font_family(theme.mono_font_family.clone())
                                .text_size(query_type(theme).0)
                                .line_height(line_h)
                                .aria_label("Terminal prompt"),
                        )
                        .children(self.render_ghost(cx)),
                    )
                    .when_some(right, |d, right| d.child(h_flex().flex_none().h(line_h).pl_3().items_center().child(right))),
            ))
            .into_any_element()
    }
}

/// Below this many columns the header drops the host and session.
const NARROW_COLUMNS: usize = 90;

/// Whether a block's output is only Jnana's own sentences (a refusal, its
/// muted "Not run · …" line), which wrap like prose; the engine's output
/// keeps its columns.
fn prose_only(lines: &[Line]) -> bool {
    !lines.is_empty() && lines.iter().all(|l| matches!(l.kind, LineKind::Refused | LineKind::Muted | LineKind::Note) && l.look.is_plain() && l.link.is_none())
}

/// The colour of a table's rules and an ordinary block's gutter dot: the
/// editor's line-number colour, fainter than muted text.
fn rule_color(theme: &gpui_kit::component::Theme) -> Hsla {
    theme.highlight_theme.style.editor_line_number.unwrap_or(theme.muted_foreground)
}

/// "1 row", "2 rows".
fn rows_word(n: u64) -> String {
    format!("{n} {}", if n == 1 { "row" } else { "rows" })
}

/// What a failed transaction can't commit: "its UPDATE of 3 rows" when its
/// first write is known, else "it".
fn failed_txn_what(write: Option<(String, u64)>) -> String {
    match write {
        Some((verb, rows)) => format!("its {verb} of {}", rows_word(rows)),
        None => "it".into(),
    }
}

/// The Autocommit checkbox's tooltip. Board AC: it is the one control for
/// your commits (Confirm commits left the connection dialog), so it names
/// no other setting.
fn autocommit_tip(on: bool) -> &'static str {
    if on {
        "Each write commits as it runs. Untick to keep writes open until you Commit. BEGIN still opens a transaction you end."
    } else {
        "Writes wait for your Commit. Tick to commit each write as it runs, from your next statement."
    }
}

/// Roll back's label with the time left before Jnana rolls the transaction
/// back by itself ("Roll back · 4:12"), and whether it is the last minute.
/// No timer when Auto-rollback is off.
fn rollback_label(left: Option<std::time::Duration>) -> (String, bool) {
    match left {
        None => ("Roll back".into(), false),
        Some(d) => {
            // Round up, so it reads 0:01 until the rollback, never 0:00.
            let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
            (format!("Roll back · {}:{:02}", s / 60, s % 60), s <= 60)
        }
    }
}

/// Which Commit bar shows under the transaction, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitBar {
    /// Commit and Roll back, naming the agent that waits.
    Open,
    /// Only Roll back is left (the transaction failed).
    Failed,
}

/// Canvas P1, P3, P9, TX1: the Commit bar shows only while an agent waits
/// on your transaction (`waiting`); never for your own alone, open or
/// failed.
fn commit_bar(waiting: bool, failed: bool, open: bool) -> Option<CommitBar> {
    match (waiting, failed, open) {
        (false, ..) => None,
        (true, true, _) => Some(CommitBar::Failed),
        (true, false, true) => Some(CommitBar::Open),
        (true, false, false) => None,
    }
}

/// The agent's Autocommit mode on its strip: "Autocommit", "Manual commit".
fn autocommit_word(on: bool) -> &'static str {
    if on { "Autocommit" } else { "Manual commit" }
}

/// Canvas P1, P3, TX1: the margin's count line under the transaction tag:
/// "2 writes · 3 rows", "writes not counted"; aborted (PostgreSQL), "1 write
/// · can’t commit" (drawn red).
fn txn_count_line(writes: usize, uncounted: bool, rows: u64, failed: bool) -> String {
    let w = prompt::writes_text(writes, uncounted);
    match (failed, uncounted) {
        (true, _) => format!("{w} · can’t commit"),
        (false, true) => w,
        (false, false) => format!("{w} · {}", crate::write_report::rows_word(rows)),
    }
}

/// Canvas TX3: the rose margin line in the automatic rollback's last
/// minute, "rolls back in 0:42"; none before it, or with Auto-rollback off.
fn rollback_countdown(left: Option<std::time::Duration>) -> Option<String> {
    let d = left?;
    // Round up, so it reads 0:01 until the rollback, never 0:00.
    let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
    (s <= 60).then(|| format!("rolls back in {}:{:02}", s / 60, s % 60))
}

/// Roll back's tooltip while the countdown shows.
fn rollback_tip(left: Option<std::time::Duration>) -> String {
    let (label, _) = rollback_label(left);
    let at = label.trim_start_matches("Roll back · ");
    format!("Jnana rolls this transaction back in {at} if it stays open (Auto-rollback, in Edit connection). Any statement you run restarts it.")
}

/// What each engine calls a session's server id.
fn pid_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "pid",
        Engine::MySql => "id",
        Engine::Oracle => "sid",
    }
}

/// "PostgreSQL 16.15", "MariaDB 11.4.4", "Oracle Database 23ai".
fn short_version_line(engine: Engine, version: &str) -> String {
    match engine {
        // `version()`: "PostgreSQL 16.4 (Debian 16.4-1.pgdg120+2) on x86_64…": the name and number.
        Engine::Postgres => version.split(" on ").next().unwrap_or(version).split(',').next().unwrap_or(version).split_whitespace().take(2).collect::<Vec<_>>().join(" "),
        Engine::MySql => {
            let v = version.split_whitespace().next().unwrap_or(version);
            match v.split_once("-MariaDB") {
                Some((n, _)) => format!("MariaDB {n}"),
                None => format!("MySQL {v}"),
            }
        }
        // "Oracle 23.0.0.0.0" (the driver) or "Oracle Database 23ai Free …": the release's name.
        Engine::Oracle => match crate::prompt::dialect_label(engine, version).strip_prefix("ora ") {
            Some(release) => format!("Oracle Database {release}"),
            None => "Oracle Database".into(),
        },
    }
}

/// The block's menu (⋯, right-click, ⌘C): Copy statement / result (in a
/// format) / both, then Open in grid and Show result history.
#[allow(clippy::too_many_arguments)]
fn copy_menu(
    menu: PopupMenu,
    tab: WeakEntity<TerminalTab>,
    ix: usize,
    format: CopyFormat,
    has_table: bool,
    has_sql: bool,
    // The block's id and how it shows: read by the caller, as the tab may
    // be the one opening this menu (Run 8: reading it here panicked).
    (block_id, shown_as): (Option<u64>, Option<block::ShowAs>),
    rename: bool,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let grid_tab = tab.clone();
    let history_tab = tab.clone();
    let show_tab = tab.clone();
    let rename_tab = tab.clone();
    // A query's block can be renamed (phase 12d); commands can't.
    let rename_id = block_id.filter(|_| rename);
    copy_items(menu, tab, ix, format, has_table, window, cx)
        .separator()
        .when_some(rename_id, |menu, id| {
            menu.item(PopupMenuItem::new("Rename query…").on_click(move |_, window, cx| {
                _ = rename_tab.update(cx, |t, cx| t.start_rename(id, window, cx));
            }))
        })
        .item(PopupMenuItem::new("Open in grid").disabled(!has_sql || !has_table).on_click(move |_, _, cx| {
            _ = grid_tab.update(cx, |t, cx| t.open_in_grid(ix, cx));
        }))
        .when(has_table, |menu| {
            let show_tab = show_tab.clone();
            menu.submenu("Show as", window, cx, move |mut submenu, _, _| {
                let current = block_id.zip(shown_as);
                for f in block::ShowAs::ALL {
                    let tab = show_tab.clone();
                    submenu = submenu.item(PopupMenuItem::new(f.label()).checked(current.is_some_and(|(_, s)| s == f)).on_click(move |_, _, cx| {
                        if let Some((id, _)) = current {
                            _ = tab.update(cx, |t, cx| t.set_show_as(id, f, cx));
                        }
                    }));
                }
                submenu
            })
        })
        .when(SHOW_HISTORY, |menu| {
            menu.item(PopupMenuItem::new("Show result history").icon(Icon::new(AppIcon::ResultHistory)).disabled(!has_sql).on_click(move |_, _, cx| {
                _ = history_tab.update(cx, |t, cx| t.show_history(ix, cx));
            }))
        })
}

/// Copy statement / result (in a format) / both: the block bar's Copy ▾,
/// and the head of the block's menu.
fn copy_items(
    menu: PopupMenu,
    tab: WeakEntity<TerminalTab>,
    ix: usize,
    format: CopyFormat,
    has_table: bool,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let item = |label: &str, part: CopyPart, tab: WeakEntity<TerminalTab>| {
        PopupMenuItem::new(label.to_string()).on_click(move |_, _, cx| {
            _ = tab.update(cx, |t, cx| t.copy(ix, part, cx));
        })
    };
    let formats_tab = tab.clone();
    menu.item(item("Copy statement", CopyPart::Statement, tab.clone()))
        .submenu("Copy result", window, cx, move |mut submenu, _, _| {
            for f in CopyFormat::ALL {
                let tab = formats_tab.clone();
                submenu = submenu.item(
                    PopupMenuItem::new(f.label())
                        .checked(f == format)
                        .disabled(f != CopyFormat::Text && !has_table)
                        .on_click(move |_, _, cx| {
                            _ = tab.update(cx, |t, cx| t.copy(ix, CopyPart::Result(f), cx));
                        }),
                );
            }
            submenu
        })
        .item(item("Copy both", CopyPart::Both(format), tab))
}

impl TerminalTab {
    /// Under 90 columns the margin folds into a meta line (phase 18, 3).
    pub(super) fn narrow(&self) -> bool {
        self.columns != 0 && self.columns < NARROW_COLUMNS
    }

    /// The result's copy split button (phase 19), top right of the result
    /// box: ⎘ copies at once in the chosen format; ▾, attached, picks the
    /// format and Include header row. Shown while the result is hovered or
    /// its block selected (⌘C copies the same way), and while it says
    /// "Copied as TSV". The block's ⋯ menu keeps every copy too.
    fn result_copy(&self, ix: usize, block: &Block, selected: bool, group: SharedString, cx: &Context<Self>) -> Option<AnyElement> {
        if !block.has_result() || block.is_running() {
            return None;
        }
        let theme = cx.theme();
        let id = block.id as usize;
        let format = self.copy_format;
        let header = self.copy_header;
        let has_table = block.table.is_some();
        let copied = self.just_copied(block.id);
        let main = match copied {
            Some(f) => Button::new(("terminal-result-copy", id))
                .ghost()
                .xsmall()
                .icon(Icon::new(AppIcon::Copied).text_color(theme.success))
                .child(div().text_color(theme.success).child(format!("Copied as {}", f.label())))
                .accessibility_label(format!("Copied as {}", f.label())),
            None => Button::new(("terminal-result-copy", id))
                .ghost()
                .xsmall()
                .icon(Icon::new(AppIcon::Copy))
                .accessibility_label(format!("Copy result as {}", format.label()))
                .tooltip(format!("Copy as {} · {}", format.label(), key("⌘C", "Ctrl+C"))),
        }
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.copy_result(ix, cx);
        }));
        let menu_tab = cx.weak_entity();
        let caret = Button::new(("terminal-result-copy-format", id))
            .ghost()
            .xsmall()
            .icon(Icon::new(AppIcon::Expanded))
            .accessibility_label("Copy format")
            .dropdown_menu(move |mut menu, _, _| {
                for f in CopyFormat::ALL {
                    let tab = menu_tab.clone();
                    let note = f.note();
                    let label = if note.is_empty() { f.label().to_string() } else { format!("{} · {note}", f.label()) };
                    menu = menu.item(PopupMenuItem::new(label).checked(f == format).disabled(f != CopyFormat::Text && !has_table).on_click(move |_, _, cx| {
                        _ = tab.update(cx, |t, cx| {
                            t.set_copy_format(f, cx);
                            t.copy_result(ix, cx);
                        });
                    }));
                }
                let tab = menu_tab.clone();
                menu.separator().item(PopupMenuItem::new("Include header row").checked(header).on_click(move |_, _, cx| {
                    _ = tab.update(cx, |t, cx| t.toggle_copy_header(cx));
                }))
            });
        let shown = selected || copied.is_some();
        Some(
            h_flex()
                .absolute()
                .top(rems(0.2667))
                .right(rems(0.2667))
                .rounded(theme.radius)
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .font_family(theme.font_family.clone())
                .when(!shown, |d| d.invisible().group_hover(group, |s| s.visible()))
                .child(main)
                // The split's hairline (a documented 1 px hairline).
                .child(div().w(gpui_kit::px(1.)).h(rems(1.0667)).bg(theme.border))
                .child(caret)
                .into_any_element(),
        )
    }

    /// Run 9: the blocks to draw as spacers this frame, with the height
    /// each had last frame: those wholly more than a viewport above or
    /// below what shows. Never the last block (it runs and grows), the
    /// selected one, one with its menu, the find bar's or a card's, nor
    /// any while the find bar is open (it scrolls to matches), nor one
    /// found on screen as a spacer last frame.
    ///
    /// Run 10: the scroll container records each block's bounds before its
    /// scroll offset applies, so they are shifted by the offset here before
    /// they are compared with the viewport (unshifted, every block two
    /// viewports below the top of the transcript was a spacer wherever it
    /// was scrolled: the blank gap above the last block at the foot).
    pub(super) fn offscreen_spacers(&self) -> HashMap<u64, Pixels> {
        let mut out = HashMap::new();
        if self.draw_all_blocks || self.search.is_some() || self.blocks.len() < 2 {
            return out;
        }
        let view = self.scroll.bounds();
        if view.size.height <= gpui_kit::px(0.) {
            return out;
        }
        let (top, bottom) = (view.top() - view.size.height, view.bottom() + view.size.height);
        let last = self.blocks.last().map(|b| b.id);
        let selected = self.selected.and_then(|i| self.blocks.get(i)).map(|b| b.id);
        let menu = self.copy_menu.as_ref().and_then(|_| self.selected).and_then(|i| self.blocks.get(i)).map(|b| b.id);
        let pending = self.pending_confirm().map(|(id, ..)| id);
        let running = self.running.as_ref().map(|r| r.block);
        let seen = self.spacers_seen.borrow();
        let shift = self.scroll.offset().y;
        for (id, item) in &self.block_items {
            if [last, selected, menu, pending, running].contains(&Some(*id)) || seen.contains(id) {
                continue;
            }
            let Some(b) = self.scroll.bounds_for_item(*item) else { continue };
            if b.size.height > gpui_kit::px(0.) && (b.bottom() + shift < top || b.top() + shift > bottom) {
                out.insert(*id, b.size.height);
            }
        }
        out
    }

    /// The block's transaction state and write bar (phase 19): `ix` is its
    /// index in `self.blocks`; the transaction after it is the next block's
    /// at its prompt, or the terminal's now for the last one.
    pub(super) fn block_txn(&self, ix: usize, block: &Block, cx: &App) -> (Option<block::TxnState>, Option<block::WriteBar>) {
        let at = |j: usize| match self.blocks.get(j) {
            Some(next) => next.at.as_ref().map_or(TxnShown::Idle, |a| a.txn),
            // As the line reads it (a headless test's simulated one too).
            None => self.line_now(cx),
        };
        let mut after = at(ix + 1);
        // A write in a transaction that later failed can't commit (master
        // query list B7, 13 Dec): follow the same transaction forward.
        if matches!(after, TxnShown::Open { .. }) && block.txn_end.is_none() {
            let mut j = ix + 1;
            while j < self.blocks.len() {
                match at(j + 1) {
                    TxnShown::Failed => {
                        after = TxnShown::Failed;
                        break;
                    }
                    TxnShown::Open { .. } => j += 1,
                    TxnShown::Idle => break,
                }
            }
        }
        block::txn_state(block, self.block_writes(block), after)
    }

    /// Every block's piece of the transaction line (TL1–TL14) and the open
    /// transaction for the prompt's tail.
    pub fn txn_lines(&self, cx: &App) -> block::TxnLines {
        let states: Vec<_> = self.blocks.iter().enumerate().map(|(ix, b)| self.block_txn(ix, b, cx)).collect();
        block::txn_lines(&self.blocks, &states, self.line_now(cx), self.engine)
    }

    /// Phase 19 (board "Query statuses"): a block's margin holds only who,
    /// when and state, one 18 px line each.
    /// - Who, once an agent worked here (Jnana's own always): the You badge,
    ///   or the agent's bot badge (it opens AgentDetails) and its name, which
    ///   shows its step on the Agent page (ShowStep, dotted underline).
    /// - When: the clock, then ◷ and the run time in steel blue, which never
    ///   carries a status.
    /// - State: the glyph and words ([`Self::block_status`]).
    ///
    /// The step line and the Dry run, Ran after your OK and Always allowed
    /// tags are gone: the line under the result says them.
    ///
    /// - Waiting (phase 18, 13 Dec, the user's call): a block with a
    ///   pending card under it (`pending`: Run anyway, the Commit bar while
    ///   an agent waits on your transaction) adds the two still ochre bars
    ///   and "Waiting for you" after any status it has ("○ Uncommitted",
    ///   then "Waiting for you"); never twice.
    fn block_margin(&self, ix: usize, block: &Block, by: RunBy, kinds: bool, pending: bool, cx: &Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let mut out: Vec<AnyElement> = Vec::new();
        // 17i: the registered name the block was made under ("RaviBot").
        // Run 7 (B2): the registered name, a guest's included (the block's
        // own, else the one the app gave for its program), never the
        // program's while a name is known.
        let name = block
            .agent
            .as_ref()
            .map(|a| self.block_agent_shown(a))
            .or_else(|| self.agent_display_name())
            .unwrap_or_else(|| self.held_write_agent());
        let ink = |t: &'static str| div().flex_none().text_color(theme.foreground).font_weight(FontWeight::MEDIUM).child(t);
        let you = || margin_line(theme).child(jnana_ui::YouMark::new(format!("terminal-you-{}", block.id))).child(ink("You"));
        if kinds || by == RunBy::Jnana {
            match by {
                RunBy::You => out.push(you().into_any_element()),
                RunBy::Agent => out.push(margin_line(theme).child(self.agent_who(block, &name, cx)).into_any_element()),
                RunBy::Assisted => {
                    out.push(you().into_any_element());
                    out.push(margin_line(theme).child("with").child(self.agent_who(block, &name, cx)).into_any_element());
                }
                RunBy::Jnana => out.push(margin_line(theme).child(div().font_weight(FontWeight::MEDIUM).child("Jnana")).into_any_element()),
            }
        }
        // When: the clock, and the run time beside it.
        let ran = (block.mark != Mark::Running && !block.statements.is_empty()).then(|| {
            h_flex()
                .flex_none()
                .gap(rems(0.2667))
                .text_color(jnana_ui::Accent::RunTime.color(cx))
                .child(div().flex_none().child("◷"))
                .child(div().flex_none().child(prompt::duration(block.elapsed)))
        });
        if block.finished.is_some() || ran.is_some() {
            // Run 8: the time is what you waited; the server's own time
            // (and where the rest went) is in its tooltip.
            let tip = block.took.clone().or_else(|| block.server.map(|s| format!("{} on the server", prompt::duration(s))));
            let line = margin_line(theme)
                .children(block.finished.map(|at| div().flex_none().child(at.format("%H:%M:%S").to_string())))
                .children(ran);
            out.push(match tip {
                Some(tip) => line
                    .id(("terminal-block-time", block.id))
                    .test_support()
                    .aria_label(tip.clone())
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .into_any_element(),
                None => line.into_any_element(),
            });
        }
        if let Some(status) = self.block_status(ix, block, cx) {
            out.push(status);
        }
        // A run your open transaction holds: its ticking clock under
        // "Waiting for you", where the margin has room for it (Run 7).
        if block.mark == Mark::Running && self.run_blocked(block.id) {
            let elapsed = self.running.as_ref().filter(|r| r.block == block.id).map(|r| r.started.elapsed()).unwrap_or_default();
            out.push(
                margin_line(theme)
                    .id(("terminal-block-wait-clock", block.id))
                    .test_support()
                    .aria_label(format!("Waiting {}", prompt::clock(elapsed)))
                    .text_color(jnana_ui::Accent::RunTime.color(cx))
                    .child(div().flex_none().child("◷"))
                    .child(div().flex_none().font_features(jnana_ui::tabular_figures()).child(prompt::clock(elapsed)))
                    .into_any_element(),
            );
        }
        // Board WC5: under a run's own state, what was decided on its card
        // ("Allowed · 18:40", "Always allowed · 18:41"); a block that never
        // ran says it as its state (block_status).
        if block.mark != Mark::Cancelled
            && let Some(decided) = block.decided.clone()
        {
            out.push(
                margin_line(theme)
                    .id(("terminal-block-decided", block.id))
                    .test_support()
                    .aria_label(decided.clone())
                    .child(div().flex_none().text_color(theme.muted_foreground).font_weight(FontWeight::MEDIUM).child(decided))
                    .into_any_element(),
            );
        }
        // Its status already is Waiting for you when the card asks about
        // this very statement (it hasn't run): never the line twice.
        let status_waits = self.pending_confirm().is_some_and(|(id, ..)| id == block.id);
        if pending && !status_waits {
            out.push(
                margin_line(theme)
                    .id(("terminal-block-waiting", block.id))
                    .test_support()
                    .aria_label("Waiting for you")
                    .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Waiting).with_word("Waiting for you", theme.warning))
                    .into_any_element(),
            );
        }
        out
    }

    /// The agent in a margin: its bot badge opens AgentDetails; its name
    /// shows its step on the Agent page (ShowStep), underlined dotted, with
    /// the step in its accessible label ("code run c4, step 6"). A block
    /// with no page step names the agent the same way, without the link.
    fn agent_who(&self, block: &Block, name: &str, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let mark = self.agent_details(format!("terminal-agent-{}", block.id), name, AgentTrigger::Mark, cx);
        let words = |d: gpui_kit::Div| d.flex_none().text_color(theme.foreground).font_weight(FontWeight::MEDIUM).child(name.to_string());
        let step = block.agent.as_ref().and_then(|a| a.step.map(|s| (s, CodeRunStep::step_label(a.code_run.as_ref(), Some(s)).unwrap_or_default())));
        let name_el = match step {
            Some((step, label)) => Button::new(("terminal-step", block.id as usize))
                .text()
                .xsmall()
                .accessibility_label(format!("{name}, {label}"))
                // The canvas draws it dotted; GPUI's underline is solid or
                // wavy, so it is solid in the faint rule colour.
                .child(words(meta_text(div(), theme)).underline().text_decoration_color(rule_color(theme)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(TerminalEvent::ShowStep(step));
                }))
                .into_any_element(),
            None => words(div()).into_any_element(),
        };
        h_flex().flex_none().gap(rems(0.4)).items_center().child(mark).child(name_el).into_any_element()
    }

    /// A scroll event over block `block`'s wide result, after its own
    /// sideways scroller took the horizontal part (QA P20-10). Each gesture
    /// keeps the axis it started on: a sideways one (|dx| > |dy|, or
    /// Shift+wheel) stops here, so the transcript doesn't drift up or down,
    /// and at the grid's edge its leftover never turns into vertical
    /// motion; an up-and-down one goes on to the transcript. A gesture ends
    /// with a new one's start or 150 ms without events.
    fn scroll_over_result(&mut self, block: u64, x: &gpui_kit::ScrollHandle, ev: &gpui_kit::ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        const GAP: std::time::Duration = std::time::Duration::from_millis(150);
        let d = ev.delta.pixel_delta(window.line_height());
        let now = std::time::Instant::now();
        // Shift+wheel: a wheel's only axis, sideways (macOS already sends
        // it as dx).
        let zero = gpui_kit::px(0.);
        let shifted = ev.modifiers.shift && d.x == zero && d.y != zero;
        let fresh = ev.touch_phase == gpui_kit::TouchPhase::Started || self.x_gesture.is_none_or(|(b, last, _)| b != block || now.duration_since(last) > GAP);
        if fresh {
            self.x_gesture = Some((block, now, shifted || d.x.abs() > d.y.abs()));
        } else if let Some(g) = self.x_gesture.as_mut() {
            g.1 = now;
        }
        let sideways = self.x_gesture.is_some_and(|(_, _, s)| s);
        if shifted {
            let (offset, max) = (x.offset(), x.max_offset());
            let to = (offset.x + d.y).clamp(-max.x, gpui_kit::px(0.));
            if to != offset.x {
                x.set_offset(gpui_kit::point(to, offset.y));
                cx.notify();
            }
        }
        if sideways {
            cx.stop_propagation();
        }
    }

    /// The state line (phase 19, ER5/ER6): the spinner and ticking time
    /// while it runs, two ochre bars while it waits on you, ⊘ when refused,
    /// cancelled or not run; otherwise its transaction state
    /// ([`block::txn_state`]): ○ Uncommitted ochre, ✓✓ Committed or
    /// Autocommitted, ↺ Rolled back rose, × Failed and × Can't commit red,
    /// ○ In transaction with muted words. Marks from the shared
    /// [`jnana_ui::StateMark`] map, each with its word.
    fn block_status(&self, ix: usize, block: &Block, cx: &Context<Self>) -> Option<AnyElement> {
        use block::TxnState;
        use jnana_ui::{MarkKind, StateMark};
        let theme = cx.theme();
        let waits = self.pending_confirm().is_some_and(|(id, ..)| id == block.id);
        let line = margin_line(theme).id(("terminal-block-state", block.id)).test_support();
        let line = match block.mark {
            _ if waits => line.aria_label("Waiting for you").child(StateMark::new(MarkKind::Waiting).with_word("Waiting for you", theme.warning)),
            // Your open transaction holds what it needs (a row lock): the
            // waiting mark, as a held write's; its clock still runs, on its
            // own line under it (block_margin; Run 7: beside the words it
            // was clipped by the margin column).
            Mark::Running if self.run_blocked(block.id) => line.aria_label("Waiting for you").child(StateMark::new(MarkKind::Waiting).with_word("Waiting for you", theme.warning)),
            Mark::Running => {
                // ER5: the one spinner and the ticking clock, steel blue,
                // tabular; it becomes the end state's mark the frame it ends.
                let elapsed = self.running.as_ref().filter(|r| r.block == block.id).map(|r| r.started.elapsed()).unwrap_or_default();
                let time = jnana_ui::Accent::RunTime.color(cx);
                line.aria_label(format!("Running · {}", prompt::clock(elapsed)))
                    .child(StateMark::new(MarkKind::Running))
                    .child(div().flex_none().text_color(time).font_features(jnana_ui::tabular_figures()).child(prompt::clock(elapsed)))
            }
            Mark::Refused => line.aria_label("Refused").child(StateMark::new(MarkKind::Refused).with_word("Refused", theme.warning)),
            // Boards WC, AN: a card's outcome is the block's own state
            // ("⊘ Denied · 18:42" in red, "⊘ Not run · no answer").
            Mark::Cancelled if let Some(decided) = block.decided.clone() => {
                let ink = if decided.starts_with(super::approval::DENIED_WORD) { theme.danger } else { theme.muted_foreground };
                line.aria_label(decided.clone()).child(StateMark::new(MarkKind::NotRun).with_word(decided, ink))
            }
            Mark::Cancelled => {
                let not_run = block.denied || block.lines.first().is_some_and(|l| l.text.starts_with("Not run"));
                let word = if not_run { "Not run" } else { "Cancelled" };
                line.aria_label(word).child(StateMark::new(MarkKind::NotRun).with_word(word, theme.muted_foreground))
            }
            Mark::Ok | Mark::Error => {
                let state = self.block_txn(ix, block, cx).0?;
                let ink = match state {
                    TxnState::Uncommitted => theme.warning,
                    TxnState::Committed | TxnState::Autocommitted => theme.success,
                    TxnState::RolledBack => jnana_ui::Accent::RolledBack.color(cx),
                    TxnState::Failed | TxnState::CantCommit => theme.danger,
                    TxnState::InTransaction => theme.muted_foreground,
                };
                // The terminal names every state (the user's call, ER5/ER6):
                // the commits are the shared ✓✓ pair and their word, always,
                // no hover reveal. Heard with its time: "Committed · 3.4 s".
                let said = match state {
                    TxnState::Committed | TxnState::Autocommitted => format!("{} · {}", state.words(), prompt::duration(block.elapsed)),
                    _ => state.words().to_string(),
                };
                line.aria_label(said).child(StateMark::new(txn_mark(state)).with_word(state.words(), ink))
            }
        };
        Some(line.into_any_element())
    }

    /// The title · reason line (4): the query's name in Inter 13 semibold,
    /// the agent's reason after it, muted and regular, one line with an
    /// ellipsis. The user's own named statement has Rename at the right
    /// (phase 12d), and a field in its place while renaming.
    fn title_line(&self, block: &Block, by: RunBy, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let id = block.id;
        if let Some((_, field, _)) = self.renaming.as_ref().filter(|(b, ..)| *b == id) {
            return Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .pb(rems(0.2667))
                    .font_family(theme.font_family.clone())
                    .child(div().w(rems(20.)).child(Input::new(field).xsmall()))
                    .child(
                        Button::new(("terminal-name-jnana", id as usize))
                            .ghost()
                            .xsmall()
                            .label("Let Jnana name it")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.renaming = None;
                                this.rename_block(id, None, cx);
                                this.focus_prompt(window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        let agent = block.agent.as_ref().filter(|_| matches!(by, RunBy::Agent | RunBy::Assisted));
        // Phase 19: your statements show their name too, Jnana's generated
        // one unless you gave one; BEGIN, COMMIT and ROLLBACK are never named.
        let control = !block.statements.is_empty() && block.statements.iter().all(|s| crate::names::is_command(s));
        // Jnana's COMMIT alone on its block (a read sat between it and the
        // write) is named "Commit", as the Agent panel names it.
        let title = if block.jnanas_commit() {
            Some("Commit".to_string())
        } else {
            block.name.as_ref().filter(|_| !control).map(|n| n.text.clone()).filter(|_| agent.is_some() || !block.is_running())
        };
        // The reason, unless it says the same as the name (board
        // TerminalRules); ran without asking, whose allowance it was.
        let mut reason = agent.map(|a| a.reason.clone()).filter(|r| !r.is_empty());
        if let (Some(t), Some(r)) = (title.as_ref(), reason.as_ref())
            && crate::names::reason_repeats_name(t, r)
        {
            reason = None;
        }
        let allowance = agent.and_then(|a| a.always_allowed.clone()).map(|how| how.strip_prefix("Always allowed").map(|r| r.trim_start_matches([' ', '·']).to_string()).unwrap_or(how)).filter(|r| !r.is_empty());
        let reason = reason.or(allowance).or_else(|| (by == RunBy::Jnana).then(|| "From your change in Terminal settings".to_string()));
        if title.is_none() && reason.is_none() {
            return None;
        }
        let rename = (by == RunBy::You && title.is_some()).then(|| {
            Button::new(("terminal-name-rename", id as usize)).ghost().xsmall().text_color(theme.muted_foreground).child("Rename").on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start_rename(id, window, cx);
            }))
        });
        Some(
            prose_text(h_flex(), theme)
                .w_full()
                .gap(rems(0.8))
                .items_center()
                .whitespace_nowrap()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(rems(0.8))
                        .overflow_hidden()
                        .children(title.map(|t| div().flex_none().max_w_full().truncate().text_color(theme.foreground).font_weight(FontWeight::SEMIBOLD).child(t)))
                        .children(reason.map(|r| div().min_w_0().truncate().text_color(theme.muted_foreground).child(r))),
                )
                .children(rename)
                .into_any_element(),
        )
    }

    /// The margin beside a card or the agent's line (phase 18, 8, 10): the
    /// agent's mark (it opens AgentDetails) and name, then the ochre ring
    /// and "Waiting for you" when it waits on you. Nothing under 90 columns
    /// (the card says who asks).
    pub(super) fn card_margin(&self, id: &str, name: &str, waits: bool, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        if self.narrow() {
            return div().into_any_element();
        }
        margin_column(theme)
            .pt(rems(0.8))
            .child(margin_line(theme).child(self.agent_details(id.to_string(), name, AgentTrigger::MarkAndName, cx)))
            .when(waits, |d| d.child(margin_line(theme).child(waiting_mark()).child(div().text_color(theme.warning).child("Waiting for you"))))
            .into_any_element()
    }

    /// An agent's note in the transcript (a saved-code step, canvas Code
    /// runs): the margin of an agent block, and "✓ {text}" in prose.
    fn render_agent_note(&self, ix: usize, block: &Block, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let text = block.agent.as_ref().map(|a| a.reason.clone()).unwrap_or_default();
        let margin = self.block_margin(ix, block, RunBy::Agent, true, false, cx);
        let (margin, folded) = if self.narrow() { (None, Some(fold_margin(margin, theme))) } else { (Some(margin), None) };
        h_flex()
            .id(("terminal-note", block.id as usize))
            .items_start()
            .gap_3()
            .px_4()
            .pt(rems(0.6667))
            .pb_3()
            .border_t_1()
            .border_color(theme.border)
            .children(margin.map(|m| margin_column(theme).children(m)))
            .child(
                v_flex().flex_1().min_w_0().children(folded.flatten()).child(
                    prose_text(h_flex(), theme)
                        .gap(rems(0.4))
                        .child(div().flex_none().text_color(theme.success).font_weight(FontWeight::SEMIBOLD).child("✓"))
                        .child(div().min_w_0().whitespace_normal().text_color(theme.foreground).child(text)),
                ),
            )
            .into_any_element()
    }

    /// The agent's own input line, above the user's prompt (phase 9
    /// decision 6): a pill with its name, `❯`, its next input, and where it
    /// came from when recalled from history.
    fn render_agent_line(&self, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let line = self.agent_line()?;
        // A guest's line in your own terminal names it (AN5).
        let name = self.card_agent_shown()?;
        let theme = cx.theme();
        // Phase 18 (14): while it types, the part typed so far, coloured as
        // the whole (final) statement colours it.
        let styles = self.sql_styles(&line.text, theme);
        let text = line.shown_text().to_string();
        let len = text.len();
        let (query_size, query_h) = query_type(theme);
        // Phase 18 (10): the agent's line has the blue ❯ and, recalled from
        // history, says so at the right; its margin names the agent and
        // what the line is.
        let recalled = line.from_history.map(|by| {
            meta_text(h_flex(), theme)
                .flex_none()
                .h(query_h)
                .gap(rems(0.4))
                .pl_3()
                .items_center()
                .text_color(theme.muted_foreground)
                .child(div().px(rems(0.2667)).border_1().border_color(theme.border).rounded(theme.radius).child("⌃R"))
                .child(format!("from history · {}", by.label(&name)))
        });
        let waits = self.collab.approval.is_some();
        // Board "the agent types": "typing" while it types in.
        let what = if waits {
            None
        } else if line.typing_since.is_some() {
            Some("typing")
        } else {
            Some("next input")
        };
        let narrow = self.narrow();
        let margin = (!narrow).then(|| {
            margin_column(theme)
                .pt(rems(0.1333))
                .child(margin_line(theme).child(self.agent_details("terminal-line-agent", &name, AgentTrigger::MarkAndName, cx)))
                .children(what.map(|w| margin_line(theme).child(w)))
                .when(waits, |d| d.child(margin_line(theme).child(waiting_mark()).child(div().text_color(theme.warning).child("Waiting for you"))))
        });
        // Narrow: who and what on one meta line above the statement, from
        // the first frame.
        let folded = narrow.then(|| {
            meta_text(h_flex(), theme)
                .gap(rems(0.4))
                .items_center()
                .text_color(theme.muted_foreground)
                .child(self.agent_details("terminal-line-agent", &name, AgentTrigger::MarkAndName, cx))
                .children(what.map(|w| div().child(format!("· {w}"))))
                .when(waits, |d| d.child(waiting_mark()).child(div().text_color(theme.warning).child("Waiting for you")))
        });
        let _ = line_h;
        // Its title · reason, whole from the first frame (as the block's
        // title line will show them).
        // WC: while its card waits the reason is the card's line, not
        // repeated here.
        let reason = line.reason.clone().filter(|_| !waits);
        let described = (line.title.is_some() || reason.is_some()).then(|| {
            prose_text(h_flex(), theme)
                .w_full()
                .min_w_0()
                .gap(rems(0.8))
                .items_center()
                .whitespace_nowrap()
                .overflow_hidden()
                .children(line.title.clone().map(|t| div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(t.clone()).test_text(t)))
                .children(reason.map(|r| div().min_w_0().truncate().text_color(theme.muted_foreground).child(r.clone()).test_text(r)))
        });
        let statement = div()
            .flex_1()
            .min_w_0()
            .whitespace_normal()
            .text_color(theme.foreground)
            .child(StyledText::new(text.clone()).with_highlights(highlight::slice(&styles, 0..len)))
            // Headless tests read what this frame painted.
            .test_text(text)
            .id("terminal-agent-statement");
        Some(
            h_flex()
                .id("terminal-agent-line")
                .items_start()
                .gap_3()
                .px_4()
                .pt(rems(0.6667))
                .pb(rems(0.6667))
                .border_t_1()
                .border_color(theme.border)
                .children(margin)
                .child(
                    v_flex().flex_1().min_w_0().children(folded).children(described).child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(query_size)
                            .line_height(query_h)
                            .child(h_flex().flex_none().h(query_h).items_center().child(cursor_mark(theme.primary, true)))
                            .child(statement)
                            .children(recalled),
                    ),
                )
                .into_any_element(),
        )
    }

}

impl TerminalTab {
    /// An agent's terminal: whose tab it is, Stop while it runs, and
    /// Release while the agent holds the connection (canvas AgentStrip).
    /// Connected: "{name} is working in this tab", tinted. Not connected
    /// (it left, or the tab came back with its connection): a hollow ring,
    /// "{name} · not connected", on the chrome; the terminal is the user's.
    fn render_agent_strip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        // 17i: the registered name while the agent is here.
        // Run 6: a restored terminal's remembered agent by its registered
        // name ("Qa21Bot · not connected").
        let name = self.agent_display_name().or_else(|| self.memory.last.as_ref().map(|l| l.shown_name().to_string()))?;
        let connected = self.agent.is_some() && self.agent_connected;
        // Its AgentMark opens AgentDetails (the name in the sentence stays
        // words). While a code run of it lives here, a RunMark before the
        // state chip (canvas EntryPoints: the strip's RunMark chip): the
        // waiting colour while the run waits for you.
        let mark = connected.then(|| self.agent_details("terminal-strip-agent", &name, AgentTrigger::Mark, cx));
        let theme = cx.theme();
        // Phase 18 (2): the run's state in words, after its glyph: the
        // spinner in ink while it runs, the ochre ring while it waits on
        // you.
        // MX1/TK2 (13 Dec, the user's call): while the run waits on you the
        // strip says nothing of it; the block's margin carries Waiting for
        // you, by the card.
        let run_state = self.collab.code_run.as_ref().filter(|_| connected).filter(|run| {
            let (card, ask) = self.collab.code_run_waits(&run.run);
            !(card || ask)
        }).map(|run| {
            h_flex()
                .id("terminal-strip-run")
                .flex_none()
                .gap(rems(0.4))
                .items_center()
                .whitespace_nowrap()
                .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).tight())
                .child(div().text_color(theme.foreground).child(format!("Running code · step {}", run.step)))
                // Observed, so headless tests find the run's state on the strip.
                .test_support()
        });
        // Run 12e (2): after the user's Esc on its open the agent isn't
        // working here, whatever its client says; Retry's open ends it.
        let stopped = connected && self.stopped_by_user();
        let copy = if stopped {
            super::last_agent::strip_stopped_copy(&name, &self.connection_name(cx))
        } else {
            super::last_agent::strip_copy(&name, connected)
        };
        let access: Option<SharedString> = self.agent.as_ref().filter(|_| connected).map(|agent| {
            if agent.read_only {
                "Read only".into()
            } else if agent.ask_writes {
                "Ask before writes".into()
            } else {
                "Read and write".into()
            }
        });
        // The app's note for the agent (board f2/f3: "reconnected this
        // terminal at 16:45 and is working in it."), after its name.
        // Run 9: while the app holds it, what it waits for, in the app's
        // words ("Qa26Bot is waiting for you to close Preferences").
        let hold = self.collab.hold_words.clone().filter(|_| connected);
        let note = self.strip_note().filter(|_| !stopped);
        let (lead_text, rest) = match (hold, note) {
            (Some(words), _) => (if words.ends_with('.') { words } else { format!("{words}.") }, String::new()),
            (None, Some(note)) => (name.clone(), format!(" {note}")),
            (None, None) => (copy.lead.clone(), copy.rest.clone()),
        };
        let lead = lead_text.len();
        let text = format!("{lead_text}{rest}");
        let len = text.len();
        let highlights = vec![
            (0..lead, HighlightStyle { color: Some(theme.foreground), font_weight: copy.gone.then_some(FontWeight::MEDIUM), ..Default::default() }),
            (lead..len, HighlightStyle { color: Some(if copy.gone { theme.muted_foreground } else { theme.foreground }), ..Default::default() }),
        ];
        Some(
            // Phase 18 (2): one 32 px line on the chrome, no tint; the
            // agent's mark is its only blue.
            h_flex()
                .flex_none()
                .items_center()
                .gap(rems(0.6667))
                .h(rems(2.1333))
                .pl_4()
                .pr_3()
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.title_bar)
                .font_family(theme.font_family.clone())
                .text_size(rems(META_SIZE))
                .when(copy.gone, |d| d.child(hollow_ring(theme).border_color(theme.muted_foreground)))
                .children(mark.map(|m| div().flex_none().child(m)))
                // Phase 19 (canvas P8, WR1): the agent's own Autocommit mode
                // here, a quiet word next to its name.
                .children(self.own_agent_autocommit(cx).filter(|_| connected).map(|on| {
                    div().id("terminal-strip-autocommit").flex_none().whitespace_nowrap().text_color(theme.muted_foreground).child(autocommit_word(on)).test_support()
                }))
                .child(
                    div()
                        .id("terminal-strip-words")
                        .test_support()
                        .aria_label(text.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(StyledText::new(text).with_highlights(highlights)),
                )
                // The agent's state ("Working · step 21", "Code run c4
                // completed", "stopped by you"), pushed by the app; while a
                // run lives here, its own state in words.
                .children(run_state)
                // QA pass 4 (I08): the state, chips and buttons keep their
                // width and the sentence gives way first; narrow, the
                // access words go (the Agent page still says them).
                // Not while it waits on you (MX1): the margin says that.
                .children(self.agent_chip.as_ref().filter(|c| connected && self.collab.code_run.is_none() && c.tone != jnana_ui::agent_status::AgentTone::Waiting).map(|c| div().flex_none().child(jnana_ui::agent_status::agent_chip(c, cx))))
                // What you always allow here: the agent's chip, then yours.
                .children(if connected { self.render_allow_chips(cx).into_iter().map(|c| div().flex_none().child(c)).collect() } else { Vec::new() })
                .children(access.filter(|_| !self.narrow()).map(|a| div().flex_none().whitespace_nowrap().text_color(theme.muted_foreground).child(a)))
                // 17c (decision 22): while a code run lives here, its Stop
                // (one click, as today) in place of Stop statement; the app
                // stops the run, which cancels its statement here.
                .when_some(self.collab.code_run.as_ref().filter(|_| connected).map(|r| r.run.clone()), |d, run| {
                    d.child(
                        Button::new("agent-stop-run")
                            .outline()
                            .xsmall()
                            .label("Stop code run")
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(TerminalEvent::StopCodeRun { run: run.clone() }))),
                    )
                })
                .when(self.running.is_some() && self.agent.is_some() && !(connected && self.collab.code_run.is_some()), |d| {
                    d.child(
                        Button::new("agent-stop")
                            .outline()
                            .xsmall()
                            .label("Stop statement")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                })
                // ⋯: Show on the Agent page, then (while the agent holds the
                // connection) Release connection…, which only asks: the app
                // opens the Agent page's confirmation. Release never happens
                // from the strip directly.
                .child({
                    let (show, release) = (cx.entity().downgrade(), cx.entity().downgrade());
                    let holds = self.memory.holds;
                    Button::new("agent-strip-more")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(AppIcon::More))
                        .accessibility_label(format!("More for {name}"))
                        .dropdown_menu(move |menu, _, _| {
                            let (show, release) = (show.clone(), release.clone());
                            menu.item(PopupMenuItem::new("Show on the Agent page").on_click(move |_, _, cx| {
                                _ = show.update(cx, |_, cx| cx.emit(TerminalEvent::ShowOnAgentPage));
                            }))
                            .when(holds, |menu| {
                                menu.separator().item(jnana_ui::agent_status::release_menu_item(move |_, _, cx| {
                                    _ = release.update(cx, |_, cx| cx.emit(TerminalEvent::RequestRelease));
                                }))
                            })
                        })
                })
                .into_any_element(),
        )
    }

    /// "Rolled back when the connection closed": one faint line after the
    /// block it follows (14l), in the opening lines' font and indent.
    fn render_rolled_back(&self, after: Option<u64>, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let note = self.memory.rolled_back.as_ref().filter(|n| n.after == after)?;
        // Canvas TX4: Jnana's ROLLBACK already joined that block, with why.
        if self.blocks.iter().any(|b| Some(b.id) == after && b.joined.iter().any(|j| j.by == block::LineBy::Jnana)) {
            return None;
        }
        let theme = cx.theme();
        let _ = line_h;
        // Phase 18: Jnana's sentence in prose, muted, after a hairline.
        Some(
            h_flex()
                .gap_3()
                .px_4()
                .pt(rems(0.6667))
                .pb_3()
                .border_t_1()
                .border_color(theme.border)
                .when(!self.narrow(), |d| d.child(margin_column(theme)))
                .child(prose_text(div(), theme).flex_1().min_w_0().whitespace_normal().text_color(theme.muted_foreground).child(note.text.clone()))
                .into_any_element(),
        )
    }
}

impl Render for TerminalTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let line_h = theme.mono_font_size * LINE_HEIGHT;
        // psql `\x auto` and the right prompt follow the transcript's width
        // in characters (the tab is at most the window's width; the gutter
        // and padding aside).
        let rem = window.rem_size();
        // Phase 18 (14), QA: the agent's line shows what the clock says is
        // typed, and asks for the next frame until all of it shows.
        if self.type_agent_line(cx) {
            window.request_animation_frame();
        }
        // Phase 20: an arriving block's flash is drawn from the clock too.
        if self.arrival_look().is_some_and(|(_, look)| look.moving) {
            window.request_animation_frame();
        }
        self.sync_quoted_ink(cx);
        self.keep_at_foot(rem);
        let area = window.viewport_size().width - rem * 3.;
        self.set_columns((area / (theme.mono_font_size * CHAR_WIDTH)).max(0.) as usize);
        self.sync_offline_placeholder(window, cx);
        // The settings sheet first: it syncs its fields with the console.
        let sheet = self.render_settings_sheet(window, cx);
        // One transcript, as in a terminal: the client's opening lines, the
        // blocks, then the live prompt as the next line. Each is a direct
        // child, so the scroll handle's items are the blocks by index after
        // the opening lines ([`FIRST_BLOCK_ITEM`]).
        self.ensure_ticking(cx);
        // A card was answered or ended: the prompt is back, with the keys if
        // the tab had them.
        if std::mem::take(&mut self.collab.refocus_prompt) && self.collab.approval.is_none() && self.focus.is_focused(window) {
            cx.defer_in(window, |this, window, cx| this.focus_prompt(window, cx));
        }
        let (gate_block, mut gate) = match self.render_gate(cx) {
            Some((block, gate)) => (block, Some(gate)),
            None => (None, None),
        };
        let mut transcript: Vec<AnyElement> = Vec::with_capacity(self.blocks.len() + 3);
        // A rolled-back note rides in its block's item (or the opening
        // lines'), so the scroll handle's items stay one per block.
        let with_note = |item: AnyElement, note: Option<AnyElement>| match note {
            Some(note) => v_flex().child(item).child(note).into_any_element(),
            None => item,
        };
        transcript.push(with_note(self.render_empty(cx).into_any_element(), self.render_rolled_back(None, line_h, cx)));
        let kinds = self.shows_run_kinds();
        let txn_lines = self.txn_lines(cx);
        transcript.extend(self.render_answers(None, line_h, cx));
        // Run 9: a block well out of view (a viewport or more away, by its
        // bounds last frame) is drawn as a spacer of the height it had, so
        // a long transcript costs a frame what the blocks in view cost.
        let spacers = self.offscreen_spacers();
        // Run 10: those found on screen last frame are drawn in full now
        // (offscreen_spacers skipped them); start the next frame's list.
        self.spacers_seen.borrow_mut().clear();
        let mut items: Vec<(u64, usize)> = Vec::with_capacity(self.blocks.len());
        for (ix, b) in self.blocks.iter().enumerate() {
            items.push((b.id, transcript.len()));
            if let Some(h) = spacers.get(&b.id) {
                // Run 10: checked again where it is painted. A jump, a
                // resize or a header that changed height since the bounds
                // it was chosen from can bring it on screen: then it asks
                // for one more frame, which draws it in full, so an idle
                // terminal never keeps a blank where a block should be.
                let (id, seen, scroll, tab) = (b.id, self.spacers_seen.clone(), self.scroll.clone(), cx.entity_id());
                transcript.push(
                    div()
                        .id(("terminal-block-spacer", b.id))
                        .test_support()
                        .w_full()
                        .h(*h)
                        .flex_none()
                        .on_prepaint(move |bounds, window, _| {
                            let view = scroll.bounds();
                            if bounds.bottom() > view.top() && bounds.top() < view.bottom() {
                                let mut seen = seen.borrow_mut();
                                if seen.is_empty() {
                                    window.on_next_frame(move |_, cx| cx.notify(tab));
                                }
                                seen.insert(id);
                            }
                        })
                        .into_any_element(),
                );
                transcript.extend(self.render_answers(Some(b.id), line_h, cx));
                continue;
            }
            let here = if gate_block == Some(b.id) { gate.take() } else { None };
            if b.agent_note {
                // The agent's note (a saved-code step): its margin, and
                // "✓ Saved code …" in prose (one item, as every block).
                transcript.push(self.render_agent_note(ix, b, cx));
                transcript.extend(self.render_answers(Some(b.id), line_h, cx));
                continue;
            }
            let seg = txn_lines.segs.get(ix).cloned().flatten();
            transcript.push(with_note(self.render_block(ix, b, here, kinds, seg, cx), self.render_rolled_back(Some(b.id), line_h, cx)));
            transcript.extend(self.render_answers(Some(b.id), line_h, cx));
        }
        self.block_items = items;
        if let Some(gate) = gate {
            // Its block was cleared (⌘L): the gate stays, above the prompt.
            transcript.push(h_flex().gap_3().px_4().pb_3().when(!self.narrow(), |d| d.child(margin_column(&theme))).child(div().flex_1().min_w_0().child(gate)).into_any_element());
        }
        transcript.extend(self.render_agent_line(line_h, cx));
        transcript.extend(self.render_approval(cx));
        // Boards WC, AN (the user, 16 Dec): while the write card waits the
        // terminal ends at it, the prompt line hidden; the Run box sits
        // under the prompt that holds its statement. Once a card is
        // answered or ends it goes, and the prompt is back.
        if self.collab.approval.is_none() {
            transcript.push(self.render_prompt_line(txn_lines.open.or_else(|| (!self.line_now(cx).is_idle()).then_some((txn_lines.next, block::LineTone::Open))), cx));
        }
        transcript.extend(self.render_run_box(cx));
        // Why ↵ didn't run while not connected, under the prompt, in the
        // opening lines' indent.
        if let Some(note) = self.render_offline_note(cx) {
            transcript.push(
                h_flex()
                    .gap_3()
                    .px_4()
                    .pb_3()
                    .when(!self.narrow(), |d| d.child(margin_column(&theme)))
                    .child(prose_text(div(), &theme).flex_1().min_w_0().text_color(theme.warning).child(note))
                    .into_any_element(),
            );
        }
        let copy_menu = self.copy_menu.as_ref().map(|(menu, at, _)| deferred(anchored().position(*at).child(menu.clone())).with_priority(1));
        let search = self.search.as_ref().map(|(s, _)| s.clone());
        // While a card waits its keys (↵, ⌘↵) outrank the tab's own.
        let context = if self.card_waits() { format!("{} {}", crate::CONTEXT, crate::CARD_CONTEXT) } else { crate::CONTEXT.to_string() };
        v_flex()
            .key_context(context.as_str())
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_card_allow))
            .on_action(cx.listener(Self::on_card_always))
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_new_line))
            .on_action(cx.listener(Self::on_complete))
            .on_action(cx.listener(Self::on_interrupt))
            .on_action(cx.listener(Self::on_history_up))
            .on_action(cx.listener(Self::on_history_down))
            .on_action(cx.listener(Self::on_suggest_right))
            .on_action(cx.listener(Self::on_suggest_take_all))
            .on_action(cx.listener(Self::on_suggest_open))
            .on_action(cx.listener(Self::on_clear))
            .on_action(cx.listener(Self::on_prev_block))
            .on_action(cx.listener(Self::on_next_block))
            .on_action(cx.listener(Self::on_search_history))
            .on_action(cx.listener(Self::on_copy_block))
            .on_action(cx.listener(|this, _: &crate::OpenSettings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, _: &crate::ResetSettings, window, cx| this.reset_settings(window, cx)))
            // Phase 20 (EP7): a click anywhere ends a block's arrival (a
            // click on a block selects it again right after).
            .on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(|this, _, _, cx| this.end_arrival(cx)))
            .size_full()
            .relative()
            .bg(theme.background)
            .text_color(theme.foreground)
            // ER5: the one live status for assistive tech. Its words change
            // once at a statement's start ("Running") and once at its end
            // ("Committed · 3.4 s"), never per tick; nothing drawn.
            .children(self.announced.last().map(|a| div().id("terminal-announce").test_support().aria_label(a.clone()).absolute().size_0().overflow_hidden()))
            .child(self.render_header(cx))
            .children(self.render_reconnect_strip(cx).or_else(|| self.render_agent_strip(cx)))
            .child(
                // The transcript, and the settings sheet beside it.
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(
                                v_flex()
                                    .id("terminal-body")
                                    .size_full()
                                    .py_2()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .font_family(theme.mono_font_family.clone())
                                    .text_size(theme.mono_font_size)
                                    .line_height(line_h)
                                    .on_click(cx.listener(|this, _, window, cx| this.focus_prompt(window, cx)))
                                    .children(transcript),
                            )
                            .when_some(search, |d, s| {
                                // Over the transcript's foot.
                                d.child(div().absolute().left_4().right_4().bottom_2().h(rems(23.75)).child(s))
                            }),
                    )
                    .children(sheet),
            )
            .children(copy_menu)
    }
}

/// The scroll handle's item of the first block: the client's opening lines
/// come before it.
pub(super) const FIRST_BLOCK_ITEM: usize = 1;

#[cfg(test)]
mod tests {
    use super::{failed_txn_what, pid_word, rows_word, short_version_line};
    use jnana_db::Engine;

    #[test]
    fn roll_back_counts_down_to_the_auto_rollback() {
        use std::time::Duration;
        assert_eq!(super::rollback_label(None), ("Roll back".into(), false));
        assert_eq!(super::rollback_label(Some(Duration::from_secs(252))), ("Roll back · 4:12".into(), false));
        assert_eq!(super::rollback_label(Some(Duration::from_millis(60_500))), ("Roll back · 1:01".into(), false));
        assert_eq!(super::rollback_label(Some(Duration::from_secs(60))), ("Roll back · 1:00".into(), true));
        assert_eq!(super::rollback_label(Some(Duration::from_millis(200))), ("Roll back · 0:01".into(), true));
        assert!(super::rollback_tip(Some(Duration::from_secs(42))).contains("back in 0:42 if"));
    }

    /// Canvas P1, P3, P9, TX1: no Commit bar for your own transaction, open
    /// or failed; only while an agent waits on it (its held write, its
    /// wait_transaction).
    #[test]
    fn the_commit_bar_shows_only_while_an_agent_waits() {
        use super::{CommitBar, commit_bar};
        assert_eq!(commit_bar(false, false, true), None, "your open transaction: no bar");
        assert_eq!(commit_bar(false, true, true), None, "your failed transaction: no bar");
        assert_eq!(commit_bar(true, false, true), Some(CommitBar::Open), "a held agent write");
        assert_eq!(commit_bar(true, true, true), Some(CommitBar::Failed), "an agent waits on a failed one: Roll back");
        assert_eq!(commit_bar(true, false, false), None, "nothing open");
    }

    /// Canvas P1, P3, TX1, TX3: the margin's count line and the countdown
    /// in the automatic rollback's last minute only.
    #[test]
    fn the_margin_says_what_the_transaction_holds() {
        use std::time::Duration;
        assert_eq!(super::txn_count_line(2, false, 3, false), "2 writes · 3 rows");
        assert_eq!(super::txn_count_line(1, false, 1, false), "1 write · 1 row");
        assert_eq!(super::txn_count_line(0, true, 0, false), "writes not counted");
        assert_eq!(super::txn_count_line(1, false, 4, true), "1 write · can’t commit");
        assert_eq!(super::rollback_countdown(None), None, "Auto-rollback off");
        assert_eq!(super::rollback_countdown(Some(Duration::from_secs(252))), None, "not in its last minute");
        assert_eq!(super::rollback_countdown(Some(Duration::from_secs(61))), None);
        assert_eq!(super::rollback_countdown(Some(Duration::from_secs(60))).as_deref(), Some("rolls back in 1:00"));
        assert_eq!(super::rollback_countdown(Some(Duration::from_millis(41_200))).as_deref(), Some("rolls back in 0:42"));
    }

    #[test]
    fn untyped_hex_bytes_read_as_binary() {
        use crate::block::SpanKind;
        assert_eq!(super::binary_by_look(SpanKind::Other, " \\xdeadbeef "), SpanKind::Binary);
        assert_eq!(super::binary_by_look(SpanKind::Text, "\\xdeadbeef"), SpanKind::Binary);
        assert_eq!(super::binary_by_look(SpanKind::Text, "\\x"), SpanKind::Text);
        assert_eq!(super::binary_by_look(SpanKind::Text, "\\xyz"), SpanKind::Text);
        assert_eq!(super::binary_by_look(SpanKind::Number, "\\xdead"), SpanKind::Number);
    }

    #[test]
    fn a_failed_transaction_names_its_write_or_says_it() {
        assert_eq!(failed_txn_what(Some(("UPDATE".into(), 3))), "its UPDATE of 3 rows");
        assert_eq!(failed_txn_what(None), "it");
    }

    #[test]
    fn one_row_is_singular() {
        assert_eq!(rows_word(1), "1 row");
        assert_eq!(rows_word(0), "0 rows");
        assert_eq!(rows_word(2), "2 rows");
    }

    #[test]
    fn the_first_line_names_the_server_shortly() {
        let line = |e, v| short_version_line(e, v);
        assert_eq!(line(Engine::Postgres, "PostgreSQL 16.15 on aarch64-apple-darwin23.6.0, compiled by Apple clang"), "PostgreSQL 16.15");
        assert_eq!(line(Engine::Postgres, "PostgreSQL 16.4 (Debian 16.4-1.pgdg120+2) on x86_64-pc-linux-gnu, compiled by gcc"), "PostgreSQL 16.4");
        assert_eq!(line(Engine::Postgres, "PostgreSQL 17.2, compiled by Visual C++"), "PostgreSQL 17.2");
        assert_eq!(line(Engine::MySql, "11.4.4-MariaDB-ubu2404"), "MariaDB 11.4.4");
        assert_eq!(line(Engine::MySql, "8.0.36"), "MySQL 8.0.36");
        assert_eq!(line(Engine::Oracle, "Oracle 23.0.0.0.0"), "Oracle Database 23ai");
        assert_eq!(line(Engine::Oracle, "Oracle 19.3.0.0.0"), "Oracle Database 19c");
        assert_eq!(line(Engine::Oracle, "Oracle"), "Oracle Database");
        assert_eq!((pid_word(Engine::Postgres), pid_word(Engine::MySql), pid_word(Engine::Oracle)), ("pid", "id", "sid"));
    }
}

/// Headless: the agent's name on a block of a step opens that step's
/// answer on the Agent page. No test reaches a server.
#[cfg(test)]
mod ui_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, ElementId, TestAppContext, Window, WindowBounds, WindowOptions, px, size};
    use jnana_connections::ConnectionRegistry;
    use uuid::Uuid;

    use super::{TerminalEvent, TerminalTab};
    use crate::block::{Block, BlockAgent, CodeRunStep, Mark, RunBy};
    use crate::tab::collab::{Ask, AskOutcome};
    use crate::tab::{AgentIdentity, ApprovalAnswer, ApprovalKind, CODE_RUN_ENDED, CODE_RUN_STOPPED};

    /// QA Run 5 C8/C10: the agent's joined `commit;` is drawn in the same
    /// keyword style whether its transaction began in the block (`begin;`
    /// … `commit;`) or earlier (Autocommit off, then `update …;` and the
    /// joined `commit;  -- sent by …`).
    #[gpui_kit::test]
    fn a_joined_end_is_a_keyword_with_or_without_its_begin(cx: &mut TestAppContext) {
        use gpui_kit::component::ActiveTheme as _;
        cx.update(|cx| gpui_kit::init(cx));
        let style_at = |styles: &super::SqlStyles, at: usize| styles.iter().find(|(r, _)| r.contains(&at)).map(|(_, s)| s.clone());
        let with_begin = "begin;\nupdate orders set status = 'paid' where id = 7;\ncommit;  -- sent by Qa21Bot · 18:40:02";
        let without = "update orders set status = 'paid' where id = 7;\ncommit;  -- sent by Qa21Bot · 18:43:13";
        cx.update(|cx| {
            let theme = cx.theme();
            let keyword = theme.highlight_theme.style("keyword").expect("the theme styles keywords");
            let c8 = super::statement_styles(with_begin, jnana_db::Engine::Postgres, theme);
            let c10 = super::statement_styles(without, jnana_db::Engine::Postgres, theme);
            let c8_commit = with_begin.rfind("commit").expect("commit");
            let c10_commit = without.find("commit").expect("commit");
            assert_eq!(style_at(&c8, 0), Some(keyword), "C8: begin; is a keyword");
            assert_eq!(style_at(&c8, c8_commit), Some(keyword), "C8: its commit; is a keyword");
            assert_eq!(style_at(&c10, c10_commit), Some(keyword), "C10: the joined commit; is a keyword too, not plain");
            assert_eq!(style_at(&c10, c10_commit), style_at(&c8, c8_commit), "the same either way");
        });
    }

    /// Live QA (12 Dec): "begin;" and its UPDATE are two rows; the Commit
    /// bar sits under the UPDATE (the transaction's last row), not BEGIN.
    #[test]
    fn the_commit_bar_sits_under_the_transactions_last_row() {
        let blocks: Vec<Block> = [3, 4, 5].into_iter().map(|id| Block::new(id, "shop=#".into(), "SELECT 1;".into())).collect();
        assert_eq!(super::txn_last_block(Some(4), &blocks), Some(5), "BEGIN at 4, UPDATE at 5");
        assert_eq!(super::txn_last_block(Some(5), &blocks), Some(5));
        assert_eq!(super::txn_last_block(None, &blocks), Some(5), "no opening row known: the last");
        assert_eq!(super::txn_last_block(Some(4), &[]), None);
        // Live QA (13 Dec): an agent's dry run in the user's transaction is
        // no row of it; the bar stays under the user's UPDATE.
        let mut with_dry = blocks.clone();
        let mut dry = agent_block(6, Some(4));
        dry.agent.as_mut().expect("agent").dry_run = true;
        with_dry.push(dry);
        assert_eq!(super::txn_last_block(Some(4), &with_dry), Some(5));
    }

    fn agent_block(id: u64, step: Option<u32>) -> Block {
        let mut b = Block::new(id, "shop=#".into(), "SELECT 1;".into());
        b.mark = Mark::Ok;
        b.finished = Some(chrono::Local::now());
        b.run_by = RunBy::Agent;
        b.agent = Some(BlockAgent {
            name: "Claude Code".into(),
            reason: "Check the server answers".into(),
            step,
            from_history: false,
            dry_run: false,
            approved: None,
            added: Vec::new(),
            always_allowed: None,
            sent_by: None,
            code_run: None,
            display: None,
            autocommit: None,
        });
        b
    }

    #[gpui_kit::test]
    fn the_margin_s_step_button_shows_its_step(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        steps_test(cx, window, tab);
    }

    /// C2 (the user's call): with Autocommit ticked, a write's block ends
    /// with the faded "-- committed by Autocommit · its time" line (no
    /// COMMIT was sent); a read's block has none; Copy keeps only the SQL.
    #[gpui_kit::test]
    fn an_autocommitted_write_shows_its_commit_comment(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let at = chrono::Local::now();
        let mk = |id: u64, sql: &str| {
            let mut b = Block::new(id, "shop=#".into(), sql.into());
            b.statements = vec![sql.into()];
            b.mark = Mark::Ok;
            b.finished = Some(at);
            b.at = Some(crate::block::BlockAt::default());
            b.autocommit = true;
            b
        };
        let update = "update orders set status = 'paid' where id = 7;";
        tab.update(cx, |t, cx| {
            t.blocks.push(mk(1, update));
            t.blocks.push(mk(2, "select count(*) from orders;"));
            t.next_block = 3;
            cx.notify();
        });
        cx.run_until_parked();
        let line = format!("-- committed by Autocommit · {}", at.format("%H:%M:%S"));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(ElementId::from(("terminal-autocommit-note", 1usize))).is_some(), "the write ends with its line");
            assert!(window.try_find(ElementId::from(("terminal-autocommit-note", 2usize))).is_none(), "the read has none");
        })
        .expect("the test window is open");
        // The line's words, as the view draws them for that block.
        let drawn = tab.read_with(cx, |t, cx| {
            let (state, _) = t.block_txn(0, &t.blocks[0], cx);
            t.blocks[0].autocommit_note(state, t.blocks[0].writes(t.engine))
        });
        assert_eq!(drawn.as_deref(), Some(line.as_str()));
        let copied = tab.read_with(cx, |t, _| t.blocks[0].copy(crate::block::CopyPart::Statement));
        assert_eq!(copied, update, "never part of its SQL");
    }

    /// An agent's running statement your open transaction blocks (a row
    /// lock): its margin says Waiting for you with its clock, the line
    /// under it says why and how to cancel; back to running when it clears.
    #[gpui_kit::test]
    fn a_run_your_transaction_blocks_waits_for_you(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        tab.update(cx, |t, cx| {
            let mut b = agent_block(1, Some(3));
            b.mark = Mark::Running;
            b.finished = None;
            b.input = "update orders set status = 'paid' where id = 7;".into();
            b.statements = vec![b.input.clone()];
            t.blocks.push(b);
            t.next_block = 2;
            t.set_run_blocked(1, true, cx);
            assert!(t.run_blocked(1));
            // A block that isn't running is never marked.
            t.set_run_blocked(9, true, cx);
            assert!(t.run_blocked(1) && !t.run_blocked(9));
        });
        cx.run_until_parked();
        let state = ElementId::NamedInteger("terminal-block-state".into(), 1);
        let under = ElementId::from(("terminal-still-running", 1usize));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let label = window.find(state.clone()).label().map(str::to_string).unwrap_or_default();
            assert_eq!(label, "Waiting for you", "the waiting mark alone on its line");
            // Run 7: the clock on its own line under it, never clipped.
            let clock = window.find(ElementId::NamedInteger("terminal-block-wait-clock".into(), 1)).label().map(str::to_string).unwrap_or_default();
            assert!(clock.starts_with("Waiting ") && clock.ends_with(" s"), "the clock line: {clock}");
            let why = window.find(under.clone()).label().map(str::to_string).unwrap_or_default();
            assert!(why.starts_with("Waits for your open transaction: Commit or Roll back · ") && why.ends_with("or Esc cancels"), "{why}");
        })
        .expect("the test window is open");
        tab.update(cx, |t, cx| t.set_run_blocked(1, false, cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let label = window.find(state).label().map(str::to_string).unwrap_or_default();
            assert!(label.starts_with("Running · "), "the lock cleared: running again: {label}");
            assert!(window.try_find(under).is_none(), "under 1 s of running: no line");
        })
        .expect("the test window is open");
    }

    /// Run 6: a resumed agent shows its registered name, and a restored
    /// terminal remembers it ("Qa21Bot · not connected"); the Commit bar's
    /// Always allow names it too, never the program.
    #[gpui_kit::test]
    fn a_resumed_or_restored_agent_keeps_its_registered_name(cx: &mut TestAppContext) {
        let (_window, tab) = open_tab(cx);
        let saved = tab.update(cx, |t, cx| {
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
            assert_eq!(t.agent_display_name().as_deref(), Some("Claude Code"), "before it registers");
            t.set_agent_identity(Some(AgentIdentity { name: "Qa21Bot".into(), program: "Claude Code".into(), ..Default::default() }), cx);
            assert_eq!(t.agent_display_name().as_deref(), Some("Qa21Bot"));
            assert_eq!(t.shown_agent_name("Claude Code"), "Qa21Bot", "a transaction's writer is named by it");
            t.last_agent().expect("remembered")
        });
        assert_eq!((saved.name.as_str(), saved.display.as_deref()), ("Claude Code", Some("Qa21Bot")), "saved with the tab");
        // A restart: the restored terminal has no live agent, only its memory.
        let (_window2, restored) = open_tab(cx);
        restored.update(cx, |t, cx| {
            t.set_last_agent(Some(saved.clone()), cx);
            assert_eq!(t.last_agent().as_ref().map(|l| l.shown_name().to_string()).as_deref(), Some("Qa21Bot"), "Qa21Bot · not connected");
        });
    }

    /// The user's rule (16 Dec): a statement the agent asked the user to run
    /// is the user's run. On a terminal whose agent has no grant (it asks
    /// before writes), the user's Enter on its UPDATE gets no write card,
    /// no agent Always allow or Autocommit, runs as the user, is still asked
    /// the user's own safety questions, and its write opens the user's
    /// transaction, never the agent's. The attribution stays: You + agent.
    #[gpui_kit::test]
    fn an_assisted_write_is_the_user_s_run_with_no_agent_permission(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let sql = "update orders set status = 'paid' where id = 7;";
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
                assert_eq!(t.allowances().agent, None, "no grant");
                t.ask_to_run(sql, "Mark paid", "the customer paid", Some(4), None, window, cx).expect("the ask goes in the prompt");
                let text = t.input(cx);
                t.take_ask_for_submit(&text);
                let mut b = crate::Block::new(1, "shop=#".into(), text.clone());
                b.statements = vec![sql.into()];
                t.stamp_block(&mut b);
                assert_eq!(b.run_by, RunBy::Assisted, "the user's run");
                let agent = b.agent.as_ref().expect("its attribution stays");
                assert_eq!((agent.approved.as_ref(), agent.always_allowed.as_ref(), agent.autocommit), (None, None, None), "no card, no agent Always allow, no agent Autocommit");
                assert_eq!(b.by().label("Claude Code"), "You + Claude");
                t.blocks.push(b);
                t.next_block = 2;
                assert!(t.approval_summary().is_none(), "no write card");
                assert!(!t.skips_question(1), "the user's own questions still ask");
                assert_eq!(super::super::writers(t.blocks.iter(), t.engine), (None, true), "its write is the user's transaction");
            });
        })
        .expect("the test window is open");
    }

    /// Whether the window drew element `id` this frame.
    fn drawn(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, id: &'static str) -> bool {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(ElementId::from(id)).is_some()
        })
        .expect("the test window is open")
    }

    /// Boards AN5, WC (16 Dec): an agent's write in your own terminal (no
    /// agent mode, no `set_agent`): the write card is the guest's, crisp
    /// ("Qa21Bot wants to write in …", its reason as the one line), the
    /// prompt line hidden while it waits; ↵ allows, and then the card goes,
    /// keeps nothing, and the prompt is back. Deny leaves the struck block
    /// "Denied · time"; a wait that ends leaves "Not run · no answer".
    #[gpui_kit::test]
    fn the_write_card_waits_alone_and_its_outcome_is_the_block_s_state(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let sql = "update orders set status = 'shipped' where id = 1042;";
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                window.focus(&t.focus, cx);
                t.ask_approval(sql, "The courier confirmed 1042 left", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
                assert!(t.card_waits());
                let a = t.collab.approval.as_ref().expect("its card");
                assert_eq!(a.reason, "The courier confirmed 1042 left");
                assert_eq!(a.tick, None, "no profile here: no tick, as on Production or read-only");
                assert_eq!(t.card_agent_shown().as_deref(), Some("Qa21Bot"), "the guest's card");
            });
        })
        .expect("the test window is open");
        assert!(drawn(cx, window, "terminal-approval"), "the card");
        assert!(!drawn(cx, window, "terminal-prompt-line"), "the prompt line is hidden while the card waits");
        // ↵ (the card's key) allows it.
        cx.update_window(window, |_, window, cx| window.dispatch_action(Box::new(crate::CardAllow), cx)).expect("the test window is open");
        cx.run_until_parked();
        tab.read_with(cx, |t, _| {
            assert_eq!(t.approval_answer(), Some(ApprovalAnswer::Run));
            assert!(t.collab.approval.is_none() && t.collab.answers.is_empty(), "the card goes and keeps nothing");
            assert!(t.collab.pending_decided.as_deref().is_some_and(|d| d.starts_with("Allowed · ")), "the run's margin will say Allowed");
            assert_eq!(t.card_autocommit(), None, "no tick, no tick's answer");
        });
        assert!(!drawn(cx, window, "terminal-approval"));
        assert!(drawn(cx, window, "terminal-prompt-line"), "the prompt is back");
        // Deny: the struck block says so.
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("a second card");
                t.answer_approval(false, cx);
                let b = t.blocks.last().expect("the denied statement's block");
                assert!(b.denied && b.mark == Mark::Cancelled);
                assert!(b.decided.as_deref().is_some_and(|d| d.starts_with("Denied · ")), "{:?}", b.decided);
                assert_eq!(b.agent.as_ref().map(|a| a.name.as_str()), Some("Qa21Bot"));
                // The wait ends: "Not run · no answer".
                t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("a third card");
                t.withdraw_approval(cx);
                assert_eq!(t.blocks.last().and_then(|b| b.decided.clone()).as_deref(), Some(super::super::approval::NO_ANSWER));
                assert!(t.collab.approval.is_none() && t.collab.answers.is_empty());
            });
        })
        .expect("the test window is open");
        let state = ElementId::NamedInteger("terminal-block-state".into(), tab.read_with(cx, |t, _| t.blocks.last().map(|b| b.id).unwrap_or_default()));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(state).label(), Some(super::super::approval::NO_ANSWER), "the block's own state says it");
        })
        .expect("the test window is open");
    }

    /// WC: the tick as it shows at Allow decides that write, and the app
    /// reads it after (card_autocommit); ⌘↵ is Always allow writes.
    #[gpui_kit::test]
    fn the_card_s_tick_decides_the_write_and_cmd_enter_always_allows(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                window.focus(&t.focus, cx);
                t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
                t.ask_approval("delete from t where id = 9;", "r", None, ApprovalKind::Real { commits: false }, None, None, window, cx).expect("the card waits");
                // As if the connection showed a tick, started on; the user unticks it.
                t.collab.approval.as_mut().expect("its card").tick = Some(true);
                t.set_card_tick(false, cx);
            });
            window.render_frame(cx);
            window.dispatch_action(Box::new(crate::CardAlwaysAllow), cx);
        })
        .expect("the test window is open");
        cx.run_until_parked();
        tab.read_with(cx, |t, _| {
            assert!(matches!(t.approval_answer(), Some(ApprovalAnswer::RunAlways(_))), "⌘↵: Always allow writes");
            assert_eq!(t.card_autocommit(), Some(false), "what the tick showed");
            assert_eq!(t.collab.tick_for_next_run, Some(false), "and the allowed run takes it");
            assert!(t.collab.pending_decided.as_deref().is_some_and(|d| d.starts_with("Always allowed · ")));
        });
    }

    /// A lab.cart_lines-shaped result: `rows` rows of 12 columns (ids,
    /// numbers, a bool, jsonb, text, timestamps) as Postgres sends them.
    fn cart_lines(rows: usize) -> jnana_db::StatementResult {
        use jnana_db::{Column, Outcome, ResultSet, StatementKind, StatementResult};
        let columns = vec![
            Column::new("id", "int8"),
            Column::new("cart_id", "int8"),
            Column::new("item_id", "int8"),
            Column::new("sort_order", "int2"),
            Column::new("qty", "int2"),
            Column::new("unit_price", "numeric"),
            Column::new("line_total", "numeric"),
            Column::new("gift_wrap", "bool"),
            Column::new("options", "jsonb"),
            Column::new("note", "text"),
            Column::new("added_at", "timestamptz"),
            Column::new("updated_at", "timestamp"),
        ];
        let mut cells: Vec<Option<Box<str>>> = Vec::with_capacity(rows * columns.len());
        for i in 0..rows {
            let row = [
                Some(format!("{}", i + 1)),
                Some(format!("{}", 1 + i / 7)),
                Some(format!("{}", 1 + (i * 37) % 900)),
                Some(format!("{}", i % 7)),
                Some(format!("{}", 1 + i % 5)),
                Some(format!("{}.{:02}", 3 + i % 90, i % 100)),
                Some(format!("{}.{:02}", 9 + i % 400, i % 100)),
                Some(if i % 3 == 0 { "t" } else { "f" }.to_string()),
                (i % 4 != 0).then(|| format!("{{\"size\": \"M\", \"color\": \"c{}\", \"engraving\": \"for line {i}\", \"tags\": [\"a\", \"b\", \"c\"]}}", i % 11)),
                (i % 5 != 0).then(|| format!("Leave at the side door, ring twice · line {i} · deliver after 5 pm")),
                Some(format!("2026-11-{:02} 10:{:02}:{:02}.123456+00", 1 + i % 28, i % 60, (i * 7) % 60)),
                (i % 2 == 0).then(|| format!("2026-12-{:02} 08:{:02}:{:02}.5", 1 + i % 28, i % 60, (i * 3) % 60)),
            ];
            cells.extend(row.into_iter().map(|c| c.map(String::into_boxed_str)));
        }
        StatementResult {
            sql: "select * from lab.cart_lines;".into(),
            outcome: Outcome::Rows(ResultSet { columns, cells, truncated: false }),
            elapsed: std::time::Duration::from_millis(40),
            error_kind: None,
            note: None,
            kind: StatementKind::Read,
            warnings: 0,
            sent: None,
        }
    }

    /// Run 8: `select * from lab.cart_lines` (7,000 rows) said 40 ms and
    /// took 20–30 s. What the terminal does with the rows once they are
    /// here: format and keep them, then draw the block (and draw again,
    /// as each tick does), each well under a second.
    #[gpui_kit::test]
    fn a_7000_row_result_is_taken_and_drawn_quickly(cx: &mut TestAppContext) {
        use std::time::Instant;
        let (window, tab) = open_tab(cx);
        let result = cart_lines(7000);
        let mut took: Vec<(&str, std::time::Duration)> = Vec::new();
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                let mut b = Block::new(1, "shop=#".into(), "select * from lab.cart_lines;".into());
                b.mark = Mark::Running;
                t.blocks.push(b);
                t.next_block = 2;
                let at = Instant::now();
                let formatted = t.console.format_lines(&result, false);
                took.push(("format", at.elapsed()));
                drop(formatted);
                let at = Instant::now();
                let (lines, mark, _) = t.take_result(1, &result, false, false, cx);
                took.push(("take", at.elapsed()));
                let at = Instant::now();
                t.push_lines(1, lines, mark, cx);
                took.push(("push", at.elapsed()));
            });
            let at = Instant::now();
            window.render_frame(cx);
            took.push(("first frame", at.elapsed()));
            let at = Instant::now();
            for _ in 0..5 {
                window.refresh();
                window.render_frame(cx);
            }
            took.push(("5 frames", at.elapsed()));
            tab.update(cx, |t, cx| {
                let at = Instant::now();
                let id = t.blocks.last().map(|b| b.id).unwrap_or_default();
                t.end_block(id, Mark::Ok, cx);
                took.push(("end", at.elapsed()));
                let at = Instant::now();
                let _ = t.blocks.last().map(|b| b.output_text());
                took.push(("output text", at.elapsed()));
            });
            let at = Instant::now();
            window.render_frame(cx);
            took.push(("ended frame", at.elapsed()));
        })
        .expect("the test window is open");
        // Measured 16 Dec (debug build): format 79 ms · take 73 ms · first
        // frame 78 ms · 5 frames 37 ms · end 248 ms. Generous bounds: a
        // regression to per-row work shows as seconds.
        let words = took.iter().map(|(w, d)| format!("{w} {} ms", d.as_millis())).collect::<Vec<_>>().join(" · ");
        assert!(took.iter().all(|(_, d)| *d < std::time::Duration::from_secs(3)), "too slow: {words}");
    }

    /// Run 8: a run's time is what the user waited (↵ to the last line),
    /// never only the server's; the server's time is kept, and the
    /// tooltip says where the rest went.
    #[gpui_kit::test]
    fn a_run_s_time_is_the_wait_with_the_server_s_in_its_tooltip(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        tab.update(cx, |t, cx| {
            let mut b = Block::new(1, "shop=#".into(), "select * from lab.cart_lines;".into());
            b.mark = Mark::Running;
            t.blocks.push(b);
            t.next_block = 2;
            t.start_running(1, gpui_kit::Task::ready(()), cx);
            let r = t.running.as_mut().expect("running");
            // As if ↵ was 24.3 s ago, sent at once, answered 24.18 s later.
            r.started -= std::time::Duration::from_millis(24_300);
            r.sent = Some(r.started + std::time::Duration::from_millis(5));
            r.server = Some(std::time::Duration::from_millis(40));
            r.answered = std::time::Duration::from_millis(24_180);
            r.rows = 7000;
            let running = t.running.take().expect("running");
            t.stamp_times(&running);
            t.end_block(1, Mark::Ok, cx);
            let b = t.blocks.last().expect("the block");
            assert!(b.elapsed >= std::time::Duration::from_millis(24_300), "the wait, not 40 ms: {:?}", b.elapsed);
            assert_eq!(b.server, Some(std::time::Duration::from_millis(40)));
            assert_eq!(b.took.as_deref(), Some("40 ms on the server · 24.1 s fetching 7,000 rows"));
        });
        let time = ElementId::NamedInteger("terminal-block-time".into(), 1);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(time).label(), Some("40 ms on the server · 24.1 s fetching 7,000 rows"), "the tooltip's words");
        })
        .expect("the test window is open");
    }

    /// Run 8: saving a terminal with a 7,000-row block. Before: the whole
    /// file was written on the UI thread at every block end. Now a block
    /// end only schedules a save; saves within 500 ms make one write,
    /// copied on the UI thread and written in the background; close and
    /// quit write at once; a forgotten file never comes back.
    #[gpui_kit::test]
    fn saving_is_debounced_and_off_the_ui_thread(cx: &mut TestAppContext) {
        use std::time::Instant;
        let (window, tab) = open_tab(cx);
        let result = cart_lines(7000);
        let mut took: Vec<(&str, std::time::Duration)> = Vec::new();
        let file = cx.update(|cx| crate::store::file(tab.read(cx).id, cx));
        cx.update_window(window, |_, _, cx| {
            tab.update(cx, |t, cx| {
                let mut b = Block::new(1, "shop=#".into(), "select * from lab.cart_lines;".into());
                b.mark = Mark::Running;
                t.blocks.push(b);
                t.next_block = 2;
                let (lines, mark, _) = t.take_result(1, &result, false, false, cx);
                t.push_lines(1, lines, mark, cx);
                if let Some(b) = t.blocks.last_mut() {
                    b.mark = Mark::Ok;
                }
                // Before: the old synchronous save, as every block end did.
                let at = Instant::now();
                crate::store::save(t.id, &t.blocks, &t.recall, Some(&t.cwd), Some(t.console.snapshot()), crate::store::Display { colour_results: t.colour_results }, cx);
                took.push(("sync save (before)", at.elapsed()));
                let _ = std::fs::remove_file(&file);
                // After: a block end's save only schedules one.
                let at = Instant::now();
                t.save(cx);
                t.save(cx);
                took.push(("save x2 (after, UI thread)", at.elapsed()));
                assert!(t.save_due.is_some(), "one save waits out the debounce");
                let at = Instant::now();
                t.write_saved(false, cx);
                took.push(("due write: copy on the UI thread", at.elapsed()));
            });
        })
        .expect("the test window is open");
        cx.run_until_parked();
        assert!(file.exists(), "written in the background");
        // Coalescing: two saves, one write when the debounce ends.
        let _ = std::fs::remove_file(&file);
        tab.update(cx, |t, cx| {
            t.save(cx);
            t.save(cx);
        });
        assert!(!file.exists(), "nothing yet");
        cx.executor().advance_clock(super::super::SAVE_AFTER);
        cx.run_until_parked();
        assert!(file.exists(), "written once the debounce ends");
        // Close keeps it at once; forgetting wins over a save still due.
        tab.update(cx, |t, cx| {
            t.save(cx);
            t.forget(cx);
        });
        cx.executor().advance_clock(super::super::SAVE_AFTER);
        cx.run_until_parked();
        assert!(!file.exists(), "a forgotten terminal's file never comes back");
        let at = Instant::now();
        tab.update(cx, |t, cx| t.close(true, cx));
        took.push(("close (written at once)", at.elapsed()));
        assert!(file.exists(), "close writes before it returns");
        // Measured 16 Dec (debug build, one 7,000-row block): the old
        // synchronous save 256 ms on the UI thread at every block end; now
        // 0 ms to schedule and 5 ms to copy when due, the write elsewhere.
        // Close still writes at once (236 ms).
        let words = took.iter().map(|(w, d)| format!("{w} {} ms", d.as_millis())).collect::<Vec<_>>().join(" · ");
        assert!(took[1].1 < std::time::Duration::from_millis(50) && took[2].1 < std::time::Duration::from_millis(150), "the UI thread's part stays small: {words}");
    }

    /// Adds a finished block of `rows` cart_lines rows to `t`.
    fn push_result(t: &mut TerminalTab, rows: usize, cx: &mut gpui_kit::Context<TerminalTab>) {
        let id = t.next_block;
        t.next_block += 1;
        let mut b = Block::new(id, "shop=#".into(), "select * from lab.cart_lines;".into());
        b.mark = Mark::Running;
        t.blocks.push(b);
        let result = cart_lines(rows);
        let (lines, mark, _) = t.take_result(id, &result, false, false, cx);
        t.push_lines(id, lines, mark, cx);
        if let Some(b) = t.blocks.iter_mut().find(|b| b.id == id) {
            b.mark = Mark::Ok;
            b.finished = Some(chrono::Local::now());
        }
    }

    /// Average time of `n` frames, each a fresh render of the whole tab;
    /// then the one frame the last render asked for, if it asked (the
    /// platform delivers it right after: a spacer found on screen asks).
    fn frames(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, n: u32) -> std::time::Duration {
        let took = cx
            .update_window(window, |_, window, cx| {
                let at = std::time::Instant::now();
                for _ in 0..n {
                    window.refresh();
                    window.render_frame(cx);
                }
                at.elapsed() / n
            })
            .expect("the test window is open");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            // At most one: never a loop of frames.
            if window.simulate_next_frame(cx) > 0 {
                window.render_frame(cx);
            }
        })
        .expect("the test window is open");
        took
    }

    /// Run 10: whether the last frame asked for another (a spacer found on
    /// screen): settled, it asks for none.
    fn asks_for_a_frame(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>) -> bool {
        tab.read_with(cx, |t, _| !t.spacers_seen.borrow().is_empty())
    }

    /// Run 9: an agent's 7,000-row select pegged the app at 100% CPU (every
    /// frame laid out every block, scanned every line, parsed every
    /// statement). A frame of a transcript with big results costs what the
    /// blocks in view cost: a 7,000- or 50,000-row block about as much as a
    /// 50-row one, and blocks out of view almost nothing. Idle, nothing
    /// asks for frames.
    #[gpui_kit::test]
    fn big_results_draw_in_a_frame_s_budget(cx: &mut TestAppContext) {
        let mut took: Vec<(String, std::time::Duration)> = Vec::new();
        let (window, tab) = open_tab(cx);
        // One block: 50 rows, then 7,000, then 50,000.
        for rows in [50usize, 7000, 50_000] {
            tab.update(cx, |t, cx| {
                t.blocks.clear();
                push_result(t, rows, cx);
            });
            frames(cx, window, 2);
            took.push((format!("1 block of {rows}"), frames(cx, window, 10)));
        }
        // A long transcript: 12 blocks of 7,000 rows and one of 50,000.
        tab.update(cx, |t, cx| {
            t.blocks.clear();
            for _ in 0..12 {
                push_result(t, 7000, cx);
            }
            push_result(t, 50_000, cx);
        });
        tab.update(cx, |t, _| t.draw_all_blocks = true);
        frames(cx, window, 2);
        took.push(("13 blocks, all drawn (before)".into(), frames(cx, window, 5)));
        tab.update(cx, |t, _| t.draw_all_blocks = false);
        frames(cx, window, 2);
        let spacers = tab.read_with(cx, |t, _| t.offscreen_spacers().len());
        took.push((format!("13 blocks, {spacers} as spacers (after)"), frames(cx, window, 10)));
        // Idle: no clock, no animation asks for frames.
        cx.run_until_parked();
        tab.read_with(cx, |t, _| {
            assert!(!t.ticking, "idle: the clock stopped");
            assert!(t.arrival_look().is_none_or(|(_, look)| !look.moving), "idle: nothing moving");
        });
        // Run 10: never a spacer on screen, and settled, no frame asked
        // for: at the foot, mid-scroll, at the top, after appends, after
        // resizes and after a header that changes height.
        let no_blank = |cx: &mut TestAppContext, at: &str| {
            assert_eq!(spacers_in_view(cx, window, &tab), Vec::<u64>::new(), "no spacer on screen {at}");
            assert!(!asks_for_a_frame(cx, &tab), "settled {at}: no frame asked for");
        };
        no_blank(cx, "at the foot");
        let max = tab.read_with(cx, |t, _| t.scroll.max_offset().y);
        tab.update(cx, |t, _| t.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), -max / 2.)));
        took.push(("13 blocks, mid-scroll".into(), frames(cx, window, 5)));
        no_blank(cx, "mid-scroll");
        // Scrolled to the top, the first block is drawn again, the last
        // but one (now far below) is a spacer.
        let (first, last) = tab.read_with(cx, |t, _| (t.blocks[0].id, t.blocks[11].id));
        tab.update(cx, |t, _| t.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.))));
        took.push(("13 blocks, at the top".into(), frames(cx, window, 5)));
        no_blank(cx, "at the top");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let spacer = |id: u64| window.try_find(ElementId::NamedInteger("terminal-block-spacer".into(), id)).is_some();
            assert!(!spacer(first), "in view: drawn");
            assert!(spacer(last), "far out of view: a spacer");
        })
        .expect("the test window is open");
        // Straight back to the foot in one jump.
        tab.update(cx, |t, _| t.reveal_foot());
        frames(cx, window, 1);
        no_blank(cx, "after a jump to the foot");
        // Appends at the foot: small blocks, then a big one.
        for rows in [3usize, 3, 3, 7000] {
            tab.update(cx, |t, cx| {
                push_result(t, rows, cx);
                t.follow(cx);
            });
            frames(cx, window, 1);
            no_blank(cx, &format!("after a {rows}-row append"));
        }
        // Resizes: much shorter, then much taller, then back.
        for h in [300., 1800., 900.] {
            cx.update_window(window, |_, window, _| window.resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(h)))).expect("the test window is open");
            frames(cx, window, 1);
            no_blank(cx, &format!("after a resize to {h} px"));
        }
        // The header changes height: an agent's strip comes and its words
        // change (the viewport shrinks), then it goes.
        tab.update(cx, |t, cx| {
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
            t.set_agent_connected(true, cx);
        });
        frames(cx, window, 1);
        no_blank(cx, "after the agent's strip came");
        tab.update(cx, |t, cx| t.set_agent_hold_words(Some("Qa26Bot is waiting for you to close Preferences".into()), cx));
        frames(cx, window, 1);
        no_blank(cx, "after the strip's words changed");
        tab.update(cx, |t, cx| t.set_agent_connected(false, cx));
        frames(cx, window, 1);
        no_blank(cx, "after the agent's strip went");
        took.push(("17 blocks at the foot, after it all".into(), frames(cx, window, 5)));
        // Measured 16 Dec (debug build, headless): one block of 50 / 7,000
        // / 50,000 rows 2.3 / 4.8 / 4.2 ms a frame; 13 big blocks all drawn
        // 52.3 ms, with the 11 out of view as spacers 8.4 ms. Debug bounds
        // (release is several times faster): 40 ms a frame.
        let words = took.iter().map(|(w, d)| format!("{w}: {:.1} ms", d.as_secs_f64() * 1000.)).collect::<Vec<_>>().join(" · ");
        let ms = |i: usize| took[i].1;
        let budget = std::time::Duration::from_millis(40);
        let small = ms(0);
        for i in [1, 2] {
            assert!(ms(i) < budget && ms(i) < (small * 3).max(small + std::time::Duration::from_millis(10)), "a big block costs a frame about what a small one does: {words}");
        }
        assert!(spacers >= 8, "the blocks out of view are spacers: {words}");
        assert!(ms(4) < budget && ms(4) < ms(3), "a long transcript fits a frame: {words}");
        for i in 5..took.len() {
            assert!(ms(i) < budget && ms(i) < ms(3), "every place in a long transcript fits a frame: {words}");
        }
        eprintln!("frame times: {words}");
    }

    /// The blocks drawn as spacers in the last frame that show in the
    /// viewport (a blank where a block should be).
    fn spacers_in_view(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, tab: &gpui_kit::Entity<TerminalTab>) -> Vec<u64> {
        let ids: Vec<u64> = tab.read_with(cx, |t, _| t.blocks.iter().map(|b| b.id).collect());
        let view = tab.read_with(cx, |t, _| t.scroll.bounds());
        cx.update_window(window, |_, window, _| {
            ids.into_iter()
                .filter(|id| {
                    window.try_find(ElementId::NamedInteger("terminal-block-spacer".into(), *id)).is_some_and(|s| {
                        let b = s.bounds();
                        b.bottom() > view.top() && b.top() < view.bottom()
                    })
                })
                .collect()
        })
        .expect("the test window is open")
    }

    /// Adds finished agent blocks `ids` of `lines` output lines each.
    fn add_agent_blocks(t: &mut TerminalTab, ids: std::ops::RangeInclusive<u64>, lines: usize) {
        for id in ids {
            let mut b = agent_block(id, None);
            b.lines = (0..lines).map(|i| crate::block::Line::out(format!("row {i} of block {id}"))).collect();
            t.blocks.push(b);
            t.next_block = id + 1;
        }
    }

    /// Run 10 repro (alpha.16, VisaFeeBot · Terminal 2): about 940 px of
    /// blank above the last block at the foot. A block's recorded bounds
    /// were compared with the viewport without the scroll offset, so at
    /// the foot the blocks in view were spacers; and spacers chosen from
    /// the previous frame's positions could show after a jump. Now the
    /// bounds are shifted, and a spacer found on screen asks for a frame.
    #[gpui_kit::test]
    fn a_jump_to_the_foot_never_leaves_blank_blocks(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        tab.update(cx, |t, _| add_agent_blocks(t, 1..=21, 20));
        // At the foot, idle: every block in view is drawn.
        frames(cx, window, 3);
        assert_eq!(spacers_in_view(cx, window, &tab), Vec::<u64>::new(), "settled at the foot");
        // The user goes to the top (⌘↑, a scroll, a link to block 1).
        tab.update(cx, |t, _| t.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.))));
        frames(cx, window, 2);
        // Back to the foot in one step (⌘↓, typing at the prompt, the
        // agent's next block, the tab brought forward): one frame, as an
        // idle terminal draws.
        tab.update(cx, |t, _| t.reveal_foot());
        frames(cx, window, 1);
        let blank = spacers_in_view(cx, window, &tab);
        assert_eq!(blank, Vec::<u64>::new(), "blocks in view drawn as blanks after the jump");
    }

    /// The space between block `a`'s item and block `b`'s, last frame; None
    /// when either has no item or no bounds (nothing was measured, which
    /// must fail the caller, never pass as a small gap).
    fn gap_between(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>, a: u64, b: u64) -> Option<gpui_kit::Pixels> {
        tab.read_with(cx, |t, _| {
            let item = |id: u64| t.block_items.iter().find(|(i, _)| *i == id).and_then(|(_, ix)| t.scroll.bounds_for_item(*ix));
            Some(item(b)?.top() - item(a)?.bottom())
        })
    }

    /// Run 10 repro, the user's own steps: an agent appends small blocks
    /// one by one while the terminal is at its foot, in front (a frame
    /// after each), or behind another tab (no frames until it comes back).
    /// Prints where it lands: spacers in view, the gap between the last two.
    #[gpui_kit::test]
    fn appends_at_the_foot_never_leave_a_gap(cx: &mut TestAppContext) {
        let mut seen = Vec::new();
        let (window, tab) = open_tab(cx);
        for in_front in [true, false] {
            tab.update(cx, |t, _| {
                t.blocks.clear();
                t.block_items.clear();
                add_agent_blocks(t, 1..=15, 6);
            });
            frames(cx, window, 3);
            for id in 16..=21 {
                tab.update(cx, |t, cx| {
                    add_agent_blocks(t, id..=id, 6);
                    t.follow(cx);
                });
                if in_front {
                    frames(cx, window, 1);
                }
            }
            frames(cx, window, 1);
            let blank = spacers_in_view(cx, window, &tab);
            let gap = gap_between(cx, &tab, 20, 21);
            seen.push(format!("{}: spacers in view {blank:?}, gap #20→#21 {gap:?}", if in_front { "in front" } else { "behind" }));
            // None: blocks 20 and 21 have no bounds (the pre-append item
            // map), the regression this test exists for.
            assert!(blank.is_empty() && gap.is_some_and(|g| g < gpui_kit::px(60.)), "{}", seen.join(" | "));
        }
    }

    /// Run 10 repro: the window grows a lot (or a banner above the
    /// transcript goes): blocks a viewport away by the old size come into
    /// view as spacers, until the frame they ask for draws them.
    #[gpui_kit::test]
    fn a_taller_window_never_leaves_blank_blocks(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        tab.update(cx, |t, _| add_agent_blocks(t, 1..=21, 20));
        cx.update_window(window, |_, window, _| window.resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(300.)))).expect("the test window is open");
        frames(cx, window, 3);
        cx.update_window(window, |_, window, _| window.resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(1800.)))).expect("the test window is open");
        frames(cx, window, 1);
        assert_eq!(spacers_in_view(cx, window, &tab), Vec::<u64>::new(), "blocks in view drawn as blanks after the resize");
    }

    /// Run 9: while the app holds the agent, the strip says what it waits
    /// for in the app's words; the held time joins its run's time.
    #[gpui_kit::test]
    fn a_held_agent_says_so_and_its_run_counts_the_hold(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let words = ElementId::from("terminal-strip-words");
        tab.update(cx, |t, cx| {
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
            t.set_agent_connected(true, cx);
            t.set_agent_hold_words(Some("Qa26Bot is waiting for you to close Preferences".into()), cx);
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(words.clone()).label(), Some("Qa26Bot is waiting for you to close Preferences."));
        })
        .expect("the test window is open");
        tab.update(cx, |t, cx| t.set_agent_hold_words(None, cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(words.clone()).label().is_some_and(|l| l.contains("is working in this tab")), "back to working");
        })
        .expect("the test window is open");
        tab.update(cx, |t, cx| {
            t.set_agent_held(Some((std::time::Duration::from_millis(7_300), "to close Preferences".into())));
            // What run_as_agent does with it for a real run.
            t.collab.held_launch = t.collab.held_next.take();
            let mut b = agent_block(1, None);
            b.run_by = RunBy::Agent;
            b.mark = Mark::Running;
            t.blocks.push(b);
            t.next_block = 2;
            t.start_running(1, gpui_kit::Task::ready(()), cx);
            let running = t.running.take().expect("running");
            t.stamp_times(&running);
            let b = t.blocks.last().expect("the block");
            assert_eq!(b.held, Some(std::time::Duration::from_millis(7_300)));
            assert!(b.elapsed >= std::time::Duration::from_millis(7_300), "the hold is part of the wait: {:?}", b.elapsed);
            assert_eq!(b.took.as_deref(), Some("7.3 s waiting for you to close Preferences"), "no server time here: the hold alone");
        });
    }

    /// Run 8: an asked statement you changed before Run says so.
    #[test]
    fn an_edited_ask_says_edited_and_run_by_you() {
        let mut b = Block::new(1, "shop=#".into(), "update t set n = 2 where id = 1;".into());
        b.run_by = RunBy::Assisted;
        b.agent = Some(BlockAgent { name: "Claude Code".into(), reason: "r".into(), step: None, from_history: false, dry_run: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: None, display: Some("Qa23Bot".into()), autocommit: None });
        b.finished = None;
        assert_eq!(b.assisted_note().as_deref(), Some("-- written by Qa23Bot · run by you"));
        b.edited = true;
        assert_eq!(b.assisted_note().as_deref(), Some("-- written by Qa23Bot · edited and run by you"));
    }

    /// Run 8: the Run box's statement changed before Run marks its block
    /// edited; run as asked, it is not.
    #[gpui_kit::test]
    fn a_run_box_statement_you_change_is_marked_edited(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let sql = "update orders set status = 'shipped' where id = 1042;";
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                for edited in [false, true] {
                    t.ask_to_run(sql, "Mark it shipped", "r", None, Some("Qa21Bot"), window, cx).expect("the ask is in the prompt");
                    // What the prompt holds (its name line included), as is or changed.
                    let held = t.input(cx);
                    let typed = if edited { held.replace("1042", "1043") } else { held };
                    let typed = typed.as_str();
                    t.take_ask_for_submit(typed);
                    let mut b = Block::new(t.next_block, "shop=#".into(), typed.into());
                    t.stamp_block(&mut b);
                    t.next_block += 1;
                    assert_eq!((b.run_by, b.edited), (RunBy::Assisted, edited), "{typed}");
                }
            });
        })
        .expect("the test window is open");
    }

    /// Run 8 item 5: the user's tick changes the connection's default, and
    /// an agent's mode in effect never follows it. Attaching, being asked
    /// about a write, or running one pins the agent's mode here; the
    /// default flipping after that changes nothing for it.
    #[gpui_kit::test]
    fn the_user_s_tick_never_changes_an_agent_s_autocommit(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                // No profile here: the default is Autocommit (Confirm commits off).
                t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
                let before = t.own_agent_autocommit(cx);
                assert_eq!(t.agent_autocommit.get("Claude Code").copied(), before, "pinned when it attached");
                // The user ticks: the default flips (Confirm commits on).
                assert_eq!(super::super::autocommit_of(&t.agent_autocommit, "Claude Code", true), before.expect("an agent"), "its own mode stays");
                assert_eq!(super::super::autocommit_of(&t.agent_autocommit, "Claude Code", false), before.expect("an agent"));
                // A guest's mode is pinned when its write is asked about.
                t.agent = None;
                t.ask_approval("update t set n = 1 where id = 1;", "r", None, ApprovalKind::Real { commits: false }, None, Some("Codex"), window, cx).expect("the card waits");
                assert!(t.agent_autocommit.contains_key("Codex"), "the guest's mode is its own from its first card");
                // The agent itself still changes it.
                t.set_agent_autocommit("Codex", false, cx).expect("no transaction of its own");
                assert_eq!(t.agent_autocommit("Codex", cx), false);
            });
        })
        .expect("the test window is open");
    }

    /// Run 8: an Esc that closes a menu cancels nothing. With a statement
    /// running (waiting on a lock), Esc in the block's open menu closes the
    /// menu; Esc on the tab while the menu is still open closes it too; only
    /// an Esc with nothing open cancels the run.
    #[gpui_kit::test]
    fn esc_that_closes_a_menu_never_cancels_the_run(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                let mut b = agent_block(1, None);
                b.mark = Mark::Running;
                b.finished = None;
                t.blocks.push(b);
                t.next_block = 2;
                t.start_running(1, gpui_kit::Task::ready(()), cx);
                t.open_copy_menu(0, None, window, cx);
            });
            window.render_frame(cx);
            window.press("escape", cx);
        })
        .expect("the test window is open");
        cx.run_until_parked();
        tab.read_with(cx, |t, _| assert!(t.running.as_ref().is_some_and(|r| !r.cancelling), "the menu's Esc cancels nothing"));
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                // The menu open while the tab has the keys.
                t.open_copy_menu(0, None, window, cx);
                window.focus(&t.focus, cx);
                t.on_interrupt(&crate::Interrupt, window, cx);
                assert!(t.copy_menu.is_none(), "Esc closes the menu");
                assert!(t.running.as_ref().is_some_and(|r| !r.cancelling), "and only the menu");
                t.on_interrupt(&crate::Interrupt, window, cx);
                assert!(t.running.as_ref().is_none_or(|r| r.cancelling), "nothing open: Esc cancels the run");
            });
        })
        .expect("the test window is open");
    }

    /// Run 7 (B2): a guest in your terminal comes under its program's name
    /// ("Claude Code"); the app gives its registered name, and the card,
    /// the struck block, the held-write lines and the block headers say
    /// that name, never the program's and never "The agent".
    #[gpui_kit::test]
    fn a_guest_is_named_by_its_registered_name_everywhere(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let sql = "update orders set status = 'shipped' where id = 1042;";
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                assert_eq!(t.held_write_agent(), "Agent", "no agent known yet: never \"The agent\"");
                t.set_guest_name("Claude Code", Some("Qa23Bot".into()), cx);
                t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Claude Code"), window, cx).expect("the card waits");
                assert_eq!(t.card_agent_shown().as_deref(), Some("Qa23Bot"), "the card's title");
                assert_eq!(t.held_write_agent(), "Qa23Bot");
                t.answer_approval(false, cx);
                let b = t.blocks.last().expect("the denied statement's block");
                let a = b.agent.as_ref().expect("the guest's block");
                assert_eq!((a.name.as_str(), a.shown_name()), ("Claude Code", "Qa23Bot"), "the key stays the program; the block shows the name");
                assert_eq!(t.block_agent_shown(a), "Qa23Bot");
                // A block stamped before the name came shows it too.
                let mut old = a.clone();
                old.display = None;
                assert_eq!(t.block_agent_shown(&old), "Qa23Bot");
                t.set_guest_name("Claude Code", None, cx);
                assert_eq!(t.shown_agent_name("Claude Code"), "Qa23Bot", "forgotten: the latest block's own name");
            });
        })
        .expect("the test window is open");
    }

    /// Run 7: one click on the card's ▾ opens its menu (Always allow
    /// writes), and focus stays off the hidden prompt while the card waits.
    #[gpui_kit::test]
    fn one_click_on_the_card_s_caret_opens_its_menu(cx: &mut TestAppContext) {
        use gpui_kit::Focusable as _;
        use gpui_kit::test::TestQueryExt as _;
        let (window, tab) = open_tab(cx);
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                window.focus(&t.focus, cx);
                t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
                t.ask_approval("delete from t where id = 9;", "r", None, ApprovalKind::Real { commits: false }, None, None, window, cx).expect("the card waits");
            });
            window.render_frame(cx);
            assert!(window.find_all_by_role(gpui_kit::Role::Menu).is_empty(), "closed at first");
            window.within("approval-allow").click("popup", cx);
            window.render_frame(cx);
        })
        .expect("the test window is open");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find_all_by_role(gpui_kit::Role::Menu).len(), 1, "one click opens the menu");
            tab.update(cx, |t, cx| {
                // What the app's bring-forward does: never the hidden prompt.
                t.focus_prompt(window, cx);
                assert!(!t.editor.read(cx).focus_handle(cx).contains_focused(window, cx), "the prompt is hidden: it never takes the keys");
            });
            window.render_frame(cx);
            assert_eq!(window.find_all_by_role(gpui_kit::Role::Menu).len(), 1, "and it stays open");
        })
        .expect("the test window is open");
    }

    /// Board AN7: ask_to_run's Run box sits under the statement in your
    /// prompt (the prompt stays), says "{agent} asks you to run this", and
    /// Esc does nothing; its wait ending leaves "Not run · no answer", the
    /// statement out of the prompt and the box gone (AN9).
    #[gpui_kit::test]
    fn the_run_box_waits_under_your_prompt_and_ends_unanswered(cx: &mut TestAppContext) {
        let (window, tab) = open_tab(cx);
        let sql = "update orders set status = 'shipped' where id = 1042;";
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.ask_to_run(sql, "Mark 1042 shipped", "Please make this change yourself", Some(3), Some("Qa21Bot"), window, cx).expect("the ask is in the prompt");
                assert!(t.card_waits());
            });
        })
        .expect("the test window is open");
        assert!(drawn(cx, window, "terminal-run-box"), "the Run box");
        assert!(drawn(cx, window, "terminal-prompt-line"), "the prompt holding the statement stays");
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                window.focus(&t.focus, cx);
                t.on_interrupt(&crate::Interrupt, window, cx);
                assert!(t.ask().is_some(), "Esc does nothing on the Run box");
                assert!(!t.end_request_unanswered("select 1;", window, cx), "not that ask");
                assert!(t.end_request_unanswered(sql, window, cx));
                assert!(t.ask().is_none() && t.input(cx).is_empty(), "the box goes; the statement leaves the prompt");
                assert_eq!(t.take_ask_outcome(), Some(AskOutcome::NoAnswer));
                let b = t.blocks.last().expect("the asked statement's block");
                assert_eq!(b.decided.as_deref(), Some(super::super::approval::NO_ANSWER));
                assert_eq!((b.run_by, b.agent.as_ref().map(|a| a.name.as_str())), (RunBy::Agent, Some("Qa21Bot")));
            });
        })
        .expect("the test window is open");
        assert!(!drawn(cx, window, "terminal-run-box"));
    }

    /// A restored terminal on no saved connection, in a window of its own
    /// (nothing opens, no server): the kit, Jnana and its files set up in a
    /// temp folder.
    fn open_tab(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<TerminalTab>) {
        static CONFIG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let config = CONFIG.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("jnana-terminal-ui-tests-{}", Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("create a temp folder");
            // SAFETY: set once, before any App of this process reads them.
            unsafe {
                std::env::set_var("JNANA_CONFIG_DIR", &dir);
                std::env::set_var("JNANA_NO_KEYCHAIN", "1");
                std::env::set_var("JNANA_NO_SESSION", "1");
                std::env::set_var("JNANA_NO_DISCOVERY", "1");
                std::env::set_var("JNANA_NO_LAUNCH_MERGE", "1");
            }
            dir
        });
        let dir = config.join(format!("tab-{}", Uuid::new_v4().simple()));
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            jnana_connections::init(cx);
            crate::init(cx);
            crate::store::set_dir(dir.join("terminals"), cx);
            cx.set_reduce_motion(true);
        });
        // A restored terminal on no saved connection: nothing opens.
        let (window, tab) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1440.), px(900.))))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), Uuid::new_v4(), true, window, cx)))
                .expect("open the test window")
        });
        (window.into(), tab)
    }

    fn steps_test(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, tab: gpui_kit::Entity<TerminalTab>) {
        let shown = Rc::new(RefCell::new(Vec::new()));
        let seen = shown.clone();
        let _watch = cx.update(|cx| {
            cx.subscribe(&tab, move |_, e: &TerminalEvent, _| {
                if let TerminalEvent::ShowStep(n) = e {
                    seen.borrow_mut().push(*n);
                }
            })
        });
        tab.update(cx, |t, cx| {
            t.blocks.push(agent_block(1, Some(6)));
            t.blocks.push(agent_block(2, None));
            t.next_block = 3;
            cx.notify();
        });
        cx.run_until_parked();

        // Phase 18: the margin's step button shows the step (ShowStep); the
        // name link and the chip are gone.
        let link = ElementId::from(("terminal-step", 1usize));
        let none = ElementId::from(("terminal-step", 2usize));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // Phase 19: the agent's name is the button, labelled with its step.
            assert_eq!(window.find(link.clone()).label(), Some("Claude Code, Step 6"));
            assert!(window.try_find(("terminal-step-answer", 1usize)).is_none(), "no name link");
            // A block without a step has no step button.
            assert!(window.try_find(none).is_none(), "a block without a step has no step button");
        })
        .expect("the test window is open");

        cx.update_window(window, |_, window, cx| window.click(link, cx)).expect("the test window is open");
        cx.run_until_parked();
        assert_eq!(*shown.borrow(), [6]);

        // 17d: a code run's step says so at the end of its agent line.
        tab.update(cx, |t, cx| {
            let mut b = agent_block(3, Some(263));
            b.agent.as_mut().unwrap().code_run = Some(CodeRunStep::new("c4", 6));
            t.blocks.push(b);
            t.next_block = 4;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // One number pair: the chip says the run's step, not "Step 263".
            // Phase 19: the agent's name is the button; its label adds the step.
            assert_eq!(window.find(("terminal-step", 3usize)).label(), Some("Claude Code, code run c4, step 6"));
            assert_eq!(window.find(("terminal-step", 1usize)).label(), Some("Claude Code, Step 6"), "outside a run, the page's step");
        })
        .expect("the test window is open");

        // 17d: the run's stop cancels its statement with the run's line.
        tab.update(cx, |t, cx| {
            let mut b = agent_block(4, Some(264));
            b.mark = Mark::Running;
            b.agent.as_mut().unwrap().code_run = Some(CodeRunStep::new("c4", 7));
            t.blocks.push(b);
            t.next_block = 5;
            t.collab.code_run_stopped = Some(4);
            t.end_block(4, Mark::Cancelled, cx);
            let b = t.blocks.iter().find(|b| b.id == 4).unwrap();
            assert_eq!(b.lines.last().map(|l| l.text.as_str()), Some(CODE_RUN_STOPPED));
            assert_eq!(t.collab.code_run_stopped, None);
        });

        // 17i: the registered name shows; the program's stays the key.
        tab.update(cx, |t, cx| {
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
            t.set_agent_connected(true, cx);
            assert_eq!(t.agent_display_name().as_deref(), Some("Claude Code"), "before register: the program");
            let who = AgentIdentity { name: "RaviBot".into(), program: "Claude Code".into(), path: "/usr/bin/claude".into(), session: Some("as_7f3a91c2".into()), ..Default::default() };
            t.set_agent_identity(Some(who), cx);
            assert_eq!(t.agent_display_name().as_deref(), Some("RaviBot"));
            assert_eq!(t.agent_name(), Some("Claude Code"), "the key is unchanged");
            // A block made now keeps the name it was made under.
            t.collab.next = Some(crate::tab::collab::NextRun {
                by: RunBy::Agent,
                reason: "r".into(),
                step: Some(300),
                from_history: false,
                guest: None,
                dry_run: false,
                approved: None,
                added: Vec::new(),
                names: Vec::new(),
                ask_name: None,
                always_allowed: None,
                sent_by: None,
                autocommit: None,
                code_run: None,
            });
            let mut b = Block::new(5, "shop=#".into(), "SELECT 5;".into());
            t.stamp_block(&mut b);
            let agent = b.agent.clone().expect("the agent's block");
            assert_eq!((agent.name.as_str(), agent.shown_name()), ("Claude Code", "RaviBot"));
            b.mark = Mark::Ok;
            t.blocks.push(b);
            t.next_block = 6;
            // Rename: refused shows why and keeps the field; done closes it.
            t.set_agent_rename_result(Err("ShopBot is another agent session's name".into()), cx);
            assert_eq!(t.agent_rename_state(), (true, Some("ShopBot is another agent session's name")));
            t.set_agent_rename_result(Ok(()), cx);
            assert_eq!(t.agent_rename_state(), (false, None));
            // One session, one name: a rename relabels its earlier blocks.
            let renamed = t.agent_identity().cloned().map(|i| AgentIdentity { name: "OpsBot".into(), ..i });
            t.set_agent_identity(renamed, cx);
            let b = t.blocks.iter().find(|b| b.id == 5).unwrap();
            assert_eq!(b.agent.as_ref().map(|a| (a.name.as_str(), a.shown_name())), Some(("Claude Code", "OpsBot")));
            let back = t.agent_identity().cloned().map(|i| AgentIdentity { name: "RaviBot".into(), ..i });
            t.set_agent_identity(back, cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // Its margin mark opens AgentDetails; the step button shows the step.
            let trigger = jnana_ui::AgentDetails::part("terminal-agent-5", "trigger");
            assert_eq!(window.find(trigger).label(), Some("About RaviBot"));
            assert_eq!(window.find(("terminal-step", 5usize)).label(), Some("RaviBot, Step 300"));
            // The strip's mark too.
            assert_eq!(window.find(jnana_ui::AgentDetails::part("terminal-strip-agent", "trigger")).label(), Some("About RaviBot"));
        })
        .expect("the test window is open");

        // A note line of the agent's (a saved-code step), kept with the blocks.
        let note = tab.update(cx, |t, cx| t.push_agent_note("Saved code 'Table sizes' for reuse", None, Some(CodeRunStep::new("c4", 9)), cx)).expect("an agent's terminal");
        tab.update(cx, |t, _| {
            let b = t.blocks.iter().find(|b| b.id == note).unwrap();
            assert!(b.agent_note && b.input.is_empty() && b.statements.is_empty(), "a note, nothing sent");
            assert_eq!(b.agent.as_ref().map(|a| (a.shown_name(), a.reason.as_str())), Some(("RaviBot", "Saved code 'Table sizes' for reuse")));
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(jnana_ui::AgentDetails::part(&format!("terminal-agent-{note}"), "trigger")).label(), Some("About RaviBot"));
        })
        .expect("the test window is open");

        // Phase 18 (14), QA: the agent's line types in frame by frame, from
        // the clock; the painted text is the typed prefix of the final text.
        let sql = "select count(*) from orders where status = 'paid' and total > 100;";
        let painted = |window: &Window| {
            let statement = ElementId::from("terminal-agent-statement");
            gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.path().contains(&statement)).map(|t| t.text().to_string())
        };
        cx.update(|cx| cx.set_reduce_motion(false));
        tab.update(cx, |t, cx| {
            t.show_agent_line(sql, None, cx);
            t.describe_agent_line(Some("Paid orders over 100"), Some("You asked how many"), cx);
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(matches!(painted(window).as_deref(), None | Some("")), "0 ms: the line opens, caret only");
            // The title and reason show at once.
            let texts: Vec<String> = gpui_kit::base::test_support::texts(window).into_iter().map(|t| t.text().to_string()).collect();
            assert!(texts.iter().any(|t| t == "Paid orders over 100") && texts.iter().any(|t| t == "You asked how many"), "title · reason at once: {texts:?}");
        })
        .expect("the test window is open");
        let left = tab.read_with(cx, |t, _| t.agent_line_typing_left());
        // One line: 1 s (2 s is only the ceiling, for 5 lines and more).
        assert!(left >= std::time::Duration::from_secs(1) && left <= std::time::Duration::from_millis(1_100), "the run waits for its 1 s of typing: {left:?}");
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let part = painted(window).expect("the agent's statement is painted");
            assert!(!part.is_empty() && part.len() < sql.len() && sql.starts_with(&part), "500 ms: part of it, unchanged: {part:?}");
            assert_eq!(part.len(), sql.len() / 2, "500 ms: half of it");
        })
        .expect("the test window is open");
        cx.executor().advance_clock(std::time::Duration::from_millis(600));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(painted(window).as_deref(), Some(sql), "past 1 s: all of it");
        })
        .expect("the test window is open");
        assert_eq!(tab.read_with(cx, |t, _| t.agent_line_typing_left()), std::time::Duration::ZERO);
        tab.update(cx, |t, cx| {
            t.collab.line = None;
            cx.notify();
        });
        cx.update(|cx| cx.set_reduce_motion(true));

        // 17c: while a run lives here, the strip's Stop stops the run.
        tab.update(cx, |t, cx| {
            t.set_code_run_step(Some(CodeRunStep::new("c4", 7)));
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("agent-stop-run").is_some(), "Stop code run on the strip");
            assert!(window.try_find("terminal-strip-run").is_some(), "the strip's run state (Running code · step 7)");
        })
        .expect("the test window is open");
        tab.update(cx, |t, cx| {
            t.set_code_run_step(None);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("agent-stop-run").is_none(), "no run, no Stop code run");
        })
        .expect("the test window is open");

        // 17d: the run's end withdraws what it handed over, and only that.
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.set_code_run_step(Some(CodeRunStep::new("c4", 8)));
                assert_eq!(t.code_run_step(), Some(&CodeRunStep::new("c4", 8)));
                t.collab.ask = Some(Ask { sql: "SELECT 2;".into(), asked: "SELECT 2;".into(), name: String::new(), reason: "r".into(), step: Some(265), code_run: t.code_run_step().cloned(), guest: None });
                t.set_input("SELECT 2;", window, cx);
                // Another run's end leaves it.
                assert!(t.end_code_run("c5", window, cx).is_empty());
                assert!(t.ask().is_some());
                let ended = t.end_code_run("c4", window, cx);
                assert_eq!(ended.ask.as_deref(), Some("SELECT 2;"));
                assert_eq!((ended.cancelled, ended.card.as_ref(), ended.question.as_ref()), (None, None, None));
                assert!(t.ask().is_none(), "withdrawn");
                assert_eq!(t.ask_outcome(), None, "withdrawn, not declined: the user never answered it");
                assert_eq!(t.input(cx), "", "the prompt held only what was handed over");
                assert_eq!(t.code_run_step(), None, "the run's tag goes with it");
                let line = t.collab.answers.last().map(|(_, l)| l.text.clone()).unwrap_or_default();
                assert!(line.starts_with(&format!("Not run. {CODE_RUN_ENDED} · ")), "{line}");
            });
        })
        .expect("the test window is open");

        // Live QA D7: a write of the run held by the user's transaction (no
        // card) is withdrawn by the run's end: the Commit bar's line goes
        // and nothing of it is left to evaluate once the user commits.
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.set_code_run_step(Some(CodeRunStep::new("c83", 1)));
                t.hold_write("delete from jnana_tt where id = 99;", Some("Delete nothing".into()), cx);
                assert!(t.holds_write() && t.awaits_approval());
                // Another run's end leaves it.
                assert!(t.end_code_run("c84", window, cx).is_empty());
                assert!(t.holds_write());
                let ended = t.end_code_run("c83", window, cx);
                assert_eq!(ended.card.as_deref(), Some("delete from jnana_tt where id = 99;"));
                assert!(!t.holds_write() && !t.awaits_approval(), "withdrawn: no Commit bar line, nothing waits");
                assert!(t.held_write_title(cx).is_none());
                let line = t.collab.answers.last().map(|(_, l)| l.text.clone()).unwrap_or_default();
                // QA Run 3, D7: it sits under the user's block, so it names
                // whose write didn't run, never reading as the user's.
                assert!(line.contains("’s “Delete nothing” not run: its code run ended · ") || line.contains("'s “Delete nothing” not run: its code run ended · "), "{line}");
                assert!(!line.starts_with("Not run"), "{line}");
            });
        })
        .expect("the test window is open");
    }

    // -----------------------------------------------------------------------
    // Agent truth repro (18 Dec, the user's VisaFeeBot run c2 on PODIMPL
    // NFS): an agent comes back to a terminal whose connection isn't
    // connected and runs a statement; the run sat 87.6 s with nothing said
    // until it was cancelled ("Not run: … hadn't opened yet." Cancelled.).
    // These record what the terminal does; they fail until the fix.
    // -----------------------------------------------------------------------

    /// The terminal's link, in words.
    fn link_word(t: &TerminalTab) -> &'static str {
        match &t.link {
            super::super::Link::Closed => "Closed",
            super::super::Link::Waiting => "Waiting",
            super::super::Link::Opening(_) => "Opening",
            super::super::Link::Open { .. } => "Open",
            super::super::Link::Failed(_) => "Failed",
        }
    }

    /// What the terminal shows and does now, in one line.
    fn seen_now(t: &TerminalTab, cx: &gpui_kit::App) -> String {
        let (_, header, _) = t.header_state(cx);
        let block = t.blocks.last().map(|b| format!("block #{} {:?} {:?}", b.id, b.mark, b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>())).unwrap_or_else(|| "no block".into());
        let age = t.connect_since.map(|s| format!("{} ms", s.elapsed().as_millis())).unwrap_or_else(|| "none".into());
        format!(
            "link {}, running {}, header {header:?}, prompt {:?}, connect clock {age}, registry {:?}, {block}",
            link_word(t),
            t.is_running(),
            t.prompt_mode(cx),
            ConnectionRegistry::global(cx).read(cx).status(t.connection),
        )
    }

    /// A terminal whose connection is connecting and never answers (a
    /// reconnect or connect in flight: the VPN down, the keychain prompt
    /// unanswered, a server that doesn't answer). The agent that comes
    /// back is set on it.
    fn on_a_connect_that_never_answers(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<TerminalTab>) {
        let (window, tab) = open_tab(cx);
        let conn = tab.read_with(cx, |t, _| t.connection);
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
        tab.update(cx, |t, cx| t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: true, ask_writes: false }, cx));
        cx.run_until_parked();
        (window, tab)
    }

    /// Past the terminal's connect deadline (CONNECT_TIMEOUT, on the real
    /// clock): the clock it started is moved back, then the watch looks.
    fn past_the_connect_deadline(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>) {
        tab.update(cx, |t, _| {
            if t.connect_since.is_some() {
                t.connect_since = Some(std::time::Instant::now() - super::super::CONNECT_TIMEOUT - std::time::Duration::from_secs(1));
            }
        });
        for _ in 0..4 {
            cx.executor().advance_clock(std::time::Duration::from_millis(500));
            cx.run_until_parked();
        }
    }

    /// Control: with no run waiting, the terminal's open gives up at its
    /// deadline and says why (it does).
    #[gpui_kit::test]
    fn an_open_with_no_run_waiting_gives_up_at_its_deadline(cx: &mut TestAppContext) {
        let (_window, tab) = on_a_connect_that_never_answers(cx);
        tab.update(cx, |t, cx| t.open_now(cx));
        cx.run_until_parked();
        let before = tab.read_with(cx, |t, cx| seen_now(t, cx));
        past_the_connect_deadline(cx, &tab);
        let after = tab.read_with(cx, |t, cx| seen_now(t, cx));
        assert!(tab.read_with(cx, |t, _| link_word(t) == "Failed"), "gives up: before {before} | after {after}");
    }

    /// Repro: an agent's run (run, codemode's jnana.run, ask_to_run's Run,
    /// run_file's statements all start here) on a terminal whose
    /// connection is connecting waits with no end: every 50 ms poll of the
    /// run calls ensure_open, which restarts the connect clock, so the
    /// 25 s deadline never comes. The block spins, the header says "Not
    /// connected", and the agent hears nothing until it is cancelled.
    #[gpui_kit::test]
    fn an_agent_s_run_on_a_connect_that_never_answers_ends_by_the_deadline(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        let started = cx
            .update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(2), None, window, cx)))
            .expect("the test window is open");
        assert!(started, "the run starts");
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        let waiting = tab.read_with(cx, |t, cx| seen_now(t, cx));
        past_the_connect_deadline(cx, &tab);
        let after = tab.read_with(cx, |t, cx| seen_now(t, cx));
        // A minute more of polls (the app's clock).
        for _ in 0..60 {
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            cx.run_until_parked();
        }
        let later = tab.read_with(cx, |t, cx| seen_now(t, cx));
        let ended = tab.read_with(cx, |t, _| !t.is_running());
        assert!(ended, "the run ends with Not run by the deadline.\n  waiting: {waiting}\n  past the deadline: {after}\n  a minute on: {later}");
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            let b = t.blocks.last().expect("its block");
            assert_eq!(b.mark, Mark::Refused, "not run, never an error: {seen}");
            assert!(b.lines.iter().any(|l| l.text.starts_with("Not run · not connected: couldn’t connect to the server within 25 s") && l.text.ends_with("Nothing was sent.")), "{seen}");
            // The prompt stays usable: Try again opens again.
            assert!(matches!(t.prompt_mode(cx), super::super::offline::PromptMode::Down(_)), "{seen}");
            assert!(matches!(t.link_state(), super::super::LinkState::Failed(_)), "{seen}");
        });
    }

    /// Repro: the same for the user's own statement typed at the prompt
    /// (the prompt stays live while the terminal waits).
    #[gpui_kit::test]
    fn a_typed_statement_on_a_connect_that_never_answers_ends_by_the_deadline(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        let mode = tab.read_with(cx, |t, cx| format!("{:?}", t.prompt_mode(cx)));
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("select 1;", window, cx))).expect("the test window is open");
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        let waiting = tab.read_with(cx, |t, cx| seen_now(t, cx));
        past_the_connect_deadline(cx, &tab);
        let after = tab.read_with(cx, |t, cx| seen_now(t, cx));
        let ended = tab.read_with(cx, |t, _| !t.is_running());
        assert!(ended, "the run ends with Not run by the deadline.\n  prompt before ↵: {mode}\n  waiting: {waiting}\n  past the deadline: {after}");
    }

    /// A TCP proxy on a local port to `to` (as app/tests/reconnect.rs);
    /// `kill` shuts the port and every socket through it: the sessions
    /// through it are dead, though nothing told them.
    struct Proxy {
        port: u16,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        open: std::sync::Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
    }

    impl Proxy {
        fn start(to: &'static str) -> Proxy {
            use std::net::{Shutdown, TcpListener, TcpStream};
            use std::sync::atomic::Ordering;
            let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
            listener.set_nonblocking(true).expect("non-blocking");
            let port = listener.local_addr().expect("its address").port();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let open: std::sync::Arc<std::sync::Mutex<Vec<TcpStream>>> = Default::default();
            let (s, o) = (stop.clone(), open.clone());
            std::thread::spawn(move || {
                while !s.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((client, _)) => {
                            let Ok(server) = TcpStream::connect(to) else { continue };
                            _ = client.set_nonblocking(false);
                            for (mut from, mut into) in [(client.try_clone().expect("clone"), server.try_clone().expect("clone")), (server.try_clone().expect("clone"), client.try_clone().expect("clone"))] {
                                std::thread::spawn(move || {
                                    _ = std::io::copy(&mut from, &mut into);
                                    _ = into.shutdown(Shutdown::Both);
                                });
                            }
                            o.lock().expect("lock").extend([client, server]);
                        }
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    }
                }
            });
            Proxy { port, stop, open }
        }

        fn kill(&self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            for s in self.open.lock().expect("lock").drain(..) {
                _ = s.shutdown(std::net::Shutdown::Both);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    /// Runs the app and the real sockets until `done`; whether it came
    /// within `secs`.
    fn pump_until(cx: &mut TestAppContext, secs: u64, mut done: impl FnMut(&mut TestAppContext) -> bool) -> bool {
        let begun = std::time::Instant::now();
        while begun.elapsed() < std::time::Duration::from_secs(secs) {
            cx.executor().advance_clock(std::time::Duration::from_millis(100));
            cx.run_until_parked();
            if done(cx) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    }

    /// Agent truth: a session found lost is not "Connected". The local
    /// Postgres through a proxy; the terminal opens, the proxy dies (the
    /// network dropped), a statement finds the session lost. The header
    /// says Session lost, link_state is Lost, the prompt isn't live, and
    /// an agent's run is refused at once (nothing sent, nothing waits).
    /// Needs the local test Postgres (postgres/jnana@localhost:5432/shop);
    /// skipped without it.
    #[gpui_kit::test]
    fn a_lost_session_is_not_connected(cx: &mut TestAppContext) {
        const SERVER: &str = "127.0.0.1:5432";
        if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
            eprintln!("skipped: no local Postgres at {SERVER}");
            return;
        }
        let (window, _first) = open_tab(cx);
        let proxy = Proxy::start(SERVER);
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.name = "Shop Lost".into();
        p.host = "127.0.0.1".into();
        p.port = proxy.port;
        p.database = "shop".into();
        p.user = "postgres".into();
        p.password = "jnana".into();
        let id = p.id;
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        // A terminal of its own on that connection, opened now.
        let tab = cx
            .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), id, true, window, cx)))
            .expect("the test window is open");
        tab.update(cx, |t, cx| t.open_now(cx));
        let opened = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| t.link_state() == super::super::LinkState::Open));
        assert!(opened, "opens through the proxy: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
        assert_eq!(tab.read_with(cx, |t, cx| t.header_state(cx).1), "Connected");
        assert_eq!(tab.read_with(cx, |t, _| t.lost_since()), None, "open: never lost");

        proxy.kill();
        // A statement finds the session gone.
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("select 1;", window, cx))).expect("the test window is open");
        // (session_lost: a look that stamps nothing; this tab is never drawn,
        // as one behind another tab.)
        let lost = pump_until(cx, 60, |cx| tab.read_with(cx, |t, _| !t.is_running() && t.session_lost()));
        assert!(lost, "found lost: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
        // CS6: the time of the loss, stamped by its event while hidden, not
        // when it is first read (the status bar would say "just now").
        std::thread::sleep(std::time::Duration::from_millis(500));
        let since = tab.read_with(cx, |t, _| t.lost_since()).expect("lost since");
        assert!(since.elapsed() >= std::time::Duration::from_millis(450), "stamped at the loss: {} ms ago", since.elapsed().as_millis());
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert_eq!(t.header_state(cx).1, "Session lost", "{seen}");
            assert_eq!(t.conn_state(cx), jnana_ui::status::ConnState::Lost, "{seen}");
            assert_eq!(t.conn_state(cx).actions(), &[jnana_ui::status::ConnAction::Reconnect], "{seen}");
            assert_eq!(t.prompt_mode(cx), super::super::offline::PromptMode::Down(super::super::Offline::SessionLost), "{seen}");
            assert!(t.session().is_some(), "kept (its pid, what it held): {seen}");
        });
        // CS6: when it was first seen lost, the same on every read.
        let first = tab.read_with(cx, |t, _| t.lost_since());
        assert!(first.is_some(), "lost since a moment");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(tab.read_with(cx, |t, _| t.lost_since()), first, "kept, not reset on each read");
        // An agent comes back and runs: refused at once, not waiting.
        tab.update(cx, |t, cx| t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: true, ask_writes: false }, cx));
        let before = tab.read_with(cx, |t, _| t.blocks.len());
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 2;", "check it", Some(3), None, window, cx))).expect("the test window is open");
        let ended = pump_until(cx, 3, |cx| tab.read_with(cx, |t, _| !t.is_running() && t.blocks.len() > before));
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(ended, "ends at once: {seen}");
            let b = t.blocks.last().expect("its block");
            assert_eq!(b.mark, Mark::Refused, "{seen}");
            assert!(b.lines.iter().any(|l| l.text.starts_with("Not run · not connected") && l.text.contains("session was lost")), "{seen}");
        });
        // Reconnect drops the lost session: no longer "lost since".
        tab.update(cx, |t, cx| t.try_again(cx));
        assert_eq!(tab.read_with(cx, |t, _| t.lost_since()), None, "cleared on reopen");
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.disconnect(id, cx)));
        pump_until(cx, 2, |_| false);
    }

    /// QA Run 11b (c180): the user typed `lksdf;` in the agent's terminal
    /// while the agent's call waited; its answer's blocks[0] was the
    /// user's block. A call's blocks are its own, found by id and step.
    #[gpui_kit::test]
    fn a_call_s_blocks_never_include_one_the_user_typed_meanwhile(cx: &mut TestAppContext) {
        let (_window, tab) = open_tab(cx);
        tab.update(cx, |t, _| {
            t.blocks.push(agent_block(1, Some(4)));
            // The call starts: the last block before it.
            let since = 1;
            // The user types meanwhile (its error first, as in the log).
            let mut typed = Block::new(2, "MariaDB [shop]>".into(), "lksdf;".into());
            typed.mark = Mark::Error;
            typed.run_by = RunBy::You;
            t.blocks.push(typed);
            // Then the agent's own statement runs.
            let mut own = agent_block(3, Some(5));
            own.mark = Mark::Error;
            t.blocks.push(own);
            t.next_block = 4;
            let ids = |step| t.call_blocks_since(since, step).iter().map(|b| b.id).collect::<Vec<_>>();
            assert_eq!(ids(Some(5)), vec![3], "only its own block");
            assert_eq!(ids(None), vec![3], "never the user's, even without a step");
        });
    }

    /// QA Run 11b: a name an agent gave a statement (in History, renamed
    /// elsewhere) goes only on the agent's blocks of it, never on the
    /// same statement the user typed.
    #[gpui_kit::test]
    fn an_agent_s_name_never_lands_on_a_block_the_user_typed(cx: &mut TestAppContext) {
        let (_window, tab) = open_tab(cx);
        tab.update(cx, |t, cx| {
            let mut own = agent_block(1, Some(2));
            own.input = "lksdf;".into();
            own.statements = vec!["lksdf".into()];
            t.blocks.push(own);
            let mut typed = Block::new(2, "MariaDB [shop]>".into(), "lksdf;".into());
            typed.statements = vec!["lksdf".into()];
            typed.run_by = RunBy::You;
            t.blocks.push(typed);
            t.next_block = 3;
            t.apply_rename("lksdf", "R11b e1", crate::block::NameBy::Agent("Qa31Bot".into()), cx);
            assert_eq!(t.blocks[0].name().map(str::to_string).as_deref(), Some("R11b e1"), "the agent's block");
            assert_eq!(t.blocks[1].name(), None, "the user's typed block keeps no agent name");
            // A name the user gives goes on both.
            t.apply_rename("lksdf", "My typo", crate::block::NameBy::User, cx);
            assert_eq!(t.blocks[1].name().map(str::to_string).as_deref(), Some("My typo"));
        });
    }

    /// Board CS: the header and the prompt margin say the shared state, in
    /// the shared words, with its actions: Not connected, Connecting…, a
    /// failed open with Retry, Reconnecting… after Retry, Waiting for
    /// Connect while held.
    #[gpui_kit::test]
    fn the_header_and_margin_say_the_shared_state(cx: &mut TestAppContext) {
        use jnana_ui::status::{ConnAction, ConnState};
        let (window, tab) = on_a_connect_that_never_answers(cx);
        let drawn = |cx: &mut TestAppContext, id: &'static str| {
            cx.update_window(window, |_, window, cx| {
                window.refresh();
                window.render_frame(cx);
                window.try_find(ElementId::from(id)).is_some()
            })
            .expect("the test window is open")
        };
        let words = |cx: &mut TestAppContext| tab.read_with(cx, |t, cx| (t.conn_state(cx), t.header_state(cx).1));
        // Not opened yet: Not connected.
        assert_eq!(words(cx), (ConnState::Idle, "Not connected"));
        // Opening: Connecting…
        tab.update(cx, |t, cx| t.open_now(cx));
        cx.run_until_parked();
        assert_eq!(words(cx), (ConnState::Connecting, "Connecting…"));
        // Past the deadline: the failure, with Retry in the margin.
        past_the_connect_deadline(cx, &tab);
        let (state, word) = words(cx);
        assert!(matches!(state, ConnState::Failed(_)), "{state:?}");
        assert_eq!(word, state.words());
        assert_eq!(state.actions(), &[ConnAction::Retry]);
        assert!(drawn(cx, "terminal-retry"), "Retry in the margin");
        assert!(!drawn(cx, "terminal-reconnect"), "Reconnect is for a lost session");
        // Retry: Reconnecting…, the shared spinner.
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_conn_action(ConnAction::Retry, window, cx))).expect("the test window is open");
        cx.run_until_parked();
        assert_eq!(words(cx), (ConnState::Reconnecting, "Reconnecting…"));
        // Held (Production restored): Idle's mark, its own words.
        tab.update(cx, |t, _| t.held = true);
        assert_eq!(words(cx), (ConnState::Idle, "Waiting for Connect"));
    }

    /// QA Run 12 (1, 2): ↵ never silently becomes a newline while the
    /// terminal can't run; a new attempt clears the old failure; ↵ during
    /// Retry runs and waits (board ER8).
    #[gpui_kit::test]
    fn enter_while_not_connected_always_says_or_waits(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        tab.update(cx, |t, cx| t.open_now(cx));
        cx.run_until_parked();
        past_the_connect_deadline(cx, &tab);
        // Down: `select 1` (no terminator) + ↵ says why; no newline.
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.set_input("select 1", window, cx);
                t.enter(window, cx);
                assert_eq!(t.input(cx), "select 1", "no newline swallowed the ↵");
                let note = t.offline_note().unwrap_or_default().to_string();
                assert!(note.starts_with("Not run: not connected"), "{note}");
            })
        })
        .expect("the test window is open");
        // The failure shows until a new attempt starts, then goes.
        assert!(tab.read_with(cx, |t, cx| !t.failure_lines(cx).is_empty()), "the failure shows");
        tab.update(cx, |t, cx| t.try_again(cx));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, cx| t.failure_lines(cx).is_empty()), "a new attempt clears it");
        // During Retry, ↵ runs: its block waits for the connection.
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.set_input("select 1;", window, cx);
                t.enter(window, cx);
            })
        })
        .expect("the test window is open");
        assert!(tab.read_with(cx, |t, _| t.is_running()), "runs and waits, shown as running");
        // ER13: at the deadline its block ends Not run, saying why and that
        // nothing was sent (QA Run 12 continued: `;` alone has nothing to
        // send, so it ends at once; a statement waits for this).
        past_the_connect_deadline(cx, &tab);
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(!t.is_running(), "{seen}");
            let b = t.blocks.last().expect("its block");
            assert_eq!(b.mark, Mark::Refused, "{seen}");
            assert!(
                b.lines.iter().any(|l| l.text.starts_with("Not run · not connected: couldn’t connect to the server") && l.text.ends_with("Nothing was sent.")),
                "{seen}"
            );
        });
    }

    /// Phase 23: a transaction whose COMMIT was on the wire when its session
    /// ended arrives as `TxnEnded(Unknown)`. The terminal forgets it (its
    /// record of the open transaction is cleared) and marks its blocks with
    /// no ending: never Committed, never Rolled back (showing "outcome
    /// unknown" is a later phase, docs/PHASE23.md). Through the registry
    /// event itself, on a real session: needs the local test Postgres
    /// (postgres/jnana@localhost:5432/shop); skipped without it. Writes only
    /// to a temp table, in a transaction never committed.
    #[gpui_kit::test]
    fn an_unknown_commit_outcome_marks_no_ending(cx: &mut TestAppContext) {
        const SERVER: &str = "127.0.0.1:5432";
        if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
            eprintln!("skipped: no local Postgres at {SERVER}");
            return;
        }
        let (window, _first) = open_tab(cx);
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.name = "Shop Unknown".into();
        p.host = "127.0.0.1".into();
        p.port = 5432;
        p.database = "shop".into();
        p.user = "postgres".into();
        p.password = "jnana".into();
        let id = p.id;
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        let tab = cx
            .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), id, true, window, cx)))
            .expect("the test window is open");
        tab.update(cx, |t, cx| t.open_now(cx));
        let opened = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| t.link_state() == super::super::LinkState::Open));
        assert!(opened, "opens: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
        for sql in ["create temp table jnana_p23_unknown (x int);", "begin;", "insert into jnana_p23_unknown values (1);"] {
            cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit(sql, window, cx))).expect("the test window is open");
            let done = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| !t.is_running()));
            assert!(done, "{sql}: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
        }
        let (key, txn) = tab.read_with(cx, |t, cx| {
            let key = t.session_key().expect("its session");
            let txn = ConnectionRegistry::global(cx).read(cx).txn(key).map(|i| i.id).expect("the transaction is open");
            (key, txn)
        });
        assert!(tab.read_with(cx, |t, _| t.txn_block.is_some()), "the terminal holds the open transaction");
        let ending = jnana_connections::TxnEnding::Unknown { txn, statements: 1, rows_changed: 1 };
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |_, cx| cx.emit(jnana_connections::RegistryEvent::TxnEnded(key, ending))));
        cx.run_until_parked();
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(t.txn_block.is_none(), "its record of the open transaction is cleared: {seen}");
            assert!(t.blocks.iter().all(|b| b.txn_end.is_none()), "no block gets an ending (neither committed nor rolled back): {seen}");
            assert!(t.rolled_back_note().is_none(), "no automatic-rollback note: {seen}");
        });
        // Leave nothing open on the server.
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("rollback;", window, cx))).expect("the test window is open");
        pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| !t.is_running()));
    }

    /// ER12 (QA Run 12 continued, defect 11): while its first open is in
    /// flight (an agent's open_terminal) the margin says Connecting… and
    /// the prompt "Opening …", never a live-looking prompt; a new attempt
    /// after a failure says Reconnecting….
    #[gpui_kit::test]
    fn an_open_in_flight_never_looks_live(cx: &mut TestAppContext) {
        let (_window, tab) = on_a_connect_that_never_answers(cx);
        tab.update(cx, |t, cx| t.open_now(cx));
        cx.run_until_parked();
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(t.is_opening(), "{seen}");
            assert_eq!(t.prompt_mode(cx), super::super::offline::PromptMode::Retrying, "{seen}");
            assert_eq!(t.conn_state(cx), jnana_ui::status::ConnState::Connecting, "{seen}");
        });
        past_the_connect_deadline(cx, &tab);
        tab.update(cx, |t, cx| t.open_now(cx));
        cx.run_until_parked();
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert_eq!(t.conn_state(cx), jnana_ui::status::ConnState::Reconnecting, "{seen}");
        });
    }

    /// QA Run 12 continued, item 5: ↵ while a statement runs here keeps the
    /// text and says why, under the prompt; the next ↵ after it ends runs.
    #[gpui_kit::test]
    fn enter_while_a_statement_runs_says_why(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(1), None, window, cx))).expect("the test window is open");
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.is_running()), "the agent's statement waits, running");
        let before = tab.read_with(cx, |t, _| t.blocks.len());
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.set_input("select 99;", window, cx);
                t.enter(window, cx);
                assert_eq!(t.input(cx), "select 99;", "kept in the prompt");
                let note = t.busy_note.clone().unwrap_or_default();
                assert!(note.starts_with("Not run: ") && note.contains("is running a statement here"), "{note}");
            })
        })
        .expect("the test window is open");
        assert_eq!(tab.read_with(cx, |t, _| t.blocks.len()), before, "no block for the held ↵");
    }

    /// QA Run 12 (3): one deadline. While the connection itself connects,
    /// its connect decides; the terminal ends with it, not at its own 25 s.
    #[gpui_kit::test]
    fn the_connection_s_own_connect_decides_while_it_connects(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        let conn = tab.read_with(cx, |t, _| t.connection);
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(2), None, window, cx))).expect("the test window is open");
        cx.run_until_parked();
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
        cx.run_until_parked();
        past_the_connect_deadline(cx, &tab);
        let still = tab.read_with(cx, |t, cx| seen_now(t, cx));
        assert!(tab.read_with(cx, |t, _| t.is_running()), "the connection is still connecting: no terminal deadline of its own: {still}");
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(conn, "connection timed out", std::time::SystemTime::now(), cx)));
        for _ in 0..3 {
            cx.executor().advance_clock(std::time::Duration::from_millis(100));
            cx.run_until_parked();
        }
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(!t.is_running(), "ends with the connection's connect: {seen}");
            let b = t.blocks.last().expect("its block");
            assert_eq!(b.mark, Mark::Refused, "{seen}");
            assert!(b.lines.iter().any(|l| l.text == "Not run · not connected: couldn’t connect to the server: connection timed out. Nothing was sent."), "{seen}");
        });
    }

    /// QA Run 12 (4): Esc while the connection opens (an agent's
    /// open_terminal waiting on it) stops it at once: the open fails with
    /// why, which is what the agent's wait reads.
    #[gpui_kit::test]
    fn esc_stops_an_open_at_once(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        let conn = tab.read_with(cx, |t, _| t.connection);
        tab.update(cx, |t, cx| t.open_now(cx));
        cx.run_until_parked();
        // The connect it waits on was started elsewhere (an agent's
        // open_terminal starts it from the app).
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.is_opening()));
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.on_interrupt(&crate::Interrupt, window, cx))).expect("the test window is open");
        cx.run_until_parked();
        // CS4 (defect 4): the connection stops connecting at the same moment.
        assert_ne!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(conn)), jnana_connections::ConnStatus::Connecting, "the switcher and status bar no longer say Connecting");
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(!t.is_opening(), "stopped: {seen}");
            assert_eq!(t.open_error(), Some(super::super::offline::stopped_text("the server").as_str()), "{seen}");
            // A user's Esc is no error: Not connected (muted), with Retry.
            let state = t.conn_state(cx);
            assert_eq!(state, jnana_ui::status::ConnState::Idle, "{seen}");
            assert_eq!(t.header_state(cx).1, "Not connected", "{seen}");
            assert_eq!(t.conn_actions(&state), &[jnana_ui::status::ConnAction::Retry], "{seen}");
        });
        // CS4 (defect 5): a new connect of its connection (a focus, ⌃⌘N,
        // the switcher) is this terminal's attempt too: Connecting together.
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
        cx.run_until_parked();
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(t.is_opening(), "follows the connection's new attempt: {seen}");
            assert!(t.failure_lines(cx).is_empty(), "the stop line goes with the new attempt: {seen}");
        });
    }

    /// QA Run 12 (5): a new agent terminal knows its agent and name before
    /// its open starts (`new` opened first, as the user's, and the agent's
    /// first run reopened it: Activity's "jnana" connect rows).
    #[gpui_kit::test]
    fn an_agent_terminal_opens_as_its_agent_from_the_start(cx: &mut TestAppContext) {
        let (window, first) = open_tab(cx);
        let conn = first.read_with(cx, |t, _| t.connection);
        let agent = jnana_db::AgentSession { name: "Claude Code".into(), read_only: true, ask_writes: false };
        let identity = crate::tab::AgentIdentity { name: "Qa32Bot".into(), ..Default::default() };
        let tab = cx
            .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new_for_agent(Uuid::new_v4(), conn, agent, Some(identity), window, cx)))
            .expect("the test window is open");
        tab.read_with(cx, |t, _| {
            assert_eq!(t.agent.as_ref().map(|a| a.name.to_string()).as_deref(), Some("Claude Code"));
            assert_eq!(t.identity.agent.as_ref().map(|i| i.name.to_string()).as_deref(), Some("Qa32Bot"));
            assert_ne!(link_word(t), "Closed", "its open started, after both were set");
        });
    }

    /// Esc frees a waiting run at once, with the lines the user's block 1
    /// has (it does): nothing was sent, and it says so.
    #[gpui_kit::test]
    fn esc_frees_a_run_waiting_for_its_connection(cx: &mut TestAppContext) {
        let (window, tab) = on_a_connect_that_never_answers(cx);
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(2), None, window, cx))).expect("the test window is open");
        cx.executor().advance_clock(std::time::Duration::from_secs(3));
        cx.run_until_parked();
        tab.update(cx, |t, cx| t.cancel(cx));
        cx.run_until_parked();
        tab.read_with(cx, |t, cx| {
            let seen = seen_now(t, cx);
            assert!(!t.is_running(), "{seen}");
            let b = t.blocks.last().expect("its block");
            assert_eq!(b.mark, Mark::Cancelled, "{seen}");
            let texts: Vec<&str> = b.lines.iter().map(|l| l.text.as_str()).collect();
            assert!(texts.contains(&"Not run: the terminal's connection to the server hadn't opened yet."), "{seen}");
        });
    }
}

