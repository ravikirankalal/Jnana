//! "Claude Code wants to work on shop-dev" (phase 9, docs/PHASE9.md
//! decision 2): the first time an agent asks for a connection that isn't in
//! agent mode, the user turns it on or not.
//!
//! Phase 14b, never silent: the tool doesn't wait on the dialog. It answers
//! at once with `{ status: "needs_user", needs: "agent_mode", … }` while the
//! dialog stays up; calling again picks it up (on, declined, or still
//! asking). `wait_ms` lets the agent block instead. With another dialog in
//! front, nothing is stacked on it: `needs: "dialog_open"`. The same
//! [`Asks`] keep the allow-client dialog's state (`needs: "allow_client"`).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{AppContext as _, AsyncApp, Global, ParentElement as _, SharedString, Styled as _, div, rems};
use jnana_db::{AgentAccess, ConnectionProfile};
use serde_json::{Value, json};

use super::Target;
use super::errors::{AgentError, Code, err, window_gone};
use crate::agent_mode::AgentMode;
use crate::agent_steps::{AgentSteps, Entry};
use jnana_terminal::RunBy;

/// How soon the agent should call again, in a `needs_user` answer.
pub const RETRY_AFTER_MS: u64 = 3_000;
const POLL: Duration = Duration::from_millis(100);

/// `{ status: "needs_user", needs, message, retry_after_ms }` (14b).
pub fn needs_user(needs: &str, message: impl Into<String>) -> Value {
    json!({ "status": "needs_user", "needs": needs, "message": message.into(), "retry_after_ms": RETRY_AFTER_MS })
}

/// The hello's refusal while the user hasn't answered (its hint carries
/// `needs`); the bridge turns it back into [`needs_user`].
pub fn needs_error(needs: &str, message: impl Into<String>) -> AgentError {
    err(Code::NeedsUser, message).hint(format!("needs: {needs}; call again after {RETRY_AFTER_MS} ms"))
}

/// A hello's `needs_user` refusal as the agent hears it: the one answer
/// shape (`None` for any other refusal).
pub fn needs_answer(e: &AgentError) -> Option<Value> {
    if e.code != Code::NeedsUser {
        return None;
    }
    let needs = e.hint.as_deref()?.strip_prefix("needs: ")?.split(';').next()?.trim();
    Some(needs_user(needs, e.message.clone()))
}

/// What a question to the user is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Not asked (or answered yes, or the answer was collected).
    New,
    /// The dialog is up.
    Asking,
    /// The user said no; the next call hears it once.
    Declined,
}

/// The questions Jnana has up for the user, by key (`agent_mode:<id>`,
/// `client:<name>\n<path>`).
#[derive(Default, Debug)]
pub struct Asks {
    asking: HashSet<String>,
    declined: HashSet<String>,
}

impl Global for Asks {}

impl Asks {
    /// Where `key` is at; a decline is collected (the next call asks again).
    pub fn check(&mut self, key: &str) -> Ask {
        if self.declined.remove(key) {
            Ask::Declined
        } else if self.asking.contains(key) {
            Ask::Asking
        } else {
            Ask::New
        }
    }

    pub fn start(&mut self, key: &str) {
        self.declined.remove(key);
        self.asking.insert(key.to_string());
    }

    /// The user answered `key`'s dialog.
    pub fn answered(&mut self, key: &str, yes: bool) {
        self.asking.remove(key);
        if !yes {
            self.declined.insert(key.to_string());
        }
    }

    /// The dialog went without an answer (the window closed): ask again.
    pub fn forget(&mut self, key: &str) {
        self.asking.remove(key);
    }
}

/// Whether agent mode is on for `profile`: at once when it is on already;
/// else Jnana comes to the front and asks, and the agent hears
/// [`Turned::NeedsUser`] (or, with `wait_ms`, waits that long for the
/// answer). `Err` when the user said Not now.
pub(crate) enum Turned {
    On,
    NeedsUser(Value),
}

fn declined(conn: &str) -> AgentError {
    err(Code::Declined, format!("The user didn't turn on agent mode for {conn}. Ask them, or work on another connection."))
}

pub(crate) async fn ensure(
    agent: &str,
    reason: &str,
    profile: &ConnectionProfile,
    access: AgentAccess,
    wait_ms: Option<u64>,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<Turned, AgentError> {
    if cx.update(|cx| AgentMode::is_on(profile.id, cx)) {
        return Ok(Turned::On);
    }
    let key = format!("agent_mode:{}", profile.id);
    let conn = profile.display_name();
    let state = cx.update(|cx| cx.default_global::<Asks>().check(&key));
    // A dialog is in front (ours, still asking, or another one).
    let in_front = cx.update_window(t.window, |_, window, cx| window.has_active_dialog(cx)).map_err(window_gone)?;
    match state {
        Ask::Declined => return Err(declined(&conn)),
        Ask::Asking if in_front => {}
        // Ours went without an answer: ask again.
        Ask::Asking | Ask::New => {
            cx.update(|cx| cx.default_global::<Asks>().forget(&key));
            if in_front {
                return Ok(Turned::NeedsUser(needs_user(
                    "dialog_open",
                    format!("A dialog is open in Jnana. Once the user closes it, call again and Jnana asks them to turn on agent mode for {conn}."),
                )));
            }
            show(agent, reason, profile, access, &key, t, cx)?;
        }
    }
    let wait = Duration::from_millis(wait_ms.unwrap_or(0));
    let begun = Instant::now();
    loop {
        if cx.update(|cx| AgentMode::is_on(profile.id, cx)) {
            return Ok(Turned::On);
        }
        if cx.update(|cx| cx.default_global::<Asks>().check(&key)) == Ask::Declined {
            return Err(declined(&conn));
        }
        if begun.elapsed() >= wait {
            return Ok(Turned::NeedsUser(needs_user(
                "agent_mode",
                format!("Jnana asks the user to turn on agent mode for {conn}. Call again (after retry_after_ms) to pick up the answer, or pass wait_ms to wait for it."),
            )));
        }
        super::tools::sleep(cx, POLL).await;
    }
}

/// Brings Jnana to the front and puts the question up; its buttons record
/// the answer in [`Asks`] (and Turn on sets agent mode).
fn show(agent: &str, reason: &str, profile: &ConnectionProfile, access: AgentAccess, key: &str, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let (name, conn, reason, id) = (agent.to_string(), profile.display_name(), reason.trim().to_string(), profile.id);
    let access_words = match access {
        AgentAccess::ReadOnly => "It can only read there.",
        AgentAccess::AskWrites => "It reads freely there; each write waits for your OK, with a dry run.",
        _ => "It can read and write there. Each write is dry-run first and runs only if the dry run works. Production confirmations still come to you.",
    };
    cx.update(|cx| cx.default_global::<Asks>().start(key));
    let key = key.to_string();
    // 14b: Activity shows what the agent waits for.
    let ix = cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(id, &name, cx);
            let step = s.next_step(id);
            let entry = Entry {
                step: Some(step),
                by: RunBy::Agent,
                title: "Waiting for you to turn on agent mode".into(),
                reason: reason.clone(),
                tab: None,
                block: None,
                file: None,
                outcome: None,
                name: None,
                sql: None,
                tag: Some("waiting".into()),
                queries: Vec::new(),
            };
            s.push(id, entry, cx)
        })
    });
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
                let key = key.clone();
                move |_: &gpui_kit::ClickEvent, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                    window.close_dialog(cx);
                    if yes {
                        AgentMode::set(id, true, cx);
                    }
                    cx.default_global::<Asks>().answered(&key, yes);
                    AgentSteps::global(cx).update(cx, |s, cx| {
                        s.update(
                            id,
                            ix,
                            |e| {
                                e.outcome = Some(if yes { "turned on" } else { "not now" }.into());
                                e.tag = None;
                            },
                            cx,
                        )
                    });
                }
            };
            let theme = cx.theme();
            // Only its buttons close it: the agent picks the answer up.
            dialog
                .title(title.clone())
                .w(width)
                .close_button(false)
                .keyboard(false)
                .overlay_closable(false)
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
    shown.map_err(window_gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_user_has_the_one_shape() {
        let v = needs_user("agent_mode", "Jnana asks the user");
        assert_eq!(v["status"], "needs_user");
        assert_eq!(v["needs"], "agent_mode");
        assert_eq!(v["message"], "Jnana asks the user");
        assert_eq!(v["retry_after_ms"], json!(RETRY_AFTER_MS));
    }

    #[test]
    fn the_hello_s_refusal_reads_back_as_needs_user() {
        let e = needs_error("allow_client", "Jnana asks the user to allow Claude Code");
        assert_eq!(e.code, Code::NeedsUser);
        // Through the socket and back, as the bridge reads it.
        let back = AgentError::from_text(&e.text());
        let v = needs_answer(&back).unwrap();
        assert_eq!(v["status"], "needs_user");
        assert_eq!(v["needs"], "allow_client");
        assert_eq!(v["message"], "Jnana asks the user to allow Claude Code");
        assert_eq!(needs_answer(&needs_error("dialog_open", "x")).unwrap()["needs"], "dialog_open");
        assert!(needs_answer(&err(Code::Declined, "no")).is_none());
        assert!(needs_answer(&err(Code::NeedsUser, "an earlier write waits")).is_none(), "a tab's needs_user stays a refusal");
    }

    #[test]
    fn asking_again_picks_the_dialog_up() {
        let mut a = Asks::default();
        let key = "agent_mode:1";
        assert_eq!(a.check(key), Ask::New);
        a.start(key);
        assert_eq!(a.check(key), Ask::Asking, "no second dialog");
        assert_eq!(a.check(key), Ask::Asking);
        a.answered(key, false);
        assert_eq!(a.check(key), Ask::Declined, "the next call hears the no");
        assert_eq!(a.check(key), Ask::New, "once: after that Jnana may ask again");
        a.start(key);
        a.answered(key, true);
        assert_eq!(a.check(key), Ask::New, "a yes leaves nothing behind");
        a.start(key);
        a.forget(key);
        assert_eq!(a.check(key), Ask::New, "a dialog gone without an answer is asked again");
    }
}
