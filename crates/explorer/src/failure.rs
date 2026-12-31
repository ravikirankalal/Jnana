//! The Database page when the active connection couldn't connect (phase
//! 11f amendment "Not answering", board `ConnRefusedClean`): a stopped
//! server is a normal state, so the panel says "Not answering" in ochre,
//! the plain cause, what the system said with the times it was tried, and
//! Try again with Edit connection…. Red only for a refused password.
//! Plain data here; `lib.rs` draws it, the title and its colour from
//! `jnana_ui::status::ConnState` (as the tab and the status bar).

/// What went wrong, as the panel names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// Nothing answers on the host and port (refused, timed out, no route).
    NotAnswering,
    /// The server answered and refused the user or password.
    PasswordRefused,
    /// Anything else (TLS, an SSH failure, a server error).
    Other,
}

/// Reads a connect error: not answering as the status bar and the tab
/// read it (`jnana_ui::status::is_not_answering`), else a refused sign-in.
pub(crate) fn trouble_of(error: &str) -> Trouble {
    if jnana_ui::status::is_not_answering(error) || error.to_lowercase().contains("nothing answers") {
        return Trouble::NotAnswering;
    }
    // A tunnel's hint speaks of "the key or password" whichever was refused.
    if jnana_ui::status::no_password_mends(error) {
        return Trouble::Other;
    }
    let e = error.to_lowercase();
    let auth = e.contains("ora-01017")
        || e.contains("access denied for user")
        || (e.contains("password") && (e.contains("fail") || e.contains("invalid") || e.contains("denied") || e.contains("refused")))
        || e.contains("authentication failed")
        || e.contains("rejected for user")
        || e.contains("check the password");
    if auth { Trouble::PasswordRefused } else { Trouble::Other }
}

/// The error's first line without the OS error number: "Connection
/// refused (os error 111)" reads "Connection refused".
pub(crate) fn plain(error: &str) -> String {
    let line = error.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let line = match line.find(" (os error") {
        Some(at) => &line[..at],
        None => line,
    };
    // "error connecting to server: Connection refused" → the last clause.
    let lower = line.to_lowercase();
    if lower.contains("connection refused") {
        return "Connection refused".into();
    }
    line.trim_end_matches('.').to_string()
}

/// What the system said, short, for "Connection refused, tried 10:40": the
/// connect error's kind, never its whole message (the cause says that).
/// "Nothing answers on localhost:1521. Is the server running? …" reads
/// "Connection refused"; a timeout "No answer"; an unknown host keeps its
/// sentence.
pub(crate) fn short_detail(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("connection refused") || lower.contains("nothing answers") {
        return "Connection refused".into();
    }
    if lower.contains("timed out") || lower.contains("no answer") || lower.contains("can’t reach") || lower.contains("can't reach") {
        return "No answer".into();
    }
    if let Some(at) = lower.find("there is no host named") {
        let rest = &error[at..];
        let end = rest.find('.').unwrap_or(rest.len());
        return rest[..end].to_string();
    }
    plain(error)
}

/// The engine as the cause names it, and the port it usually listens on.
fn usual(engine: jnana_db::Engine) -> (&'static str, u16) {
    match engine {
        jnana_db::Engine::Postgres => ("PostgreSQL", 5432),
        jnana_db::Engine::MySql => ("MySQL", 3306),
        jnana_db::Engine::Oracle => ("Oracle", 1521),
    }
}

/// The plain cause, first in the panel.
pub(crate) fn cause(trouble: Trouble, engine: jnana_db::Engine, target: Option<(&str, u16)>, user: &str) -> String {
    match trouble {
        Trouble::NotAnswering => {
            let (name, port) = usual(engine);
            match target {
                Some((host, p)) => format!("Nothing answers on {host}:{p}. Is the server running? {name} usually listens on {port}."),
                None => format!("Nothing answers. Is the server running? {name} usually listens on {port}."),
            }
        }
        Trouble::PasswordRefused if user.is_empty() => "The server answered and refused the password.".into(),
        Trouble::PasswordRefused => format!("The server answered and refused the password for {user}."),
        Trouble::Other => "Jnana couldn’t open a session.".into(),
    }
}

/// The first sentence of an error Jnana worded itself (a tunnel's title:
/// "bastion.example.com refused the sign-in.").
pub(crate) fn first_sentence(error: &str) -> String {
    let line = error.lines().next().unwrap_or_default();
    line.split_inclusive(". ").next().unwrap_or(line).trim_end().to_string()
}

/// "Connection refused, tried 10:07 and 10:08"; the times as "HH:MM",
/// oldest first (the last two).
pub(crate) fn tried_line(detail: &str, times: &[String]) -> String {
    let detail = detail.trim().trim_end_matches('.');
    let times: Vec<&String> = times.iter().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect();
    let mut seen: Vec<&String> = Vec::new();
    for t in times {
        if !seen.contains(&t) {
            seen.push(t);
        }
    }
    match seen.as_slice() {
        [] => detail.to_string(),
        [one] => format!("{detail}, tried {one}"),
        [a, b] => format!("{detail}, tried {a} and {b}"),
        _ => unreachable!(),
    }
}

/// What to do, under the buttons.
pub(crate) fn hint(trouble: Trouble) -> Option<&'static str> {
    match trouble {
        Trouble::NotAnswering => Some("Start the server, then Try again. The schema list fills in when it answers."),
        Trouble::PasswordRefused => Some("Enter password… to try another one."),
        Trouble::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    #[test]
    fn a_stopped_server_reads_not_answering() {
        let e = "error connecting to server: Connection refused (os error 111)";
        assert_eq!(trouble_of(e), Trouble::NotAnswering);
        assert_eq!(plain(e), "Connection refused");
        assert_eq!(
            cause(Trouble::NotAnswering, Engine::Oracle, Some(("localhost", 1521)), "jnana"),
            "Nothing answers on localhost:1521. Is the server running? Oracle usually listens on 1521.",
            "board ConnRefusedClean"
        );
        assert_eq!(
            tried_line("Connection refused", &["10:07".into(), "10:08".into()]),
            "Connection refused, tried 10:07 and 10:08"
        );
        assert_eq!(tried_line("Connection refused", &["10:08".into()]), "Connection refused, tried 10:08");
        assert_eq!(tried_line("Connection refused", &["10:08".into(), "10:08".into()]), "Connection refused, tried 10:08");
        assert_eq!(tried_line("x", &["1".into(), "2".into(), "3".into()]), "x, tried 2 and 3", "the last two");
    }

    #[test]
    fn the_muted_line_is_the_short_detail_only() {
        // The connect error as the session reports it (title and hint).
        let e = "Nothing answers on localhost:1521. Is the server running? Oracle usually listens on 1521.";
        assert_eq!(trouble_of("Connection refused (os error 111)"), Trouble::NotAnswering);
        assert_eq!(short_detail(e), "Connection refused");
        assert_eq!(tried_line(&short_detail(e), &["10:40".into()]), "Connection refused, tried 10:40", "board ConnRefusedClean");
        assert_eq!(
            tried_line(&short_detail(e), &["10:39".into(), "10:40".into()]),
            "Connection refused, tried 10:39 and 10:40"
        );
        assert_eq!(short_detail("Connection refused (os error 111)"), "Connection refused");
        assert_eq!(short_detail("Can’t reach db1.shop.internal:5432. Are you on the VPN?"), "No answer");
        assert_eq!(short_detail("There is no host named db9. Check the spelling."), "There is no host named db9");
        // The reach check's detail is short already; no double period.
        assert_eq!(tried_line("No answer within 2 s.", &["10:40".into()]), "No answer within 2 s, tried 10:40");
        assert!(!tried_line(&short_detail(e), &["10:40".into()]).contains(".,"));
    }

    #[test]
    fn a_reach_detail_holding_the_whole_error_is_shortened_too() {
        // `Discovery::note_reach` after a failed connect keeps the full message.
        let reach_detail = "Nothing answers on localhost:1521. Is the server running? Oracle usually listens on 1521.";
        assert_eq!(tried_line(&short_detail(reach_detail), &["10:46".into()]), "Connection refused, tried 10:46");
        // The check's own short details stay readable.
        assert_eq!(short_detail("Connection refused"), "Connection refused");
        assert_eq!(short_detail("No answer within 2 s"), "No answer");
    }

    #[test]
    fn a_refused_password_is_its_own_trouble() {
        assert_eq!(trouble_of("ORA-01017: invalid username/password; logon denied"), Trouble::PasswordRefused);
        assert_eq!(trouble_of("password authentication failed for user \"shop\""), Trouble::PasswordRefused);
        assert_eq!(trouble_of("Access denied for user 'jnana'@'localhost' (using password: YES)"), Trouble::PasswordRefused);
        assert_eq!(trouble_of("server requires SSL"), Trouble::Other);
        // How the session words it now (QA 11e).
        assert_eq!(
            trouble_of("Rejected for user postgres. Check the password. If it’s right, the server may not let postgres sign in from this computer."),
            Trouble::PasswordRefused
        );
        assert_eq!(cause(Trouble::PasswordRefused, Engine::Postgres, None, "shop"), "The server answered and refused the password for shop.");
    }
}
