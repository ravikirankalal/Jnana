//! An agent working in a query tab with the user (phase 9b, boards "The
//! agent opens a file" and "Editing a file together"): its edits go through
//! the editor, so ⌘Z undoes them and the user's cursor stays where it was;
//! a strip above the editor says the agent is here and on which step.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Focusable as _, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_ui::AppIcon;

use gpui_kit::component::input::{RangeDecoration, RangeDecorationStyle};

use super::{QueryTab, QueryTabEvent};

/// The strip above the editor while an agent works in the tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentStrip {
    pub agent: String,
    pub step: Option<u32>,
    pub text: String,
}

/// What an agent's edit did, for its step on the Agent page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineEdit {
    pub removed: usize,
    pub added: usize,
}

/// Byte offset where 1-based `line` starts in `text` (`text.len()` past
/// the end).
fn line_start(text: &str, line: usize) -> usize {
    if line <= 1 {
        return 0;
    }
    text.match_indices('\n').nth(line - 2).map_or(text.len(), |(i, _)| i + 1)
}

/// The byte range of lines `start..=end` (1-based), with the newline after
/// them; `end == start - 1` is an empty range at `start` (an insert).
fn lines_range(text: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let from = line_start(text, start);
    let to = if end < start { from } else { line_start(text, end + 1) };
    from..to.max(from)
}

impl QueryTab {
    /// Shows (or clears) the strip saying an agent works here.
    pub fn set_agent_strip(&mut self, agent: Option<(&str, Option<u32>, &str)>, cx: &mut Context<Self>) {
        let strip = agent.map(|(a, step, text)| AgentStrip { agent: a.to_string(), step, text: text.to_string() });
        if strip.is_none() {
            self.agent_range.clear(cx);
        }
        if self.agent_strip != strip {
            self.agent_strip = strip;
            cx.notify();
        }
    }

    /// The text with 1-based line numbers, as an agent reads it.
    pub fn numbered_text(&self, cx: &gpui_kit::App) -> String {
        self.sql(cx).lines().enumerate().map(|(i, l)| format!("{:>4}  {l}", i + 1)).collect::<Vec<_>>().join("\n")
    }

    /// Scrolls to lines `start..=end` (1-based), selects them and gives the
    /// editor the keyboard: what the agent is about to change or run.
    pub fn reveal_lines(&mut self, start: usize, end: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.sql(cx);
        let range = lines_range(&text, start.max(1), end.max(start));
        let range = range.start..range.end.min(text.len());
        // Without the last line break, so the selection ends on the line.
        let end = if text[range.clone()].ends_with('\n') { range.end - 1 } else { range.end };
        self.reveal_range(range.start..end.max(range.start), window, cx);
    }

    /// Puts the caret at the start of line `line` (1-based; past the end
    /// goes to the last line), scrolls it into view and focuses the
    /// editor. Nothing is selected or tinted (the Scripts tree, Go to line).
    pub fn go_to_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sql(cx).split('\n').count().max(1);
        let line = line.clamp(1, count) - 1;
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(lsp_types::Position::new(line as u32, 0), window, cx);
        });
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Scrolls to statement `number` (1-based) and selects it.
    pub fn reveal_statement(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = number.checked_sub(1).and_then(|ix| self.statements.get(ix)).map(|s| s.range().clone()) else { return };
        self.reveal_range(range, window, cx);
    }

    /// The caret at the range's start (so its first line is in view), the
    /// range selected, the editor focused.
    fn reveal_range(&mut self, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.sql(cx);
        let start = range.start.min(text.len());
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let line = text[..line_start].matches('\n').count() as u32;
        let character = text[line_start..start].encode_utf16().count() as u32;
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(lsp_types::Position::new(line, character), window, cx);
            editor.set_selected_range_with_direction(range.clone(), true, cx);
        });
        // A tint that shows with or without the editor's focus; the user's
        // next edit clears it.
        let color = cx.theme().primary.opacity(0.14);
        self.agent_range.set(vec![RangeDecoration::new(range).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
        cx.notify();
    }

    /// Replaces lines `start..=end` (1-based) with `text`, or inserts it
    /// before `start` when `end` is `start - 1`. One undo step; the new
    /// lines are left selected and in view.
    pub fn replace_lines(&mut self, start: usize, end: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<LineEdit, String> {
        let current = self.sql(cx);
        let count = current.lines().count().max(1);
        if start == 0 || start > count + 1 || end + 1 < start || end > count {
            return Err(format!("lines {start}–{end} are outside the file's {count} lines (1-based; end = start - 1 inserts)"));
        }
        let range = lines_range(&current, start, end);
        let removed = if end < start { 0 } else { end - start + 1 };
        let mut new_text = text.to_string();
        // Whole lines in, whole lines out.
        if !new_text.is_empty() && !new_text.ends_with('\n') && range.end <= current.len() && (range.end < current.len() || current.ends_with('\n')) {
            new_text.push('\n');
        }
        let added = new_text.lines().count();
        let new_range = range.start..range.start + new_text.len();
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(range.clone(), cx);
            editor.replace(new_text, window, cx);
        });
        self.agent_text = Some(self.sql(cx));
        self.on_text_edited(window, cx);
        // What it wrote stays marked and in view: the user sees the edit.
        self.reveal_range(new_range, window, cx);
        cx.notify();
        Ok(LineEdit { removed, added })
    }

    pub(super) fn render_agent_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = self.agent_strip.as_ref()?;
        // Always allow (phase 14): what the agent, and the user, are always
        // allowed on this connection; each chip opens its switches.
        let connection = self.connection(cx);
        let profile = connection.and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).cloned());
        let agent_kinds = profile.as_ref().and_then(|p| crate::allow::allowed_kinds(p, Some(&strip.agent), cx));
        let yours = profile.as_ref().is_some_and(|p| crate::allow::allowed_kinds(p, None, cx).is_some());
        let step = strip.step;
        let chip = |id: &'static str, text: String, agent: Option<String>, tinted: bool, cx: &mut Context<Self>| {
            let theme = cx.theme();
            div()
                .id(id)
                .test_support()
                .flex_none()
                .h(rems(1.4667))
                .px_2()
                .flex()
                .items_center()
                .rounded(theme.radius)
                .border_1()
                .text_size(rems(0.8))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(tinted, |d| d.border_color(theme.primary.opacity(0.35)).bg(theme.primary.opacity(0.12)).text_color(theme.primary))
                .when(!tinted, |d| d.border_color(theme.border).bg(theme.muted).text_color(theme.foreground))
                .hover(|s| s.opacity(0.85))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Change what is always allowed here").build(window, cx))
                .child(SharedString::from(text))
                .when_some(connection, |d, connection| {
                    d.on_click(cx.listener(move |_, _, _, cx| cx.emit(QueryTabEvent::OpenAllowances { connection, agent: agent.clone() })))
                })
                .into_any_element()
        };
        let agent_chip = agent_kinds.map(|kinds| chip("query-agent-allowed", format!("{}: {kinds}", strip.agent), Some(strip.agent.clone()), true, cx));
        let your_chip = yours.then(|| chip("query-you-allowed", "Your commits: always allowed".to_string(), None, false, cx));
        let theme = cx.theme();
        Some(
            h_flex()
                .id("query-agent-strip")
                .test_support()
                .flex_none()
                .w_full()
                .h(rems(2.2667))
                .px_3()
                .gap_2()
                .items_center()
                .text_size(rems(0.8))
                .text_color(theme.foreground)
                .bg(theme.primary.opacity(0.07))
                .border_b_1()
                .border_color(theme.border)
                .child(Icon::new(AppIcon::Agent).xsmall().text_color(theme.primary))
                .child(div().flex_none().text_color(theme.primary).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(strip.agent.clone())))
                .child(div().min_w_0().truncate().child(SharedString::from(strip.text.clone())))
                .child(div().flex_1())
                .children(your_chip)
                .children(agent_chip)
                .children(step.map(|s| {
                    Button::new("query-agent-step")
                        .outline()
                        .xsmall()
                        .label(format!("Step {s}"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(QueryTabEvent::ShowAgentStep(s))))
                        .into_any_element()
                })),
        )
        .map(|e| e.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::lines_range;

    #[test]
    fn line_ranges_cover_whole_lines() {
        let t = "a\nbb\nccc\n";
        assert_eq!(&t[lines_range(t, 2, 2)], "bb\n");
        assert_eq!(&t[lines_range(t, 1, 3)], t);
        assert_eq!(lines_range(t, 2, 1), 2..2, "insert before line 2");
        assert_eq!(lines_range(t, 4, 3), t.len()..t.len(), "append");
        let u = "a\nb";
        assert_eq!(&u[lines_range(u, 2, 2)], "b");
    }
}
