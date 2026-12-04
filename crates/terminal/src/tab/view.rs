//! Drawing a terminal tab (Terminal canvas, boards 6.1–6.8): the status
//! header with its Settings button, then one scrolling transcript as psql
//! shows it in a terminal (the client's opening lines with the keys, each
//! block's prompt line and output with the commit gate under the block that
//! opened the transaction, then the live prompt as the next line, with its
//! right prompt), and the settings sheet beside it when open.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Editor;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, DismissEvent, Focusable as _, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, Render, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, WeakEntity, Window, anchored, deferred, div,
    point, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnStatus, ConnectionRegistry};
use jnana_db::Engine;
use jnana_db::console::PromptState;
use jnana_ui::AppIcon;

use super::{TerminalEvent, TerminalTab};
use crate::block::{Block, CopyFormat, CopyPart, Faint, LineKind, Mark, faint_ranges};
use crate::prompt::{self, Tone, TxnShown};

/// "Show result history", last in a block's menu (phase 7 decision 8, no
/// key; the app answers [`TerminalEvent::ShowHistory`]).
const SHOW_HISTORY: bool = true;

/// The transcript's rows, as a multiple of the code font's size (the
/// editor's own leading, so the input and the output line up).
const LINE_HEIGHT: f32 = 1.5;

/// The width of one monospace character, as a share of the font size.
const CHAR_WIDTH: f32 = 0.6;

/// The editor's left padding at its smallest size tier, which the prompt
/// line takes back so the input starts right after the prompt.
const EDITOR_INSET: Pixels = gpui_kit::px(4.);

/// The gutter's cell on a transcript row, one row high.
fn gutter_cell(line_h: Pixels) -> gpui_kit::Div {
    div().w(rems(0.875)).h(line_h).flex_none().flex().items_center().justify_center()
}

/// A client prompt followed by one space, as a terminal shows it before
/// the input ("SQL> ", "nfs=> ").
fn with_space(prompt: &str) -> String {
    if prompt.is_empty() || prompt.ends_with(char::is_whitespace) { prompt.to_string() } else { format!("{prompt} ") }
}

/// A prompt in the transcript, muted, with psql's transaction marker
/// ("nfs=*>", "nfs=!>") in its colour.
fn prompt_text(prompt: &str, engine: Engine, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    let p = with_space(prompt);
    let marked = if engine == Engine::Postgres { p.trim_end().rfind(['*', '!']).filter(|i| *i + 2 >= p.trim_end().len()) } else { None };
    let row = h_flex().flex_none().text_color(theme.muted_foreground);
    match marked {
        Some(i) => row
            .child(p[..i].to_string())
            .child(div().text_color(if &p[i..i + 1] == "*" { theme.warning } else { theme.danger }).child(p[i..i + 1].to_string()))
            .child(p[i + 1..].to_string()),
        None => row.child(p),
    }
}

/// The prompts of a past block's input lines: its own prompt on the first,
/// the client's continuation prompts (from the text before each line) on
/// the others.
fn block_prompts(console: &jnana_db::console::Console, state: &PromptState, first: &str, input: &str) -> Vec<String> {
    let mut out = vec![first.to_string()];
    let mut upto = 0;
    for line in input.split_inclusive('\n') {
        upto += line.len();
        if line.ends_with('\n') {
            out.push(console.continuation_prompt(state, &input[..upto]));
        }
    }
    out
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
        let tab = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| copy_menu(menu, tab.clone(), ix, format, has_table, has_sql, window, cx));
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
        let info = self.server_info(cx);
        let (dot, status): (Hsla, &str) = if self.held {
            (theme.muted_foreground, "Waiting for Connect")
        } else if self.session().is_some() {
            (theme.success, "Connected")
        } else if self.is_opening() {
            (theme.warning, "Connecting…")
        } else if self.open_error().is_some() || matches!(registry.status(self.connection), ConnStatus::Failed(_)) {
            (theme.danger, "Couldn't connect")
        } else {
            (theme.muted_foreground, "Not connected")
        };
        let mut items: Vec<String> = Vec::new();
        if let Some(i) = info.as_ref().filter(|i| !i.version.is_empty()) {
            items.push(short_version_line(self.engine, &i.version));
        }
        if let Some(p) = profile {
            items.push(format!("{}:{}", p.host, p.port));
        }
        let database = info.as_ref().map(|i| i.current_database.clone()).filter(|d| !d.is_empty()).or_else(|| profile.map(|p| p.database.clone()));
        if let Some(db) = database.filter(|d| !d.is_empty()) {
            items.push(format!("{} {db}", if self.engine == Engine::Oracle { "schema" } else { "database" }));
        }
        let user = info.as_ref().map(|i| i.current_user.clone()).filter(|u| !u.is_empty()).or_else(|| profile.map(|p| p.user.clone()));
        if let Some(u) = user.filter(|u| !u.is_empty()) {
            items.push(format!("user {u}"));
        }
        if let Some(pid) = self.pid(cx) {
            items.push(format!("{} {pid}, own connection", pid_word(self.engine)));
        }
        let (txn_text, txn_color) = match self.txn_shown(cx) {
            TxnShown::Idle => ("No open transaction".to_string(), theme.muted_foreground),
            TxnShown::Open { writes } => {
                let rows = self.txn(cx).map_or(0, |t| t.rows);
                (format!("In transaction · {writes} {}, {}", if writes == 1 { "write" } else { "writes" }, rows_word(rows)), theme.warning)
            }
            TxnShown::Failed => ("Transaction failed · roll back to continue".to_string(), theme.danger),
        };
        let production = self.is_production(cx);
        h_flex()
            .h_8()
            .flex_none()
            .px_4()
            .gap_3()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(h_flex().gap_1p5().child(div().size_1p5().rounded_full().bg(dot)).child(div().text_color(theme.foreground).child(status)))
            .children(items.into_iter().map(|i| div().whitespace_nowrap().child(i)))
            .child(div().flex_1())
            .when(self.held, |d| {
                d.child(Button::new("terminal-connect").label("Connect").small().primary().on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))
            })
            .child(div().whitespace_nowrap().text_color(txn_color).child(txn_text))
            .when(production, |d| {
                d.child(div().px_1p5().rounded(theme.radius).bg(jnana_ui::tokens::danger_tint(cx)).text_color(theme.danger).child("Production"))
            })
            .child(self.render_settings_button(cx))
    }

    /// A past block, as psql in a terminal shows it: the prompt line with the
    /// statement as typed (continuation prompts on its further lines), then
    /// the client's output exactly as formatted. Nothing wraps: a block
    /// wider than the view scrolls sideways on its own, across the block's
    /// full width. The gutter mark sits left of it; the timing sits over its
    /// first line, at the right.
    fn render_block(&self, ix: usize, block: &Block, state: &PromptState, line_h: Pixels, gate: Option<AnyElement>, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = self.selected == Some(ix);
        // A block the settings sheet ran is marked in the primary colour.
        let dot = if block.from_settings { theme.primary } else { rule_color(theme) };
        let gutter: AnyElement = match block.mark {
            Mark::Ok => div().size_1p5().rounded_full().bg(dot).into_any_element(),
            Mark::Error => div().text_color(theme.danger).child("×").into_any_element(),
            Mark::Refused => div().text_color(theme.warning).child("⊘").into_any_element(),
            Mark::Cancelled => div().text_color(theme.muted_foreground).child("⊘").into_any_element(),
            Mark::Running => div().text_color(theme.muted_foreground).child("…").into_any_element(),
        };
        let timing = match (block.mark, block.finished) {
            (Mark::Running, _) => "running…".to_string(),
            (_, Some(at)) if block.from_settings => format!("Terminal settings · {}", at.format("%H:%M:%S")),
            (_, Some(at)) => format!("{} · {}", prompt::duration(block.elapsed), at.format("%H:%M:%S")),
            _ => String::new(),
        };
        let timing_color = if block.from_settings { theme.primary } else { theme.muted_foreground };
        // The statement as typed: the block's prompt on its first line, the
        // client's continuation prompts on the others.
        let prompts = block_prompts(&self.console, state, &block.prompt, &block.input);
        let input_rows: Vec<AnyElement> = block
            .input
            .split('\n')
            .zip(prompts)
            .map(|(text, p)| {
                h_flex()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(prompt_text(&p, self.engine, theme))
                    .child(div().text_color(theme.foreground).child(text.to_string()))
                    .into_any_element()
            })
            .collect();
        let (visible, hidden) = block.visible();
        let tab = cx.weak_entity();
        let faint = |f: Faint| HighlightStyle { color: Some(if f == Faint::Null { theme.muted_foreground } else { rule_color(theme) }), ..Default::default() };
        let lines = visible.iter().map(|l| {
            let color = match l.kind {
                LineKind::Out | LineKind::Statement => theme.foreground,
                LineKind::Muted => theme.muted_foreground,
                LineKind::Error => theme.danger,
                LineKind::Refused => theme.warning,
                LineKind::Note => theme.warning,
            };
            let text = if l.text.is_empty() { " ".to_string() } else { l.text.clone() };
            let line = div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(color)
                .when(l.kind == LineKind::Statement, |d| d.font_weight(gpui_kit::FontWeight::SEMIBOLD));
            match &l.link {
                Some(path) => {
                    let (path, tab) = (path.clone(), tab.clone());
                    line.child(
                        div()
                            .id(SharedString::from(format!("link-{}-{}", block.id, path.display())))
                            .cursor_pointer()
                            .text_color(theme.primary)
                            .underline()
                            .child(text)
                            .on_click(move |_, _, cx| {
                                _ = tab.update(cx, |_, cx| cx.emit(TerminalEvent::OpenFile(path.clone())));
                            }),
                    )
                    .into_any_element()
                }
                // Client output: NULLs and the table's rules drawn faint.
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
        });
        let block_id = block.id;
        let (format, has_table, has_sql) = (self.copy_format, block.table.is_some(), !block.statements.is_empty());
        let menu_tab = cx.weak_entity();
        // The selected block's bar (phase 7 board 7.2): Open in grid, Copy ▾
        // and ⋯, the block's menu.
        let bar = selected.then(|| {
            let (grid_tab, copy_tab, more_tab) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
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
                    Button::new(("terminal-block-copy", block_id as usize))
                        .ghost()
                        .xsmall()
                        .label("Copy")
                        .dropdown_caret(true)
                        .dropdown_menu(move |menu, window, cx| copy_items(menu, copy_tab.clone(), ix, format, has_table, window, cx)),
                )
                .child(
                    Button::new(("terminal-block-more", block_id as usize))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(AppIcon::More))
                        .accessibility_label("More")
                        .dropdown_menu(move |menu, window, cx| copy_menu(menu, more_tab.clone(), ix, format, has_table, has_sql, window, cx)),
                )
        });
        h_flex()
            .id(("terminal-block", block_id as usize))
            .relative()
            .items_start()
            .gap_2()
            .px_4()
            .when(selected, |d| d.bg(theme.selection))
            .on_click(cx.listener(move |this, _, _, cx| this.select_block(Some(ix), cx)))
            .child(gutter_cell(line_h).child(gutter))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        // The block's own sideways scroll: its rows are its
                        // direct children at their full width (items_start),
                        // so a wide result scrolls instead of wrapping. The
                        // wheel's vertical motion goes on to the transcript.
                        v_flex()
                            .id(("terminal-block-x", block_id as usize))
                            .w_full()
                            .items_start()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .children(input_rows)
                            .children(lines)
                            .when(hidden > 0, |d| {
                                d.child(
                                    div().py_1().child(
                                        Button::new(("terminal-more", block_id as usize))
                                            .label(format!("Show more · {hidden} more lines"))
                                            .xsmall()
                                            .ghost()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(b) = this.blocks.iter_mut().find(|b| b.id == block_id) {
                                                    b.show_more();
                                                }
                                                cx.notify();
                                            })),
                                    ),
                                )
                            }),
                    )
                    // The commit gate, under the block that opened the
                    // transaction (board 6.2); it doesn't scroll sideways.
                    .children(gate),
            )
            // The time at the right of the prompt line, as on the canvas
            // (its `pline`), laid over the block instead of beside it so the
            // output below uses the block's full width. Its background keeps
            // it readable over a long first line; the selected block's bar
            // goes over it.
            .when(!timing.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_4()
                        .bg(theme.background)
                        .child(
                            div()
                                .h(line_h)
                                .pl_3()
                                .flex()
                                .items_center()
                                .when(selected, |d| d.bg(theme.selection))
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(timing_color)
                                .child(timing),
                        ),
                )
            })
            .children(bar)
            .context_menu(move |menu, window, cx| copy_menu(menu, menu_tab.clone(), ix, format, has_table, has_sql, window, cx))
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
        let pid = match (self.pid(cx), self.held, self.open_error()) {
            (Some(p), _, _) => format!("Own connection, {} {p}. ", pid_word(self.engine)),
            (None, true, _) => "Its own connection opens when you choose Connect. ".to_string(),
            (None, _, Some(e)) => format!("Couldn't open its connection: {e} "),
            (None, _, None) if self.is_opening() => "Opening its own connection… ".to_string(),
            (None, _, None) => "Its own connection opens when the prompt has focus. ".to_string(),
        };
        let help = match self.engine {
            Engine::Postgres => "Type \\? for commands, \\h for SQL help, \\q to close this tab.",
            Engine::MySql => "Type help for commands, \\G for vertical output.",
            Engine::Oracle => "Type HELP for commands; / runs the buffer.",
        };
        // The terminal's own keys, which the key-hint bar used to show.
        let keys = format!(
            "↵ runs a complete statement · {} history · {} blocks · {} copy · {} clear",
            key("⌃R", "Ctrl+R"),
            key("⌘↑↓", "Ctrl+↑↓"),
            key("⌘C", "Ctrl+C"),
            key("⌘L", "Ctrl+L")
        );
        // In the transcript's font, the lines a client prints when it starts,
        // always at the top of the transcript, aligned with the blocks'
        // input (past the gutter).
        h_flex()
            .items_start()
            .gap_2()
            .px_4()
            .pb(rems(0.4))
            .child(div().w(rems(0.875)).flex_none())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.muted_foreground)
                    .child(div().whitespace_nowrap().text_color(theme.foreground).child(first))
                    .child(div().whitespace_nowrap().child(format!("{pid}SQL only: it never starts programs.")))
                    .child(div().whitespace_nowrap().child(help))
                    .child(div().whitespace_nowrap().child(keys)),
            )
    }

    /// The gate in the transcript (board 6.2), with the id of the block it
    /// sits under: the Run-anyway question under the block it holds, the
    /// commit gate (or the failed transaction's) under the block that opened
    /// the transaction, else the last block.
    fn render_gate(&self, cx: &Context<Self>) -> Option<(Option<u64>, AnyElement)> {
        let theme = cx.theme();
        let name = self.connection_name(cx);
        let bar = |danger: bool, title: String, note: String| {
            h_flex()
                .flex_none()
                .gap_3()
                .mt(rems(0.4))
                .mb(rems(0.1333))
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(if danger { jnana_ui::tokens::danger_tint(cx) } else { jnana_ui::tokens::warning_tint(cx) })
                .font_family(theme.font_family.clone())
                .text_sm()
                .line_height(rems(1.25))
                .whitespace_normal()
                .child(Icon::new(AppIcon::Warning).small().text_color(if danger { theme.danger } else { theme.warning }))
                .child(v_flex().flex_1().min_w_0().child(div().text_color(theme.foreground).child(title)).child(div().text_xs().text_color(theme.muted_foreground).child(note)))
        };
        if let Some(c) = &self.confirm {
            return Some((
                Some(c.block),
                bar(false, "Jnana asks before running this.".into(), "Run anyway sends it as typed; Esc leaves it.".into())
                    .child(Button::new("terminal-confirm-cancel").label("Cancel").small().outline().on_click(cx.listener(|this, _, _, cx| this.dismiss_confirm(cx))))
                    .child(Button::new("terminal-confirm-run").label("Run anyway").small().warning().on_click(cx.listener(|this, _, window, cx| this.confirm_run(window, cx))))
                    .into_any_element(),
            ));
        }
        let under = self.txn_block.or_else(|| self.blocks.last().map(|b| b.id));
        let verb = |t: &super::TxnSummary| t.first_write.as_deref().map(jnana_db::sql::first_keyword).filter(|v| !v.is_empty()).unwrap_or_else(|| "The transaction".into());
        if self.txn_shown(cx) == TxnShown::Failed {
            let txn = self.txn(cx);
            let what = txn.as_ref().map(|t| format!("its {} of {}", verb(t), rows_word(t.rows))).unwrap_or_else(|| "it".into());
            return Some((
                under,
                bar(true, format!("The transaction failed, so {what} can’t be committed."), "Roll back to continue, or type ROLLBACK;".into())
                    .child(Button::new("terminal-rollback").label("Roll back").small().outline().on_click(cx.listener(|this, _, window, cx| this.end_transaction(false, window, cx))))
                    .into_any_element(),
            ));
        }
        let confirms = ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|p| p.confirms_commits());
        let txn = self.txn(cx).filter(|t| confirms && t.writes > 0)?;
        let marked = if self.is_production(cx) { format!("{name} (Production)") } else { name };
        Some((
            under,
            bar(false, format!("{} changed {} in {marked}.", verb(&txn), rows_word(txn.rows)), "Nothing is committed until you choose Commit, or type COMMIT; or ROLLBACK;".into())
                .child(Button::new("terminal-rollback").label("Roll back").small().outline().on_click(cx.listener(|this, _, window, cx| this.end_transaction(false, window, cx))))
                .child(Button::new("terminal-commit").label("Commit").small().warning().on_click(cx.listener(|this, _, window, cx| this.end_transaction(true, window, cx))))
                .into_any_element(),
        ))
    }

    /// The live prompt: the next line of the transcript after the last
    /// output, as in psql in a terminal. The client's prompt ("SQL> ",
    /// "nfs=*> ") and the input share one line, font and baseline, with the
    /// cursor right after the prompt; further input lines continue in place
    /// beside the continuation prompts. The right prompt (status, user@db,
    /// transaction, timing) sits muted at the right of the first line and
    /// hides once the input reaches it.
    fn render_prompt_line(&self, line_h: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        let info = self.server_info(cx);
        let user = info.as_ref().map(|i| i.current_user.clone()).filter(|u| !u.is_empty()).or_else(|| profile.map(|p| p.user.clone())).unwrap_or_default();
        let database = info.as_ref().map(|i| i.current_database.clone()).filter(|d| !d.is_empty()).or_else(|| profile.map(|p| p.database.clone())).unwrap_or_default();
        let right = prompt::right_prompt(&user, &database, self.txn_shown(cx), self.running.is_some(), self.last_run.map(|(m, d, _)| (m, d)));
        let prompts: Vec<String> = self.line_prompts(cx).iter().map(|p| with_space(p)).collect();
        let input = self.input(cx);
        let rows = prompts.len().clamp(1, 12);
        let first_used = prompts.first().map_or(0, |p| p.chars().count()) + input.split('\n').next().map_or(0, |l| l.chars().count());
        let shows_right = prompt::right_prompt_fits(&right, first_used, self.columns);
        let tone = |t: Tone| match t {
            Tone::Txn => theme.warning,
            Tone::Failed | Tone::Production => theme.danger,
            Tone::Idle => theme.success,
            Tone::Primary => theme.primary,
            Tone::Muted => theme.muted_foreground,
        };
        let right_prompt = shows_right.then(|| {
            h_flex()
                .absolute()
                .top_0()
                .right_4()
                .h(line_h)
                .gap(rems(0.75))
                .whitespace_nowrap()
                .children(right.into_iter().map(|s| div().text_color(tone(s.tone)).child(s.text)))
        });
        h_flex()
            .id("terminal-prompt-line")
            .relative()
            .items_start()
            .gap_2()
            .px_4()
            .child(gutter_cell(line_h))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .child(v_flex().flex_none().children(prompts.iter().map(|p| prompt_text(p, self.engine, theme).whitespace_nowrap())))
                    .child(
                        div().key_context(crate::CONTEXT).flex_1().min_w_0().h(line_h * rows as f32).child(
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
                                .text_size(theme.mono_font_size)
                                .line_height(line_h)
                                .aria_label("Terminal prompt"),
                        ),
                    ),
            )
            .children(right_prompt)
            .into_any_element()
    }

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
        Engine::Postgres => version.split(" on ").next().unwrap_or(version).split(',').next().unwrap_or(version).trim().to_string(),
        Engine::MySql => {
            let v = version.split_whitespace().next().unwrap_or(version);
            match v.split_once("-MariaDB") {
                Some((n, _)) => format!("MariaDB {n}"),
                None => format!("MySQL {v}"),
            }
        }
        Engine::Oracle => version.split_whitespace().take(3).collect::<Vec<_>>().join(" "),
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
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let grid_tab = tab.clone();
    let history_tab = tab.clone();
    copy_items(menu, tab, ix, format, has_table, window, cx)
        .separator()
        .item(PopupMenuItem::new("Open in grid").disabled(!has_sql || !has_table).on_click(move |_, _, cx| {
            _ = grid_tab.update(cx, |t, cx| t.open_in_grid(ix, cx));
        }))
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

impl Render for TerminalTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let line_h = theme.mono_font_size * LINE_HEIGHT;
        // psql `\x auto` and the right prompt follow the transcript's width
        // in characters (the tab is at most the window's width; the gutter
        // and padding aside).
        let rem = window.rem_size();
        let area = window.viewport_size().width - rem * 3.;
        self.set_columns((area / (theme.mono_font_size * CHAR_WIDTH)).max(0.) as usize);
        // The settings sheet first: it syncs its fields with the console.
        let sheet = self.render_settings_sheet(window, cx);
        // One transcript, as in a terminal: the client's opening lines, the
        // blocks, then the live prompt as the next line. Each is a direct
        // child, so the scroll handle's items are the blocks by index after
        // the opening lines ([`FIRST_BLOCK_ITEM`]).
        let state = self.prompt_state(cx);
        let (gate_block, mut gate) = match self.render_gate(cx) {
            Some((block, gate)) => (block, Some(gate)),
            None => (None, None),
        };
        let mut transcript: Vec<AnyElement> = Vec::with_capacity(self.blocks.len() + 3);
        transcript.push(self.render_empty(cx).into_any_element());
        for (ix, b) in self.blocks.iter().enumerate() {
            let here = if gate_block == Some(b.id) { gate.take() } else { None };
            transcript.push(self.render_block(ix, b, &state, line_h, here, cx));
        }
        if let Some(gate) = gate {
            // Its block was cleared (⌘L): the gate stays, above the prompt.
            transcript.push(h_flex().gap_2().px_4().child(div().w(rems(0.875)).flex_none()).child(div().flex_1().min_w_0().child(gate)).into_any_element());
        }
        transcript.push(self.render_prompt_line(line_h, cx));
        let copy_menu = self.copy_menu.as_ref().map(|(menu, at, _)| deferred(anchored().position(*at).child(menu.clone())).with_priority(1));
        let search = self.search.as_ref().map(|(s, _)| s.clone());
        v_flex()
            .key_context(crate::CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_new_line))
            .on_action(cx.listener(Self::on_complete))
            .on_action(cx.listener(Self::on_interrupt))
            .on_action(cx.listener(Self::on_history_up))
            .on_action(cx.listener(Self::on_history_down))
            .on_action(cx.listener(Self::on_clear))
            .on_action(cx.listener(Self::on_prev_block))
            .on_action(cx.listener(Self::on_next_block))
            .on_action(cx.listener(Self::on_search_history))
            .on_action(cx.listener(Self::on_copy_block))
            .on_action(cx.listener(|this, _: &crate::OpenSettings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, _: &crate::ResetSettings, window, cx| this.reset_settings(window, cx)))
            .size_full()
            .relative()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_header(cx))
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
    use super::rows_word;

    #[test]
    fn one_row_is_singular() {
        assert_eq!(rows_word(1), "1 row");
        assert_eq!(rows_word(0), "0 rows");
        assert_eq!(rows_word(2), "2 rows");
    }
}
