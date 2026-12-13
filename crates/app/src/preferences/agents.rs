//! Preferences › Agents (docs/AGENTS.md; mockup "Preferences › Agents"):
//! the switch, access by environment, what an agent can do, the command
//! that connects Claude Code, and the allowed clients.

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{AgentAccess, AllowedClient, CodeLimit, CodeRunLimits};
use jnana_ui::{AppPrefs, NumberSetting};

/// The command that adds Jnana to Claude Code: this program, `--mcp`.
pub fn connect_command() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "jnana".into());
    let exe = if exe.contains(' ') { format!("\"{exe}\"") } else { exe };
    format!("claude mcp add jnana -- {exe} --mcp")
}

/// A stored time ("2026-12-05T10:41:00Z") as the list shows it, in local
/// time: "today at 10:41", else "5 December".
fn when(stamp: &str) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(stamp) else { return String::new() };
    let at = at.with_timezone(&chrono::Local);
    if at.date_naive() == chrono::Local::now().date_naive() { format!("today at {}", at.format("%H:%M")) } else { at.format("%-d %B").to_string() }
}

fn section(title: &'static str, cx: &App) -> impl IntoElement {
    let _ = cx;
    div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title)
}

pub fn render(agent_terminals: &gpui_kit::Entity<gpui_kit::component::input::InputState>, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let prefs = AppPrefs::global(cx).prefs().agents.clone();
    let muted = theme.muted_foreground;
    let note = |text: &'static str| div().text_sm().text_color(muted).child(text);

    let header = h_flex()
        .items_start()
        .gap_6()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_base().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Agents"))
                .child(note(
                    "Let AI agents such as Claude Code use Jnana over MCP. An agent works in its own terminal tab, so you can watch every statement, and everything it sends is in Activity and Result history.",
                )),
        )
        .child(
            h_flex().flex_none().gap_2().pt_0p5().child(div().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child("Let agents connect")).child(
                Switch::new("agents-enabled")
                    .checked(prefs.enabled)
                    .accessibility_label("Let agents connect")
                    .on_change(|on: &bool, _, cx| {
                        let on = *on;
                        AppPrefs::update(cx, move |p| p.agents.enabled = on);
                    }),
            ),
        );

    let rows = crate::agents::access_rows(&prefs);
    let access = v_flex().border_1().border_color(theme.border).rounded(theme.radius_lg).children(rows.into_iter().enumerate().map(
        |(i, (env, label, access))| {
            h_flex()
                .gap_3()
                .pl_3p5()
                .pr_2()
                .py_1p5()
                .when(i > 0, |r| r.border_t_1().border_color(theme.border))
                .child(
                    // QA round 2: "No environment set  Was: Read only" pushed
                    // the button out of its column; the note wraps instead.
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .gap_x_2()
                        .text_sm()
                        .child(crate::agents::environment_label(env, label, cx))
                        // Staging's and unset's default was Read only before
                        // Ask before writes (board "Ask before writes").
                        .when(access == AgentAccess::AskWrites && matches!(env, Some(jnana_db::Environment::Staging) | None), |d| {
                            d.child(div().text_xs().text_color(muted).child("Was: Read only"))
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("agents-access-{i}")))
                        .outline()
                        .small()
                        .flex_none()
                        .w(rems(10.))
                        .label(access.label())
                        .dropdown_menu(move |mut menu, _, _| {
                            for choice in AgentAccess::ALL {
                                menu = menu.item(PopupMenuItem::new(choice.label()).checked(choice == access).on_click(move |_, _, cx| {
                                    AppPrefs::update(cx, move |p| p.agents.access.set(env, choice));
                                }));
                            }
                            menu
                        }),
                )
        },
    ));

    // Canvas agent-allow (Prefs): Always allow replaces "Set on their own".
    let always_allow = super::always_allow::render(cx);

    // Phase 9 decision 9: when Jnana comes to the front for an agent.
    let front_now = prefs.bring_to_front;
    let front = v_flex()
        .items_start()
        .gap_2()
        .child(
            v_flex()
                .w_full()
                .gap_0p5()
                .child(div().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child("Bring Jnana to the front"))
                .child(note("When an agent asks you to run something. Never while you have a dialog open.")),
        )
        .child(
            Button::new("agents-bring-to-front")
                .outline()
                .small()
                .w(rems(13.))
                .label(front_now.label())
                .dropdown_menu(move |mut menu, _, _| {
                    for choice in jnana_db::BringToFront::ALL {
                        menu = menu.item(PopupMenuItem::new(choice.label()).checked(choice == front_now).on_click(move |_, _, cx| {
                            AppPrefs::update(cx, move |p| p.agents.bring_to_front = choice);
                        }));
                    }
                    menu
                }),
        );

    // Phase 20 (EP5): a macOS notification when an agent waits for you
    // while Jnana is behind.
    let notify = h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child("Notify me when an agent waits for me"))
                .child(note("Only while Jnana is in the background. On by default.")),
        )
        .child(
            Switch::new("agents-notify-waits")
                .checked(prefs.notify_waits)
                .accessibility_label("Notify me when an agent waits for me")
                .on_change(|on: &bool, _, cx| {
                    let on = *on;
                    AppPrefs::update(cx, move |p| p.agents.notify_waits = on);
                }),
        );

    // 14i: one agent per connection is always on (17j: its switch is
    // gone). 14k: the most terminals one agent opens on one connection (1 to 5).
    let terminals_row = h_flex()
        .items_center()
        .gap_2p5()
        .child(div().flex_1().min_w_0().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child("Terminals per agent per connection"))
        .child(
            div().flex_none().w(rems(6.)).child(
                gpui_kit::component::input::NumberInput::new(agent_terminals)
                    .small()
                    .accessibility_label("Terminals per agent per connection"),
            ),
        );
    let one_per_connection = v_flex()
        .gap_2p5()
        .px_3()
        .py_2p5()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .child(terminals_row);

    // 17c (decision 10): the four limits of a code run.
    let code_runs = code_runs_section(&prefs.code_runs, cx);

    let can_do = v_flex()
        .gap_1p5()
        .child(section("What an agent can do", cx))
        .child(
            v_flex()
                .gap_1()
                .text_sm()
                .child("• See connection names, schemas and tables")
                .child("• Open terminal tabs and run statements, within the access above. Each statement comes with the agent’s reason, shown above it in the tab and in Activity.")
                .child("• Read results and Result history"),
        )
        .child(note("It never sees passwords, changes connections or preferences, or uses the rest of the app."));

    let command: SharedString = connect_command().into();
    let copy_text = command.to_string();
    let connect = v_flex()
        .gap_2()
        .child(section("Connect Claude Code", cx))
        .child(note("Run this once in a shell. Other MCP clients start the same command over stdio."))
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .pl_3()
                .pr_1p5()
                .py_1p5()
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius)
                .bg(theme.muted)
                .child(div().flex_1().min_w_0().text_xs().font_family(theme.mono_font_family.clone()).child(command))
                .child(Button::new("agents-copy-command").outline().xsmall().label("Copy").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copy_text.clone()));
                })),
        );

    let clients = prefs.clients.clone();
    let client_rows: Vec<AnyElement> = clients
        .into_iter()
        .enumerate()
        .map(|(i, c)| client_row(i, c, cx))
        .collect();
    let allowed = v_flex()
        .gap_2()
        .child(section("Allowed clients", cx))
        .when(client_rows.is_empty(), |d| d.child(note("None yet. A client shows here once you allow it the first time it connects.")))
        .when(!client_rows.is_empty(), |d| {
            d.child(v_flex().border_1().border_color(theme.border).rounded(theme.radius_lg).children(client_rows))
                .child(note("A client you remove has to ask again next time it connects."))
        });

    v_flex()
        .gap_5()
        .child(header)
        .child(always_allow)
        .child(
            h_flex()
                .items_start()
                .gap_8()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_5()
                        .child(
                            v_flex()
                                .gap_2()
                                .child(section("Access by environment", cx))
                                .child(note("Set by each connection’s environment. Production confirmations always come to you, not to the agent."))
                                .child(access),
                        )
                        .child(front)
                        .child(notify)
                        .child(one_per_connection)
                        .child(code_runs)
                        .child(can_do),
                )
                .child(v_flex().flex_1().min_w_0().gap_5().child(connect).child(allowed)),
        )
        .into_any_element()
}

/// A limit typed out of range: its message stays under the field until a
/// value in range is typed (decision 27); nothing is saved meanwhile.
#[derive(Default)]
struct LimitErrors(std::collections::HashMap<CodeLimit, (String, i64)>);
impl gpui_kit::Global for LimitErrors {}

/// Clear asks once (decision 5).
#[derive(Default)]
struct ClearAsked(bool);
impl gpui_kit::Global for ClearAsked {}

/// Code runs: the four limits, each a NumberSetting, and the quiet line
/// about saved code (shown only when there is any).
fn code_runs_section(limits: &CodeRunLimits, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let live = crate::agents::code::any_live(cx);
    let errors = cx.try_global::<LimitErrors>().map(|e| e.0.clone()).unwrap_or_default();
    let rows = CodeLimit::ALL.into_iter().map(|limit| {
        let r = limit.range();
        // QA round 2: the field shows what was typed (500 with its error),
        // never the last value saved on the way there (50).
        let shown = errors.get(&limit).map_or(limits.get(limit) as i64, |(_, typed)| *typed);
        let mut setting = NumberSetting::new(SharedString::from(format!("agents-code-{}", limit.label().to_lowercase().replace(' ', "-"))), limit.label(), shown, limit.unit())
            .range(*r.start() as i64, *r.end() as i64)
            .default_value(limit.default_value() as i64)
            .on_change(move |v, _, cx| {
                let checked = u32::try_from(v).map_err(|_| String::new()).and_then(|v| limit.check(v));
                match checked {
                    Ok(v) => {
                        cx.default_global::<LimitErrors>().0.remove(&limit);
                        AppPrefs::update(cx, move |p| {
                            let _ = p.agents.code_runs.set(limit, v);
                        });
                    }
                    Err(msg) => {
                        let msg = if msg.is_empty() { limit.check(u32::MAX).err().unwrap_or_default() } else { msg };
                        cx.default_global::<LimitErrors>().0.insert(limit, (msg, v));
                    }
                }
                cx.refresh_windows();
            });
        if live {
            setting = setting.note("Applies to the next run.");
        }
        if let Some((e, _)) = errors.get(&limit) {
            setting = setting.error(e.clone());
        }
        setting.into_any_element()
    });
    let saved = crate::agents::code::saved_count(cx);
    let asked = cx.try_global::<ClearAsked>().is_some_and(|a| a.0);
    let saved_line = (saved > 0).then(|| {
        let words = if saved == 1 { "Agents saved 1 piece of code for reuse".to_string() } else { format!("Agents saved {saved} pieces of code for reuse") };
        let line = h_flex().gap_1().items_center().text_sm().text_color(muted).child(words).child("·");
        if asked {
            line.child(div().text_color(theme.foreground).child(if saved == 1 { "Remove it?".to_string() } else { format!("Remove all {saved}?") }))
                .child(Button::new("agents-code-clear-yes").ghost().xsmall().label("Remove").on_click(|_, _, cx| {
                    crate::agents::code::clear_saved_now(cx);
                    cx.set_global(ClearAsked(false));
                    cx.refresh_windows();
                }))
                .child(Button::new("agents-code-clear-no").ghost().xsmall().label("Cancel").on_click(|_, _, cx| {
                    cx.set_global(ClearAsked(false));
                    cx.refresh_windows();
                }))
        } else {
            line.child(Button::new("agents-code-clear").ghost().xsmall().label("Clear").on_click(|_, _, cx| {
                cx.set_global(ClearAsked(true));
                cx.refresh_windows();
            }))
        }
    });
    v_flex()
        .gap_2()
        .child(section("Code runs", cx))
        .child(div().text_sm().text_color(muted).child("An agent’s code run stops when it reaches one of these. Waiting for you doesn’t count."))
        .child(v_flex().gap_3().children(rows))
        .children(saved_line)
        .into_any_element()
}

fn client_row(i: usize, c: AllowedClient, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let connected = crate::agents::is_connected(&c.name, cx);
    let status = if connected {
        format!("Connected now. Allowed {}.", when(&c.allowed_at))
    } else {
        match c.last_seen.as_deref() {
            Some(seen) => format!("Last connected {}.", when(seen)),
            None => format!("Allowed {}.", when(&c.allowed_at)),
        }
    };
    let (name, path) = (c.name.clone(), c.path.clone());
    let top = h_flex()
        .gap_3()
        .pl_3p5()
        .pr_2()
        .py_2()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_1p5()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(
                            div().size_1p5().rounded_full().when(connected, |d| d.bg(theme.primary)).when(!connected, |d| d.border_1().border_color(theme.muted_foreground)),
                        )
                        .child(c.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(if c.path.is_empty() { "Program unknown".to_string() } else { c.path.clone() }),
                )
                .child(div().text_sm().text_color(theme.muted_foreground).child(status)),
        )
        .child(Button::new(SharedString::from(format!("agents-remove-{i}"))).outline().small().label("Remove").on_click(move |_, _, cx| {
            let (n, p) = (name.clone(), path.clone());
            crate::agents::disconnect(&n, cx);
            AppPrefs::update(cx, move |prefs| prefs.agents.clients.retain(|c| !(c.name == n && c.path == p)));
        }));
    v_flex()
        .when(i > 0, |r| r.border_t_1().border_color(theme.border))
        .child(top)
        .child(always_row(i, &c, cx))
        .into_any_element()
}

/// Phase 14: the client's Always allow switch (canvas PrefsAgents):
/// "Agent mode without asking", tinted when on. Turning it off leaves agent mode on
/// where it is on; removing the client ends it too.
fn always_row(i: usize, c: &AllowedClient, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let on = c.always_allow;
    let (name, path) = (c.name.clone(), c.path.clone());
    h_flex()
        .items_start()
        .gap_3()
        .ml_3p5()
        .mr_2()
        .mb_2()
        .px_2p5()
        .py_2()
        .rounded(theme.radius)
        .border_1()
        .map(|d| if on { d.border_color(jnana_ui::tokens::agent_line(cx)).bg(jnana_ui::tokens::agent_tint(cx)) } else { d.border_color(theme.border) })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(if on { theme.primary } else { theme.foreground })
                        .child(always_label(on)),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(ALWAYS_NOTE)),
        )
        .child(
            div().flex_none().pt_0p5().child(
                Switch::new(SharedString::from(format!("agents-always-{i}")))
                    .checked(on)
                    .accessibility_label(format!("{}: agent mode without asking", c.name))
                    .on_change(move |on: &bool, _, cx| {
                        let (on, n, p) = (*on, name.clone(), path.clone());
                        AppPrefs::update(cx, move |prefs| {
                            crate::agents::turn_on::set_always_allow(&mut prefs.agents, &n, &p, on);
                        });
                    }),
            ),
        )
        .into_any_element()
}

/// Canvas agent-allow (Prefs): renamed so it isn't mistaken for Always allow
/// of writes and commits, which is set per connection above.
const ALWAYS_NOTE: &str = "Turns agent mode on for it on every connection except Production, after restarts too. What it may run without asking is set in Always allow.";

/// The switch's label, on or off.
fn always_label(on: bool) -> &'static str {
    let _ = on;
    "Agent mode without asking"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_runs_this_program_with_mcp() {
        let c = connect_command();
        assert!(c.starts_with("claude mcp add jnana -- ") && c.ends_with(" --mcp"), "{c}");
        assert_eq!(when("not a time"), "");
    }

    /// Phase 14: the switch sets Always allow for that client only, and
    /// reads "Agent mode without asking".
    #[test]
    fn the_always_allow_switch_is_per_client() {
        let client = |name: &str, path: &str| AllowedClient { name: name.into(), path: path.into(), allowed_at: String::new(), last_seen: None, always_allow: false };
        let mut prefs = jnana_db::AgentPrefs::default();
        prefs.clients = vec![client("Claude Code", "/usr/local/bin/claude"), client("Claude Code", "/opt/claude")];
        assert!(crate::agents::turn_on::set_always_allow(&mut prefs, "Claude Code", "/usr/local/bin/claude", true));
        assert!(prefs.always_allows("Claude Code", "/usr/local/bin/claude"));
        assert!(!prefs.always_allows("Claude Code", "/opt/claude"), "same name, other program");
        assert!(!crate::agents::turn_on::set_always_allow(&mut prefs, "Cursor", "/x", true), "not an allowed client");
        assert_eq!((always_label(true), always_label(false)), ("Agent mode without asking", "Agent mode without asking"));
        crate::agents::turn_on::set_always_allow(&mut prefs, "Claude Code", "/usr/local/bin/claude", false);
        assert!(!prefs.always_allows("Claude Code", "/usr/local/bin/claude"));
        // Remove ends it: the entry is gone.
        prefs.clients.retain(|c| c.path != "/opt/claude");
        assert!(!prefs.always_allows("Claude Code", "/opt/claude"));
    }
}
