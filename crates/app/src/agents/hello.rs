//! A client coming in: its hello (let an allowed client in, or ask the
//! user), the first-connection allow dialog with its words and answer, and
//! the "{agent} connected" news queued for the workspace's tick.
//!
//! Not here: the socket the hello arrives on (socket.rs), the stored Always
//! allow rules (allow.rs), the status bar's connected pill (status_pill.rs),
//! the hub's clients and sessions (hub_clients.rs).

use std::os::unix::net::UnixStream;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Global, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, rems};
use jnana_db::AllowedClient;
use jnana_ui::AppPrefs;

use super::errors::{AgentError, Code, err};
use super::socket::{HelloPeer, HelloReply, Welcome};
use super::{Hub, Target, asks, bridge, resume};

// ---------------------------------------------------------------------------
// The hello
// ---------------------------------------------------------------------------

/// Lets `name` in on `stream` (14j): it resumes `session` when it may,
/// else gets a new one; a resumed session's tabs come back as its own and
/// its next answer says so.
fn admit(name: String, path: String, session: Option<String>, peer: HelloPeer, stream: UnixStream, t: &Target, cx: &mut App) -> Welcome {
    let (client, session, resumed) = Hub::global(cx).update(cx, |h, cx| h.add(name, path, peer.folder, stream, session, cx));
    if resumed {
        let answer = resume::answer(client, &session, t, cx);
        Hub::global(cx).update(cx, |h, _| h.set_resumed(client, answer));
    }
    Welcome { client, session, resumed }
}

/// A client introduced itself: let it in when the user allowed it before
/// (same name, same program), else ask.
#[allow(clippy::too_many_arguments)]
pub(super) fn hello(name: String, path: String, session: Option<String>, peer: HelloPeer, stream: UnixStream, reply: HelloReply, t: &Target, cx: &mut App) {
    let prefs = AppPrefs::global(cx).prefs().agents.clone();
    if !prefs.enabled {
        let _ = reply.send(Err(bridge::not_running()));
        return;
    }
    if prefs.client(&name, &path).is_some() {
        let now = chrono::Utc::now().to_rfc3339();
        let (n, p) = (name.clone(), path.clone());
        AppPrefs::update(cx, move |prefs| {
            if let Some(c) = prefs.agents.clients.iter_mut().find(|c| c.name == n && c.path == p) {
                c.last_seen = Some(now);
            }
        });
        let (n, p) = (name.clone(), path.clone());
        let welcome = admit(name, path, session, peer, stream, t, cx);
        // Board AN3/AN4: never a silent connect.
        let label = Hub::global(cx).read(cx).agent_label(welcome.client).unwrap_or_else(|| n.clone());
        cx.default_global::<ConnectedNews>().connected(&n, &p, label);
        let _ = reply.send(Ok(welcome));
        return;
    }
    // 14b, never silent: the hello is answered at once (needs_user) while
    // the dialog stays up; the next hello picks the answer up.
    drop((session, stream));
    let _ = reply.send(Err(ask_to_allow(name, path, &peer, t, cx)));
}

/// The refusal a hello hears while the user hasn't allowed the client:
/// `needs_user` (the dialog is up, or another one is in front), or
/// `declined` once when they said no.
fn ask_to_allow(name: String, path: String, peer: &HelloPeer, t: &Target, cx: &mut App) -> AgentError {
    let key = format!("client:{name}\n{path}");
    // 17g (decision 38): the dialog names the agent when its first call
    // was register, with its program and folder.
    let shown_as = ShownAs { agent: peer.agent.clone(), folder: peer.folder.as_ref().map(|f| f.display().to_string()) };
    let state = cx.default_global::<asks::Asks>().check(&key);
    let Ok(in_front) = t.window.update(cx, |_, window, cx| window.has_active_dialog(cx)) else {
        return err(Code::JnanaGone, "Jnana's window is closed");
    };
    match state {
        asks::Ask::Declined => return err(Code::Declined, format!("The user didn't allow {name} to use Jnana.")),
        asks::Ask::Asking if in_front => {}
        asks::Ask::Asking | asks::Ask::New => {
            cx.default_global::<asks::Asks>().forget(&key);
            if in_front {
                return asks::needs_error("dialog_open", format!("A dialog is open in Jnana. Once the user closes it, call again and Jnana asks them to allow {name}."));
            }
            // A dialog takes the keyboard: never from a user who is typing.
            if t.window.update(cx, |_, window, cx| crate::typing::user_typing(window, cx)).unwrap_or(false) {
                return asks::needs_error("user_typing", format!("The user is typing in Jnana. Call again and Jnana asks them to allow {name} once they pause."));
            }
            cx.default_global::<asks::Asks>().start(&key);
            let shown = t.window.update(cx, |_, window, cx| approval_dialog(name.clone(), path, shown_as, key.clone(), window, cx));
            if shown.is_err() {
                cx.default_global::<asks::Asks>().forget(&key);
                return err(Code::JnanaGone, "Jnana's window is closed");
            }
        }
    }
    asks::needs_error("allow_client", format!("Jnana asks the user to allow {name} to use it. Call again (after retry_after_ms) once they have."))
}

// ---------------------------------------------------------------------------
// The approval dialog (mockup "First connection: allow the client")
// ---------------------------------------------------------------------------

/// 17g: how the dialog names the agent: its registered name, when its
/// first call was register, and the folder it runs in.
pub(super) struct ShownAs {
    pub(super) agent: Option<String>,
    pub(super) folder: Option<String>,
}

/// The dialog's words (board AN2, crisp: "he just need to take an
/// action"): the title (the registered name, else the program's), the
/// program the hello came from, the one sentence, and the ⓘ's lines.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DialogWords {
    pub(super) title: String,
    /// The program's name; its path follows in mono ("Claude Code ·
    /// /usr/local/bin/claude").
    pub(super) program_name: String,
    pub(super) what: String,
    /// The title's ⓘ: everything else the dialog used to say.
    pub(super) info: String,
}

/// AN2's one sentence.
const CAN_DO: &str = "It can read any connection; each write asks you.";

pub(super) fn dialog_words(program: &str, shown_as: &ShownAs) -> DialogWords {
    let called = shown_as.agent.clone().unwrap_or_else(|| program.to_string());
    let mut info = vec![
        "Check that you started this program: the name is what it says it is; the path is where it really runs from.".to_string(),
    ];
    if let Some(f) = &shown_as.folder {
        info.push(format!("It works in {f}."));
    }
    info.push("Reads run in any tab, yours included. Each write asks you first, unless you Always allow its writes. A read-only connection refuses its writes.".into());
    info.push("It never sees your passwords. Each statement shows its name and reason where it runs.".into());
    info.push("Change this later in Preferences › Agents.".into());
    DialogWords { title: format!("Allow {called} to use Jnana?"), program_name: program.to_string(), what: CAN_DO.into(), info: info.join("\n") }
}

/// A key's hint inside a dialog button ("↵", "Esc"), faded like the
/// write card's.
fn key_hint(key: &'static str) -> impl IntoElement {
    div().ml_1p5().text_xs().opacity(0.72).child(key)
}

/// The dialog only records the answer (14b): the client hears it at its
/// next hello. The answer is kept for the program (`name`, `path`); the
/// agent's name is only shown (decision 38).
fn approval_dialog(name: String, path: String, shown_as: ShownAs, key: String, window: &mut Window, cx: &mut App) {
    let width = rems(27.5).to_pixels(window.rem_size());
    window.activate_window();
    let words = dialog_words(&name, &shown_as);
    let title: SharedString = words.title.into();
    let info: SharedString = words.info.into();
    let what: SharedString = words.what.into();
    let program_name: SharedString = format!("{} · ", words.program_name).into();
    let program: SharedString = if path.is_empty() { "Jnana couldn't read which program this is".into() } else { path.clone().into() };
    // ↵ answers only on the button the user put the keyboard on (the dialog
    // may land in someone's typing).
    let (allow_key, deny_key) = (cx.focus_handle(), cx.focus_handle());
    window.open_dialog(cx, move |dialog, window, cx| {
        let enter_allows = allow_key.is_focused(window);
        let (allow_focus, deny_focus) = (allow_key.clone(), deny_key.clone());
        // Each way of answering records once: a button, Esc or ↵.
        let record = |allow: bool| {
            let (key, name, path) = (key.clone(), name.clone(), path.clone());
            move |cx: &mut App| answer_client(allow, &key, &name, &path, cx)
        };
        let (no, yes, no_key, yes_key, enter_no) = (record(false), record(true), record(false), record(true), record(false));
        let theme = cx.theme();
        // Only its buttons and keys close it: the agent waits for an answer.
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .overlay_closable(false)
            .on_cancel(move |_, _, cx| {
                no_key(cx);
                true
            })
            .on_ok(move |_, window, cx| {
                if allow_focus.is_focused(window) {
                    yes_key(cx);
                    true
                } else if deny_focus.is_focused(window) {
                    enter_no(cx);
                    true
                } else {
                    false
                }
            })
            .title(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(jnana_ui::system::DialogWords::new("agent-allow-title", title.clone()))
                    .child(jnana_ui::InfoMark::new("agent-allow-info", info.clone())),
            )
            .child(
                v_flex()
                    .gap_3p5()
                    .text_sm()
                    .child(
                        h_flex()
                            .min_w_0()
                            .text_color(theme.muted_foreground)
                            .child(div().flex_none().child(jnana_ui::system::DialogWords::new("agent-allow-by", program_name.clone())))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .child(jnana_ui::system::DialogWords::new("agent-allow-path", program.clone())),
                            ),
                    )
                    .child(div().child(jnana_ui::system::DialogWords::new("agent-allow-what", what.clone()))),
            )
            .footer(
                DialogFooter::new()
                    .w_full()
                    .child(div().flex_1())
                    .child(Button::new("agent-deny").outline().label("Don’t allow").child(key_hint("Esc")).track_focus(&deny_key).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        no(cx);
                    }))
                    .child(Button::new("agent-allow").primary().label("Allow").when(enter_allows, |b| b.child(key_hint("↵"))).track_focus(&allow_key).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        yes(cx);
                    })),
            )
    });
}

/// The first connect's answer, kept for the program (`name`, `path`):
/// Allow lists it in Preferences › Agents (it connects at its next hello);
/// Don't allow refuses it once.
fn answer_client(allow: bool, key: &str, name: &str, path: &str, cx: &mut App) {
    cx.default_global::<asks::Asks>().answered(key, allow);
    if !allow {
        return;
    }
    // The dialog was the notice: its next hello shows no toast.
    cx.default_global::<ConnectedNews>().skip_next(name, path);
    let client = AllowedClient {
        name: name.to_string(),
        path: path.to_string(),
        allowed_at: chrono::Utc::now().to_rfc3339(),
        last_seen: Some(chrono::Utc::now().to_rfc3339()),
        always_allow: false,
    };
    AppPrefs::update(cx, move |p| {
        p.agents.clients.retain(|c| !(c.name == client.name && c.path == client.path));
        p.agents.clients.push(client);
    });
}

// ---------------------------------------------------------------------------
// The connect news
// ---------------------------------------------------------------------------

/// Board AN3/AN4: each connect of an allowed agent is told once, "{agent}
/// connected": a toast while Jnana is in front, else a macOS notification.
/// The hello queues it; the workspace's tick shows it.
#[derive(Default)]
pub struct ConnectedNews {
    queued: Vec<String>,
    /// Programs whose next connect follows the first connect's Allow.
    skip: std::collections::HashSet<String>,
}

impl Global for ConnectedNews {}

impl ConnectedNews {
    pub(super) fn skip_next(&mut self, name: &str, path: &str) {
        self.skip.insert(format!("{name}\n{path}"));
    }

    /// An allowed agent connected, shown as `label`.
    pub(crate) fn connected(&mut self, name: &str, path: &str, label: String) {
        if !self.skip.remove(&format!("{name}\n{path}")) {
            self.queued.push(label);
        }
    }

    /// The connects not told yet, oldest first.
    pub fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.queued)
    }
}

/// "Qa21Bot connected" (board AN3, AN4).
pub fn connected_line(agent: &str) -> String {
    format!("{agent} connected")
}
