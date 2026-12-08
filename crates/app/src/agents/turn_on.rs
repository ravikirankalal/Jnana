//! "Claude Code wants to work on shop-dev" (phase 9, docs/PHASE9.md
//! decision 2): the first time an agent asks for a connection that isn't in
//! agent mode, the user turns it on or not. Waits for the answer.

use std::sync::Arc;

use futures::channel::oneshot;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{AppContext as _, AsyncApp, ParentElement as _, SharedString, Styled as _, div, rems};
use jnana_db::{AgentAccess, ConnectionProfile};

use super::Target;
use super::errors::{AgentError, Code, err, window_gone};
use super::parking_lot_free::Once;
use crate::agent_mode::AgentMode;

/// Turns agent mode on for `profile` with the user's yes: at once when it
/// is on already; else Jnana comes to the front and asks. `Err` with what
/// to tell the agent when the user says Not now.
pub(crate) async fn ensure(agent: &str, reason: &str, profile: &ConnectionProfile, access: AgentAccess, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    if cx.update(|cx| AgentMode::is_on(profile.id, cx)) {
        return Ok(());
    }
    let (tx, rx) = oneshot::channel::<bool>();
    let pending = Arc::new(Once::new(tx));
    let (name, conn, reason) = (agent.to_string(), profile.display_name(), reason.trim().to_string());
    let access_words = match access {
        AgentAccess::ReadOnly => "It can only read there.",
        AgentAccess::AskWrites => "It reads freely there; each write waits for your OK, with a dry run.",
        _ => "It can read and write there. Each write is dry-run first and runs only if the dry run works. Production confirmations still come to you.",
    };
    let shown = cx.update_window(t.window, |_, window, cx| {
        window.activate_window();
        let width = rems(30.).to_pixels(window.rem_size());
        let title: SharedString = format!("{name} wants to work on {conn}").into();
        let body: SharedString = format!(
            "Turn on agent mode for {conn}? {name} works in tabs you can watch, and every step it takes is listed on the Agent page with its reason. {access_words} Agent mode lasts until you turn it off or quit Jnana."
        )
        .into();
        let reason: Option<SharedString> = (!reason.is_empty()).then(|| format!("Its reason: “{reason}”").into());
        window.open_dialog(cx, move |dialog, _, cx| {
            let answer = |yes: bool| {
                let pending = pending.clone();
                move |_: &gpui_kit::ClickEvent, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                    window.close_dialog(cx);
                    if let Some(tx) = pending.take() {
                        let _ = tx.send(yes);
                    }
                }
            };
            let theme = cx.theme();
            dialog
                .title(title.clone())
                .w(width)
                .child(
                    v_flex()
                        .gap_2()
                        .text_sm()
                        .child(body.clone())
                        .children(reason.clone().map(|r| div().text_color(theme.muted_foreground).child(r))),
                )
                .footer(
                    DialogFooter::new()
                        .child(Button::new("agent-mode-not-now").outline().label("Not now").on_click(answer(false)))
                        .child(Button::new("agent-mode-turn-on").primary().label("Turn on agent mode").on_click(answer(true))),
                )
        });
    });
    shown.map_err(window_gone)?;
    let yes = rx.await.unwrap_or(false);
    if !yes {
        return Err(err(Code::Declined, format!("The user didn't turn on agent mode for {conn}. Ask them, or work on another connection.")));
    }
    cx.update(|cx| AgentMode::set(profile.id, true, cx));
    Ok(())
}
