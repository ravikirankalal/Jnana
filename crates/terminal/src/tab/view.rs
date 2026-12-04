//! Drawing a terminal tab (Terminal canvas): the status header, the blocks,
//! the commit gate, the two-line prompt and the key hints.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Editor;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, DismissEvent, Focusable as _, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, anchored, deferred, div, point,
    prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnStatus, ConnectionRegistry};
use jnana_db::Engine;
use jnana_ui::AppIcon;

use super::{TerminalEvent, TerminalTab};
use crate::block::{Block, CopyFormat, CopyPart, LineKind, Mark};
use crate::prompt::{self, Tone, TxnShown};

/// "Show history" in a block's menu: on once phase 7's history tab lands
/// (the app answers [`TerminalEvent::ShowHistory`]).
const SHOW_HISTORY: bool = false;

/// The width of one character of the block text, in rems (monospace at
/// text_sm: 0.875rem × about 0.6).
const CHAR_REMS: f32 = 0.525;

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
            .or_else(|| self.scroll.bounds_for_item(ix).map(|b| point(b.left() + rems(2.).to_pixels(window.rem_size()), b.bottom())))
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
                (format!("In transaction · {writes} {}, {rows} rows", if writes == 1 { "write" } else { "writes" }), theme.warning)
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
    }

    fn render_block(&self, ix: usize, block: &Block, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let selected = self.selected == Some(ix);
        let gutter: AnyElement = match block.mark {
            Mark::Ok => div().size_1p5().rounded_full().bg(theme.muted_foreground).into_any_element(),
            Mark::Error => div().text_color(theme.danger).child("×").into_any_element(),
            Mark::Refused => div().text_color(theme.warning).child("⊘").into_any_element(),
            Mark::Cancelled => div().text_color(theme.muted_foreground).child("⊘").into_any_element(),
            Mark::Running => div().text_color(theme.muted_foreground).child("…").into_any_element(),
        };
        let timing = match (block.mark, block.finished) {
            (Mark::Running, _) => "running…".to_string(),
            (_, Some(at)) => format!("{} · {}", prompt::duration(block.elapsed), at.format("%H:%M:%S")),
            _ => String::new(),
        };
        let mut input_lines = block.input.lines();
        let first = input_lines.next().unwrap_or_default().to_string();
        let rest: Vec<String> = input_lines.map(str::to_string).collect();
        let indent = " ".repeat(block.prompt.chars().count() + 1);
        let (visible, hidden) = block.visible();
        let tab = cx.weak_entity();
        let lines = visible.iter().map(|l| {
            let color = match l.kind {
                LineKind::Out | LineKind::Statement => theme.foreground,
                LineKind::Muted => theme.muted_foreground,
                LineKind::Error => theme.danger,
                LineKind::Refused => theme.warning,
                LineKind::Note => theme.warning,
            };
            let text = if l.text.is_empty() { " ".to_string() } else { l.text.clone() };
            let line = div().whitespace_nowrap().text_color(color).when(l.kind == LineKind::Statement, |d| d.font_weight(gpui_kit::FontWeight::SEMIBOLD));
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
                None => line.child(text).into_any_element(),
            }
        });
        let block_id = block.id;
        let (format, has_table, has_sql) = (self.copy_format, block.table.is_some(), !block.statements.is_empty());
        let menu_tab = cx.weak_entity();
        h_flex()
            .id(("terminal-block", block_id as usize))
            .items_start()
            .gap_2()
            .px_4()
            .py_1()
            .when(selected, |d| d.bg(theme.selection))
            .font_family(mono)
            .text_sm()
            .on_click(cx.listener(move |this, _, _, cx| this.select_block(Some(ix), cx)))
            .child(div().w(rems(0.875)).h(rems(1.125)).flex_none().flex().items_center().justify_center().child(gutter))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .items_start()
                            .gap_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(div().text_color(theme.muted_foreground).child(block.prompt.clone()))
                                            .child(div().text_color(theme.foreground).child(first)),
                                    )
                                    .children(rest.into_iter().map(|l| div().whitespace_nowrap().child(format!("{indent}{l}")))),
                            )
                            .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(timing)),
                    )
                    .children(lines)
                    .when(hidden > 0, |d| {
                        d.child(
                            div().pt_1().child(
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
        v_flex()
            .px_4()
            .py_2()
            .gap_0p5()
            .font_family(theme.mono_font_family.clone())
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(div().text_color(theme.foreground).child(first))
            .child(format!("{pid}SQL only: it never starts programs."))
            .child(help)
    }

    fn render_gate(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let name = self.connection_name(cx);
        let bar = |danger: bool, title: String, note: String| {
            h_flex()
                .flex_none()
                .gap_3()
                .px_4()
                .py_2()
                .border_t_1()
                .border_color(theme.border)
                .bg(if danger { jnana_ui::tokens::danger_tint(cx) } else { jnana_ui::tokens::warning_tint(cx) })
                .child(Icon::new(AppIcon::Warning).small().text_color(if danger { theme.danger } else { theme.warning }))
                .child(v_flex().flex_1().min_w_0().text_sm().child(div().text_color(theme.foreground).child(title)).child(div().text_xs().text_color(theme.muted_foreground).child(note)))
        };
        if let Some(c) = &self.confirm {
            let _ = c;
            return Some(
                bar(false, "Jnana asks before running this.".into(), "Run anyway sends it as typed; Esc leaves it.".into())
                    .child(Button::new("terminal-confirm-cancel").label("Cancel").small().outline().on_click(cx.listener(|this, _, _, cx| this.dismiss_confirm(cx))))
                    .child(Button::new("terminal-confirm-run").label("Run anyway").small().warning().on_click(cx.listener(|this, _, window, cx| this.confirm_run(window, cx))))
                    .into_any_element(),
            );
        }
        let verb = |t: &super::TxnSummary| t.first_write.as_deref().map(jnana_db::sql::first_keyword).filter(|v| !v.is_empty()).unwrap_or_else(|| "The transaction".into());
        if self.txn_shown(cx) == TxnShown::Failed {
            let txn = self.txn(cx);
            let what = txn.as_ref().map(|t| format!("its {} of {} rows", verb(t), t.rows)).unwrap_or_else(|| "it".into());
            return Some(
                bar(true, format!("The transaction failed, so {what} can’t be committed."), "Roll back to continue, or type ROLLBACK;".into())
                    .child(Button::new("terminal-rollback").label("Roll back").small().outline().on_click(cx.listener(|this, _, window, cx| this.end_transaction(false, window, cx))))
                    .into_any_element(),
            );
        }
        let confirms = ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|p| p.confirms_commits());
        let txn = self.txn(cx).filter(|t| confirms && t.writes > 0)?;
        let marked = if self.is_production(cx) { format!("{name} (Production)") } else { name };
        Some(
            bar(false, format!("{} changed {} rows in {marked}.", verb(&txn), txn.rows), "Nothing is committed until you choose Commit, or type COMMIT; or ROLLBACK;".into())
                .child(Button::new("terminal-rollback").label("Roll back").small().outline().on_click(cx.listener(|this, _, window, cx| this.end_transaction(false, window, cx))))
                .child(Button::new("terminal-commit").label("Commit").small().warning().on_click(cx.listener(|this, _, window, cx| this.end_transaction(true, window, cx))))
                .into_any_element(),
        )
    }

    fn render_prompt(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        let info = self.server_info(cx);
        let version = info.as_ref().map(|i| i.version.clone()).unwrap_or_default();
        let user = info.as_ref().map(|i| i.current_user.clone()).filter(|u| !u.is_empty()).or_else(|| profile.map(|p| p.user.clone())).unwrap_or_default();
        let database = info.as_ref().map(|i| i.current_database.clone()).filter(|d| !d.is_empty()).or_else(|| profile.map(|p| p.database.clone())).unwrap_or_default();
        let segments = prompt::segments(&prompt::engine_label(self.engine, &version), &user, &database, self.txn_shown(cx), self.is_production(cx));
        let chip = |s: prompt::Segment| {
            let (bg, fg) = match s.tone {
                Tone::Primary => (theme.primary, theme.primary_foreground),
                Tone::Muted => (theme.muted, theme.foreground),
                Tone::Idle => (theme.success.opacity(if theme.is_dark() { 0.16 } else { 0.12 }), theme.success),
                Tone::Txn => (theme.warning, theme.background),
                Tone::Failed => (theme.danger, theme.background),
                Tone::Production => (jnana_ui::tokens::danger_tint(cx), theme.danger),
            };
            div().px_2().h(rems(1.375)).flex().items_center().bg(bg).text_color(fg).child(s.text)
        };
        let right = match (&self.running, self.last_run) {
            (Some(_), _) => div().text_color(theme.muted_foreground).child("running…  Esc cancels"),
            (None, Some((mark, d, at))) => {
                let tail = format!("{} · {}", prompt::duration(d), at.format("%H:%M:%S"));
                match mark {
                    Mark::Error => div().text_color(theme.danger).child(format!("✕ {tail}")),
                    Mark::Refused => div().text_color(theme.warning).child(format!("⊘ refused · {tail}")),
                    Mark::Cancelled => div().text_color(theme.muted_foreground).child(format!("⊘ cancelled · {tail}")),
                    _ => div().text_color(theme.muted_foreground).child(format!("✓ {tail}")),
                }
            }
            (None, None) => div(),
        };
        // One prompt per input line: the client's first-line prompt, then its
        // continuation prompts. psql's transaction marker gets its colour.
        let prompts = self.line_prompts(cx);
        let lines = prompts.len().clamp(1, 12) as f32;
        let prompt_column = v_flex().flex_none().text_color(theme.muted_foreground).children(prompts.into_iter().map(|p| {
            let marked = if self.engine == Engine::Postgres { p.rfind(['*', '!']).filter(|i| *i + 2 >= p.len()) } else { None };
            let row = h_flex().h(rems(1.375)).whitespace_nowrap();
            match marked {
                Some(i) => row
                    .child(p[..i].to_string())
                    .child(div().text_color(if &p[i..i + 1] == "*" { theme.warning } else { theme.danger }).child(p[i..i + 1].to_string()))
                    .child(p[i + 1..].to_string()),
                None => row.child(p),
            }
        }));
        let _ = window;
        v_flex()
            .flex_none()
            .px_4()
            .pt_2()
            .pb_1()
            .gap_1()
            .border_t_1()
            .border_color(theme.border)
            .font_family(theme.mono_font_family.clone())
            .child(
                h_flex()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(h_flex().gap_0p5().children(segments.into_iter().map(chip)))
                    .child(div().flex_1())
                    .child(right.font_weight(gpui_kit::FontWeight::NORMAL)),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .text_sm()
                    .child(prompt_column)
                    .child(
                        div()
                            .key_context(crate::CONTEXT)
                            .flex_1()
                            .min_w_0()
                            .h(rems(1.375 * lines))
                            .child(Editor::new(&self.editor).appearance(false).bordered(false).aria_label("Terminal prompt")),
                    ),
            )
    }

    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let hint = |k: String, label: &str| h_flex().gap_1().child(div().text_color(theme.foreground).child(k)).child(label.to_string());
        let help = match self.engine {
            Engine::Postgres => "\\? Commands · \\h SQL help",
            Engine::MySql => "help Commands · \\G vertical output",
            Engine::Oracle => "HELP Commands · / runs the buffer",
        };
        h_flex()
            .h_7()
            .flex_none()
            .px_4()
            .gap_4()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(hint("↵".into(), "Runs a complete statement"))
            .child(hint(key("⌃R", "Ctrl+R"), "History"))
            .child(hint(key("⌘↑↓", "Ctrl+↑↓"), "Blocks"))
            .child(hint(key("⌘C", "Ctrl+C"), "Copy"))
            .child(hint(key("⌘L", "Ctrl+L"), "Clear"))
            .child(div().flex_1())
            .child(help)
    }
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

/// Copy statement / result (in a format) / both, then Open in grid.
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
    let item = |label: &str, part: CopyPart, tab: WeakEntity<TerminalTab>| {
        PopupMenuItem::new(label.to_string()).on_click(move |_, _, cx| {
            _ = tab.update(cx, |t, cx| t.copy(ix, part, cx));
        })
    };
    let formats_tab = tab.clone();
    let grid_tab = tab.clone();
    let history_tab = tab.clone();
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
        .separator()
        .item(PopupMenuItem::new("Open in grid").disabled(!has_sql || !has_table).on_click(move |_, _, cx| {
            _ = grid_tab.update(cx, |t, cx| t.open_in_grid(ix, cx));
        }))
        .when(SHOW_HISTORY, |menu| {
            menu.item(PopupMenuItem::new("Show history").disabled(!has_sql).on_click(move |_, _, cx| {
                _ = history_tab.update(cx, |t, cx| t.show_history(ix, cx));
            }))
        })
}

impl Render for TerminalTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // psql `\x auto` and wide results follow the block area's width (the
        // tab is at most the window's width; the gutter and padding aside).
        let rem = window.rem_size();
        let area = window.viewport_size().width - rem * 3.;
        self.set_columns((area / (rem * CHAR_REMS)).max(0.) as usize);
        let theme = cx.theme().clone();
        let body = if self.blocks.is_empty() {
            div().child(self.render_empty(cx)).into_any_element()
        } else {
            v_flex()
                .children(self.blocks.iter().enumerate().map(|(ix, b)| self.render_block(ix, b, cx)))
                .into_any_element()
        };
        let copy_menu = self.copy_menu.as_ref().map(|(menu, at, _)| deferred(anchored().position(*at).child(menu.clone())).with_priority(1));
        let search = self.search.as_ref().map(|(s, _)| s.clone());
        v_flex()
            .key_context(crate::CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_new_line))
            .on_action(cx.listener(Self::on_interrupt))
            .on_action(cx.listener(Self::on_history_up))
            .on_action(cx.listener(Self::on_history_down))
            .on_action(cx.listener(Self::on_clear))
            .on_action(cx.listener(Self::on_prev_block))
            .on_action(cx.listener(Self::on_next_block))
            .on_action(cx.listener(Self::on_search_history))
            .on_action(cx.listener(Self::on_copy_block))
            .size_full()
            .relative()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_header(cx))
            .child(
                div()
                    .id("terminal-body")
                    .flex_1()
                    .min_h_0()
                    .py_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_click(cx.listener(|this, _, window, cx| this.focus_prompt(window, cx)))
                    .child(body),
            )
            .children(self.render_gate(cx))
            .child(self.render_prompt(window, cx))
            .child(self.render_toolbar(cx))
            .children(copy_menu)
            .when_some(search, |d, s| {
                d.child(div().absolute().left_4().right_4().bottom(rems(4.5)).h(rems(23.75)).child(s))
            })
    }
}
