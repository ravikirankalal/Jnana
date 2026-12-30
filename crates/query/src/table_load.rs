//! What a table tab shows in place of its grid when its table query didn't
//! load (phase 22, boards TT12 and TT13): what failed and when, the server's
//! error verbatim, Retry and Copy error. A table tab has no Messages tab, so
//! every trouble its run reports is said here, truthfully: a cancelled load
//! is "Cancelled", never an empty grid; a refused run says its reason.

use jnana_db::SessionEnd;

use crate::messages::{Message, Problem, Tone};

/// Which trouble the load ran into; Retry does what fits it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadProblemKind {
    /// The server's error (Retry runs the table query again).
    Failed,
    /// No connection to load it on (Retry connects and loads).
    CouldntConnect,
    /// The session dropped (Retry reconnects and loads again: a read, so safe).
    Lost,
    /// The gate refused it before it was sent; its reason verbatim.
    Refused,
    /// The user cancelled it.
    Cancelled,
    /// The user's cancel failed.
    CouldntCancel,
}

/// The block in place of the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadProblem {
    pub kind: LoadProblemKind,
    /// "Couldn’t load cart_lines", "Couldn’t connect", "The connection was lost".
    pub title: String,
    /// "SELECT failed after 4 ms · 14:21:07": what happened and when.
    pub line: String,
    /// The server's (or the gate's) words, verbatim, for the block and Copy error.
    pub error: Option<String>,
}

impl LoadProblem {
    /// What Copy error puts on the clipboard: the title, the line, the error.
    pub fn copy_text(&self) -> String {
        let mut text = format!("{}\n{}", self.title, self.line);
        if let Some(error) = &self.error {
            text.push('\n');
            text.push_str(error);
        }
        text
    }
}

/// The trouble a table query's last run reported (its messages, which every
/// run starts afresh), or `None` when it loaded (or reported nothing wrong).
/// `table` is the table's own name, as the tab shows it.
pub fn load_problem(table: &str, messages: &[Message]) -> Option<LoadProblem> {
    let loaded = messages.iter().any(|m| m.tone == Tone::Success && m.problem.is_none());
    let cancelled = messages.iter().any(|m| m.problem == Some(Problem::CancelRequested));
    let at = |m: &Message| m.at.format("%H:%M:%S").to_string();
    let body = |m: &Message| m.body.clone().or_else(|| m.detail.as_ref().map(|d| format!("{}\n{}", d.title, d.body)));
    let first = messages
        .iter()
        .find(|m| matches!(m.problem, Some(Problem::Failed | Problem::Connect | Problem::Lost | Problem::Refused)));
    if let Some(m) = first {
        let problem = match m.problem {
            Some(Problem::Failed) if cancelled => LoadProblem {
                kind: LoadProblemKind::Cancelled,
                title: "Cancelled".into(),
                line: format!("You cancelled loading {table} · {}", at(m)),
                error: body(m),
            },
            Some(Problem::Failed) => LoadProblem {
                kind: LoadProblemKind::Failed,
                title: format!("Couldn’t load {table}"),
                line: format!("{} · {}", m.title, at(m)),
                error: body(m),
            },
            Some(Problem::Connect) => LoadProblem {
                kind: LoadProblemKind::CouldntConnect,
                title: "Couldn’t connect".into(),
                line: format!("{} · {}", m.title, at(m)),
                error: m.body.clone(),
            },
            Some(Problem::Lost) => LoadProblem {
                kind: LoadProblemKind::Lost,
                // The entry starts with what cut it, as the session told it
                // ([`crate::messages::for_unknown`]).
                title: {
                    let told = m.detail.as_ref().map_or("", |d| d.title.as_str());
                    [SessionEnd::Stop, SessionEnd::AgentStop(String::new()), SessionEnd::JnanaStop, SessionEnd::TimeLimit].iter().map(SessionEnd::cut).find(|cut| told.starts_with(cut)).unwrap_or("The connection was lost").into()
                },
                line: format!("{table} didn’t load · {}", at(m)),
                error: body(m).or_else(|| Some(m.title.clone())),
            },
            _ => LoadProblem {
                kind: LoadProblemKind::Refused,
                title: format!("{table} wasn’t loaded"),
                line: format!("{} · {}", m.note.clone().unwrap_or_else(|| crate::messages::NOTHING_SENT.into()), at(m)),
                // The gate's reason, verbatim.
                error: Some(m.title.clone()),
            },
        };
        return Some(problem);
    }
    if loaded {
        return None;
    }
    if let Some(m) = messages.iter().find(|m| m.problem == Some(Problem::CancelFailed)) {
        return Some(LoadProblem {
            kind: LoadProblemKind::CouldntCancel,
            title: "Couldn’t cancel".into(),
            line: format!("Loading {table} · {}", at(m)),
            error: m.body.clone(),
        });
    }
    messages.iter().find(|m| m.problem == Some(Problem::CancelRequested)).map(|m| LoadProblem {
        kind: LoadProblemKind::Cancelled,
        title: "Cancelled".into(),
        line: format!("You cancelled loading {table} · {}", at(m)),
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(tone: Tone, title: &str, body: Option<&str>, problem: Option<Problem>) -> Message {
        let m = Message::new(tone, title, body.map(str::to_string));
        match problem {
            Some(p) => m.with_problem(p),
            None => m,
        }
    }

    #[test]
    fn a_loaded_table_has_no_problem() {
        let msgs = [m(Tone::Success, "SELECT returned 100 rows in 3.1 ms", None, None)];
        assert_eq!(load_problem("cart_lines", &msgs), None);
        assert_eq!(load_problem("cart_lines", &[]), None);
    }

    #[test]
    fn a_server_error_is_shown_verbatim_with_what_failed() {
        let msgs = [m(
            Tone::Error,
            "SELECT failed after 4 ms",
            Some("ERROR: permission denied for table cart_lines"),
            Some(Problem::Failed),
        )];
        let p = load_problem("cart_lines", &msgs).unwrap();
        assert_eq!(p.kind, LoadProblemKind::Failed);
        assert_eq!(p.title, "Couldn’t load cart_lines");
        assert!(p.line.starts_with("SELECT failed after 4 ms · "));
        assert_eq!(p.error.as_deref(), Some("ERROR: permission denied for table cart_lines"));
        assert!(p.copy_text().contains("permission denied"));
    }

    #[test]
    fn a_cancelled_load_says_cancelled_not_failed() {
        let msgs = [
            m(Tone::Info, "Cancel requested", None, Some(Problem::CancelRequested)),
            m(Tone::Error, "SELECT failed after 2 s", Some("ERROR: canceling statement due to user request"), Some(Problem::Failed)),
        ];
        let p = load_problem("cart_lines", &msgs).unwrap();
        assert_eq!(p.kind, LoadProblemKind::Cancelled);
        assert_eq!(p.title, "Cancelled");
        assert!(p.error.unwrap().contains("canceling statement"));
        // Cancel asked, but the rows came anyway: it loaded.
        let msgs = [
            m(Tone::Info, "Cancel requested", None, Some(Problem::CancelRequested)),
            m(Tone::Success, "SELECT returned 100 rows in 3.1 ms", None, None),
        ];
        assert_eq!(load_problem("cart_lines", &msgs), None);
    }

    #[test]
    fn connection_troubles_have_their_own_titles() {
        let p = load_problem("t", &[m(Tone::Error, "Not connected", Some("Connect, then run again."), Some(Problem::Connect))]).unwrap();
        assert_eq!((p.kind, p.title.as_str()), (LoadProblemKind::CouldntConnect, "Couldn’t connect"));
        let p = load_problem("t", &[m(Tone::Error, "SELECT failed after 1 ms", Some("connection closed"), Some(Problem::Lost))]).unwrap();
        assert_eq!((p.kind, p.title.as_str()), (LoadProblemKind::Lost, "The connection was lost"));
    }

    #[test]
    fn a_refusal_gives_its_reason_verbatim() {
        let mut r = m(Tone::Error, "This connection is read only.", None, Some(Problem::Refused));
        r.note = Some(crate::messages::NOTHING_SENT.into());
        let p = load_problem("t", &[r]).unwrap();
        assert_eq!(p.kind, LoadProblemKind::Refused);
        assert_eq!(p.error.as_deref(), Some("This connection is read only."));
        assert!(p.line.starts_with(crate::messages::NOTHING_SENT));
    }

    #[test]
    fn a_failed_cancel_is_said_when_nothing_loaded() {
        let msgs = [m(Tone::Error, "Couldn’t cancel the statement", Some("timeout"), Some(Problem::CancelFailed))];
        let p = load_problem("t", &msgs).unwrap();
        assert_eq!(p.kind, LoadProblemKind::CouldntCancel);
        assert_eq!(p.error.as_deref(), Some("timeout"));
    }
}
