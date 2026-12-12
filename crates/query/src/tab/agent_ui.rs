//! An agent working in a query tab with the user (phase 9b, boards "The
//! agent opens a file" and "Editing a file together"): its edits go through
//! the editor, so ⌘Z undoes them and the user's cursor stays where it was;
//! a strip above the editor says the agent is here and on which step.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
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

/// The strip after a release (canvas Agent status, after).
fn released_text(agent: &str, at: &str) -> String {
    format!("{agent} released this file at {at}. Its edits stay; undo them with ⌘Z.")
}

impl QueryTab {
    /// Shows (or clears) the strip saying an agent works here.
    pub fn set_agent_strip(&mut self, agent: Option<(&str, Option<u32>, &str)>, cx: &mut Context<Self>) {
        let strip = agent.map(|(a, step, text)| AgentStrip { agent: a.to_string(), step, text: text.to_string() });
        if strip.is_none() {
            self.agent_range.clear(cx);
            self.agent_chip = None;
            self.agent_holds = false;
        } else if self.released.take().is_some() {
            cx.notify();
        }
        // A closed delete card's words stay only while the app still shows
        // the question it asked.
        if self.delete_ended.as_ref().is_some_and(|(asked, _)| strip.as_ref().is_none_or(|s| &s.text != asked)) {
            self.delete_ended = None;
        }
        // The agent's next step (a new step number): an ended run's step
        // gives way to it.
        if self.last_run_step.is_some() && strip.as_ref().map(|s| s.step) != self.agent_strip.as_ref().map(|s| s.step) {
            self.last_run_step = None;
        }
        if self.agent_strip != strip {
            self.agent_strip = strip;
            cx.notify();
        }
    }

    /// The agent was renamed: the strip shown now (and a table tab's note
    /// under its grid, and an open delete card) take its new name, keeping
    /// the step and text. Nothing without a strip.
    pub fn rename_agent_strip(&mut self, name: &str, cx: &mut Context<Self>) {
        // An open card asks in the agent's current name, strip or not.
        if self.rename_delete_ask(name) {
            cx.notify();
        }
        let Some(strip) = self.agent_strip.as_mut() else { return };
        if strip.agent == name {
            return;
        }
        let old = std::mem::replace(&mut strip.agent, name.to_string());
        self.results_ui.update(cx, |c, cx| c.rename_agent_note(&old, name, cx));
        cx.notify();
    }

    /// The words the agent's strip shows after the agent's name, as shown:
    /// during a code run's step "Code run c20, step 3: …"; a delete card
    /// that closed while the strip still asks says what happened instead
    /// ("Not deleted: …"). `None` without a strip.
    pub fn agent_strip_text(&self) -> Option<String> {
        let strip = self.agent_strip.as_ref()?;
        let said = match &self.delete_ended {
            Some((asked, ended)) if *asked == strip.text => ended,
            _ => &strip.text,
        };
        Some(match &self.code_run {
            Some(run) => super::agent_work::code_run_text(run, said),
            None => said.clone(),
        })
    }

    /// The agent's state on its strip, after the strip's text (canvas Agent
    /// status: "Working · step 21", "Active · 4 s ago", "Waiting for you",
    /// "Idle since 15:02", "Left · frees at 15:17"); the app keeps it current.
    /// `holds`: the agent holds this tab's connection now, so ⋯ offers
    /// Release connection… (never otherwise: it would do nothing).
    pub fn set_agent_chip(&mut self, chip: Option<jnana_ui::AgentChip>, holds: bool, cx: &mut Context<Self>) {
        if self.agent_chip != chip || self.agent_holds != holds {
            self.agent_chip = chip;
            self.agent_holds = holds;
            cx.notify();
        }
    }

    /// After the user released the connection from `agent` at `at`
    /// ("15:20"): the agent's strip gives way to "Claude Code released this
    /// file at 15:20. Its edits stay; undo them with ⌘Z." until an agent
    /// works here again (or `None` clears it).
    pub fn set_released(&mut self, released: Option<(&str, &str)>, cx: &mut Context<Self>) {
        let text = released.map(|(agent, at)| released_text(agent, at));
        if text.is_some() {
            self.agent_strip = None;
            self.agent_chip = None;
            self.agent_holds = false;
            self.agent_range.clear(cx);
        }
        if self.released != text {
            self.released = text;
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
        // The agent's lines (17l), with or without the editor's focus; the
        // user's next edit or a save clears them. The decoration only keeps
        // the range as the text moves: the tint across the whole line and
        // the 2 px Agent bar are painted by `render_agent_bars`.
        let color = gpui_kit::Hsla::transparent_black();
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

    /// After a release: "Yours · Claude Code released this file at 15:20…"
    /// on the chrome, no chip, no ⋯ (canvas Agent status, after).
    fn render_released(&self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        h_flex()
            .id("query-agent-released")
            .test_support()
            .flex_none()
            .w_full()
            .h(rems(2.1333))
            .px_3()
            .gap_2()
            .items_center()
            .text_size(rems(0.8667))
            .text_color(theme.foreground)
            .bg(theme.tab_bar)
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Yours"))
            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(text.to_string())))
            .into_any_element()
    }

    pub(super) fn render_agent_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.agent_strip.is_none()
            && let Some(text) = &self.released
        {
            return Some(self.render_released(text, cx));
        }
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
                .when(tinted, |d| d.border_color(jnana_ui::Tone::Agent.line(cx)).bg(jnana_ui::Tone::Agent.tint(cx)).text_color(jnana_ui::Tone::Agent.fg(cx)))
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
        let state_chip = self.agent_chip.as_ref().map(|c| jnana_ui::agent_status::agent_chip(c, cx));
        // ⋯: Show on the Agent page, then Release connection…, which only
        // asks: the app opens the Agent page's confirmation and releases
        // there, never from the strip directly.
        let more = {
            let (show, release) = (cx.entity().downgrade(), cx.entity().downgrade());
            let connection = connection.filter(|_| self.agent_holds);
            Button::new("query-agent-more")
                .ghost()
                .xsmall()
                .icon(Icon::new(AppIcon::More))
                .accessibility_label(format!("More for {}", strip.agent))
                .dropdown_menu(move |menu, _, _| {
                    let (show, release) = (show.clone(), release.clone());
                    menu.item(PopupMenuItem::new("Show on the Agent page").on_click(move |_, _, cx| {
                        _ = show.update(cx, |_, cx| {
                            cx.emit(match step {
                                Some(s) => QueryTabEvent::ShowAgentStep(s),
                                None => QueryTabEvent::ShowOnAgentPage,
                            })
                        });
                    }))
                    .when_some(connection, |menu, connection| {
                        menu.separator().item(jnana_ui::agent_status::release_menu_item(move |_, _, cx| {
                            _ = release.update(cx, |_, cx| cx.emit(QueryTabEvent::RequestRelease { connection }));
                        }))
                    })
                })
        };
        // During a code run's step (17l): "Code run c20, step 3: …", the
        // run's chip and Stop code run.
        let text = self.agent_strip_text().unwrap_or_default();
        // The strip's second row (canvas F5, T2): the run's RunMark with
        // "Running code: <reason>" (or "Waiting for your OK"), "4 steps ·
        // 56 s", then Stop code run.
        let reason = self.agent_note.as_ref().and_then(|n| n.reason.as_deref()).map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
        let state = self.code_run_state().unwrap_or("Running code");
        // Waiting for the user is a warning, as on the Agent page.
        let run_tone = if state == "Running code" { jnana_ui::Tone::Agent } else { jnana_ui::Tone::Warning };
        let run_label = match reason {
            Some(r) => format!("{state}: {r}"),
            None => state.to_string(),
        };
        let chip_text = self.code_run.as_ref().and_then(|r| super::agent_work::run_chip_text(r.chip.as_deref(), self.code_run_started));
        let run_row = self.code_run.as_ref().map(|r| {
            let run = r.run.clone();
            let stop = Button::new("query-agent-stop-run")
                .outline()
                .xsmall()
                .label("Stop code run")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(QueryTabEvent::StopCodeRun { run: run.clone() })));
            h_flex()
                .w_full()
                .pb_1()
                .gap_2()
                .items_center()
                .child(super::agent_work::run_chip(run_label, run_tone, cx))
                .child(div().flex_1())
                .children(chip_text.map(|t| {
                    div()
                        .id("query-agent-run-time")
                        .test_support()
                        .flex_none()
                        .text_size(rems(0.8))
                        .text_color(cx.theme().muted_foreground)
                        .child(SharedString::from(t))
                }))
                .child(stop)
        });
        let agent = jnana_ui::Tone::Agent;
        let (agent_fg, agent_faint) = (agent.fg(cx), agent.faint(cx));
        let theme = cx.theme();
        let first = h_flex()
                .w_full()
                .min_h(rems(2.2667))
                .py_1()
                .gap_2()
                .items_center()
                // The agent's mark opens its AgentDetails, as in Activity.
                .child(jnana_ui::agent_details("query-agent-details", &strip.agent, cx).trigger(jnana_ui::AgentTrigger::Mark))
                .child(div().flex_none().text_color(agent_fg).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(strip.agent.clone())))
                // The whole sentence: it wraps rather than cutting off what
                // the user should know ("Its edits are undone with ⌘Z").
                .child(div().id("query-agent-strip-text").test_support().flex_1().min_w_0().whitespace_normal().child(SharedString::from(text)))
                .children(state_chip)
                .children(your_chip)
                .children(agent_chip)
                .children(step.map(|s| {
                    // During a code run the chip names the run's step, as the
                    // strip's text does ("Code run c17, step 7"); it still
                    // opens the session's step on the Agent page.
                    let shown = self.strip_step_label().unwrap_or(s);
                    Button::new("query-agent-step")
                        .outline()
                        .xsmall()
                        .label(format!("Step {shown}"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(QueryTabEvent::ShowAgentStep(s))))
                        .into_any_element()
                }))
                .child(more);
        Some(
            gpui_kit::component::v_flex()
                .id("query-agent-strip")
                .test_support()
                .flex_none()
                .w_full()
                .px_3()
                .text_size(rems(0.8))
                .text_color(theme.foreground)
                .bg(agent_faint)
                .border_b_1()
                .border_color(theme.border)
                .child(first)
                .children(run_row)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{lines_range, released_text};

    #[test]
    fn the_released_strip_says_the_edits_stay() {
        assert_eq!(released_text("Claude Code", "15:20"), "Claude Code released this file at 15:20. Its edits stay; undo them with ⌘Z.");
    }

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
