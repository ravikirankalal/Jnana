//! Phase 14j: agent sessions that outlive the socket. Jnana issues a session
//! (`as_` and a random token) on a client's first call, bound to the
//! client's name and program path. The hub keys an agent's terminals and
//! files by session; a session keeps them while no socket is attached, for
//! the resume grace (decision 8: 15 minutes), and in
//! `<config dir>/agents/sessions.json` across a restart. An expired
//! session's terminals stay the user's.
//!
//! This is the pure part: the records, issue, attach, detach, expiry,
//! which sessions may be resumed, and the file's form.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use super::ClientId;
use super::errors::{AgentError, Code, err};

/// Decision 8: a disconnected agent keeps its session this long.
pub const GRACE: Duration = Duration::from_secs(15 * 60);

/// One agent session.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRec {
    pub token: String,
    /// The client's name and program, as allowed clients are known.
    pub name: String,
    pub path: String,
    /// Its terminals, by terminal id (they name the saved blocks).
    pub terminals: Vec<Uuid>,
    /// Its files, by path.
    pub files: Vec<PathBuf>,
    pub last_seen: DateTime<Utc>,
    /// When its last socket left; `None` while one is attached.
    pub detached_at: Option<DateTime<Utc>>,
    /// The socket attached now (this run of Jnana only).
    pub held_by: Option<ClientId>,
}

impl SessionRec {
    /// Past the grace with no socket attached.
    pub fn expired(&self, now: DateTime<Utc>) -> bool {
        self.held_by.is_none() && self.detached_at.is_some_and(|at| now.signed_duration_since(at).to_std().is_ok_and(|d| d >= GRACE))
    }

    fn same_client(&self, name: &str, path: &str) -> bool {
        self.name == name && self.path == path
    }
}

/// A new session token: `as_` and 26 random characters.
pub fn new_token() -> String {
    format!("as_{}", &Uuid::new_v4().simple().to_string()[..26])
}

/// "16:49 IST": times in the agents' answers are India Standard Time.
pub fn ist(at: DateTime<Utc>) -> String {
    let offset = chrono::FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("IST");
    format!("{} IST", at.with_timezone(&offset).format("%H:%M"))
}

/// Every session Jnana knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sessions {
    list: Vec<SessionRec>,
}

/// The refusal of a session that can't be resumed (14d's `no_session`).
fn no_session(message: impl Into<String>) -> AgentError {
    err(Code::NoSession, message).hint("call list_tabs with resumable: true to see the sessions you may resume, or just carry on in a new one")
}

impl Sessions {
    pub fn get(&self, token: &str) -> Option<&SessionRec> {
        self.list.iter().find(|s| s.token == token)
    }

    pub fn get_mut(&mut self, token: &str) -> Option<&mut SessionRec> {
        self.list.iter_mut().find(|s| s.token == token)
    }

    pub fn all(&self) -> &[SessionRec] {
        &self.list
    }

    /// The session `client` is attached to.
    pub fn of_client(&self, client: ClientId) -> Option<&SessionRec> {
        self.list.iter().find(|s| s.held_by == Some(client))
    }

    /// A new session for `client`. Its token.
    pub fn issue(&mut self, name: &str, path: &str, client: ClientId, now: DateTime<Utc>) -> String {
        let token = new_token();
        self.list.push(SessionRec {
            token: token.clone(),
            name: name.to_string(),
            path: path.to_string(),
            terminals: Vec::new(),
            files: Vec::new(),
            last_seen: now,
            detached_at: None,
            held_by: Some(client),
        });
        token
    }

    /// Whether `token` may be taken by a client of `name` and `path`: the
    /// same client, not expired, no other socket attached.
    pub fn check(&self, token: &str, name: &str, path: &str, client: ClientId, now: DateTime<Utc>) -> Result<(), AgentError> {
        let Some(s) = self.get(token) else {
            return Err(no_session(format!("no session {token}: it expired (15 minutes after its agent left) or never was")));
        };
        if !s.same_client(name, path) {
            return Err(no_session(format!("session {token} belongs to another client (its name or program differs)")));
        }
        if s.expired(now) {
            return Err(no_session(format!("session {token} expired: its agent left more than 15 minutes ago")));
        }
        if s.held_by.is_some_and(|h| h != client) {
            return Err(no_session(format!("session {token} is held by another connected agent")));
        }
        Ok(())
    }

    /// Attaches `client` to `token` (see [`Self::check`]). Its earlier
    /// session's terminals and files move into this one, and that session
    /// goes.
    pub fn attach(&mut self, token: &str, name: &str, path: &str, client: ClientId, now: DateTime<Utc>) -> Result<(), AgentError> {
        self.check(token, name, path, client, now)?;
        let (mut terminals, mut files) = (Vec::new(), Vec::new());
        if let Some(at) = self.list.iter().position(|s| s.held_by == Some(client) && s.token != token) {
            let old = self.list.remove(at);
            terminals = old.terminals;
            files = old.files;
        }
        let s = self.get_mut(token).expect("checked");
        s.held_by = Some(client);
        s.detached_at = None;
        s.last_seen = now;
        for t in terminals {
            if !s.terminals.contains(&t) {
                s.terminals.push(t);
            }
        }
        for f in files {
            if !s.files.contains(&f) {
                s.files.push(f);
            }
        }
        Ok(())
    }

    /// `client`'s socket left: its session waits for the grace.
    pub fn detach(&mut self, client: ClientId, now: DateTime<Utc>) {
        for s in self.list.iter_mut().filter(|s| s.held_by == Some(client)) {
            s.held_by = None;
            s.detached_at = Some(now);
            s.last_seen = now;
        }
    }

    /// `client` did something: last seen now.
    pub fn seen(&mut self, client: ClientId, now: DateTime<Utc>) {
        for s in self.list.iter_mut().filter(|s| s.held_by == Some(client)) {
            s.last_seen = now;
        }
    }

    /// Takes out the sessions past the grace.
    pub fn expire(&mut self, now: DateTime<Utc>) -> Vec<SessionRec> {
        let (gone, kept) = std::mem::take(&mut self.list).into_iter().partition(|s| s.expired(now));
        self.list = kept;
        gone
    }

    /// Sessions a client of `name` and `path` may resume: the same client,
    /// no socket attached, not expired; never `except` (its own).
    pub fn resumable(&self, name: &str, path: &str, except: Option<&str>, now: DateTime<Utc>) -> Vec<&SessionRec> {
        self.list
            .iter()
            .filter(|s| s.same_client(name, path) && s.held_by.is_none() && !s.expired(now) && Some(s.token.as_str()) != except)
            .collect()
    }

    /// `sessions.json`'s form.
    pub fn to_json(&self) -> Value {
        json!({
            "sessions": self.list.iter().map(|s| json!({
                "session": s.token,
                "client": s.name,
                "path": s.path,
                "terminals": s.terminals.iter().map(Uuid::to_string).collect::<Vec<_>>(),
                "files": s.files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                "last_seen": s.last_seen.to_rfc3339(),
                "detached_at": s.detached_at.map(|d| d.to_rfc3339()),
            })).collect::<Vec<_>>(),
        })
    }

    /// Reads `sessions.json` at launch: no socket holds any of them, and
    /// one that was attached when Jnana quit waits from when it was last
    /// seen. Entries it can't read are skipped.
    pub fn from_json(v: &Value) -> Self {
        let time = |v: &Value| v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.with_timezone(&Utc));
        let list = v
            .get("sessions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| {
                        let token = s.get("session")?.as_str()?.to_string();
                        let last_seen = time(s.get("last_seen")?)?;
                        Some(SessionRec {
                            token,
                            name: s.get("client")?.as_str()?.to_string(),
                            path: s.get("path").and_then(Value::as_str).unwrap_or_default().to_string(),
                            terminals: s.get("terminals").and_then(Value::as_array).map(|t| t.iter().filter_map(|t| t.as_str()?.parse().ok()).collect()).unwrap_or_default(),
                            files: s.get("files").and_then(Value::as_array).map(|f| f.iter().filter_map(|f| f.as_str().map(PathBuf::from)).collect()).unwrap_or_default(),
                            last_seen,
                            detached_at: Some(s.get("detached_at").and_then(time).unwrap_or(last_seen)),
                            held_by: None,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self { list }
    }
}

/// `<config dir>/agents/sessions.json`.
pub fn file_path() -> Option<PathBuf> {
    jnana_db::Store::default_dir().ok().map(|d| d.join("agents").join("sessions.json"))
}

pub fn load() -> Sessions {
    file_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| Sessions::from_json(&v))
        .unwrap_or_default()
}

/// Saves through a temporary file, so a crash never leaves half a file.
pub fn save(sessions: &Sessions) {
    let Some(path) = file_path() else { return };
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&sessions.to_json()).unwrap_or_default())?;
        std::fs::rename(tmp, &path)
    };
    if let Err(e) = write() {
        log::warn!("agents: couldn't save the sessions: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = "Claude Code";
    const BIN: &str = "/usr/local/bin/claude";

    fn at(min: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-08T11:00:00Z").unwrap().with_timezone(&Utc) + chrono::Duration::minutes(min)
    }

    #[test]
    fn a_session_is_issued_and_expires_after_the_grace() {
        let mut s = Sessions::default();
        let token = s.issue(CLAUDE, BIN, 1, at(0));
        assert!(token.starts_with("as_") && token.len() == 29, "{token}");
        assert_eq!(s.of_client(1).map(|r| r.token.clone()), Some(token.clone()));
        assert!(s.expire(at(60)).is_empty(), "attached: never expires");
        s.detach(1, at(1));
        assert!(s.expire(at(15)).is_empty(), "within the grace");
        let gone = s.expire(at(16));
        assert_eq!(gone.len(), 1);
        assert!(s.get(&token).is_none());
    }

    #[test]
    fn resume_is_refused_for_another_client_an_expired_token_or_a_held_session() {
        let mut s = Sessions::default();
        let token = s.issue(CLAUDE, BIN, 1, at(0));
        // Held by client 1, still connected.
        let held = s.check(&token, CLAUDE, BIN, 2, at(1)).unwrap_err();
        assert_eq!(held.code, Code::NoSession);
        s.detach(1, at(1));
        assert_eq!(s.check(&token, "Cursor", BIN, 2, at(2)).unwrap_err().code, Code::NoSession, "another name");
        assert_eq!(s.check(&token, CLAUDE, "/tmp/claude", 2, at(2)).unwrap_err().code, Code::NoSession, "another program");
        assert_eq!(s.check("as_nope", CLAUDE, BIN, 2, at(2)).unwrap_err().code, Code::NoSession, "unknown");
        assert_eq!(s.check(&token, CLAUDE, BIN, 2, at(17)).unwrap_err().code, Code::NoSession, "expired");
        assert!(s.attach(&token, CLAUDE, BIN, 2, at(5)).is_ok(), "the same client within the grace");
        assert_eq!(s.get(&token).unwrap().held_by, Some(2));
    }

    #[test]
    fn attaching_moves_the_new_session_s_tabs_in() {
        let mut s = Sessions::default();
        let old = s.issue(CLAUDE, BIN, 1, at(0));
        let t1 = Uuid::new_v4();
        s.get_mut(&old).unwrap().terminals.push(t1);
        s.detach(1, at(1));
        // A new bridge: a new session first, then resume.
        let fresh = s.issue(CLAUDE, BIN, 2, at(2));
        let t2 = Uuid::new_v4();
        s.get_mut(&fresh).unwrap().terminals.push(t2);
        s.attach(&old, CLAUDE, BIN, 2, at(3)).unwrap();
        assert!(s.get(&fresh).is_none(), "the new one goes");
        assert_eq!(s.get(&old).unwrap().terminals, vec![t1, t2]);
    }

    #[test]
    fn the_resumable_list_excludes_held_sessions_and_other_clients() {
        let mut s = Sessions::default();
        let free = s.issue(CLAUDE, BIN, 1, at(0));
        let held = s.issue(CLAUDE, BIN, 2, at(0));
        let other = s.issue("Cursor", "/Applications/Cursor", 3, at(0));
        let mine = s.issue(CLAUDE, BIN, 4, at(0));
        s.detach(1, at(1));
        s.detach(3, at(1));
        let listed: Vec<&str> = s.resumable(CLAUDE, BIN, Some(&mine), at(2)).into_iter().map(|r| r.token.as_str()).collect();
        assert_eq!(listed, vec![free.as_str()], "not {held} (held by a connected agent), not {other}, not its own");
        assert!(s.resumable(CLAUDE, BIN, Some(&mine), at(20)).is_empty(), "not once expired");
    }

    #[test]
    fn sessions_survive_a_restart() {
        let mut s = Sessions::default();
        let token = s.issue(CLAUDE, BIN, 1, at(0));
        let t = Uuid::new_v4();
        s.get_mut(&token).unwrap().terminals.push(t);
        s.get_mut(&token).unwrap().files.push(PathBuf::from("/tmp/q.sql"));
        s.seen(1, at(3));
        let back = Sessions::from_json(&s.to_json());
        let r = back.get(&token).unwrap();
        assert_eq!((r.held_by, r.detached_at), (None, Some(at(3))), "waits from when it was last seen");
        assert_eq!((r.terminals.clone(), r.files.clone()), (vec![t], vec![PathBuf::from("/tmp/q.sql")]));
        assert!(back.clone().expire(at(19)).len() == 1);
    }

    #[test]
    fn times_read_in_ist() {
        assert_eq!(ist(at(0)), "16:30 IST");
    }
}
