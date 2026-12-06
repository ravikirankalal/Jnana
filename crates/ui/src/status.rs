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
//! | Idle (not connected) | hollow dot | muted |
//! | Connecting | spinner ring | primary |
//! | Reconnecting | spinner ring | warning |
//! | Lost, or a connect that failed | ✕ | danger |

use std::time::Duration;

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable as _};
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
            ConnState::Reconnecting => "Reconnecting…",
            ConnState::Lost => "Session lost",
            ConnState::Idle => "Not connected",
            ConnState::Failed(e) if is_not_answering(e) => "Not answering",
            ConnState::Failed(e) if is_refused_sign_in(e) => "Password refused",
            ConnState::Failed(_) => "Couldn’t connect",
        }
    }

    /// The server didn't answer (phase 11f): a failed connect that never
    /// reached it, or a session the server dropped. Ochre, not red; red is
    /// for a refused sign-in.
    pub fn is_not_answering(&self) -> bool {
        match self {
            ConnState::Lost => true,
            ConnState::Failed(e) => is_not_answering(e),
            _ => false,
        }
    }

    /// Whether the state offers Reconnect (lost, or a failed connect).
    pub fn is_down(&self) -> bool {
        matches!(self, ConnState::Lost | ConnState::Failed(_))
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
        match self {
            ConnState::Connecting => format!("Connecting to {name}…"),
            ConnState::Reconnecting => format!("Reconnecting to {name}…"),
            ConnState::Connected => "Connected".into(),
            ConnState::Lost => match since.map(ago) {
                Some(when) => format!("Session lost {when}"),
                None => "Session lost".into(),
            },
            ConnState::Idle => match since.filter(|d| d.as_secs() >= 60) {
                Some(d) => format!("Not connected · idle for {}", span(d)),
                None => "Not connected".into(),
            },
            ConnState::Failed(error) if is_not_answering(error) => {
                let at = std::time::SystemTime::now() - since.unwrap_or_default();
                format!("{name} isn’t answering. Tried at {}.", clock(at))
            }
            ConnState::Failed(error) => match first_line(error) {
                "" => format!("Couldn’t connect to {name}"),
                line => format!("Couldn’t connect to {name}: {line}"),
            },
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

/// Whether a connect error says the server never answered (refused, no
/// answer, no such host) rather than refusing the sign-in.
pub fn is_not_answering(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    ["connection refused", "no answer", "no host named", "timed out", "unreachable", "can’t reach", "can't reach", "connection reset", "no route to host"]
        .iter()
        .any(|w| e.contains(w))
}

/// Whether a connect error says the server refused the sign-in (the
/// password, or the user), not that it never answered.
pub fn is_refused_sign_in(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    ["password authentication failed", "access denied for user", "ora-01017", "authentication failed", "invalid username/password", "password refused"]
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
fn ago(d: Duration) -> String {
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
    state: ConnState,
}

impl StatusMark {
    pub fn new(state: ConnState) -> Self {
        Self { state }
    }
}

impl RenderOnce for StatusMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        // The drawn mark is 7 px on the 15 px base; the slot is a 16 px square.
        let dot = rems(0.4667);
        let ring = rems(0.5333).to_pixels(window.rem_size());
        div().size_4().flex_none().flex().items_center().justify_center().map(|slot| match &self.state {
            ConnState::Connected => slot.child(div().size(dot).rounded_full().bg(theme.success)),
            // 1.5px: the hollow dot's stroke is a hairline, as drawn.
            ConnState::Idle => slot.child(
                div().size(dot).rounded_full().border(gpui_kit::px(1.5)).border_color(theme.muted_foreground),
            ),
            ConnState::Connecting | ConnState::Reconnecting => {
                let color = if self.state == ConnState::Reconnecting { theme.warning } else { theme.primary };
                slot.child(
                    Spinner::new().icon(Icon::empty().data(RING_ARC)).color(color).with_size(Size::Size(ring)),
                )
            }
            // Not answering: an ochre dot (phase 11f); a refused sign-in
            // keeps the red cross.
            s if s.is_not_answering() => slot.child(div().size(dot).rounded_full().bg(theme.warning)),
            ConnState::Lost | ConnState::Failed(_) => {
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
    fn not_answering_and_a_refused_password_read_apart() {
        let refused = ConnState::Failed("Connection refused".into());
        assert!(refused.is_not_answering());
        assert_eq!(refused.words(), "Not answering");
        assert!(refused.status_text("shop", Some(Duration::from_secs(5))).starts_with("shop isn’t answering. Tried at "));
        let password = ConnState::Failed("password authentication failed for user \"jnana\"".into());
        assert!(!password.is_not_answering());
        assert_eq!(password.words(), "Password refused");
        assert!(ConnState::Lost.is_not_answering(), "a dropped session is ochre too");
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
        assert_eq!(ConnState::Lost.status_text("orders", min(2)), "Session lost 2 min ago");
        assert_eq!(ConnState::Lost.status_text("orders", Some(Duration::from_secs(5))), "Session lost just now");
        assert_eq!(ConnState::Idle.status_text("orders", min(30)), "Not connected · idle for 30 min");
        assert_eq!(ConnState::Idle.status_text("orders", Some(Duration::from_secs(3))), "Not connected");
        assert_eq!(ConnState::Idle.status_text("orders", min(150)), "Not connected · idle for 2 h");
    }

    #[test]
    fn latency_reads_in_ms() {
        assert_eq!(latency_label(Duration::from_micros(12_400)), "12 ms");
        assert_eq!(latency_label(Duration::from_micros(200)), "1 ms");
        assert_eq!(latency_label(Duration::from_millis(1240)), "1.2 s");
    }
}
