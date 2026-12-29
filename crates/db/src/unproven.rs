//! Statements that read by their words and may still change something where
//! the session may only read, because what they call runs outside the
//! server's read-only transaction: which names to look up, and why such a
//! statement is judged a possible write.
//!
//! Not here: the class of a statement by its words (`safety.rs`), refusing or
//! asking (`user/gating.rs`, the agent's card), running the lookup
//! (`connection.rs`).
//!
//! Out of reach: a virtual column, a row-level security policy, a view of a
//! view that calls such a function (one level of view is seen on Oracle), a
//! method of an object column, a view on PostgreSQL, and a C extension's
//! function that isn't named here.

use crate::sql::{self, LexRules, TokenKind};
use crate::{Engine, StatementClass, safety};

/// A function, package, type, operator or view of a user (not the server's
/// own), as the dictionary lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCode {
    pub owner: String,
    pub name: String,
    /// `FUNCTION`, `PACKAGE`, `TYPE`, `OPERATOR` or `VIEW` (one that calls
    /// such code).
    pub kind: String,
    /// The object a synonym `name` stands for.
    pub synonym_for: Option<String>,
}

/// A statement that can't be proven to only read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenWrite {
    pub statement: String,
    pub why: String,
}

/// A name as the statement writes it: `a.b.c`, and whether `(` follows.
struct Chain {
    /// As the dictionary stores them (upper case on Oracle, lower on
    /// PostgreSQL, unless quoted).
    parts: Vec<String>,
    written: String,
    called: bool,
    /// `name@link(…)`: a function of another database.
    remote: bool,
}

/// PostgreSQL's functions that act outside the transaction.
const PG_OUTSIDE: &[&str] = &[
    "dblink", "dblink_connect", "dblink_connect_u", "dblink_exec", "dblink_fetch", "dblink_open", "dblink_send_query",
    "lo_export", "pg_cancel_backend", "pg_create_logical_replication_slot", "pg_create_physical_replication_slot",
    "pg_create_restore_point", "pg_drop_replication_slot", "pg_logical_slot_get_changes", "pg_promote", "pg_reload_conf",
    "pg_replication_origin_advance", "pg_rotate_logfile", "pg_stat_reset", "pg_stat_reset_shared", "pg_switch_wal",
    "pg_terminate_backend",
];

fn oracle_words(chain: &str) -> String {
    format!("{chain} may change data: Oracle runs functions with their own transactions, which read-only doesn’t stop.")
}

fn pg_words(chain: &str) -> String {
    format!("{chain} may change data: it acts outside the transaction, which read-only doesn’t stop.")
}

fn rules(engine: Engine) -> &'static LexRules {
    engine.dialect().lex_rules()
}

fn chains(stmt: &str, engine: Engine) -> Vec<Chain> {
    let tokens: Vec<_> = sql::lex(stmt, rules(engine))
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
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
        let written = stmt[tokens[first].start..tokens[i].end].to_string();
        let remote = text(i + 1) == "@" && is_name(i + 2) && text(i + 3) == "(";
        // Oracle's `column (+)` is its outer join, no call.
        let called = text(i + 1) == "(" && !(text(i + 2).starts_with('+') && text(i + 3) == ")");
        out.push(Chain { parts, written, called, remote });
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
        "DBMS_METADATA" | "DBMS_RANDOM" | "UTL_RAW" | "UTL_I18N" | "UTL_ENCODE" => true,
        "DBMS_LOB" => matches!(member, "SUBSTR" | "GETLENGTH" | "INSTR" | "COMPARE"),
        "DBMS_XPLAN" => member.starts_with("DISPLAY"),
        _ => false,
    })
}

/// Why `stmt` can't be a read whatever the dictionary says.
fn by_words(stmt: &str, engine: Engine, chains: &[Chain]) -> Option<String> {
    match engine {
        Engine::Oracle => {
            if sql::is_with_function(stmt) {
                let name = chains
                    .windows(2)
                    .find(|w| matches!(w[0].written.to_uppercase().as_str(), "FUNCTION" | "PROCEDURE"))
                    .map_or("WITH FUNCTION", |w| w[1].written.as_str());
                return Some(oracle_words(name));
            }
            let words = safety::words(stmt, engine);
            if words.windows(2).any(|w| w[0] == "FOR" && w[1] == "UPDATE") {
                return Some("FOR UPDATE locks rows until COMMIT, which read-only doesn’t stop.".into());
            }
            chains.iter().find_map(|c| {
                if c.parts.len() > 1 && c.parts.last().is_some_and(|p| p == "NEXTVAL") {
                    return Some(format!("{} moves a sequence, which read-only doesn’t stop.", c.written));
                }
                (c.remote || supplied(&c.parts) == Some(false)).then(|| oracle_words(&c.written))
            })
        }
        Engine::Postgres => chains
            .iter()
            .find(|c| c.called && c.parts.last().is_some_and(|p| PG_OUTSIDE.contains(&p.as_str())))
            .map(|c| pg_words(&c.written)),
        Engine::MySql => chains
            .iter()
            .find(|c| c.called && c.parts.last().is_some_and(|p| matches!(p.as_str(), "nextval" | "setval" | "sys_exec" | "sys_eval")))
            .map(|c| format!("{} may change data, which read-only doesn’t stop.", c.written)),
    }
}

/// Whether `stmt` is one to judge here: anything else is already no read.
fn reads_by_its_words(stmt: &str, engine: Engine) -> bool {
    safety::classify(stmt, engine) == StatementClass::Read
}

/// The names of `stmt` to look up in the dictionary, as it stores them: on
/// Oracle every name (a function is also called without parentheses), on
/// PostgreSQL what is called. Empty when nothing has to be asked.
pub fn names_to_look_up(stmt: &str, engine: Engine) -> Vec<String> {
    if !reads_by_its_words(stmt, engine) || engine == Engine::MySql {
        return Vec::new();
    }
    let chains = chains(stmt, engine);
    if by_words(stmt, engine, &chains).is_some() {
        return Vec::new();
    }
    let mut names: Vec<String> = chains
        .iter()
        .filter(|c| engine == Engine::Oracle || c.called)
        .flat_map(|c| c.parts.iter().cloned())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The query that finds the user's own code among `names` (Oracle and
/// PostgreSQL).
pub(crate) fn lookup_sql(engine: Engine, names: &[String]) -> String {
    let list = names.iter().map(|n| sql::quote_literal_standard(n)).collect::<Vec<_>>().join(", ");
    match engine {
        Engine::Postgres => format!(
            "SELECT DISTINCT '', p.proname, 'FUNCTION', NULL FROM pg_proc p JOIN pg_language l ON l.oid = p.prolang
WHERE NOT l.lanpltrusted AND l.lanname NOT IN ('internal', 'c', 'sql') AND p.proname IN ({list})"
        ),
        _ => {
            let ours = "(SELECT username FROM all_users WHERE oracle_maintained = 'Y')";
            let code = "('FUNCTION', 'PACKAGE', 'TYPE', 'OPERATOR')";
            format!(
                "SELECT owner, object_name, object_type, CAST(NULL AS VARCHAR2(128)) FROM all_objects
WHERE object_name IN ({list}) AND object_type IN {code} AND owner NOT IN {ours}
UNION ALL
SELECT s.owner, s.synonym_name, o.object_type, o.object_name FROM all_synonyms s
JOIN all_objects o ON o.owner = s.table_owner AND o.object_name = s.table_name
WHERE s.synonym_name IN ({list}) AND o.object_type IN {code}
AND (o.owner NOT IN {ours} OR o.object_name LIKE 'DBMS$_%' ESCAPE '$' OR o.object_name LIKE 'UTL$_%' ESCAPE '$')
UNION ALL
SELECT d.owner, d.name, 'VIEW', NULL FROM all_dependencies d
WHERE d.name IN ({list}) AND d.type = 'VIEW' AND d.referenced_type IN {code} AND d.referenced_owner NOT IN {ours}"
            )
        }
    }
}

/// The user's code `chain` reaches, from `schema`.
fn reaches<'a>(chain: &Chain, schema: &str, found: &'a [UserCode]) -> Option<&'a UserCode> {
    let parts = &chain.parts;
    found.iter().find(|u| {
        if let Some(target) = &u.synonym_for
            && supplied(&[target.clone(), parts.get(1).cloned().unwrap_or_default()]) == Some(true)
        {
            return false;
        }
        let near = u.owner == schema || u.synonym_for.is_some();
        match u.kind.as_str() {
            // A package or type by itself is no call: a member of it is.
            "PACKAGE" | "TYPE" if parts.len() > 1 && parts[0] == u.name => true,
            "PACKAGE" => parts.len() > 2 && parts[0] == u.owner && parts[1] == u.name,
            // Alone, or followed by an attribute of what it returns.
            _ => parts[0] == u.name && near || parts.len() > 1 && parts[0] == u.owner && parts[1] == u.name,
        }
    })
}

/// Why `stmt`, a read by its words, can't be proven to only read; `None`
/// when it can. `schema`: the session's current one; `found`: what
/// [`names_to_look_up`] found in the dictionary.
pub fn why_not_a_read(stmt: &str, engine: Engine, schema: &str, found: &[UserCode]) -> Option<String> {
    if !reads_by_its_words(stmt, engine) {
        return None;
    }
    let chains = chains(stmt, engine);
    if let Some(why) = by_words(stmt, engine, &chains) {
        return Some(why);
    }
    match engine {
        Engine::Oracle => chains.iter().find_map(|c| {
            if let Some(user) = reaches(c, schema, found) {
                return Some(match user.kind.as_str() {
                    "VIEW" => oracle_words(&format!("{} (a view that calls functions)", c.written)),
                    _ => oracle_words(&c.written),
                });
            }
            // `alias.column.method()`: an object type's method.
            (c.called && c.parts.len() > 2 && supplied(&c.parts) != Some(true)).then(|| oracle_words(&c.written))
        }),
        Engine::Postgres => chains
            .iter()
            .find(|c| c.called && found.iter().any(|u| c.parts.last() == Some(&u.name)))
            .map(|c| pg_words(&c.written)),
        Engine::MySql => None,
    }
}
