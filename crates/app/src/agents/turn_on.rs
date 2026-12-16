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

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{AnyElement, AppContext as _, AsyncApp, FontWeight, Global, IntoElement as _, ParentElement as _, Styled as _, div, rems};
use super::access::AgentAccess;
use jnana_db::{AgentPrefs, ConnectionProfile, Environment};
use jnana_ui::{AppIcon, AppPrefs};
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

    /// The questions up now, by key (phase 20: a notification while Jnana
    /// is behind).
    pub fn asking(&self) -> impl Iterator<Item = &str> {
        self.asking.iter().map(String::as_str)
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
    shown: &str,
    program: &str,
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
    // Phase 14, Always allow: the user's standing yes turns it on here,
    // never on Production, nor where the user turned it off this run.
    let production = profile.environment == Some(Environment::Production);
    let always = cx.update(|cx| AppPrefs::global(cx).prefs().agents.always_allows(agent, program));
    if cx.update(|cx| turn_on_if_always(always, agent, profile, cx)) {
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
            show(agent, shown, program, reason, profile, access, Allow { production, always }, &key, t, cx)?;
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

/// Whether `ensure` turns agent mode on without the dialog: the client is
/// always allowed, the connection isn't Production (no environment set is
/// covered), and the user hasn't turned agent mode off there this run.
pub(crate) fn turns_on_without_asking(always: bool, production: bool, user_off: bool) -> bool {
    always && !production && !user_off
}

/// Turns agent mode on for an always-allowed agent (`always`) where Always
/// allow covers `profile` ([`turns_on_without_asking`]), with Activity's
/// line; true when agent mode is on. `open_terminal` and `resume` use it,
/// so a resumed terminal's connection comes back on after a restart.
pub(crate) fn turn_on_if_always(always: bool, agent: &str, profile: &ConnectionProfile, cx: &mut gpui_kit::App) -> bool {
    if AgentMode::is_on(profile.id, cx) {
        return true;
    }
    let production = profile.environment == Some(Environment::Production);
    if !turns_on_without_asking(always, production, AgentMode::turned_off_by_user(profile.id, cx)) {
        return false;
    }
    AgentMode::turn_on_by(profile.id, crate::agent_mode::TurnedOnBy::AlwaysAllow { agent: agent.to_string() }, cx);
    note_always_allowed(agent, profile, cx);
    true
}

/// Sets or clears Always allow for the allowed client `name` with
/// `program`; false when no such client is allowed.
pub(crate) fn set_always_allow(prefs: &mut AgentPrefs, name: &str, program: &str, on: bool) -> bool {
    match prefs.clients.iter_mut().find(|c| c.name == name && c.path == program) {
        Some(c) => {
            c.always_allow = on;
            true
        }
        None => false,
    }
}

/// The log's presence line when Always allow turned agent mode on:
/// Jnana's, saying why (canvas agent activity, Spec (d)).
fn note_always_allowed(agent: &str, profile: &ConnectionProfile, cx: &mut gpui_kit::App) {
    let stamp = format!("At once, because you always allow {agent} on {}.", profile.display_name());
    AgentSteps::global(cx).update(cx, |s, cx| {
        s.set_agent(profile.id, agent, cx);
        s.push(profile.id, Entry::presence(RunBy::Jnana, None, "Turned agent mode on".into(), &stamp), cx);
    });
}

/// What the dialog offers about Always allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allow {
    /// The connection is Production: a line instead of the box.
    pub production: bool,
    /// The agent is always allowed already.
    pub always: bool,
}

/// The dialog's Always allow part, as copy (canvas AllowDialog).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AllowPart {
    /// The box: its label, note and the "This client only" line (none for
    /// an unknown program).
    Box { label: String, note: &'static str, path: Option<String> },
    /// One muted line instead of the box (Production).
    Line(String),
}

pub(crate) fn allow_part(agent: &str, program: &str, allow: Allow) -> AllowPart {
    match (allow.production, allow.always) {
        (true, true) => AllowPart::Line(format!("{agent} is always allowed on your other connections. Production asks every time.")),
        (true, false) => AllowPart::Line("Production asks every time. Always allow doesn’t cover it.".into()),
        (false, _) => AllowPart::Box {
            label: format!("Always allow {agent}"),
            note: "Every connection except Production, after restarts too. Undo in Preferences › Agents.",
            path: (!program.is_empty()).then(|| format!("This client only: {program}")),
        },
    }
}

/// The agent mode dialog as copy (canvas AllowDialog), so its drawing
/// ([`render_dialog`]) takes plain values.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DialogCopy {
    pub title: String,
    /// The connection's environment word after the title, and whether it
    /// is Production (red; Staging is yellow), as the tab bar marks it.
    pub env: Option<(&'static str, bool)>,
    /// "{agent} says", above the reason (none without a reason).
    pub says: String,
    /// The reason in its quotes.
    pub reason: Option<String>,
    pub lead: String,
    /// "Access here:", the level's name and what it means.
    pub level: &'static str,
    pub level_detail: &'static str,
    pub allow: AllowPart,
}

pub(crate) const WATCH: (&str, &str) = ("You can watch it", "Every step is listed on the Agent page with its reason.");

/// The third fact: how long agent mode lasts, with the box ticked or not.
pub(crate) fn until(ticked: bool) -> &'static str {
    if ticked { "Until you turn it off. Always allow brings it back after a restart." } else { "Until you turn it off or quit Jnana" }
}

/// The primary button: "Turn on and always allow" while the box is ticked.
pub(crate) fn primary_label(ticked: bool) -> &'static str {
    if ticked { "Turn on and always allow" } else { "Turn on agent mode" }
}

/// What the access level means here (the first fact's second line).
pub(crate) fn level_detail(access: AgentAccess) -> &'static str {
    match access {
        AgentAccess::ReadOnly => "It can only read here.",
        AgentAccess::AskWrites => "Reads run; each write waits for your Allow.",
    }
}

pub(crate) fn dialog_copy(agent: &str, program: &str, reason: &str, conn: &str, env: Option<Environment>, access: AgentAccess, allow: Allow) -> DialogCopy {
    let reason = reason.trim();
    DialogCopy {
        title: format!("{agent} wants to work on {conn}"),
        env: env.filter(|e| e.is_marked()).map(|e| (e.label(), e == Environment::Production)),
        says: format!("{agent} says"),
        reason: (!reason.is_empty()).then(|| format!("“{reason}”")),
        lead: format!("Turn on agent mode for {conn}?"),
        level: access.label(),
        level_detail: level_detail(access),
        allow: allow_part(agent, program, allow),
    }
}

/// The dialog's title: the sentence, then the environment word in the tab
/// bar's colours.
fn render_title(copy: &DialogCopy, cx: &gpui_kit::App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .items_baseline()
        .flex_wrap()
        .child(copy.title.clone())
        .children(copy.env.map(|(word, production)| {
            div().ml_2().text_xs().font_weight(FontWeight::MEDIUM).whitespace_nowrap().text_color(if production { theme.danger } else { theme.warning }).child(word)
        }))
        .into_any_element()
}

/// The dialog's body from its copy: the reason, the lead and its three
/// facts, and Always allow (the box, or one line). `ticked` holds the
/// box between renders.
fn render_dialog(copy: &DialogCopy, ticked: &Rc<Cell<bool>>, cx: &gpui_kit::App) -> AnyElement {
    let (tint, line) = (jnana_ui::tokens::agent_tint(cx), jnana_ui::tokens::agent_line(cx));
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let icon = |i: AppIcon| div().flex_none().pt_0p5().child(Icon::new(i).small().text_color(muted));
    let fact = |i: AppIcon, head: AnyElement, detail: Option<&'static str>| {
        h_flex()
            .items_start()
            .gap_2p5()
            .child(icon(i))
            .child(v_flex().min_w_0().child(head).children(detail.map(|d| div().text_xs().text_color(muted).child(d))))
    };
    let reason = copy.reason.clone().map(|r| {
        h_flex()
            .items_start()
            .gap_2p5()
            .child(div().flex_none().child(Icon::new(AppIcon::Agent).text_color(theme.primary)))
            .child(
                v_flex()
                    .min_w_0()
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.primary).child(copy.says.clone()))
                    .child(div().text_sm().text_color(theme.foreground).child(r)),
            )
    });
    let facts = v_flex()
        .gap_2()
        .text_sm()
        .child(div().font_weight(FontWeight::MEDIUM).child(copy.lead.clone()))
        .child(
            v_flex()
                .gap_2()
                .child(fact(
                    AppIcon::Access,
                    h_flex().gap_1().child("Access here:").child(div().font_weight(FontWeight::MEDIUM).child(copy.level)).into_any_element(),
                    Some(copy.level_detail),
                ))
                .child(fact(AppIcon::Watch, div().child(WATCH.0).into_any_element(), Some(WATCH.1)))
                .child(fact(AppIcon::Lasts, div().child(until(ticked.get())).into_any_element(), None)),
        );
    let allow = match &copy.allow {
        AllowPart::Line(text) => h_flex().items_start().gap_2p5().text_xs().text_color(muted).child(icon(AppIcon::Info)).child(text.clone()).into_any_element(),
        AllowPart::Box { label, note, path } => {
            let check = Checkbox::new("agent-mode-always-allow")
                .checked(ticked.get())
                .accessibility_label(label.clone())
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(label.clone()))
                .child(div().text_xs().text_color(muted).child(*note))
                .children(path.clone().map(|p| div().text_xs().font_family(theme.mono_font_family.clone()).text_color(muted).child(p)))
                .on_change({
                    let ticked = ticked.clone();
                    move |on: &bool, window, _| {
                        ticked.set(*on);
                        window.refresh();
                    }
                });
            div().px_3().py_2p5().rounded(theme.radius_lg).border_1().border_color(line).bg(tint).child(check).into_any_element()
        }
    };
    v_flex().gap_4().children(reason).child(facts).child(allow).into_any_element()
}

/// Records the user's answer: agent mode (and Always allow when the box is
/// ticked) on a yes, the answer for the agent, and the Activity entry.
#[allow(clippy::too_many_arguments)]
fn record(yes: bool, always: bool, id: uuid::Uuid, ix: usize, key: &str, name: &str, said: &str, program: &str, cx: &mut gpui_kit::App) {
    if yes {
        // Said as the dialog says it: the registered name (Run 5: "answering
        // yes to Qa21Bot's request", not the program's "Claude Code").
        AgentMode::turn_on_by(id, crate::agent_mode::TurnedOnBy::UserYes { agent: said.to_string() }, cx);
        if always {
            let (name, program) = (name.to_string(), program.to_string());
            AppPrefs::update(cx, move |p| {
                set_always_allow(&mut p.agents, &name, &program, true);
            });
        }
    }
    cx.default_global::<Asks>().answered(key, yes);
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
    // A code run step that ended waiting on this question ends as answered
    // (QA pass 3, c30: "1 waiting" after agent mode was turned on).
    super::code::agent_mode_answered(name, program, yes, cx);
}

/// Brings Jnana to the front and puts the question up; its buttons (and
/// Esc for Not now, ↵ for the primary) record the answer in [`Asks`].
#[allow(clippy::too_many_arguments)]
fn show(
    agent: &str,
    shown: &str,
    program: &str,
    reason: &str,
    profile: &ConnectionProfile,
    access: AgentAccess,
    allow: Allow,
    key: &str,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<(), AgentError> {
    let (name, conn, reason, id) = (agent.to_string(), profile.display_name(), reason.trim().to_string(), profile.id);
    let program = program.to_string();
    let said = shown.to_string();
    // The dialog says the registered name ("RaviBot wants to work on …",
    // QA); the program's name stays the key the answer is kept under.
    let copy = Rc::new(dialog_copy(shown, &program, &reason, &conn, profile.environment, access, allow));
    // The box, ticked or not ("Not now" ignores it; Production has none).
    let ticked = Rc::new(Cell::new(false));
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
                actor: Some(name.clone()),
                title: "Waiting for you to turn on agent mode".into(),
                reason: reason.clone(),
                tag: Some("waiting".into()),
                ..Entry::default()
            };
            s.push(id, entry, cx)
        })
    });
    let shown = cx.update_window(t.window, |_, window, cx| {
        window.activate_window();
        let width = rems(30.).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, _, cx| {
            // Each way of answering records once: a button, Esc or ↵.
            let answer = |yes: bool| {
                let (key, ticked, name, said, program) = (key.clone(), ticked.clone(), name.clone(), said.clone(), program.clone());
                move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                    let _ = window;
                    record(yes, yes && ticked.get() && !allow.production, id, ix, &key, &name, &said, &program, cx);
                }
            };
            let (no, yes) = (answer(false), answer(true));
            let (no_key, yes_key) = (answer(false), answer(true));
            let primary = primary_label(ticked.get() && !allow.production);
            // Only its buttons and keys close it: the agent picks the answer up.
            dialog
                .title(render_title(&copy, cx))
                .w(width)
                .close_button(false)
                .overlay_closable(false)
                .on_cancel(move |_, window, cx| {
                    no_key(window, cx);
                    true
                })
                .on_ok(move |_, window, cx| {
                    yes_key(window, cx);
                    true
                })
                .child(render_dialog(&copy, &ticked, cx))
                .footer(
                    DialogFooter::new()
                        .child(Button::new("agent-mode-not-now").outline().label("Not now").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            no(window, cx);
                        }))
                        .child(Button::new("agent-mode-turn-on").primary().label(primary).on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            yes(window, cx);
                        })),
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

    /// Phase 14: an always-allowed client gets agent mode without the
    /// dialog, but never on Production, nor where the user turned it off.
    #[test]
    fn always_allow_skips_the_dialog_except_on_production_or_after_off() {
        assert!(turns_on_without_asking(true, false, false));
        assert!(!turns_on_without_asking(true, true, false), "Production always asks");
        assert!(!turns_on_without_asking(true, false, true), "the user turned it off there");
        assert!(!turns_on_without_asking(false, false, false), "not always allowed");
    }

    /// After a restart, resume (or open_terminal) turns agent mode back on
    /// for an always-allowed agent, so list_tabs, which reads the mode live,
    /// says agent_mode: true; never on Production or after the user's off.
    #[gpui_kit::test]
    fn resume_turns_agent_mode_back_on_for_an_always_allowed_agent(cx: &mut gpui_kit::TestAppContext) {
        let mut local = ConnectionProfile::new(jnana_db::Engine::Oracle);
        local.name = "Local Oracle".into();
        let mut prod = ConnectionProfile::new(jnana_db::Engine::Oracle);
        prod.environment = Some(Environment::Production);
        let off = ConnectionProfile::new(jnana_db::Engine::Postgres);
        cx.update(|cx| {
            assert!(!turn_on_if_always(false, "Claude Code", &local, cx), "not always allowed: the dialog asks");
            assert!(!AgentMode::is_on(local.id, cx));
            assert!(turn_on_if_always(true, "Claude Code", &local, cx));
            assert!(AgentMode::is_on(local.id, cx), "what list_tabs reads for t1");
            assert!(!turn_on_if_always(true, "Claude Code", &prod, cx), "Production asks every time");
            AgentMode::turn_off_by_user(off.id, cx);
            assert!(!turn_on_if_always(true, "Claude Code", &off, cx), "the user turned it off this run");
            let steps = AgentSteps::global(cx);
            assert_eq!(steps.read(cx).entries(local.id).len(), 1, "one Activity line");
        });
    }

    /// Run 5: the user's yes is recorded with the agent's registered name,
    /// as the dialog says it, so open_terminal's agent_mode message names
    /// Qa21Bot, not the program.
    #[gpui_kit::test]
    fn the_users_yes_names_the_registered_agent(cx: &mut gpui_kit::TestAppContext) {
        let id = uuid::Uuid::new_v4();
        cx.update(|cx| {
            record(true, false, id, 0, "agent_mode:test", "Claude Code", "Qa21Bot", "", cx);
            let (by, at) = AgentMode::turned_on(id, cx).expect("recorded");
            assert!(by.sentence(at).ends_with("answering yes to Qa21Bot's request"), "{}", by.sentence(at));
        });
    }

    /// The dialog's box saves the flag for that client (name and program).
    #[test]
    fn ticking_the_box_saves_always_allow_for_the_client() {
        let mut prefs = AgentPrefs::default();
        prefs.clients.push(jnana_db::AllowedClient { name: "Claude Code".into(), path: "/usr/local/bin/claude".into(), allowed_at: String::new(), last_seen: None, always_allow: false });
        assert!(set_always_allow(&mut prefs, "Claude Code", "/usr/local/bin/claude", true));
        assert!(prefs.always_allows("Claude Code", "/usr/local/bin/claude"));
        assert!(!prefs.always_allows("Claude Code", "/somewhere/else"));
    }

    /// The copy of the canvas's three variants.
    #[test]
    fn the_allow_part_matches_the_canvas() {
        let ask = allow_part("Claude Code", "/usr/local/bin/claude", Allow { production: false, always: false });
        assert_eq!(
            ask,
            AllowPart::Box {
                label: "Always allow Claude Code".into(),
                note: "Every connection except Production, after restarts too. Undo in Preferences › Agents.",
                path: Some("This client only: /usr/local/bin/claude".into()),
            }
        );
        assert_eq!(
            allow_part("Claude Code", "/usr/local/bin/claude", Allow { production: true, always: false }),
            AllowPart::Line("Production asks every time. Always allow doesn’t cover it.".into()),
            "no checkbox on Production"
        );
        assert_eq!(
            allow_part("Claude Code", "/usr/local/bin/claude", Allow { production: true, always: true }),
            AllowPart::Line("Claude Code is always allowed on your other connections. Production asks every time.".into())
        );
        let unknown = allow_part("Claude Code", "", Allow { production: false, always: false });
        assert!(matches!(unknown, AllowPart::Box { path: None, .. }), "no program: no line");
    }

    /// The redrawn dialog's copy (canvas AllowDialog, approved).
    #[test]
    fn the_dialog_copy_matches_the_canvas() {
        let ask = Allow { production: false, always: false };
        let c = dialog_copy("Claude Code", "/usr/local/bin/claude", " To find the orders stuck in pending since Friday ", "Staging orders", Some(Environment::Staging), AgentAccess::AskWrites, ask);
        assert_eq!(c.title, "Claude Code wants to work on Staging orders");
        assert_eq!(c.env, Some(("Staging", false)));
        assert_eq!(c.says, "Claude Code says");
        assert_eq!(c.reason.as_deref(), Some("“To find the orders stuck in pending since Friday”"));
        assert_eq!(c.lead, "Turn on agent mode for Staging orders?");
        assert_eq!((c.level, c.level_detail), ("Ask before writes", "Reads run; each write waits for your Allow."));
        assert_eq!(WATCH, ("You can watch it", "Every step is listed on the Agent page with its reason."));
        assert_eq!(until(false), "Until you turn it off or quit Jnana");
        assert_eq!(until(true), "Until you turn it off. Always allow brings it back after a restart.");
        assert_eq!((primary_label(false), primary_label(true)), ("Turn on agent mode", "Turn on and always allow"));

        let prod = dialog_copy("Claude Code", "/usr/local/bin/claude", "", "Production orders", Some(Environment::Production), AgentAccess::ReadOnly, Allow { production: true, always: false });
        assert_eq!(prod.env, Some(("Production", true)));
        assert_eq!(prod.reason, None, "no reason: no row");
        assert_eq!((prod.level, prod.level_detail), ("Read only", "It can only read here."));
        // 16 Dec: Production asks the same as any connection.
        let prod_ask = dialog_copy("Claude Code", "", "", "Production orders", Some(Environment::Production), AgentAccess::AskWrites, Allow { production: true, always: false });
        assert_eq!((prod_ask.level, prod_ask.level_detail), ("Ask before writes", "Reads run; each write waits for your Allow."));

        let plain = dialog_copy("Claude Code", "", "x", "Local Postgres", None, AgentAccess::AskWrites, ask);
        assert_eq!(plain.env, None, "no environment: no word");
    }
}
