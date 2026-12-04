//! Which connections and tabs were open, kept across restarts so the window
//! comes back as it was left (board "Restore" of the phase 3 canvas).
//!
//! Only connections that were open come back, and lazily: none connects by
//! itself at launch, the one in front connects when used, and a Production
//! connection always waits for a click. Script tabs come back with their
//! files, table tabs with their table; a tab that was never saved has no
//! file and is not kept (in the default mode every edited tab has one).
//!
//! Kept in `session.txt` beside the preferences, one record per line:
//!
//! ```text
//! front <connection id>
//! connection <id>
//! file <connection id> <path>
//! table <connection id> <schema>\t<name>
//! terminal <connection id> <terminal id>
//! history <connection id> <query key, hex>\t<statement, escaped>
//! ```
//!
//! A history tab's statement is kept on one line: `\`, newlines and tabs
//! are written `\\`, `\n`, `\r` and `\t`.

use std::path::{Path, PathBuf};

use gpui_kit::App;
use jnana_db::QueryKey;
use jnana_ui::AppPrefs;
use uuid::Uuid;

pub const SESSION_FILE: &str = "session.txt";

/// One restorable query tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedTab {
    File(PathBuf),
    Table { schema: String, name: String },
    /// A terminal tab, by its id (which names its saved blocks).
    Terminal(Uuid),
    /// A history tab (phase 7): its query, and the statement it shows while
    /// History has no run of it.
    History { key: QueryKey, sql: String },
}

/// `sql` on one line (see the module notes).
fn escape(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    for c in sql.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// Reads [`escape`]'s output back; an unknown escape keeps its character.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// An open connection and its tabs, in tab order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedConnection {
    pub id: Uuid,
    pub tabs: Vec<SavedTab>,
}

/// The window's open connections, in tab order, and the one in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedSession {
    pub connections: Vec<SavedConnection>,
    pub front: Option<Uuid>,
}

impl SavedSession {
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(front) = self.front {
            out.push_str(&format!("front {front}\n"));
        }
        for c in &self.connections {
            out.push_str(&format!("connection {}\n", c.id));
            for tab in &c.tabs {
                match tab {
                    SavedTab::File(path) => out.push_str(&format!("file {} {}\n", c.id, path.display())),
                    SavedTab::Table { schema, name } => out.push_str(&format!("table {} {schema}\t{name}\n", c.id)),
                    SavedTab::Terminal(id) => out.push_str(&format!("terminal {} {id}\n", c.id)),
                    SavedTab::History { key, sql } => {
                        out.push_str(&format!("history {} {}\t{}\n", c.id, key.to_hex(), escape(sql)))
                    }
                }
            }
        }
        out
    }

    /// Reads [`Self::to_text`]; lines it does not understand are skipped.
    pub fn parse(text: &str) -> Self {
        let mut session = SavedSession::default();
        for line in text.lines() {
            let Some((kind, rest)) = line.split_once(' ') else { continue };
            match kind {
                "front" => session.front = rest.trim().parse().ok(),
                "connection" => {
                    if let Ok(id) = rest.trim().parse() {
                        session.connections.push(SavedConnection { id, tabs: Vec::new() });
                    }
                }
                "file" | "table" | "terminal" | "history" => {
                    let Some((id, value)) = rest.split_once(' ') else { continue };
                    let Ok(id) = id.parse::<Uuid>() else { continue };
                    let Some(conn) = session.connections.iter_mut().find(|c| c.id == id) else { continue };
                    let tab = if kind == "file" {
                        SavedTab::File(PathBuf::from(value))
                    } else if kind == "terminal" {
                        let Ok(terminal) = value.trim().parse::<Uuid>() else { continue };
                        SavedTab::Terminal(terminal)
                    } else if kind == "history" {
                        let (key, sql) = value.split_once('\t').unwrap_or((value, ""));
                        let Some(key) = QueryKey::from_hex(key.trim()) else { continue };
                        SavedTab::History { key, sql: unescape(sql) }
                    } else {
                        let Some((schema, name)) = value.split_once('\t') else { continue };
                        SavedTab::Table { schema: schema.into(), name: name.into() }
                    };
                    conn.tabs.push(tab);
                }
                _ => {}
            }
        }
        session
    }
}

/// Where the session is kept; `None` (nothing kept) with
/// `JNANA_NO_SESSION` set, as in the headless tests, whose windows share
/// one settings folder.
fn path(cx: &App) -> Option<PathBuf> {
    if std::env::var_os("JNANA_NO_SESSION").is_some() {
        return None;
    }
    AppPrefs::global(cx).store().map(|s| s.dir().join(SESSION_FILE))
}

/// The session the window last saved; `None` when it never saved one.
pub fn load(cx: &App) -> Option<SavedSession> {
    let text = std::fs::read_to_string(path(cx)?).ok()?;
    Some(SavedSession::parse(&text))
}

/// Saves `session`; written through a temporary file so a crash never
/// leaves half a file.
pub fn save(session: &SavedSession, cx: &App) {
    let Some(path) = path(cx) else { return };
    if let Err(e) = write(&path, &session.to_text()) {
        log::warn!("couldn't save the open connections: {e:#}");
    }
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_reads_back_as_written() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let session = SavedSession {
            front: Some(b),
            connections: vec![
                SavedConnection {
                    id: a,
                    tabs: vec![
                        SavedTab::File("/home/me/Jnana/nfs prod/Query 1.sql".into()),
                        SavedTab::Table { schema: "public".into(), name: "orders".into() },
                        SavedTab::Terminal(Uuid::new_v4()),
                        SavedTab::History {
                            key: QueryKey::of(a, jnana_db::Engine::Postgres, "select 1"),
                            sql: "select status,\n\tcount(*) -- a \\ b\r\n  from orders".into(),
                        },
                    ],
                },
                SavedConnection { id: b, tabs: vec![] },
            ],
        };
        assert_eq!(SavedSession::parse(&session.to_text()), session);
    }

    #[test]
    fn unknown_lines_are_skipped() {
        let id = Uuid::new_v4();
        let text = format!("hello\nconnection {id}\nfile nope x\ntable {id} broken\nfuture {id} x\n");
        let session = SavedSession::parse(&text);
        assert_eq!(session.connections, vec![SavedConnection { id, tabs: vec![] }]);
        assert_eq!(session.front, None);
    }

    #[test]
    fn a_history_line_with_a_bad_key_is_skipped() {
        let id = Uuid::new_v4();
        let text = format!("connection {id}\nhistory {id} nothex\tselect 1\n");
        assert_eq!(SavedSession::parse(&text).connections[0].tabs, vec![]);
        assert_eq!(unescape(&escape("a\\nb")), "a\\nb", "a literal backslash-n stays two characters");
    }
}
