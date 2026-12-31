//! A connection's state, in the same shape and words everywhere: the
//! connection tab, the sidebar header and the status bar (board
//! "StatusStates" of the phase 3 canvas).
//!
//! Each state differs by shape as well as colour, so status never depends on
//! colour alone:
//!
//! | State | Shape | Colour |
//! | --- | --- | --- |
//! | Connected | filled dot | success |
//! | Idle (not connected), Waiting for Connect | hollow dot | muted |
//! | Connecting, Reconnecting | spinner ring | warning |
//! | Session lost | filled dot | danger |
//! | Not answering | filled dot | warning |
//! | Password refused, Can’t connect | ✕ | danger |
//!
//! Board CS (approved 18 Dec 2026): [`ConnWord`] is the one place each
//! state's words, mark and actions come from.

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable as _};
use crate::system::{Spinner, StatusDot, Tone};
use gpui_kit::{App, Hsla, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

/// Three quarters of a ring on a 16-unit grid: turned by the spinner.
const RING_ARC: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2a6 6 0 1 1-6 6" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round"/></svg>"#;
/// The lost mark: a bold ✕ on the 24-unit grid.
const CROSS: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12" fill="none" stroke="currentColor" stroke-width="3.4" stroke-linecap="round"/></svg>"#;

/// Where a connection's session stands, as the user sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnState {
    /// Opening a session.
    Connecting,
    /// A live session.
    Connected,
    /// A live session whose SSH tunnel says nothing just now: nothing is
    /// closed, and it is Connected again when the far end answers.
    NotAnswering,
    /// Replacing a session that was lost (or applying changed settings).
    Reconnecting,
    /// The server or the network dropped the session; nothing retries it in
    /// the background; the next statement reconnects first, unless the
    /// profile reconnects only when the user chooses (Manual).
    Lost,
    /// No session: never opened this run, closed, or idle-disconnected.
    /// The next use connects.
    Idle,
    /// Opening the session failed; the server's message, verbatim.
    Failed(String),
}

impl ConnState {
    /// The state's short words: "Connecting…", "Session lost", …
    pub fn words(&self) -> &'static str {
        match self {
            ConnState::Connecting => "Connecting…",
            ConnState::Connected => "Connected",
            ConnState::NotAnswering => "Not answering",
            ConnState::Reconnecting => "Reconnecting…",
            ConnState::Lost => "Session lost",
            ConnState::Idle => "Not connected",
            ConnState::Failed(e) if is_not_answering(e) => "Not answering",
            ConnState::Failed(e) if is_refused_sign_in(e) && !no_password_mends(e) => "Password refused",
            ConnState::Failed(_) => "Can’t connect",
        }
    }

    /// The server didn't answer (phase 11f): a failed connect that never
    /// reached it. Ochre. Board CS: a lost session is red, not this.
    pub fn is_not_answering(&self) -> bool {
        match self {
            ConnState::Failed(e) => is_not_answering(e),
            ConnState::NotAnswering => true,
            _ => false,
        }
    }

    /// Whether a session is being opened.
    pub fn is_busy(&self) -> bool {
        matches!(self, ConnState::Connecting | ConnState::Reconnecting)
    }

    /// The hover text of a connection tab: "Connected · 12 ms",
    /// "Session lost. Click to reconnect", …
    pub fn tooltip(&self, latency: Option<Duration>) -> String {
        match self {
            ConnState::Connected => match latency {
                Some(ms) => format!("Connected · {}", latency_label(ms)),
                None => "Connected".into(),
            },
            ConnState::Connecting => "Connecting…".into(),
            ConnState::Reconnecting => "Reconnecting…".into(),
            ConnState::NotAnswering => "Not answering: the SSH tunnel says nothing. Click to reconnect".into(),
            ConnState::Lost => "Session lost. Click to reconnect".into(),
            ConnState::Idle => "Not connected. Connects on first use".into(),
            ConnState::Failed(error) if is_not_answering(error) => format!("Not answering: {}. Click to try again", first_line(error)),
            ConnState::Failed(error) => match first_line(error) {
                "" => "Couldn’t connect. Click to try again".into(),
                line => format!("Couldn’t connect: {line}. Click to try again"),
            },
        }
    }

    /// The note beside the sidebar header's connection name; nothing when
    /// connected.
    pub fn note(&self) -> Option<&'static str> {
        (*self != ConnState::Connected).then(|| self.words())
    }

    /// The status bar's words for the front connection `name`:
    /// "Connecting to orders…", "Session lost 2 min ago",
    /// "Not connected · idle for 30 min". `since` is how long the state has
    /// lasted. Connected is told by the session segments that follow.
    pub fn status_text(&self, name: &str, since: Option<Duration>) -> String {
        self.word_since(since).line(name)
    }

    /// Board CS: its word with how long it has lasted filled in ("2 min
    /// ago", "tried at 13:42", "idle for 30 min").
    pub fn word_since(&self, since: Option<Duration>) -> ConnWord {
        match self.word() {
            ConnWord::SessionLost { .. } => ConnWord::SessionLost { ago: since.map(ago) },
            ConnWord::NotConnected { .. } => ConnWord::NotConnected { idle: since.filter(|d| d.as_secs() >= 60).map(span) },
            ConnWord::NotAnswering { .. } => ConnWord::NotAnswering { tried: Some(clock(std::time::SystemTime::now() - since.unwrap_or_default())) },
            w => w,
        }
    }

    /// The colour of the state's words where they are not plain: danger for
    /// a lost or failed session, warning while reconnecting, else muted.
    pub fn text_color(&self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            s if s.is_not_answering() => theme.warning,
            ConnState::Lost | ConnState::Failed(_) => theme.danger,
            ConnState::Reconnecting => theme.warning,
            ConnState::Connected => theme.foreground,
            _ => theme.muted_foreground,
        }
    }
}

impl ConnState {
    /// Board CS: the one word set every surface tells this state in.
    pub fn word(&self) -> ConnWord {
        match self {
            ConnState::Connecting => ConnWord::Connecting,
            ConnState::Connected => ConnWord::Connected,
            ConnState::Reconnecting => ConnWord::Reconnecting,
            ConnState::NotAnswering => ConnWord::NotAnswering { tried: None },
            ConnState::Lost => ConnWord::SessionLost { ago: None },
            ConnState::Idle => ConnWord::NotConnected { idle: None },
            ConnState::Failed(e) => ConnWord::failed(e),
        }
    }

    /// Board CS: the actions this state offers, the first primary.
    pub fn actions(&self) -> &'static [ConnAction] {
        self.word().actions()
    }
}

/// Board CS (approved 18 Dec 2026): what fixes a state, as a button's
/// words. The same buttons in the switcher, the status bar and the
/// terminal's prompt margin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnAction {
    Connect,
    /// A new session for the lost one only (never closes the others).
    Reconnect,
    /// The same open again.
    Retry,
    EnterPassword,
}

impl ConnAction {
    pub fn label(self) -> &'static str {
        match self {
            ConnAction::Connect => "Connect",
            ConnAction::Reconnect => "Reconnect",
            ConnAction::Retry => "Try again",
            ConnAction::EnterPassword => "Enter password…",
        }
    }
}

/// Board CS (approved 18 Dec 2026): one connection state, told the same
/// everywhere. Each state's words, mark and actions, from this one place:
/// the switcher header, its rail chip, the status bar, and the terminal's
/// header and prompt margin.
///
/// | State | Mark | Action |
/// | --- | --- | --- |
/// | Connected | green dot | |
/// | Connecting…, Reconnecting… | ochre spinner | |
/// | Session lost | red dot | Reconnect |
/// | Not answering | ochre dot | Retry |
/// | Password refused | red × | Enter password…, Retry |
/// | Can’t connect | red × | Retry |
/// | Not connected | muted ring | Connect |
/// | Waiting for Connect | muted ring | Connect |
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnWord {
    Connected,
    Connecting,
    Reconnecting,
    /// `ago`: "2 min ago", when known.
    SessionLost { ago: Option<String> },
    /// `tried`: "13:42", when known.
    NotAnswering { tried: Option<String> },
    PasswordRefused,
    /// The server's reason, its first line.
    CantConnect(String),
    /// `idle`: "30 min", when known.
    NotConnected { idle: Option<String> },
    /// A Production connection restored at launch: nothing opens until the
    /// user chooses.
    WaitingForConnect,
}

impl ConnWord {
    /// A failed open, by kind.
    pub fn failed(error: &str) -> ConnWord {
        if is_not_answering(error) {
            ConnWord::NotAnswering { tried: None }
        } else if is_refused_sign_in(error) && !no_password_mends(error) {
            ConnWord::PasswordRefused
        } else {
            ConnWord::CantConnect(first_line(error).to_string())
        }
    }

    /// The short words: "Session lost", "Reconnecting…", "Can’t connect".
    pub fn label(&self) -> &'static str {
        match self {
            ConnWord::Connected => "Connected",
            ConnWord::Connecting => "Connecting…",
            ConnWord::Reconnecting => "Reconnecting…",
            ConnWord::SessionLost { .. } => "Session lost",
            ConnWord::NotAnswering { .. } => "Not answering",
            ConnWord::PasswordRefused => "Password refused",
            ConnWord::CantConnect(_) => "Can’t connect",
            ConnWord::NotConnected { .. } => "Not connected",
            ConnWord::WaitingForConnect => "Waiting for Connect",
        }
    }

    /// The long form on `name` where there is room: "Session lost · 2 min
    /// ago", "Shop isn’t answering · tried at 13:42", "Can’t connect: why",
    /// "Not connected · idle for 30 min".
    pub fn line(&self, name: &str) -> String {
        match self {
            ConnWord::Connecting => format!("Connecting to {name}…"),
            ConnWord::Reconnecting => format!("Reconnecting to {name}…"),
            ConnWord::SessionLost { ago: Some(ago) } => format!("Session lost · {ago}"),
            ConnWord::NotAnswering { tried: Some(at) } => format!("{name} isn’t answering · tried at {at}"),
            ConnWord::NotAnswering { tried: None } => format!("{name} isn’t answering"),
            ConnWord::CantConnect(why) if !why.is_empty() => format!("Can’t connect: {why}"),
            ConnWord::NotConnected { idle: Some(idle) } => format!("Not connected · idle for {idle}"),
            other => other.label().to_string(),
        }
    }

    /// The actions it offers, the first primary.
    pub fn actions(&self) -> &'static [ConnAction] {
        match self {
            ConnWord::SessionLost { .. } => &[ConnAction::Reconnect],
            ConnWord::NotAnswering { .. } | ConnWord::CantConnect(_) => &[ConnAction::Retry],
            ConnWord::PasswordRefused => &[ConnAction::EnterPassword, ConnAction::Retry],
            ConnWord::NotConnected { .. } | ConnWord::WaitingForConnect => &[ConnAction::Connect],
            ConnWord::Connected | ConnWord::Connecting | ConnWord::Reconnecting => &[],
        }
    }

    /// Its mark.
    pub fn mark(&self) -> StatusMark {
        StatusMark { word: self.clone() }
    }

    /// Its words' colour: red for Session lost, Password refused and Can’t
    /// connect; ochre for Not answering; muted while idle or connecting.
    pub fn color(&self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            ConnWord::SessionLost { .. } | ConnWord::PasswordRefused | ConnWord::CantConnect(_) => theme.danger,
            ConnWord::NotAnswering { .. } => theme.warning,
            ConnWord::Connected => theme.foreground,
            _ => theme.muted_foreground,
        }
    }
}

/// Whether a connect error says the server never answered (refused, no
/// answer, no such host) rather than refusing the sign-in.
pub fn is_not_answering(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    ["connection refused", "no answer", "no host named", "timed out", "unreachable", "can’t reach", "can't reach", "connection reset", "no route to host"]
        .iter()
        .any(|w| e.contains(w))
}

/// Whether a failed sign-in is one no password or passphrase mends (an SSH
/// key the host refused): no surface then says "Password refused" or offers
/// Enter password….
pub fn no_password_mends(error: &str) -> bool {
    matches!(jnana_db::ssh_reason(error), "Key refused" | "Too many keys tried" | "Sign-in not offered" | "Needs another step")
}

/// Whether a connect error says the server refused the sign-in (the
/// password, or the user), not that it never answered.
pub fn is_refused_sign_in(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    [
        "password authentication failed",
        "access denied for user",
        "ora-01017",
        "authentication failed",
        "invalid username/password",
        "password refused",
        // An SSH host's refusals: the password, a key, or a question only a
        // person can answer. Tried again by itself, it would send the same.
        "refused the sign-in",
        "asks for more than jnana",
        "refused the password",
        "refused the key",
        "refused every key",
        "refused the answers",
        "which jnana can’t answer",
        "password has expired",
        "passphrase for the key",
        "doesn’t take passwords",
        "doesn’t take keys",
        "maxauthtries",
    ]
    .iter()
    .any(|w| e.contains(w))
}

/// "10:08", local time.
pub fn clock(at: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(at).format("%H:%M").to_string()
}

/// "12 ms", "1.2 s".
pub fn latency_label(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.;
    if ms < 1000. { format!("{} ms", ms.round().max(1.) as u64) } else { format!("{:.1} s", ms / 1000.) }
}

/// "just now", "2 min ago", "3 h ago".
pub fn ago(d: Duration) -> String {
    if d.as_secs() < 60 { "just now".into() } else { format!("{} ago", span(d)) }
}

/// "30 min", "2 h".
fn span(d: Duration) -> String {
    let mins = d.as_secs() / 60;
    if mins < 60 { format!("{} min", mins.max(1)) } else { format!("{} h", mins / 60) }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default().trim()
}

/// A connection state's mark, in a fixed square slot so labels never move
/// when the state changes. Pair it with words (the tab's tooltip, the
/// sidebar note, the status bar text).
#[derive(IntoElement)]
pub struct StatusMark {
    word: ConnWord,
}

impl StatusMark {
    pub fn new(state: ConnState) -> Self {
        Self { word: state.word() }
    }
}

impl RenderOnce for StatusMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        // The drawn mark is 7 px on the 15 px base; the slot is a 16 px square.
        let ring = rems(0.5333).to_pixels(window.rem_size());
        // Board CS2: one mark per state, the same everywhere; the dot is the
        // library's (board "dots-adoption").
        div().size_4().flex_none().flex().items_center().justify_center().map(|slot| match &self.word {
            ConnWord::Connected => slot.child(StatusDot::new(Tone::Success)),
            ConnWord::NotConnected { .. } | ConnWord::WaitingForConnect => slot.child(StatusDot::new(Tone::Muted).ring()),
            ConnWord::Connecting | ConnWord::Reconnecting => {
                slot.child(Spinner::new().icon(RING_ARC).tone(Tone::Warning).with_size(Size::Size(ring)))
            }
            ConnWord::SessionLost { .. } => slot.child(StatusDot::new(Tone::Danger)),
            ConnWord::NotAnswering { .. } => slot.child(StatusDot::new(Tone::Warning)),
            ConnWord::PasswordRefused | ConnWord::CantConnect(_) => {
                slot.child(Icon::empty().data(CROSS).size(rems(0.6667)).text_color(theme.danger))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_state_has_its_own_words() {
        let ms = Some(Duration::from_millis(12));
        assert_eq!(ConnState::Connected.tooltip(ms), "Connected · 12 ms");
        assert_eq!(ConnState::Connected.tooltip(None), "Connected");
        assert_eq!(ConnState::Connecting.tooltip(ms), "Connecting…");
        assert_eq!(ConnState::Reconnecting.tooltip(ms), "Reconnecting…");
        assert_eq!(ConnState::Lost.tooltip(ms), "Session lost. Click to reconnect");
        assert_eq!(ConnState::Idle.tooltip(ms), "Not connected. Connects on first use");
        assert_eq!(
            ConnState::Failed("password authentication failed\nDETAIL".into()).tooltip(None),
            "Couldn’t connect: password authentication failed. Click to try again"
        );
    }

    #[test]
    fn an_ssh_hosts_refusal_is_a_refused_sign_in() {
        for said in [
            "bastion refused the key for ops.",
            "bastion accepted a key, then refused every key file for ops.",
            "bastion asks for “Verification code:”, which Jnana can’t answer yet.",
            "bastion says the password has expired.",
            "bastion refused the sign-in.",
        ] {
            assert!(is_refused_sign_in(said), "{said}");
        }
        assert!(!is_refused_sign_in("The tunnel couldn’t reach bastion."));
        // A key is no password: no surface calls it one.
        let key = "bastion refused the sign-in. Check the user and the key or password for this host.\nbastion refused every key file for ops.";
        assert_eq!(ConnState::Failed(key.into()).words(), "Can’t connect");
        assert_eq!(ConnWord::failed(key).label(), "Can’t connect");
    }

    #[test]
    fn not_answering_and_a_refused_password_read_apart() {
        let refused = ConnState::Failed("Connection refused".into());
        assert!(refused.is_not_answering());
        assert_eq!(refused.words(), "Not answering");
        assert!(refused.status_text("shop", Some(Duration::from_secs(5))).starts_with("shop isn’t answering · tried at "));
        let password = ConnState::Failed("password authentication failed for user \"jnana\"".into());
        assert!(!password.is_not_answering());
        assert_eq!(password.words(), "Password refused");
        assert!(!ConnState::Lost.is_not_answering(), "board CS: a lost session is red");
    }

    #[test]
    fn the_sidebar_notes_every_state_but_connected() {
        assert_eq!(ConnState::Connected.note(), None);
        assert_eq!(ConnState::Connecting.note(), Some("Connecting…"));
        assert_eq!(ConnState::Reconnecting.note(), Some("Reconnecting…"));
        assert_eq!(ConnState::Lost.note(), Some("Session lost"));
        assert_eq!(ConnState::Idle.note(), Some("Not connected"));
    }

    #[test]
    fn the_status_bar_says_how_long() {
        let min = |m: u64| Some(Duration::from_secs(m * 60));
        assert_eq!(ConnState::Connecting.status_text("orders", None), "Connecting to orders…");
        assert_eq!(ConnState::Reconnecting.status_text("orders", None), "Reconnecting to orders…");
        assert_eq!(ConnState::Lost.status_text("orders", min(2)), "Session lost · 2 min ago");
        assert_eq!(ConnState::Lost.status_text("orders", Some(Duration::from_secs(5))), "Session lost · just now");
        assert_eq!(ConnState::Idle.status_text("orders", min(30)), "Not connected · idle for 30 min");
        assert_eq!(ConnState::Idle.status_text("orders", Some(Duration::from_secs(3))), "Not connected");
        assert_eq!(ConnState::Idle.status_text("orders", min(150)), "Not connected · idle for 2 h");
    }

    /// Board CS2: one word set and one action set per state.
    #[test]
    fn each_state_has_one_word_and_its_actions() {
        use ConnAction::*;
        let rows: Vec<(ConnWord, &str, &[ConnAction])> = vec![
            (ConnWord::Connected, "Connected", &[]),
            (ConnWord::Connecting, "Connecting…", &[]),
            (ConnWord::Reconnecting, "Reconnecting…", &[]),
            (ConnWord::SessionLost { ago: None }, "Session lost", &[Reconnect]),
            (ConnWord::NotAnswering { tried: None }, "Not answering", &[Retry]),
            (ConnWord::PasswordRefused, "Password refused", &[EnterPassword, Retry]),
            (ConnWord::CantConnect("no such database".into()), "Can’t connect", &[Retry]),
            (ConnWord::NotConnected { idle: None }, "Not connected", &[Connect]),
            (ConnWord::WaitingForConnect, "Waiting for Connect", &[Connect]),
        ];
        for (w, label, actions) in rows {
            assert_eq!((w.label(), w.actions()), (label, actions), "{w:?}");
        }
        assert_eq!(ConnWord::failed("password authentication failed for user \"postgres\""), ConnWord::PasswordRefused);
        assert_eq!(ConnWord::failed("Connection refused"), ConnWord::NotAnswering { tried: None });
        assert_eq!(ConnWord::failed("database \"x\" does not exist\nDETAIL"), ConnWord::CantConnect("database \"x\" does not exist".into()));
        assert_eq!(ConnWord::CantConnect("why".into()).line("Shop"), "Can’t connect: why");
        assert_eq!(ConnWord::SessionLost { ago: Some("1 min ago".into()) }.line("Shop"), "Session lost · 1 min ago");
        assert_eq!(ConnWord::NotAnswering { tried: Some("13:42".into()) }.line("Shop"), "Shop isn’t answering · tried at 13:42");
        assert_eq!(ConnState::Lost.actions(), &[Reconnect]);
        assert_eq!(EnterPassword.label(), "Enter password…");
    }

    #[test]
    fn latency_reads_in_ms() {
        assert_eq!(latency_label(Duration::from_micros(12_400)), "12 ms");
        assert_eq!(latency_label(Duration::from_micros(200)), "1 ms");
        assert_eq!(latency_label(Duration::from_millis(1240)), "1.2 s");
    }
}
