//! Preferences › Agents as board AC draws it (approved 16 Dec 2026): Let
//! agents connect in the header's top-right, the Agents table first with
//! one row per allowed client, and one Always allow writes switch per
//! agent that turns its grant on and off Jnana-wide (no connection in it).
//!
//! Run: `cargo test -p jnana --test app agent_prefs::`.

use crate::common::*;
use gpui_kit::TestAppContext;
#[allow(unused_imports)]
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use jnana_db::{AllowKind, AllowedClient};
use jnana_ui::AppPrefs;

fn client(name: &str, path: &str) -> AllowedClient {
    AllowedClient { name: name.into(), path: path.into(), allowed_at: chrono::Utc::now().to_rfc3339(), last_seen: None, always_allow: false }
}

fn open_agents(ui: &Ui, cx: &mut TestAppContext) {
    cx.update(|cx| {
        AppPrefs::update(cx, |p| {
            p.agents.clients = vec![client("Qa21Bot", "/usr/local/bin/claude"), client("Cursor", "/Applications/Cursor.app")];
            p.agents.agent_allow.clear();
        })
    });
    ui.press(cx, "secondary-,");
    ui.click(cx, "pref-Agents");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_page_puts_the_switch_in_the_header_and_the_agents_table_first(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_agents(&ui, cx);
    ui.look(cx, |w, _| {
        let switch = w.find("agents-enabled").bounds();
        let table = w.find("agents-table").bounds();
        let what = w.find("agents-what").bounds();
        assert!(switch.top() < table.top(), "Let agents connect sits above the table, in the header");
        assert!(switch.left() > what.left(), "and right of the title's ⓘ");
        // Agents first, then While agents work, then Code runs.
        let while_working = w.find("agents-while").bounds();
        let code = w.find("agents-code").bounds();
        assert!(table.top() < while_working.top() && while_working.top() < code.top());
        // One row per allowed client, each with its switches and Remove.
        for i in 0..2 {
            for part in ["agents-row", "agents-writes", "agents-remove"] {
                assert!(shown(w, gpui_kit::SharedString::from(format!("{part}-{i}"))), "{part}-{i}");
            }
            // Board AN: no Agent mode column.
            assert!(w.try_find(gpui_kit::SharedString::from(format!("agents-mode-{i}"))).is_none(), "agents-mode-{i} is gone");
        }
        assert!(w.try_find("agents-row-2").is_none(), "one row per client");
        assert!(shown(w, "agents-copy-command"), "the foot row adds Jnana to Claude Code");
        // No Yours table, no Jnana's questions, no old sections.
        for gone in ["allow-you-back-0", "agents-open-0", "agents-questions-0", "allow-agent-open-0"] {
            assert!(w.try_find(gone).is_none(), "{gone} is gone");
        }
        assert!(!has_visible_label(w, "Allowed clients") && !has_visible_label(w, "What an agent can do"));
    });
}

#[gpui_kit::test]
fn the_writes_switch_turns_the_grant_on_and_off_everywhere(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_agents(&ui, cx);
    ui.click(cx, "agents-writes-0");
    let since = cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed("Qa21Bot", AllowKind::Writes).map(str::to_string));
    assert!(since.is_some(), "Always allow writes is on for Qa21Bot");
    cx.update(|cx| {
        let prefs = &AppPrefs::global(cx).prefs().agents;
        assert!(prefs.allowed("Cursor", AllowKind::Writes).is_none(), "only that agent");
        // One grant per agent, with no connection: it covers every one.
        assert_eq!(prefs.agent_allow.iter().filter(|a| a.agent == "Qa21Bot").count(), 1);
    });
    ui.look(cx, |w, _| assert!(w.find("agents-writes-since-0").bounds().size.width > gpui_kit::px(0.)));
    // Run 8: with the switch on, the row says since when, beside it.
    let at = chrono::DateTime::parse_from_rfc3339(since.as_deref().unwrap()).unwrap().with_timezone(&chrono::Local);
    let words = format!("Since {}", at.format("%H:%M"));
    ui.look(cx, |w, _| assert_eq!(w.find("agents-writes-since-0").label(), Some(words.as_str()), "the row shows since when"));
    ui.click(cx, "agents-writes-0");
    ui.look(cx, |w, _| assert_eq!(w.find("agents-writes-since-0").label(), Some("Asks"), "off: it asks again"));
    let after = cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed("Qa21Bot", AllowKind::Writes).map(str::to_string));
    assert!(after.is_none(), "off takes the grant back everywhere");
}

#[gpui_kit::test]
fn remove_drops_the_agents_always_allow(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_agents(&ui, cx);
    ui.click(cx, "agents-writes-1");
    assert!(cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed("Cursor", AllowKind::Writes).is_some()));
    ui.click(cx, "agents-remove-1");
    cx.update(|cx| {
        let prefs = &AppPrefs::global(cx).prefs().agents;
        assert!(prefs.clients.iter().all(|c| c.name != "Cursor"), "the client is gone");
        assert!(prefs.allowed("Cursor", AllowKind::Writes).is_none(), "and its Always allow with it");
    });
}
