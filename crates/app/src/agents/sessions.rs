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
use super::identity::Identity;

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
    /// 14i: the connections it holds, since when.
    pub holds: Vec<(Uuid, DateTime<Utc>)>,
    /// 17g: its name, purpose, folder and start.
    pub identity: Identity,
    /// QA Run 11b: it said goodbye with a transaction of its own open:
    /// the connections that keeps held (this run only). Everything else
    /// it had was freed at once.
    pub left_txn: Vec<Uuid>,
}

impl SessionRec {
    /// How the app names it: its registered name (17g), else its program's
    /// name (before `register`).
    pub fn label(&self) -> &str {
        self.identity.name.as_deref().unwrap_or(&self.name)
    }

    /// A session that left and waits out its grace: when it left, and when
    /// its holds free unless that agent resumes. `None` while attached.
    pub fn left(&self) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let at = self.detached_at.filter(|_| self.held_by.is_none())?;
        Some((at, at + chrono::Duration::from_std(GRACE).expect("grace")))
    }

    /// Past the grace with no socket attached.
    pub fn expired(&self, now: DateTime<Utc>) -> bool {
        self.held_by.is_none() && self.detached_at.is_some_and(|at| now.signed_duration_since(at).to_std().is_ok_and(|d| d >= GRACE))
    }

    /// Its agent closed the connection for good (Run 9): past the grace
    /// now, so it expires at once.
    pub fn end_now(&mut self, now: DateTime<Utc>) {
        self.held_by = None;
        self.detached_at = Some(now - chrono::Duration::from_std(GRACE).expect("grace"));
    }

    /// QA Run 11b, the rule for a clean leave (goodbye): the session ends
    /// at once (its name, its connections and its terminals free) unless it
    /// left a transaction of its own open: then the connections in `txn`
    /// stay held for its grace, so it can resume and end it, and nothing
    /// else does.
    pub fn end_clean(&mut self, now: DateTime<Utc>, txn: Vec<Uuid>) {
        if txn.is_empty() {
            self.end_now(now);
            return;
        }
        self.held_by = None;
        self.detached_at = Some(now);
        self.holds.retain(|(c, _)| txn.contains(c));
        self.left_txn = txn;
    }

    /// Whether it dropped (its socket went without a goodbye): it left and
    /// kept no transaction's hold. A goodbye with its transaction open is
    /// a leave, never a drop (QA Run 12, defect 8).
    pub fn dropped(&self) -> bool {
        self.left().is_some() && self.left_txn.is_empty()
    }

    fn same_client(&self, name: &str, path: &str) -> bool {
        self.name == name && self.path == path
    }
}

/// A new session token: `as_` and 26 random characters.
pub fn new_token() -> String {
    format!("as_{}", &Uuid::new_v4().simple().to_string()[..26])
}

/// "16:49 +05:30": every clock time an agent reads is this computer's local
/// time, as the screen shows it, with its offset.
pub fn clock<Tz: chrono::TimeZone>(at: DateTime<Tz>) -> String {
    at.with_timezone(&chrono::Local).format("%H:%M %:z").to_string()
}

/// [`clock`] to the second: "16:52:07 +05:30".
pub fn clock_s<Tz: chrono::TimeZone>(at: DateTime<Tz>) -> String {
    at.with_timezone(&chrono::Local).format("%H:%M:%S %:z").to_string()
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

    pub fn all_mut(&mut self) -> &mut [SessionRec] {
        &mut self.list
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
            holds: Vec::new(),
            identity: Identity { started: Some(now), ..Identity::default() },
            left_txn: Vec::new(),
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
        let (mut terminals, mut files, mut holds) = (Vec::new(), Vec::new(), Vec::new());
        let mut identity = None;
        if let Some(at) = self.list.iter().position(|s| s.held_by == Some(client) && s.token != token) {
            let old = self.list.remove(at);
            terminals = old.terminals;
            files = old.files;
            holds = old.holds;
            identity = Some(old.identity);
        }
        let s = self.get_mut(token).expect("checked");
        // 17g: the resumed session keeps its name; one that had none takes
        // the name its client registered meanwhile.
        if let Some(old) = identity
            && s.identity.name.is_none()
        {
            s.identity.name = old.name;
            s.identity.purpose = s.identity.purpose.take().or(old.purpose);
        }
        s.held_by = Some(client);
        s.detached_at = None;
        s.last_seen = now;
        // QA Run 12 (defect 8): back, it no longer "left a transaction
        // open"; a later drop is a drop.
        s.left_txn.clear();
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
        for h in holds {
            if !s.holds.iter().any(|(c, _)| *c == h.0) {
                s.holds.push(h);
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 14i: one agent per connection
    // -----------------------------------------------------------------------

    /// The session holding `connection`, and since when.
    pub fn holder(&self, connection: Uuid, now: DateTime<Utc>) -> Option<(&SessionRec, DateTime<Utc>)> {
        self.list.iter().filter(|s| !s.expired(now)).find_map(|s| s.holds.iter().find(|(c, _)| *c == connection).map(|(_, since)| (s, *since)))
    }

    /// Whether session `token` may work on `connection`: no other session
    /// holds it (one agent per connection, always on since 17j).
    /// `connection_name` for the refusal.
    pub fn check_hold(&self, token: &str, connection: Uuid, connection_name: &str, now: DateTime<Utc>) -> Result<(), AgentError> {
        match self.holder(connection, now) {
            Some((s, since)) if s.token != token => {
                let me = self.get(token);
                // 17j: the holder by its name (17g), and since when.
                let who = if me.is_some_and(|m| m.label() == s.label()) { format!("{} (another session)", s.label()) } else { s.label().to_string() };
                let mut e = busy_refusal(&who, s.label(), connection_name, since, s.left());
                // The same agent program's own session that left: resume it.
                if s.left().is_some() && me.is_some_and(|m| m.name == s.name && m.path == s.path) {
                    e.message = format!("{} — this is your earlier session", e.message);
                    e.hint = Some("call resume to take your earlier session back (list_tabs with resumable: true gives its session), or ask the user to release it".into());
                }
                Err(e)
            }
            _ => Ok(()),
        }
    }

}

/// The `connection_busy` refusal. `who`: the holder as the caller reads it
/// ("Claude Code (another session)"); `name`: its agent. `left`: when a
/// holder that left did, and when its hold frees (said, with `frees_at`).
pub fn busy_refusal(who: &str, name: &str, connection_name: &str, since: DateTime<Utc>, left: Option<(DateTime<Utc>, DateTime<Utc>)>) -> AgentError {
    match left {
        None => err(Code::ConnectionBusy, format!("{who} is working on {connection_name} since {}", clock(since))).hint("ask the user to release it, or wait"),
        Some((at, frees)) => {
            let mut e = err(
                Code::ConnectionBusy,
                format!("{connection_name} is held by a {name} session that left at {}; it frees at {} unless that agent resumes", clock(at), clock(frees)),
            )
            .hint("ask the user to release it (the Release button on the Agent page's hold line, or Release connection… in the agent strip's ⋯ menu), or wait until frees_at");
            e.frees_at = Some(clock(frees));
            e
        }
    }
}

impl Sessions {
    /// Session `token` holds `connection` from now (its first terminal or
    /// file there). Whether it is a new hold.
    pub fn hold(&mut self, token: &str, connection: Uuid, now: DateTime<Utc>) -> bool {
        let Some(s) = self.get_mut(token) else { return false };
        if s.holds.iter().any(|(c, _)| *c == connection) {
            return false;
        }
        s.holds.push((connection, now));
        true
    }

    /// Ends every hold on `connection` (Release, or its last tab there
    /// closed). The tokens that held it.
    pub fn release(&mut self, connection: Uuid, now: DateTime<Utc>) -> Vec<String> {
        let mut out = Vec::new();
        for s in &mut self.list {
            let before = s.holds.len();
            s.holds.retain(|(c, _)| *c != connection);
            if s.holds.len() != before {
                out.push(s.token.clone());
                // QA Run 12 (defect 9): a session that left (a drop, or a
                // goodbye with its transaction open) and now holds nothing
                // is done: the user took over what it held, so it isn't
                // resuming, and its name is free at once, as after a clean
                // goodbye.
                if s.left().is_some() && s.holds.is_empty() {
                    s.end_now(now);
                    s.left_txn.clear();
                }
            }
        }
        out
    }

    /// A tab on `connection` closed: every session holding it that has no
    /// terminal or file left there (`has_tabs` says) lets it go. Whether
    /// any did.
    pub fn release_unused(&mut self, connection: Uuid, now: DateTime<Utc>, has_tabs: impl Fn(&str) -> bool) -> bool {
        let mut changed = false;
        for s in &mut self.list {
            if s.expired(now) || !s.holds.iter().any(|(c, _)| *c == connection) || has_tabs(&s.token) {
                continue;
            }
            s.holds.retain(|(c, _)| *c != connection);
            changed = true;
        }
        changed
    }

    /// Ends every hold (agents turned off, or the preference off). The
    /// connections that were held.
    pub fn release_all(&mut self) -> Vec<Uuid> {
        self.list.iter_mut().flat_map(|s| std::mem::take(&mut s.holds).into_iter().map(|(c, _)| c)).collect()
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

    /// Phase 15c (decision 10): holds on a merged-away connection move to
    /// the one it was merged into (`resolve`), once per session. Returns
    /// whether anything changed.
    pub fn resolve_connections(&mut self, resolve: impl Fn(Uuid) -> Uuid) -> Vec<(String, Uuid, Uuid)> {
        // (session token, the merged-away id, the kept id) of each move.
        let mut moved = Vec::new();
        for s in &mut self.list {
            let mut holds: Vec<(Uuid, DateTime<Utc>)> = Vec::with_capacity(s.holds.len());
            for (c, since) in std::mem::take(&mut s.holds) {
                let now = resolve(c);
                if now != c {
                    moved.push((s.token.clone(), c, now));
                }
                match holds.iter_mut().find(|(o, _)| *o == now) {
                    // The earlier hold's time stays.
                    Some((_, at)) => *at = (*at).min(since),
                    None => holds.push((now, since)),
                }
            }
            s.holds = holds;
        }
        moved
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
                "holds": s.holds.iter().map(|(c, since)| json!({ "connection": c.to_string(), "since": since.to_rfc3339() })).collect::<Vec<_>>(),
                // 17g: a resumed session keeps its name, across a restart too.
                "agent": {
                    "name": s.identity.name,
                    "purpose": s.identity.purpose,
                    "folder": s.identity.folder.as_ref().map(|f| f.display().to_string()),
                    "started": s.identity.started.map(|d| d.to_rfc3339()),
                },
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
                            holds: s
                                .get("holds")
                                .and_then(Value::as_array)
                                .map(|h| h.iter().filter_map(|h| Some((h.get("connection")?.as_str()?.parse().ok()?, time(h.get("since")?)?))).collect())
                                .unwrap_or_default(),
                            identity: {
                                let text = |k: &str| s.pointer(&format!("/agent/{k}")).and_then(Value::as_str).map(str::to_string);
                                Identity {
                                    name: text("name").filter(|n| super::identity::valid_name(n)),
                                    purpose: text("purpose"),
                                    folder: text("folder").map(PathBuf::from),
                                    started: s.pointer("/agent/started").and_then(time),
                                    renamed: None,
                                }
                            },
                            left_txn: Vec::new(),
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
    file_path().map(|p| load_from(&p)).unwrap_or_default()
}

/// The sessions of the file at `path`: every one that can be read.
pub fn load_from(path: &std::path::Path) -> Sessions {
    let bytes = std::fs::read(path);
    let whole = match &bytes {
        Ok(bytes) => reads_whole(bytes),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    jnana_db::files::note_read(path, whole);
    bytes
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .map(|v| Sessions::from_json(&v))
        .unwrap_or_default()
}

fn reads_whole(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes).is_ok_and(|v| {
        v.get("sessions").and_then(Value::as_array).is_some_and(|all| all.len() == Sessions::from_json(&v).list.len())
    })
}

/// Saves through a temporary file, so a crash never leaves half a file.
pub fn save(sessions: &Sessions) {
    let Some(path) = file_path() else { return };
    save_to(sessions, &path);
}

/// Saves to the file at `path`, keeping first what couldn't be read of it.
pub fn save_to(sessions: &Sessions, path: &std::path::Path) {
    let text = serde_json::to_string_pretty(&sessions.to_json()).unwrap_or_default();
    if let Err(e) = jnana_db::files::save(path, reads_whole, || jnana_db::files::replace(path, text.as_bytes())) {
        log::warn!("agents: couldn't save the sessions: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA Run 11b, the rule: a clean goodbye ends the session at once,
    /// unless it left its own transaction open: then only that connection
    /// stays held, for the grace.
    #[test]
    fn a_clean_leave_frees_everything_but_an_open_transaction() {
        let (shop, maria) = (Uuid::new_v4(), Uuid::new_v4());
        let now = Utc::now();
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, now);
        s.hold(&a, shop, now);
        s.hold(&a, maria, now);
        s.get_mut(&a).unwrap().end_clean(now, Vec::new());
        assert!(s.expire(now).iter().any(|r| r.token == a), "no transaction: ended at once");

        let b = s.issue("Claude Code", "/bin/claude", 2, now);
        s.hold(&b, shop, now);
        s.hold(&b, maria, now);
        s.get_mut(&b).unwrap().end_clean(now, vec![shop]);
        assert!(s.expire(now).is_empty(), "its transaction keeps it");
        let rec = s.get(&b).unwrap();
        assert_eq!(rec.holds.iter().map(|(c, _)| *c).collect::<Vec<_>>(), vec![shop], "Maria is free");
        assert_eq!(rec.left_txn, vec![shop]);
        assert!(rec.left().is_some(), "it can resume to end it");
    }

    /// Phase 15c (decision 10): a hold on a merged-away id moves to the
    /// kept one, once.
    #[test]
    fn holds_follow_a_merge() {
        let (kept, dropped) = (Uuid::new_v4(), Uuid::new_v4());
        let at = Utc::now();
        let v = json!({ "sessions": [{
            "session": "s1", "client": "claude", "last_seen": at.to_rfc3339(),
            "holds": [{ "connection": dropped.to_string(), "since": at.to_rfc3339() },
                      { "connection": kept.to_string(), "since": at.to_rfc3339() }],
        }]});
        let mut s = Sessions::from_json(&v);
        assert_eq!(s.resolve_connections(|id| if id == dropped { kept } else { id }), vec![("s1".to_string(), dropped, kept)]);
        assert_eq!(s.all()[0].holds.iter().map(|(c, _)| *c).collect::<Vec<_>>(), vec![kept]);
        assert!(s.resolve_connections(|id| id).is_empty(), "nothing left to move");
    }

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
    fn a_second_session_is_refused_on_a_held_connection() {
        let mut s = Sessions::default();
        let conn = Uuid::new_v4();
        let first = s.issue(CLAUDE, BIN, 1, at(0));
        let second = s.issue(CLAUDE, BIN, 2, at(0));
        let codex = s.issue("Codex", "/usr/local/bin/codex", 3, at(0));
        assert!(s.check_hold(&first, conn, "Local Postgres", at(1)).is_ok(), "free");
        assert!(s.hold(&first, conn, at(1)));
        assert!(!s.hold(&first, conn, at(2)), "held once");
        assert!(s.check_hold(&first, conn, "Local Postgres", at(2)).is_ok(), "its own hold");
        let busy = s.check_hold(&second, conn, "Local Postgres", at(2)).unwrap_err();
        assert_eq!(busy.code, Code::ConnectionBusy);
        // Local time with its offset, whatever zone the computer is in.
        let since = at(1).with_timezone(&chrono::Local).format("%H:%M %:z").to_string();
        assert_eq!(busy.message, format!("Claude Code (another session) is working on Local Postgres since {since}"));
        assert_eq!(busy.hint.as_deref(), Some("ask the user to release it, or wait"));
        let other = s.check_hold(&codex, conn, "Local Postgres", at(2)).unwrap_err();
        assert_eq!(other.message, format!("Claude Code is working on Local Postgres since {since}"));
        assert!(s.check_hold(&second, Uuid::new_v4(), "Other", at(2)).is_ok(), "other connections aren't affected");
        // 17g/17j: once named, the holder is named by its Bot name.
        super::super::identity::register(&mut s, &first, &json!({ "name": "RaviBot" }), at(2)).unwrap();
        let named = s.check_hold(&codex, conn, "Local Postgres", at(2)).unwrap_err();
        assert_eq!(named.message, format!("RaviBot is working on Local Postgres since {since}"));
    }

    /// 17g: the name, purpose, folder and start survive a restart.
    #[test]
    fn a_session_keeps_its_name_across_a_restart() {
        let mut s = Sessions::default();
        let token = s.issue(CLAUDE, BIN, 1, at(0));
        super::super::identity::register(&mut s, &token, &json!({ "name": "RaviBot", "purpose": "Tidy orders" }), at(1)).unwrap();
        s.get_mut(&token).unwrap().identity.folder = Some(PathBuf::from("/home/ravi/shop"));
        let back = Sessions::from_json(&s.to_json());
        let id = &back.get(&token).unwrap().identity;
        assert_eq!((id.name.as_deref(), id.purpose.as_deref()), (Some("RaviBot"), Some("Tidy orders")));
        assert_eq!((id.folder.clone(), id.started), (Some(PathBuf::from("/home/ravi/shop")), Some(at(0))));
        assert_eq!(back.get(&token).unwrap().label(), "RaviBot");
    }

    /// 17g: resume keeps the resumed session's name.
    #[test]
    fn resume_keeps_the_name() {
        let mut s = Sessions::default();
        let old = s.issue(CLAUDE, BIN, 1, at(0));
        super::super::identity::register(&mut s, &old, &json!({ "name": "RaviBot" }), at(0)).unwrap();
        s.detach(1, at(1));
        let new = s.issue(CLAUDE, BIN, 2, at(2));
        s.attach(&old, CLAUDE, BIN, 2, at(3)).unwrap();
        assert!(s.get(&new).is_none(), "the new session went into the old one");
        assert_eq!(s.get(&old).unwrap().identity.name.as_deref(), Some("RaviBot"));
    }

    /// A holder that left is named as such, with when it frees.
    #[test]
    fn a_detached_holder_says_when_it_frees() {
        let mut s = Sessions::default();
        let conn = Uuid::new_v4();
        let first = s.issue(CLAUDE, BIN, 1, at(0));
        let second = s.issue(CLAUDE, BIN, 2, at(0));
        assert!(s.hold(&first, conn, at(1)));
        s.detach(1, at(2));
        let busy = s.check_hold(&second, conn, "Local Oracle", at(3)).unwrap_err();
        assert_eq!(busy.code, Code::ConnectionBusy);
        let (left, frees) = (clock(at(2)), clock(at(17)));
        assert!(busy.message.starts_with(&format!("Local Oracle is held by a Claude Code session that left at {left}; it frees at {frees} unless that agent resumes")));
        assert_eq!(busy.frees_at.as_deref(), Some(frees.as_str()));
        assert_eq!(busy.to_json()["frees_at"], frees);
        // The same program's own earlier session: resume it.
        assert!(busy.message.ends_with("this is your earlier session"), "{}", busy.message);
        assert!(busy.hint.as_deref().unwrap().starts_with("call resume"));
        assert!(s.get(&first).unwrap().left().is_some());
        assert!(s.get(&second).unwrap().left().is_none(), "attached: it hasn't left");
    }

    /// Defect 8: a socket that closes with no goodbye is a drop; a goodbye
    /// with its own transaction open is a leave, never a drop.
    #[test]
    fn a_goodbye_with_its_transaction_open_is_left_not_dropped() {
        let mut s = Sessions::default();
        let conn = Uuid::new_v4();
        let gone = s.issue(CLAUDE, BIN, 1, at(0));
        let bye = s.issue(CLAUDE, BIN, 2, at(0));
        s.hold(&gone, conn, at(1));
        s.hold(&bye, conn, at(1));
        s.detach(1, at(2));
        assert!(s.get(&gone).unwrap().dropped(), "no goodbye: dropped");
        s.get_mut(&bye).unwrap().end_clean(at(2), vec![conn]);
        let rec = s.get(&bye).unwrap();
        assert!(rec.left().is_some() && !rec.dropped(), "goodbye with its transaction open: left");
        // Resumed: neither.
        s.attach(&bye, CLAUDE, BIN, 3, at(3)).unwrap();
        assert!(!s.get(&bye).unwrap().dropped());
    }

    #[test]
    fn a_hold_ends_by_release_by_expiry_or_when_agents_go_off() {
        let mut s = Sessions::default();
        let conn = Uuid::new_v4();
        let first = s.issue(CLAUDE, BIN, 1, at(0));
        let second = s.issue(CLAUDE, BIN, 2, at(0));
        s.hold(&first, conn, at(1));
        // Disconnected within the grace: still held.
        s.detach(1, at(2));
        assert!(s.check_hold(&second, conn, "c", at(10)).is_err(), "kept within the grace");
        // Release (the user, or its last tab there closed).
        assert_eq!(s.release(conn, at(10)), vec![first.clone()]);
        assert!(s.check_hold(&second, conn, "c", at(10)).is_ok());
        // Defect 9: it had left and now holds nothing, so it ended at once.
        assert!(s.get(&first).unwrap().expired(at(10)));
        // Expiry: a session that left keeps its hold for the grace only.
        let third = s.issue(CLAUDE, BIN, 3, at(2));
        s.hold(&third, conn, at(2));
        s.detach(3, at(3));
        assert!(s.holder(conn, at(17)).is_some(), "within the grace");
        assert!(s.holder(conn, at(18)).is_none(), "expired 15 minutes after it left");
        assert!(s.holder(conn, at(18)).is_none(), "expired 15 minutes after it left");
        s.expire(at(18));
        assert!(s.check_hold(&second, conn, "c", at(18)).is_ok());
        // Agents turned off.
        s.hold(&second, conn, at(19));
        assert_eq!(s.release_all(), vec![conn]);
        assert!(s.holder(conn, at(19)).is_none());
    }

    #[test]
    fn closing_the_last_tab_there_lets_the_connection_go() {
        let mut s = Sessions::default();
        let (conn, other) = (Uuid::new_v4(), Uuid::new_v4());
        let first = s.issue(CLAUDE, BIN, 1, at(0));
        let second = s.issue("Codex", "/usr/local/bin/codex", 2, at(0));
        s.hold(&first, conn, at(1));
        s.hold(&first, other, at(1));
        // A terminal closed, another of its tabs is still open there.
        assert!(!s.release_unused(conn, at(2), |_| true));
        assert!(s.check_hold(&second, conn, "c", at(2)).is_err(), "still held");
        // Its last one closed.
        assert!(s.release_unused(conn, at(3), |_| false));
        assert!(s.check_hold(&second, conn, "c", at(3)).is_ok(), "free for another agent");
        assert!(s.check_hold(&second, other, "c", at(3)).is_err(), "other connections stay held");
        // Its own session is never refused.
        assert!(s.check_hold(&first, other, "c", at(3)).is_ok());
    }
}
