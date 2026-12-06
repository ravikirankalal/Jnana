//! The Database page when the active connection couldn't connect (phase
//! 11f amendment "Not answering", board `ConnRefusedClean`): a stopped
//! server is a normal state, so the panel says "Not answering" in ochre,
//! the plain cause, what the system said with the times it was tried, and
//! Try again with Edit connection…. Red only for a refused password.
//! Plain data here; `lib.rs` draws it.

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

impl Trouble {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Trouble::NotAnswering => "Not answering",
            Trouble::PasswordRefused => "Password refused",
            Trouble::Other => "Couldn’t connect",
        }
    }
}

/// Reads a connect error.
pub(crate) fn trouble_of(error: &str) -> Trouble {
    let e = error.to_lowercase();
    let auth = e.contains("ora-01017")
        || e.contains("access denied for user")
        || (e.contains("password") && (e.contains("fail") || e.contains("invalid") || e.contains("denied") || e.contains("refused")))
        || e.contains("authentication failed");
    if auth {
        return Trouble::PasswordRefused;
    }
    let down = [
        "connection refused",
        "os error 111",
        "os error 61",
        "os error 10061",
        "timed out",
        "no answer",
        "no route to host",
        "network is unreachable",
        "host is unreachable",
        "could not connect",
        "can't connect",
        "can’t reach",
        "ora-12541",
        "ora-12170",
        "no listener",
    ];
    if down.iter().any(|d| e.contains(d)) { Trouble::NotAnswering } else { Trouble::Other }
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

/// "Connection refused, tried 10:07 and 10:08"; the times as "HH:MM",
/// oldest first (the last two).
pub(crate) fn tried_line(detail: &str, times: &[String]) -> String {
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
        Trouble::PasswordRefused => Some("Edit connection… to enter the password again."),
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
        assert_eq!(Trouble::NotAnswering.title(), "Not answering");
    }

    #[test]
    fn a_refused_password_is_its_own_trouble() {
        assert_eq!(trouble_of("ORA-01017: invalid username/password; logon denied"), Trouble::PasswordRefused);
        assert_eq!(trouble_of("password authentication failed for user \"shop\""), Trouble::PasswordRefused);
        assert_eq!(trouble_of("Access denied for user 'jnana'@'localhost' (using password: YES)"), Trouble::PasswordRefused);
        assert_eq!(trouble_of("server requires SSL"), Trouble::Other);
        assert_eq!(cause(Trouble::PasswordRefused, Engine::Postgres, None, "shop"), "The server answered and refused the password for shop.");
    }
}
