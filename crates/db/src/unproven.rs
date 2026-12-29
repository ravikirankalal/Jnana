//! Statements that read by their words and may still change something where
//! the session may only read, because what they call runs outside the
//! server's read-only transaction: what of the user's a statement names,
//! what that code is seen to do, and the words for why it isn't proven a
//! read.
//!
//! On Oracle, under `SET TRANSACTION READ ONLY`, a function a `SELECT` calls
//! changes data only in a transaction of its own, over a database link or
//! through a supplied package that reaches out. So a user's code is a read
//! when all it reaches can be seen, is PL/SQL and does none of that.
//!
//! Not here: the class of a statement by its words (`safety.rs`), refusing or
//! asking (`user/gating.rs`, the agent's card), the dictionary's queries
//! (`lookup.rs`) and running them (`connection.rs`).
//!
//! Out of reach: a virtual column, a row-level security policy, a method of
//! an object column of a view, a view on PostgreSQL, a C extension's function
//! that isn't named here, and a name new since the list of the user's code was
//! read ([`LIST_AGE`], or a Refresh).

mod lookup;

use std::collections::HashSet;

use crate::sql::{self, TokenKind};
use crate::{Engine, StatementClass, safety};

pub(crate) use lookup::{STAMP, catalog_sql, references_sql, source_sql, stamps_sql};

/// A function, package, type, operator or view of a user (not the server's
/// own), as the dictionary lists it: the views that call such code, and on
/// PostgreSQL the functions in an untrusted language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCode {
    pub owner: String,
    pub name: String,
    /// `FUNCTION`, `PACKAGE`, `TYPE`, `OPERATOR` or `VIEW`; on PostgreSQL
    /// the language.
    pub kind: String,
    /// The object a synonym `name` stands for: (owner, name).
    pub target: Option<(String, String)>,
}

/// An object to read the code of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub owner: String,
    pub name: String,
    pub kind: String,
}

/// User code a statement names, as it writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    pub written: String,
    pub object: Object,
}

/// One unit's source (`ALL_SOURCE`), its lines joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub owner: String,
    pub name: String,
    /// `FUNCTION`, `PACKAGE`, `PACKAGE BODY`…
    pub kind: String,
    pub text: String,
}

/// One dependency below an object (`ALL_DEPENDENCIES`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The kind of the object that depends.
    pub from: String,
    pub owner: String,
    pub name: String,
    pub kind: String,
    /// Over a database link.
    pub link: bool,
    /// The server's own.
    pub supplied: bool,
}

/// Why reached code isn't proven to only read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opaque {
    Commits,
    Unseen(String),
}

/// What a statement is, before any code is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judgement {
    /// It names nothing of the user's, or isn't a read by its words.
    Read,
    /// No code has to be read to say it may change something.
    Write(String),
    /// The code of these says.
    Look(Vec<Reached>),
}

/// A statement that can't be proven to only read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenWrite {
    pub statement: String,
    pub why: String,
}

/// When the dictionary last saw one reached object change: a row per kind (a
/// package has its specification and its body).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub owner: String,
    pub name: String,
    pub kind: String,
    pub changed: String,
}

/// What following one object's code answered, and the state it answered for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Answer {
    /// `None`: it only reads.
    pub verdict: Option<Opaque>,
    /// Everything that was read to answer it: (owner, name).
    pub objects: Vec<(String, String)>,
    pub stamps: Vec<Stamp>,
}

impl Answer {
    pub fn new(verdict: Option<Opaque>, objects: Vec<(String, String)>, mut stamps: Vec<Stamp>) -> Self {
        stamps.sort();
        stamps.dedup();
        Answer { verdict, objects, stamps }
    }

    /// Whether nothing it reaches changed: `now` holds the stamps as they are,
    /// of these objects and maybe others. An object changed, gone or given a
    /// body since makes the answer old.
    pub fn holds(&self, now: &[Stamp]) -> bool {
        let mut own: Vec<&Stamp> = now.iter().filter(|s| self.objects.iter().any(|(o, n)| *o == s.owner && *n == s.name)).collect();
        own.sort();
        own.dedup();
        own.into_iter().eq(self.stamps.iter())
    }
}

/// How long the list of the user's code is used before it is read again, in
/// the background.
pub const LIST_AGE: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// How old a list may be and still be used: past this, a statement waits for
/// the new one.
pub const LIST_OLD: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// What to do with a list read `age` ago.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListUse {
    AsItIs,
    /// Use it, and read it again in the background.
    AndReadAgain,
    /// Too old: wait for a new one.
    Wait,
}

pub fn list_use(age: std::time::Duration) -> ListUse {
    if age >= LIST_OLD {
        ListUse::Wait
    } else if age >= LIST_AGE {
        ListUse::AndReadAgain
    } else {
        ListUse::AsItIs
    }
}

/// The words for reached code, as the statement writes it.
pub fn words(written: &str, opaque: &Opaque) -> String {
    match opaque {
        Opaque::Commits => format!("{written} commits by itself, which read-only doesn’t stop."),
        Opaque::Unseen(why) => format!("Jnana can’t see what {written} does ({why}), so it may change data."),
    }
}

/// [`words`] for a call that reached `object`: what commits in a package is
/// not told of the one member the statement calls, which may be harmless.
pub fn words_of(written: &str, object: &Object, opaque: &Opaque) -> String {
    if object.kind == "PACKAGE" && *opaque == Opaque::Commits {
        return format!("{written}: its package {} commits by itself in places, which read-only doesn’t stop.", object.name);
    }
    words(written, opaque)
}

/// Why `stmt`, a read by its words, can't be one whatever code the user has:
/// what needs no dictionary.
pub(crate) fn by_words_alone(stmt: &str, engine: Engine) -> Option<String> {
    by_words(stmt, engine, &chains(stmt, engine))
}

/// A name as a text writes it: `a.b.c`, and whether `(` follows.
struct Chain {
    /// As the dictionary stores them (upper case on Oracle, lower on
    /// PostgreSQL, unless quoted).
    parts: Vec<String>,
    written: String,
    called: bool,
    /// `name@link`.
    remote: bool,
    /// A function of another database: `name@link(…)`, or a `name@link`
    /// standing where only a value can.
    remote_call: bool,
}

/// PostgreSQL's functions that act outside the transaction.
const PG_OUTSIDE: &[&str] = &[
    "dblink", "dblink_connect", "dblink_connect_u", "dblink_exec", "dblink_fetch", "dblink_open", "dblink_send_query",
    "lo_export", "pg_cancel_backend", "pg_create_logical_replication_slot", "pg_create_physical_replication_slot",
    "pg_create_restore_point", "pg_drop_replication_slot", "pg_logical_slot_get_changes", "pg_promote", "pg_reload_conf",
    "pg_replication_origin_advance", "pg_rotate_logfile", "pg_stat_reset", "pg_stat_reset_shared", "pg_switch_wal",
    "pg_terminate_backend",
];

fn lexed(text: &str, engine: Engine) -> Vec<sql::Token> {
    sql::lex(text, engine.dialect().lex_rules())
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect()
}

fn chains(stmt: &str, engine: Engine) -> Vec<Chain> {
    let tokens = lexed(stmt, engine);
    let text = |i: usize| tokens.get(i).map_or("", |t| &stmt[t.start..t.end]);
    let is_name = |i: usize| {
        tokens.get(i).is_some_and(|t| {
            matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function | TokenKind::QuotedIdent)
        })
    };
    let stored = |i: usize| match tokens[i].kind {
        TokenKind::QuotedIdent => text(i).trim_matches(['"', '`']).to_string(),
        _ if engine == Engine::Oracle => text(i).to_uppercase(),
        _ => text(i).to_lowercase(),
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if !is_name(i) {
            i += 1;
            continue;
        }
        let first = i;
        let mut parts = vec![stored(i)];
        while text(i + 1) == "." && is_name(i + 2) {
            i += 2;
            parts.push(stored(i));
        }
        // Oracle's `name@link`, the link's name possibly dotted
        // (`db.example.com`): what follows it says whether it is a call.
        let remote = engine == Engine::Oracle && text(i + 1) == "@" && is_name(i + 2);
        if remote {
            i += 2;
            while text(i + 1) == "." && is_name(i + 2) {
                i += 2;
            }
        }
        let written = stmt[tokens[first].start..tokens[i].end].to_string();
        // Where an expression stands, not a table: a function of the other
        // database may be called without parentheses.
        let in_expression = first > 0 && matches!(text(first - 1).to_ascii_uppercase().as_str(), "SELECT" | "DISTINCT");
        // Oracle's `column (+)` is its outer join, no call.
        let called = text(i + 1) == "(" && !(text(i + 2).starts_with('+') && text(i + 3) == ")");
        let remote_call = remote && (called || in_expression);
        out.push(Chain { parts, written, called, remote, remote_call });
        i += 1;
    }
    out
}

/// Whether a member of an Oracle-supplied package only reads; `None` when
/// the chain names no such package.
fn supplied(parts: &[String]) -> Option<bool> {
    let parts = match parts {
        [sys, rest @ ..] if sys == "SYS" && !rest.is_empty() => rest,
        all => all,
    };
    let (package, member) = (parts.first()?.as_str(), parts.get(1).map(String::as_str));
    // `HTTPURITYPE(…)` reaches out.
    if matches!(package, "HTTPURITYPE" | "URIFACTORY") {
        return Some(false);
    }
    let member = member?;
    if !package.starts_with("DBMS_") && !package.starts_with("UTL_") {
        return None;
    }
    Some(match package {
        "DBMS_METADATA" | "DBMS_RANDOM" | "DBMS_OUTPUT" | "DBMS_ASSERT" | "DBMS_STANDARD" | "DBMS_APPLICATION_INFO" | "UTL_RAW"
        | "UTL_I18N" | "UTL_ENCODE" | "UTL_LMS" => true,
        "DBMS_LOB" => matches!(member, "SUBSTR" | "GETLENGTH" | "INSTR" | "COMPARE"),
        "DBMS_XPLAN" => member.starts_with("DISPLAY"),
        "DBMS_UTILITY" => member.starts_with("FORMAT_") || member.starts_with("GET_"),
        _ => false,
    })
}

/// Why `stmt` can't be a read whatever the dictionary says.
fn by_words(stmt: &str, engine: Engine, chains: &[Chain]) -> Option<String> {
    let may = |what: &str, why: &str| words(what, &Opaque::Unseen(why.into()));
    match engine {
        Engine::Oracle => {
            if sql::is_with_function(stmt) {
                let name = chains
                    .windows(2)
                    .find(|w| matches!(w[0].written.to_uppercase().as_str(), "FUNCTION" | "PROCEDURE"))
                    .map_or("WITH FUNCTION", |w| w[1].written.as_str());
                return Some(may(name, "it is written in the statement"));
            }
            let found = safety::words(stmt, engine);
            if found.windows(2).any(|w| w[0] == "FOR" && w[1] == "UPDATE") {
                return Some("FOR UPDATE locks rows until COMMIT, which read-only doesn’t stop.".into());
            }
            chains.iter().find_map(|c| {
                if c.parts.len() > 1 && c.parts.last().is_some_and(|p| p == "NEXTVAL") {
                    return Some(format!("{} moves a sequence, which read-only doesn’t stop.", c.written));
                }
                if c.remote_call {
                    return Some(may(&c.written, "it runs over a database link"));
                }
                (supplied(&c.parts) == Some(false)).then(|| may(&c.written, "a supplied package that can write or reach out"))
            })
        }
        Engine::Postgres => chains
            .iter()
            .find(|c| c.called && c.parts.last().is_some_and(|p| PG_OUTSIDE.contains(&p.as_str())))
            .map(|c| format!("{} acts outside the transaction, which read-only doesn’t stop.", c.written)),
        Engine::MySql => chains
            .iter()
            .find(|c| c.called && c.parts.last().is_some_and(|p| matches!(p.as_str(), "nextval" | "setval" | "sys_exec" | "sys_eval")))
            .map(|c| format!("{} may change data, which read-only doesn’t stop.", c.written)),
    }
}

/// The user's code `chain` reaches, from `schema`.
fn reaches<'a>(chain: &Chain, schema: &str, catalog: &'a [UserCode]) -> Option<&'a UserCode> {
    let parts = &chain.parts;
    catalog.iter().find(|u| {
        let near = u.owner == schema || u.target.is_some();
        match u.kind.as_str() {
            // A package or type by itself is no call: a member of it is.
            "PACKAGE" | "TYPE" => {
                parts.len() > 1 && parts[0] == u.name && near || parts.len() > 1 && parts[0] == u.owner && parts[1] == u.name
            }
            // Alone, or followed by an attribute of what it returns.
            _ => parts[0] == u.name && near || parts.len() > 1 && parts[0] == u.owner && parts[1] == u.name,
        }
    })
}

/// The object `code` stands for.
fn object(code: &UserCode) -> Object {
    let (owner, name) = code.target.clone().unwrap_or_else(|| (code.owner.clone(), code.name.clone()));
    Object { owner, name, kind: code.kind.clone() }
}

/// What `stmt` is, from `schema` (the session's current one), by the user's
/// code in `catalog`.
pub fn judge(stmt: &str, engine: Engine, schema: &str, catalog: &[UserCode]) -> Judgement {
    // Anything else is already no read.
    if safety::classify(stmt, engine) != StatementClass::Read {
        return Judgement::Read;
    }
    let chains = chains(stmt, engine);
    if let Some(why) = by_words(stmt, engine, &chains) {
        return Judgement::Write(why);
    }
    match engine {
        Engine::Oracle => {
            let mut found = Vec::new();
            for c in &chains {
                match reaches(c, schema, catalog) {
                    Some(code) => found.push(Reached { written: c.written.clone(), object: object(code) }),
                    // `alias.column.method()`: an object type's method. Or a
                    // package of a schema this user may not see.
                    None if c.called && c.parts.len() > 2 && supplied(&c.parts) != Some(true) => {
                        return Judgement::Write(words(&c.written, &Opaque::Unseen("a method of an object, or code you can’t see".into())));
                    }
                    None => {}
                }
            }
            if found.is_empty() { Judgement::Read } else { Judgement::Look(found) }
        }
        Engine::Postgres => chains
            .iter()
            .filter(|c| c.called)
            .find_map(|c| catalog.iter().find(|u| c.parts.last() == Some(&u.name)).map(|u| (c, u)))
            .map_or(Judgement::Read, |(c, u)| {
                Judgement::Write(words(&c.written, &Opaque::Unseen(format!("it is written in {}", u.kind))))
            }),
        Engine::MySql => Judgement::Read,
    }
}

/// Why `unit`'s own text doesn't prove it only reads.
fn inspect(unit: &Unit) -> Option<Opaque> {
    let tokens = lexed(&unit.text, Engine::Oracle);
    let found: Vec<String> = tokens.iter().map(|t| unit.text[t.start..t.end].to_ascii_uppercase()).collect();
    let pair = |a: &str, b: &str| found.windows(2).any(|w| w[0] == a && w[1] == b);
    let unseen = |why: &str| Some(Opaque::Unseen(why.into()));
    // `FUNCTION f wrapped`.
    if found.iter().take(8).any(|w| w == "WRAPPED") {
        return unseen("its code is wrapped");
    }
    if pair("PRAGMA", "AUTONOMOUS_TRANSACTION") {
        return Some(Opaque::Commits);
    }
    if pair("LANGUAGE", "JAVA") || pair("LANGUAGE", "C") || pair("AS", "EXTERNAL") || pair("IS", "EXTERNAL") {
        return unseen("it isn’t PL/SQL");
    }
    // `OPEN cursor FOR text`: a query made as it runs.
    let dynamic_open = found.windows(4).any(|w| w[0] == "OPEN" && w[2] == "FOR" && !matches!(w[3].as_str(), "SELECT" | "WITH" | "("));
    if pair("EXECUTE", "IMMEDIATE") || dynamic_open {
        return unseen("it builds statements as it runs");
    }
    chains(&unit.text, Engine::Oracle).iter().find_map(|c| {
        if c.remote {
            return Some(Opaque::Unseen("it uses a database link".into()));
        }
        (supplied(&c.parts) == Some(false)).then(|| Opaque::Unseen(format!("it calls {}", c.written)))
    })
}

/// Supplied objects a view's query can call that write or reach out.
pub(crate) const REACHING: &[&str] = &[
    "DBMS_SQL", "DBMS_XMLGEN", "DBMS_XMLQUERY", "DBMS_LDAP", "DBMS_SCHEDULER", "DBMS_PIPE", "DBMS_AQ", "DBMS_ALERT", "UTL_HTTP",
    "UTL_FILE", "UTL_TCP", "UTL_SMTP", "UTL_MAIL", "UTL_INADDR", "HTTPURITYPE", "URIFACTORY",
];

/// How many objects one of a statement's calls is followed through.
const CAP: usize = 200;

/// Following what one object reaches, all levels, a batch at a time: its
/// dependencies ([`Walk::expand`]), then their sources ([`Walk::read`]).
#[derive(Debug, Default)]
pub struct Walk {
    seen: HashSet<(String, String)>,
    queue: Vec<Object>,
    opaque: Option<Opaque>,
}

impl Walk {
    pub fn new(root: Object) -> Self {
        let mut walk = Walk::default();
        walk.add(root);
        walk
    }

    fn add(&mut self, object: Object) {
        if self.seen.insert((object.owner.clone(), object.name.clone())) {
            self.queue.push(object);
        }
        if self.seen.len() > CAP {
            self.fail(Opaque::Unseen(format!("it reaches more than {CAP} objects")));
        }
    }

    fn fail(&mut self, why: Opaque) {
        // That it commits by itself says more than what else can't be seen.
        if self.opaque.is_none() || why == Opaque::Commits {
            self.opaque = Some(why);
        }
    }

    /// The objects to ask the dependencies of; `None` when done.
    pub fn next_batch(&mut self) -> Option<Vec<Object>> {
        (self.opaque.is_none() && !self.queue.is_empty()).then(|| std::mem::take(&mut self.queue))
    }

    /// `batch` with what `references` adds: the objects to read the code of.
    pub fn expand(&mut self, mut batch: Vec<Object>, references: &[Reference]) -> Vec<Object> {
        for r in references {
            if r.link {
                self.fail(Opaque::Unseen("it uses a database link".into()));
            }
            if r.supplied {
                if r.from == "VIEW" && REACHING.contains(&r.name.as_str()) {
                    self.fail(Opaque::Unseen(format!("it calls {}", r.name)));
                }
                continue;
            }
            let kind = r.kind.trim_end_matches(" BODY");
            if matches!(kind, "FUNCTION" | "PROCEDURE" | "PACKAGE" | "TYPE" | "VIEW" | "OPERATOR")
                && self.seen.insert((r.owner.clone(), r.name.clone()))
            {
                batch.push(Object { owner: r.owner.clone(), name: r.name.clone(), kind: kind.to_string() });
            }
        }
        if self.seen.len() > CAP {
            self.fail(Opaque::Unseen(format!("it reaches more than {CAP} objects")));
        }
        batch
    }

    /// Judges the `units` of `objects`, and queues the user's code they name.
    pub fn read(&mut self, objects: &[Object], units: &[Unit], catalog: &[UserCode]) {
        for object in objects {
            // A view and an operator have no source: their dependencies say.
            if matches!(object.kind.as_str(), "VIEW" | "OPERATOR") {
                continue;
            }
            let own: Vec<&Unit> = units.iter().filter(|u| u.owner == object.owner && u.name == object.name).collect();
            let declares = |u: &Unit| {
                let text = u.text.to_ascii_uppercase();
                lexed(&text, Engine::Oracle).iter().any(|t| matches!(&text[t.start..t.end], "FUNCTION" | "PROCEDURE"))
            };
            let body = own.iter().any(|u| u.kind.ends_with(" BODY"));
            let hidden = own.is_empty() || matches!(object.kind.as_str(), "PACKAGE" | "TYPE") && !body && own.iter().any(|u| declares(u));
            if hidden {
                self.fail(Opaque::Unseen(format!("the code of {}.{} can’t be seen", object.owner, object.name)));
            }
            for unit in own {
                if let Some(why) = inspect(unit) {
                    self.fail(why);
                }
                for chain in chains(&unit.text, Engine::Oracle) {
                    if let Some(code) = reaches(&chain, &unit.owner, catalog) {
                        self.add(self::object(code));
                    }
                }
            }
        }
    }

    /// Why what was walked isn't proven to only read; `None`: it is.
    pub fn verdict(&self) -> Option<Opaque> {
        self.opaque.clone()
    }
}
