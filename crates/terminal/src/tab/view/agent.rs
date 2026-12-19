//! Drawing the agent in a terminal: an agent's note in the transcript, its
//! own input line above the prompt, the strip on top of an agent's
//! terminal (state, access, Stop, Release), and the rolled-back line.
//!
//! Not here: the blocks, the gate and the prompt line (`view.rs`), what the
//! agent state is (`agent_state.rs`), the agent's details popover and
//! allow chips (`identity.rs`, `allow.rs`).

use super::*;

impl TerminalTab {
    /// An agent's note in the transcript (a saved-code step, canvas Code
    /// runs): the margin of an agent block, and "✓ {text}" in prose.
    pub(super) fn render_agent_note(&self, ix: usize, block: &Block, cx: &Context<Self>) -> AnyElement {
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
    pub(super) fn render_agent_line(&self, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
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

    /// An agent's terminal: whose tab it is, Stop while it runs, and
    /// Release while the agent holds the connection (canvas AgentStrip).
    /// Connected: "{name} is working in this tab", tinted. Not connected
    /// (it left, or the tab came back with its connection): a hollow ring,
    /// "{name} · not connected", on the chrome; the terminal is the user's.
    pub(super) fn render_agent_strip(&self, cx: &Context<Self>) -> Option<AnyElement> {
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
            super::super::last_agent::strip_stopped_copy(&name, &self.connection_name(cx))
        } else {
            super::super::last_agent::strip_copy(&name, connected)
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
                .when(copy.gone, |d| d.child(jnana_ui::StatusDot::new(jnana_ui::Tone::Muted).ring()))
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
                        .dropdown_menu(move |menu, _, cx| {
                            let (show, release) = (show.clone(), release.clone());
                            menu.item(PopupMenuItem::new("Show on the Agent page").on_click(move |_, _, cx| {
                                _ = show.update(cx, |_, cx| cx.emit(TerminalEvent::ShowOnAgentPage));
                            }))
                            .when(holds, |menu| {
                                menu.separator().item(jnana_ui::agent_status::release_menu_item(
                                    move |_, _, cx| {
                                        _ = release.update(cx, |_, cx| cx.emit(TerminalEvent::RequestRelease));
                                    },
                                    cx,
                                ))
                            })
                        })
                })
                .into_any_element(),
        )
    }

    /// "Rolled back when the connection closed": one faint line after the
    /// block it follows (14l), in the opening lines' font and indent.
    pub(super) fn render_rolled_back(&self, after: Option<u64>, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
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
