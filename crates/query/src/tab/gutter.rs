//! The statement gutter: a strip before the line numbers where each
//! statement's first line carries a badge.
//!
//! - its number, which turns into a run triangle under the pointer;
//! - a run triangle on the cursor's statement (what ⌘↵ runs);
//! - a cancel square in a turning ring on the running statement (Esc);
//! - ✓ or ✗ on the statements a file run finished, until the next edit.
//!
//! The editor reserves the strip (a gutter decoration collection, which also
//! tints the cursor's statement) and draws the line numbers; the badges are
//! placed over the strip after the editor's own layout of the same frame, so
//! they follow scrolling, wrapping and folding without lag.

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, point, rems,
};
use gpui_kit::component::input::EditorState;
use jnana_ui::actions::{CancelRun, QUERY_CONTEXT, RunStatement, RunStatementN};

use super::{OutputBody, QueryTab, RunKind};

/// The strip's width: the badge's 18 px on the 15 px base.
const STRIP_REMS: f32 = 1.2;
/// A badge is 16 px tall, centred on its line.
const BADGE_HEIGHT_REMS: f32 = 1.0667;
/// Past this many statements only those near the visible lines get a badge
/// element each frame.
const ALL_BADGES_UP_TO: usize = 400;

// The gutter's own glyphs, on the 24-unit grid (the ring on a 16-unit one),
// drawn in the current colour.
const RUN_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 3v18l15-9z" fill="currentColor"/></svg>"#;
const DONE_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M20 6 9 17l-5-5" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
const FAILED_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12" fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="round"/></svg>"#;
const RING_TRACK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.5"/></svg>"#;
const RING_ARC: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 1.5a6.5 6.5 0 0 1 6.5 6.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#;
const RING_STOP: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="5.5" y="5.5" width="5" height="5" rx="1" fill="currentColor"/></svg>"#;

/// What a statement's gutter badge shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterBadge {
    /// Its number (1-based); a click runs it.
    Number,
    /// A run triangle: the cursor's statement, or the one under the pointer.
    Run,
    /// It is running: a cancel square in a turning ring.
    Cancel,
    /// A file run finished it.
    Done,
    /// A file run stopped at it with an error.
    Failed,
    /// Its writes wait for Commit (a connection that confirms commits).
    Pending,
    /// Running on a connection that can't cancel: the ring alone (no stop).
    Busy,
}

/// The width of the strip the editor reserves for the badges.
pub(super) fn strip_width(window: &Window) -> Pixels {
    rems(STRIP_REMS).to_pixels(window.rem_size())
}

/// The tint beside the cursor's statement: the selection's lapis, as faint
/// as the mockup's (16 % on dark, 12 % on light).
pub(super) fn band_color(cx: &App) -> gpui_kit::Hsla {
    let theme = cx.theme();
    theme.primary.opacity(if theme.is_dark() { 0.16 } else { 0.12 })
}

impl QueryTab {
    /// Each statement's badge, in order.
    pub fn gutter_badges(&self) -> Vec<GutterBadge> {
        let file_running = self.is_running_file();
        let running = self.running_statement();
        (0..self.statements.len())
            .map(|ix| {
                if Some(ix) == running && self.running.as_ref().is_some_and(|r| r.cancel_off) {
                    GutterBadge::Busy
                } else if Some(ix) == running {
                    GutterBadge::Cancel
                } else if self.pending_marks.contains(&ix) {
                    GutterBadge::Pending
                } else if let Some(mark) = self.file_mark(ix) {
                    mark
                } else if !file_running && (Some(ix) == self.cursor_statement || Some(ix) == self.gutter_hover) {
                    GutterBadge::Run
                } else {
                    GutterBadge::Number
                }
            })
            .collect()
    }

    /// The file statement being run, while a run of file statements is on.
    /// Each statement's kind (read, write, schema change), in order: the
    /// colour of its badge.
    pub fn statement_kinds(&self) -> Vec<crate::StatementKind> {
        self.statements.iter().map(|s| s.kind()).collect()
    }

    pub fn running_statement(&self) -> Option<usize> {
        self.running.as_ref()?;
        let base = self.run_base?;
        match self.run_kind? {
            // The first unanswered statement; between two, the next one.
            RunKind::Script | RunKind::Range(..) => Some(
                base + self.outputs.iter().position(|o| matches!(o.body, OutputBody::Pending)).unwrap_or(self.outputs.len()),
            ),
            RunKind::Statement | RunKind::Numbered(_) => Some(base),
            RunKind::Table => None,
        }
    }

    /// ✓ or ✗ for statement `ix` once a file run answered it.
    fn file_mark(&self, ix: usize) -> Option<GutterBadge> {
        // A file run, a range of it, and the statement it stopped at after
        // them (`launch` keeps the marks for that one).
        if !self.file_marks || self.run_kind == Some(RunKind::Table) {
            return None;
        }
        let output = self.outputs.iter().find(|o| o.statement == Some(ix))?;
        match output.body {
            OutputBody::Pending => None,
            OutputBody::Error => Some(GutterBadge::Failed),
            OutputBody::Rows(_) | OutputBody::Affected(_) => Some(GutterBadge::Done),
        }
    }

    pub(super) fn set_gutter_hover(&mut self, ix: usize, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered {
            Some(ix)
        } else if self.gutter_hover == Some(ix) {
            None
        } else {
            self.gutter_hover
        };
        if next != self.gutter_hover {
            self.gutter_hover = next;
            cx.notify();
        }
    }

    /// The badges over the editor's gutter strip; `None` without statements.
    pub(super) fn render_gutter(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.statements.is_empty() {
            return None;
        }
        let near = self.lines_near_view(cx);
        let badges = self.gutter_badges();
        let mut placed: Vec<(usize, AnyElement)> = Vec::new();
        for (ix, (statement, badge)) in self.statements.iter().zip(badges).enumerate() {
            if let Some(lines) = &near
                && !lines.contains(&statement.first_line())
            {
                continue;
            }
            let current = Some(ix) == self.cursor_statement;
            placed.push((statement.range().start, self.render_badge(ix, badge, current, window, cx)));
        }
        let editor = self.editor.clone();
        let strip = strip_width(window);
        Some(
            canvas(
                move |bounds, window, cx| place_badges(&editor, placed, strip, bounds, window, cx),
                |bounds, mut badges, window, cx| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for badge in &mut badges {
                            badge.paint(window, cx);
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// With many statements, the lines around the ones last shown (a screen
    /// above and below), so a long file does not build a badge per statement
    /// every frame. `None` means every statement.
    fn lines_near_view(&self, cx: &App) -> Option<std::ops::Range<usize>> {
        if self.statements.len() <= ALL_BADGES_UP_TO {
            return None;
        }
        let state = self.editor.read(cx);
        let rows = state.visible_row_range()?;
        // Display rows and lines differ only by wrapping and folding; a
        // screen's margin either way covers both.
        let screen = rows.len().max(40);
        let first = self.cursor.0.saturating_sub(1);
        let around = rows.start.min(first).saturating_sub(screen * 2)..rows.end.max(first) + screen * 2;
        Some(around)
    }

    fn render_badge(&self, ix: usize, badge: GutterBadge, current: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let number = ix + 1;
        let kind = self.statements.get(ix).map(|s| s.kind()).unwrap_or(crate::StatementKind::Read);
        // Writes and schema changes: warning text on a subtle warning tint;
        // the run triangle and the cancel square take the same colour.
        let (accent, fill) = if kind.is_change() {
            (theme.warning, jnana_ui::tokens::warning_tint(cx))
        } else {
            (theme.primary, theme.muted)
        };
        let shortcut_action: Option<Box<dyn gpui_kit::Action>> = if current {
            Some(Box::new(RunStatement))
        } else if number <= 9 {
            Some(Box::new(RunStatementN(number)))
        } else {
            None
        };
        let base = div()
            .id(("statement-badge", number))
            .flex()
            .items_center()
            .justify_center()
            .w(rems(STRIP_REMS))
            .h(rems(BADGE_HEIGHT_REMS))
            .rounded(rems(0.2667))
            .cursor_default();
        match badge {
            GutterBadge::Number | GutterBadge::Run => {
                let label: SharedString = format!("Run statement {number}").into();
                let tooltip_label: SharedString = run_label(number, kind).into();
                let content = if badge == GutterBadge::Run {
                    Icon::empty().data(RUN_GLYPH).size(rems(0.5333)).text_color(accent).into_any_element()
                } else {
                    let color = if kind.is_change() {
                        theme.warning
                    } else if current {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    };
                    div()
                        .text_size(rems(0.6667))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(SharedString::from(number.to_string()))
                        .into_any_element()
                };
                base.role(gpui_kit::Role::Button)
                    .aria_label(label)
                    .bg(fill)
                    .child(content)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.set_gutter_hover(ix, *hovered, cx)))
                    // The editor under the strip must not move its cursor.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _: &gpui_kit::ClickEvent, window, cx| this.run_statement_number(number, window, cx)))
                    .tooltip(move |window, cx| {
                        let tooltip = Tooltip::new(tooltip_label.clone());
                        match &shortcut_action {
                            Some(action) => tooltip.action(action.as_ref(), Some(QUERY_CONTEXT)),
                            None => tooltip,
                        }
                        .build(window, cx)
                    })
                    .into_any_element()
            }
            GutterBadge::Cancel => {
                let ring = rems(1.0667).to_pixels(window.rem_size());
                let glyph = |data: &'static [u8]| Icon::empty().data(data).size(ring);
                base.role(gpui_kit::Role::Button)
                    .aria_label(SharedString::from(format!("Cancel statement {number}")))
                    .relative()
                    .child(div().absolute().child(glyph(RING_TRACK).text_color(theme.border)))
                    .child(
                        div().absolute().child(
                            Spinner::new().icon(glyph(RING_ARC)).color(accent).with_size(Size::Size(ring)),
                        ),
                    )
                    .child(div().absolute().child(glyph(RING_STOP).text_color(accent)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &gpui_kit::ClickEvent, _, cx| this.cancel(cx)))
                    .tooltip(|window, cx| Tooltip::new("Cancel").action(&CancelRun, Some(QUERY_CONTEXT)).build(window, cx))
                    .into_any_element()
            }
            GutterBadge::Busy => {
                let ring = rems(1.0667).to_pixels(window.rem_size());
                let glyph = |data: &'static [u8]| Icon::empty().data(data).size(ring);
                base.role(gpui_kit::Role::Image)
                    .aria_label(SharedString::from(format!("Statement {number} running; cancel unavailable")))
                    .relative()
                    .child(div().absolute().child(glyph(RING_TRACK).text_color(theme.border)))
                    .child(
                        div().absolute().child(
                            Spinner::new().icon(glyph(RING_ARC)).color(accent).with_size(Size::Size(ring)),
                        ),
                    )
                    .tooltip(|window, cx| Tooltip::new("Running. Cancel isn’t available on this connection").build(window, cx))
                    .into_any_element()
            }
            GutterBadge::Pending => {
                let label: SharedString = format!("Statement {number} pending commit").into();
                base.role(gpui_kit::Role::Image)
                    .aria_label(label)
                    // An 8px hollow ring in the warning colour, as drawn.
                    .child(
                        div()
                            .size(rems(0.5333))
                            .rounded_full()
                            .border(gpui_kit::px(1.5))
                            .border_color(theme.warning),
                    )
                    .tooltip(|window, cx| Tooltip::new("Pending commit").build(window, cx))
                    .into_any_element()
            }
            GutterBadge::Done | GutterBadge::Failed => {
                let done = badge == GutterBadge::Done;
                let label: SharedString =
                    format!("Statement {number} {}", if done { "done" } else { "failed" }).into();
                let tooltip_label = label.clone();
                let glyph = if done {
                    Icon::empty().data(DONE_GLYPH).size(rems(0.7333)).text_color(theme.success)
                } else {
                    Icon::empty().data(FAILED_GLYPH).size(rems(0.6667)).text_color(theme.danger)
                };
                base.role(gpui_kit::Role::Image)
                    .aria_label(label)
                    .child(h_flex().child(glyph))
                    .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
                    .into_any_element()
            }
        }
    }
}

/// A run badge's tooltip text, before its keys: "Run statement 3 · writes data".
pub(super) fn run_label(number: usize, kind: crate::StatementKind) -> String {
    format!("Run statement {number}{}", kind.note())
}

/// Lays each badge out on its statement's first line, at the strip, using
/// the editor's layout of this frame (its prepaint ran just before). Lines
/// off screen get no badge.
fn place_badges(
    editor: &Entity<EditorState>,
    badges: Vec<(usize, AnyElement)>,
    strip: Pixels,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let spots: Vec<(Option<(Point<Pixels>, Pixels)>, AnyElement)> = {
        let state = editor.read(cx);
        let x = state.input_bounds().origin.x;
        badges
            .into_iter()
            .map(|(offset, badge)| {
                let line = state.range_to_bounds(&(offset..offset)).map(|b| (point(x, b.origin.y), b.size.height));
                (line, badge)
            })
            .collect()
    };
    let mut shown = Vec::with_capacity(spots.len());
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for (line, mut badge) in spots {
            let Some((origin, line_height)) = line else { continue };
            if origin.y + line_height < bounds.top() || origin.y > bounds.bottom() {
                continue;
            }
            let size = badge.layout_as_root(AvailableSpace::min_size(), window, cx);
            let at = origin + point((strip - size.width) / 2., (line_height - size.height) / 2.);
            badge.prepaint_at(at, window, cx);
            shown.push(badge);
        }
    });
    shown
}
