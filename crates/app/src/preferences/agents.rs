//! Preferences › Agents (board AC, approved 16 Dec 2026; docs/AGENTS.md):
//! controls first. One column, one spine: labels left, controls right.
//! - The header: the title with an ⓘ ("What agents can do"), a one-line
//!   hint, and "Let agents connect" in its top-right corner.
//! - Agents: one table, one row per allowed client, first
//!   (`always_allow`): Agent mode and one Always allow writes switch each,
//!   Remove; its foot row adds Jnana to Claude Code.
//! - While agents work: Notify me, Bring Jnana to the front, Terminals per
//!   agent per connection.
//! - Code runs: the four limits with Reset, and Saved code with Clear….
//!
//! No Always allow of the user's own anywhere: Jnana never asks the user
//! Allow; their commits follow the Autocommit tick.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, div, rems};
use jnana_db::{CodeLimit, CodeRunLimits};
use jnana_ui::{AppPrefs, InfoMark, NumberSetting, SettingGroup, SettingRow};

/// The command that adds Jnana to Claude Code: this program, `--mcp`.
pub fn connect_command() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "jnana".into());
    let exe = if exe.contains(' ') { format!("\"{exe}\"") } else { exe };
    format!("claude mcp add jnana -- {exe} --mcp")
}

/// The title's ⓘ (copy table AC9: "What an agent can do" moved here).
pub const WHAT_AGENTS_CAN_DO: &str = "What agents can do\n\
✓  See connection names, schemas and tables\n\
✓  Run statements in their own terminal tabs: reads run, each write asks\n\
✓  Read results and Result history\n\
✕  Never see passwords or change connections or preferences";

pub fn render(agent_terminals: &gpui_kit::Entity<gpui_kit::component::input::InputState>, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let prefs = AppPrefs::global(cx).prefs().agents.clone();

    // The user, 16 Dec: Let agents connect stays in the header's top-right.
    let header = v_flex()
        .gap_0p5()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .child(div().text_base().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Agents"))
                        .child(InfoMark::new("agents-what", WHAT_AGENTS_CAN_DO)),
                )
                .child(
                    h_flex().flex_none().gap_2().items_center().child(div().text_sm().child("Let agents connect")).child(
                        Switch::new("agents-enabled").checked(prefs.enabled).accessibility_label("Let agents connect").on_change(|on: &bool, _, cx| {
                            let on = *on;
                            AppPrefs::update(cx, move |p| p.agents.enabled = on);
                        }),
                    ),
                ),
        )
        .child(div().text_xs().text_color(theme.muted_foreground).child("AI agents such as Claude Code, over MCP"));

    // Phase 9 decision 9: when Jnana comes to the front for an agent.
    let front_now = prefs.bring_to_front;
    let front = Button::new("agents-bring-to-front")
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
        });
    let while_working = SettingGroup::new("agents-while")
        .title("While agents work")
        // Phase 20 (EP5): a macOS notification while Jnana is behind.
        .row(SettingRow::new("agents-notify", "Notify me when an agent waits").hint("Only while Jnana is in the background").control(
            Switch::new("agents-notify-waits").checked(prefs.notify_waits).accessibility_label("Notify me when an agent waits").on_change(|on: &bool, _, cx| {
                let on = *on;
                AppPrefs::update(cx, move |p| p.agents.notify_waits = on);
            }),
        ))
        .row(SettingRow::new("agents-front", "Bring Jnana to the front").hint("Never while a dialog is open").control(front))
        // 14k: the most terminals one agent opens on one connection.
        .row(
            SettingRow::new("agents-terminals", "Terminals per agent per connection").hint("1 to 5").control(
                div().w(rems(6.)).child(
                    gpui_kit::component::input::NumberInput::new(agent_terminals).small().accessibility_label("Terminals per agent per connection"),
                ),
            ),
        );

    v_flex()
        .gap_6()
        .child(header)
        .child(super::always_allow::render(cx))
        .child(while_working)
        .child(code_runs_section(&prefs.code_runs, cx))
        .into_any_element()
}

/// A limit typed out of range: its message stays under the field until a
/// value in range is typed (decision 27); nothing is saved meanwhile.
#[derive(Default)]
struct LimitErrors(std::collections::HashMap<CodeLimit, (String, i64)>);
impl gpui_kit::Global for LimitErrors {}

/// Clear… asks once, inline (decision 5).
#[derive(Default)]
struct ClearAsked(bool);
impl gpui_kit::Global for ClearAsked {}

/// "4 pieces kept for reuse".
pub fn saved_words(saved: usize) -> String {
    match saved {
        0 => "Nothing kept".into(),
        1 => "1 piece kept for reuse".into(),
        n => format!("{n} pieces kept for reuse"),
    }
}

/// Code runs: one row per limit (number, unit, Reset), then Saved code.
fn code_runs_section(limits: &CodeRunLimits, cx: &App) -> AnyElement {
    let live = crate::agents::code::any_live(cx);
    let errors = cx.try_global::<LimitErrors>().map(|e| e.0.clone()).unwrap_or_default();
    let mut group = SettingGroup::new("agents-code").title("Code runs").lead("A run stops at the first limit it reaches");
    for limit in CodeLimit::ALL {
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
        group = group.row(setting);
    }
    let saved = crate::agents::code::saved_count(cx);
    let asked = saved > 0 && cx.try_global::<ClearAsked>().is_some_and(|a| a.0);
    let mut row = SettingRow::new("agents-saved-code", "Saved code").hint(saved_words(saved));
    if asked {
        row = row
            .control(div().text_sm().child(if saved == 1 { "Remove it?".to_string() } else { format!("Remove all {saved}?") }))
            .control(Button::new("agents-code-clear-yes").outline().small().label("Remove").on_click(|_, _, cx| {
                crate::agents::code::clear_saved_now(cx);
                cx.set_global(ClearAsked(false));
                cx.refresh_windows();
            }))
            .control(Button::new("agents-code-clear-no").ghost().small().label("Cancel").on_click(|_, _, cx| {
                cx.set_global(ClearAsked(false));
                cx.refresh_windows();
            }));
    } else {
        row = row.control(Button::new("agents-code-clear").outline().small().label("Clear…").disabled(saved == 0).on_click(|_, _, cx| {
            cx.set_global(ClearAsked(true));
            cx.refresh_windows();
        }));
    }
    group.row(row).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_runs_this_program_with_mcp() {
        let c = connect_command();
        assert!(c.starts_with("claude mcp add jnana -- ") && c.ends_with(" --mcp"), "{c}");
    }

    #[test]
    fn saved_code_is_counted_in_one_line() {
        assert_eq!(saved_words(0), "Nothing kept");
        assert_eq!(saved_words(1), "1 piece kept for reuse");
        assert_eq!(saved_words(4), "4 pieces kept for reuse");
        assert!(WHAT_AGENTS_CAN_DO.starts_with("What agents can do\n"));
    }

    /// Phase 14: the switch sets Agent mode for that client only.
    #[test]
    fn the_agent_mode_switch_is_per_client() {
        let client = |name: &str, path: &str| jnana_db::AllowedClient { name: name.into(), path: path.into(), allowed_at: String::new(), last_seen: None, always_allow: false };
        let mut prefs = jnana_db::AgentPrefs::default();
        prefs.clients = vec![client("Claude Code", "/usr/local/bin/claude"), client("Claude Code", "/opt/claude")];
        assert!(crate::agents::turn_on::set_always_allow(&mut prefs, "Claude Code", "/usr/local/bin/claude", true));
        assert!(prefs.always_allows("Claude Code", "/usr/local/bin/claude"));
        assert!(!prefs.always_allows("Claude Code", "/opt/claude"), "same name, other program");
        assert!(!crate::agents::turn_on::set_always_allow(&mut prefs, "Cursor", "/x", true), "not an allowed client");
        crate::agents::turn_on::set_always_allow(&mut prefs, "Claude Code", "/usr/local/bin/claude", false);
        assert!(!prefs.always_allows("Claude Code", "/usr/local/bin/claude"));
    }
}
