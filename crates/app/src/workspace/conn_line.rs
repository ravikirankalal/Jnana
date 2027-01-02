//! Board CS (phase 21b canvas, approved 18 Dec 2026): "One connection
//! state, told the same everywhere". What the switcher header's line 2 and
//! the status bar say about a connection and the tab in front, worked out
//! here once (pure, tested row by row) and drawn by `header_ui` and the
//! status bar. Words, marks and actions come from [`ConnWord`] only.
//!
//! Two scopes, one vocabulary: the switcher tells the connection's own
//! state; a tab (and the status bar while that tab is in front) tells its
//! own session. Where they differ, the switcher says so in place ("·
//! this terminal: Session lost"); a lost session of another tab is
//! counted ("1 session lost"), never the connection's state.

use jnana_ui::status::{ConnAction, ConnState, ConnWord};

/// Under this sidebar width, "· this terminal lost" (CS row 2).
pub(super) const SHORT_PANEL: f32 = 300.;

/// What an action acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The connection: Connect, Retry its open, Reconnect its lost sessions.
    Connection,
    /// The terminal in front: its own session.
    Terminal,
    /// The query or table tab in front: its own session.
    Tab,
}

/// The part after the connection's words, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Extra {
    /// "this terminal: Session lost", in that state's colour.
    ThisTerminal { word: ConnWord, text: String, full: String },
    /// "1 session lost", ochre; a click fronts the tab that lost it.
    Lost { count: usize, text: String },
}

/// The switcher header's line 2 (its state part).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SwitcherLine {
    /// The connection's own state: its mark and colour.
    pub word: ConnWord,
    /// Its words ("Connected", the host, "Reconnecting to localhost…").
    pub text: String,
    pub extra: Option<Extra>,
    /// The buttons, the first primary, and what each acts on.
    pub actions: Vec<(ConnAction, Target)>,
    /// The full sentence for hover and the ▾ menu.
    pub full: String,
}

/// What the window knows about one connection, for its line.
pub(super) struct Facts<'a> {
    pub state: &'a ConnState,
    /// The connection's name ("Shop") and host ("localhost").
    pub name: &'a str,
    pub host: &'a str,
    /// "localhost:5432/shop", shown when nothing else follows.
    pub target: &'a str,
    /// The terminal in front on this connection, by its own session's word.
    pub terminal: Option<ConnWord>,
    /// `terminal` is the word of a query or table tab in front instead.
    pub query_tab: bool,
    /// That tab's Reconnect failed: nothing here says "Connected".
    pub tab_failed: bool,
    /// Held sessions of the connection whose link is lost.
    pub lost: usize,
    /// A Production connection restored at launch, waiting for its Connect.
    pub waits_for_click: bool,
    /// Changed settings wait for a reconnect.
    pub apply_pending: bool,
    /// The sidebar is under [`SHORT_PANEL`].
    pub short: bool,
}

/// "1 session lost", "2 sessions lost".
fn lost_words(n: usize) -> String {
    if n == 1 { "1 session lost".to_string() } else { format!("{n} sessions lost") }
}

/// The switcher's line 2 for `f` (CS rows 1 to 10).
pub(super) fn switcher_line(f: &Facts) -> SwitcherLine {
    let conn = |a: ConnAction| (a, Target::Connection);
    let word = match f.state {
        ConnState::Idle if f.waits_for_click => ConnWord::WaitingForConnect,
        s => s.word(),
    };
    let line = |word: ConnWord, text: String, actions: Vec<(ConnAction, Target)>| SwitcherLine { full: text.clone(), word, text, extra: None, actions };
    // The server may well be down: the mark and the words say what is known.
    if f.tab_failed && *f.state == ConnState::Connected {
        return line(ConnWord::SessionLost { ago: None }, "Couldn\u{2019}t reconnect".into(), vec![(ConnAction::Reconnect, Target::Tab)]);
    }
    match f.state {
        ConnState::Connected if f.apply_pending => line(word, "Reconnect to apply".into(), vec![conn(ConnAction::Reconnect)]),
        ConnState::Connected => {
            // Row 2 and row 6: the terminal in front differs.
            if let Some(t) = f.terminal.clone().filter(|t| *t != ConnWord::Connected) {
                let (what, target) = if f.query_tab { ("tab", Target::Tab) } else { ("terminal", Target::Terminal) };
                let full = format!("this {what}: {}", t.label());
                let text = match (&t, f.short) {
                    (ConnWord::SessionLost { .. }, true) => format!("this {what} lost"),
                    _ => full.clone(),
                };
                let actions = t.actions().iter().map(|a| (*a, target)).collect();
                return SwitcherLine { full: format!("Connected · {full}"), word, text: "Connected".into(), extra: Some(Extra::ThisTerminal { word: t, text, full }), actions };
            }
            // Row 3: another tab's session lost, counted.
            if f.lost > 0 {
                let text = lost_words(f.lost);
                return SwitcherLine { full: format!("Connected · {text}"), word, text: "Connected".into(), extra: Some(Extra::Lost { count: f.lost, text }), actions: vec![conn(ConnAction::Reconnect)] };
            }
            // Row 1.
            line(word, f.target.to_string(), vec![])
        }
        // Row 7: Connecting…, Reconnecting… with the host.
        ConnState::Connecting => line(word, format!("Connecting to {}…", f.host), vec![]),
        ConnState::Reconnecting => line(word, format!("Reconnecting to {}…", f.host), vec![]),
        // Rows 6, 10: Not answering, Password refused, Can't connect.
        // QA Run 12 item 7: with a terminal in front that isn't connected
        // either, its button runs the terminal's own action (its Retry
        // connects the connection first, then opens the terminal again),
        // never the connection's alone, which left the terminal failed.
        _ => {
            let text = word.line(f.name);
            // Every session lost: the connection's Reconnect brings them all
            // back, the terminal's included.
            let target = if *f.state != ConnState::Lost && !f.query_tab && f.terminal.as_ref().is_some_and(|t| *t != ConnWord::Connected) { Target::Terminal } else { Target::Connection };
            let actions = word.actions().iter().map(|a| (*a, target)).collect();
            line(word, text, actions)
        }
    }
}

/// The status bar's state part, for the tab in front (CS rows 2, 3, 9, 10):
/// "Terminal 1: Session lost · 1 min ago" with its actions, or the
/// connection's when it isn't connected. `None`: the session segments tell
/// it (connected).
pub(super) fn status_line(state: &ConnState, since: Option<std::time::Duration>, name: &str, terminal: Option<(&str, ConnWord)>) -> Option<(ConnWord, String, Vec<(ConnAction, Target)>)> {
    if let Some((title, t)) = terminal.filter(|(_, t)| *t != ConnWord::Connected) {
        let text = format!("{title}: {}", t.line(name));
        let actions = t.actions().iter().map(|a| (*a, Target::Terminal)).collect();
        return Some((t, text, actions));
    }
    if *state == ConnState::Connected {
        return None;
    }
    let word = state.word_since(since);
    let text = match &word {
        ConnWord::PasswordRefused => format!("Password refused on {name}"),
        w => w.line(name),
    };
    let actions = word.actions().iter().map(|a| (*a, Target::Connection)).collect();
    Some((word, text, actions))
}

/// Run 12e (board CS): once an open was tried and stopped (the user's Esc),
/// "Not connected" offers Retry, as the terminal's prompt does; Connect is
/// for a connection never tried. A failed open already offers Retry.
pub(super) fn after_a_stop(actions: Vec<(ConnAction, Target)>, stopped: bool) -> Vec<(ConnAction, Target)> {
    if !stopped {
        return actions;
    }
    actions.into_iter().map(|(a, t)| (if a == ConnAction::Connect { ConnAction::Retry } else { a }, t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConnAction::*;
    use Target::*;

    #[test]
    fn a_stopped_open_offers_retry_not_connect() {
        let s = ConnState::Idle;
        let (_, _, actions) = status_line(&s, None, "Shop", None).unwrap();
        assert_eq!(after_a_stop(actions.clone(), false), vec![(Connect, Connection)], "never tried: Connect");
        assert_eq!(after_a_stop(actions, true), vec![(Retry, Connection)], "tried and stopped: Retry");
        let l = switcher_line(&Facts { terminal: Some(ConnWord::NotConnected { idle: None }), ..facts(&s) });
        assert_eq!(after_a_stop(l.actions, true), vec![(Retry, Terminal)]);
    }

    fn facts(state: &ConnState) -> Facts<'_> {
        Facts { state, name: "Shop", host: "localhost", target: "localhost:5432/shop", terminal: None, query_tab: false, tab_failed: false, lost: 0, waits_for_click: false, apply_pending: false, short: false }
    }

    /// CS row 1: all connected: the host, no action.
    #[test]
    fn row_1_connected_shows_the_host() {
        let s = ConnState::Connected;
        let l = switcher_line(&facts(&s));
        assert_eq!((l.word, l.text.as_str(), l.extra, l.actions), (ConnWord::Connected, "localhost:5432/shop", None, vec![]));
        assert_eq!(status_line(&s, None, "Shop", Some(("Terminal 1", ConnWord::Connected))), None, "the session segments say it");
    }

    /// CS row 2: this terminal's session lost, the connection fine.
    #[test]
    fn row_2_this_terminal_lost() {
        let s = ConnState::Connected;
        let f = Facts { terminal: Some(ConnWord::SessionLost { ago: None }), ..facts(&s) };
        let l = switcher_line(&f);
        assert_eq!((l.word.clone(), l.text.as_str()), (ConnWord::Connected, "Connected"), "the connection is connected");
        assert_eq!(l.full, "Connected · this terminal: Session lost");
        assert!(matches!(&l.extra, Some(Extra::ThisTerminal { text, .. }) if text == "this terminal: Session lost"));
        assert_eq!(l.actions, vec![(Reconnect, Terminal)]);
        // Under 300 px.
        let l = switcher_line(&Facts { short: true, ..f });
        assert!(matches!(&l.extra, Some(Extra::ThisTerminal { text, full, .. }) if text == "this terminal lost" && full == "this terminal: Session lost"));
        // The status bar follows the front terminal.
        let (w, text, actions) = status_line(&s, None, "Shop", Some(("Terminal 1", ConnWord::SessionLost { ago: Some("1 min ago".into()) }))).unwrap();
        assert_eq!((w.label(), text.as_str(), actions), ("Session lost", "Terminal 1: Session lost · 1 min ago", vec![(Reconnect, Terminal)]));
    }

    /// CS row 3: another tab's session lost: counted, Reconnect.
    #[test]
    fn row_3_another_session_lost_is_counted() {
        let s = ConnState::Connected;
        let l = switcher_line(&Facts { lost: 1, ..facts(&s) });
        assert_eq!((l.word, l.text.as_str(), l.full.as_str()), (ConnWord::Connected, "Connected", "Connected · 1 session lost"));
        assert_eq!(l.extra, Some(Extra::Lost { count: 1, text: "1 session lost".into() }));
        assert_eq!(l.actions, vec![(Reconnect, Connection)]);
        assert_eq!(switcher_line(&Facts { lost: 2, ..facts(&s) }).full, "Connected · 2 sessions lost");
        // The front terminal is fine: the status bar tells its session.
        assert_eq!(status_line(&s, None, "Shop", Some(("Terminal 1", ConnWord::Connected))), None);
    }

    /// CS row 6: this terminal's own open not answering.
    #[test]
    fn row_6_this_terminal_not_answering() {
        let s = ConnState::Connected;
        let t = ConnWord::NotAnswering { tried: Some("13:42".into()) };
        let l = switcher_line(&Facts { terminal: Some(t.clone()), ..facts(&s) });
        assert_eq!(l.full, "Connected · this terminal: Not answering");
        assert_eq!(l.actions, vec![(Retry, Terminal)]);
        let (_, text, actions) = status_line(&s, None, "Shop", Some(("Terminal 1", t))).unwrap();
        assert_eq!((text.as_str(), actions), ("Terminal 1: Shop isn’t answering · tried at 13:42", vec![(Retry, Terminal)]));
        // A failed open of its own: Can't connect, Retry.
        let l = switcher_line(&Facts { terminal: Some(ConnWord::CantConnect("why".into())), ..facts(&s) });
        assert_eq!((l.full.as_str(), l.actions), ("Connected · this terminal: Can’t connect", vec![(Retry, Terminal)]));
        // Still connecting: said, no action.
        let l = switcher_line(&Facts { terminal: Some(ConnWord::Connecting), ..facts(&s) });
        assert_eq!((l.full.as_str(), l.actions), ("Connected · this terminal: Connecting…", vec![]));
    }

    /// CS row 7: reconnecting, the same words.
    #[test]
    fn row_7_reconnecting() {
        let s = ConnState::Reconnecting;
        let l = switcher_line(&facts(&s));
        assert_eq!((l.word, l.text.as_str(), l.actions), (ConnWord::Reconnecting, "Reconnecting to localhost…", vec![]));
        let (_, text, _) = status_line(&s, None, "Shop", None).unwrap();
        assert_eq!(text, "Reconnecting to Shop…");
        let s = ConnState::Connecting;
        assert_eq!(switcher_line(&facts(&s)).text, "Connecting to localhost…");
    }

    /// CS row 9: idle: Not connected, Connect in the switcher and the
    /// status bar; Waiting for Connect for a restored Production.
    #[test]
    fn row_9_idle_offers_connect() {
        let s = ConnState::Idle;
        let l = switcher_line(&facts(&s));
        assert_eq!((l.text.as_str(), l.actions), ("Not connected", vec![(Connect, Connection)]));
        let (_, text, actions) = status_line(&s, Some(std::time::Duration::from_secs(1800)), "Shop", None).unwrap();
        assert_eq!((text.as_str(), actions), ("Not connected · idle for 30 min", vec![(Connect, Connection)]));
        let l = switcher_line(&Facts { waits_for_click: true, ..facts(&s) });
        assert_eq!((l.word, l.text.as_str(), l.actions), (ConnWord::WaitingForConnect, "Waiting for Connect", vec![(Connect, Connection)]));
    }

    /// CS row 10: Password refused, Enter password… and Retry everywhere.
    #[test]
    fn row_10_password_refused() {
        let s = ConnState::Failed("password authentication failed for user \"postgres\"".into());
        let l = switcher_line(&facts(&s));
        assert_eq!((l.word, l.text.as_str(), l.actions), (ConnWord::PasswordRefused, "Password refused", vec![(EnterPassword, Connection), (Retry, Connection)]));
        let (_, text, actions) = status_line(&s, None, "Shop", None).unwrap();
        assert_eq!((text.as_str(), actions), ("Password refused on Shop", vec![(EnterPassword, Connection), (Retry, Connection)]));
        // Other failures: Can't connect: why, Retry; not answering, Retry.
        let s = ConnState::Failed("database \"x\" does not exist".into());
        let l = switcher_line(&facts(&s));
        assert_eq!((l.text.as_str(), l.actions), ("Can’t connect: database \"x\" does not exist", vec![(Retry, Connection)]));
        let s = ConnState::Failed("Connection refused".into());
        let l = switcher_line(&facts(&s));
        assert_eq!((l.text.as_str(), l.actions), ("Shop isn’t answering", vec![(Retry, Connection)]));
    }

    /// QA Run 12 item 7: the connection down with a terminal in front that
    /// isn't connected either: the button is the terminal's (its Retry
    /// connects the connection, then opens the terminal again).
    #[test]
    fn a_failed_connection_with_its_terminal_in_front_retries_the_terminal() {
        let s = ConnState::Failed("Connection refused".into());
        let f = Facts { terminal: Some(ConnWord::NotAnswering { tried: None }), ..facts(&s) };
        let l = switcher_line(&f);
        assert_eq!((l.text.as_str(), l.actions), ("Shop isn’t answering", vec![(Retry, Terminal)]));
        // A query tab in front: the connection's own.
        assert_eq!(switcher_line(&facts(&s)).actions, vec![(Retry, Connection)]);
    }

    /// Every session lost: the connection is lost (red), Reconnect.
    #[test]
    fn every_session_lost_is_the_connection_s_state() {
        let s = ConnState::Lost;
        let l = switcher_line(&facts(&s));
        assert_eq!((l.word, l.text.as_str(), l.actions), (ConnWord::SessionLost { ago: None }, "Session lost", vec![(Reconnect, Connection)]));
        let l = switcher_line(&Facts { terminal: Some(ConnWord::SessionLost { ago: None }), ..facts(&s) });
        assert_eq!(l.actions, vec![(Reconnect, Connection)], "the connection's Reconnect brings the terminal's back too");
    }

    /// Changed settings: "Reconnect to apply".
    #[test]
    fn changed_settings_ask_to_reconnect() {
        let s = ConnState::Connected;
        let l = switcher_line(&Facts { apply_pending: true, ..facts(&s) });
        assert_eq!((l.text.as_str(), l.actions), ("Reconnect to apply", vec![(Reconnect, Connection)]));
    }
}
