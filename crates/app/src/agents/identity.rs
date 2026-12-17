//! Phase 17g: agent names (docs/PHASE17.md, "Agent names", decisions 31 to
//! 38). Every agent session names itself with `register` before any other
//! tool: one word, a proper noun ending in "Bot" ("RaviBot"). Jnana shows
//! that name, keeps the folder the agent runs in (read from its process,
//! never from the agent), and lets the user rename it; the agent hears of
//! a rename once, on its next answer.
//!
//! The pure part (the rule, suggestions, `register`, renames) works on
//! [`Sessions`]; the hub calls it (`register` as a tool, the gate before
//! every other tool, the rename from the agent's details).

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::errors::{AgentError, Code, bad_args, err};
use super::sessions::Sessions;

/// The tool, in the direct list next to `list_connections`.
pub const TOOLS: [&str; 1] = ["register"];

/// The longest name.
pub const MAX_LEN: usize = 20;

/// The rule, as `bad_args` and the rename field say it.
pub const RULE: &str = "A name is one word ending in Bot: letters and digits, up to 20 characters";

/// The tools that may run before `register`: `register` itself, and
/// `resume`, which takes back a session that already has its name (a
/// resumed session keeps it, decision 36). The catalog's resource reads are
/// not tools and pass too.
pub const BEFORE_NAME: [&str; 2] = ["register", "resume"];

/// Who an agent session is, beyond its program: what it calls itself, why
/// it is here, and where it runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    /// Its registered name; `None` until `register`.
    pub name: Option<String>,
    /// Its purpose, if it gave one.
    pub purpose: Option<String>,
    /// The folder its program runs in, read by Jnana from the process;
    /// `None` when it couldn't be read ("not known").
    pub folder: Option<PathBuf>,
    /// When the session started.
    pub started: Option<DateTime<Utc>>,
    /// A rename by the user the agent hasn't been told of yet.
    pub renamed: Option<Renamed>,
}

/// A rename by the user, told once on the agent's next answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Renamed {
    pub from: String,
    pub to: String,
    pub at: DateTime<Utc>,
}

impl Renamed {
    /// `{"from": "RaviBot", "to": "ShopBot", "by": "user", "at": "15:20:04"}`
    /// (the time local, as the user saw it).
    pub fn to_json(&self) -> Value {
        let at = self.at.with_timezone(&chrono::Local).format("%H:%M:%S").to_string();
        json!({ "from": self.from, "to": self.to, "by": "user", "at": at })
    }
}

/// Whether `name` follows the rule: `^[A-Z][A-Za-z0-9]{0,16}Bot$`.
pub fn valid_name(name: &str) -> bool {
    name.len() <= MAX_LEN
        && name.len() >= 4
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.ends_with("Bot")
        && name.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Names are compared without case: "ravibot" is RaviBot.
pub fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The `bad_args` for a name that breaks the rule.
pub fn bad_name() -> AgentError {
    err(Code::BadArgs, RULE).hint("e.g. RaviBot")
}

/// What any tool before `register` answers; nothing ran.
pub fn needs_name() -> AgentError {
    err(Code::NeedsName, "Register a name before any other tool").hint("call register({name}) first: one word ending in Bot, letters and digits, up to 20, e.g. RaviBot")
}

/// A free name like `wanted`, by a number before "Bot" ("Orders2Bot",
/// "Orders3Bot"…), within the rule's 20 characters. (The plan's example
/// "OrdersBot2" breaks the rule, which ends every name in "Bot".)
pub fn suggest(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem: String = wanted.strip_suffix("Bot").unwrap_or(wanted).chars().filter(char::is_ascii_alphanumeric).collect();
    let stem = if stem.starts_with(|c: char| c.is_ascii_uppercase()) { stem } else { format!("Agent{stem}") };
    for n in 2u32.. {
        let digits = n.to_string();
        let room = MAX_LEN - 3 - digits.len();
        let base: String = stem.chars().take(room).collect();
        let candidate = format!("{base}{digits}Bot");
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("some number is free")
}

/// The session (other than `except`) that has `name`: live, or left and
/// still in its resume grace.
pub fn holder_of_name<'a>(sessions: &'a Sessions, name: &str, except: Option<&str>, now: DateTime<Utc>) -> Option<&'a str> {
    sessions
        .all()
        .iter()
        .filter(|s| Some(s.token.as_str()) != except && !s.expired(now))
        .find(|s| s.identity.name.as_deref().is_some_and(|n| same_name(n, name)))
        .map(|s| s.token.as_str())
}

/// Whether session `token` has registered a name.
pub fn has_name(sessions: &Sessions, token: &str) -> bool {
    sessions.get(token).is_some_and(|s| s.identity.name.is_some())
}

/// `register({name, purpose?})` for session `token`:
/// `{status: "registered", name, session}`. Refused with `bad_args` (the
/// rule, or a second name: only the user renames), `name_taken` (with a
/// free one suggested).
pub fn register(sessions: &mut Sessions, token: &str, args: &Value, now: DateTime<Utc>) -> Result<Value, AgentError> {
    let name = match args.get("name") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(bad_name()),
        None => return Err(bad_args("name", "\"name\" is required: one word ending in Bot, letters and digits, up to 20 characters, e.g. RaviBot")),
    };
    if !valid_name(&name) {
        return Err(bad_name());
    }
    let purpose = match args.get("purpose") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) => Some(p.trim().chars().take(300).collect::<String>()).filter(|p| !p.is_empty()),
        Some(_) => return Err(bad_args("purpose", "\"purpose\" is one sentence of text")),
    };
    let Some(current) = sessions.get(token).map(|s| s.identity.name.clone()) else {
        return Err(super::errors::client_gone());
    };
    match current {
        // Once: the same name again answers registered again.
        Some(have) if same_name(&have, &name) => {}
        Some(have) => {
            return Err(err(Code::BadArgs, format!("This session is {have}; only the user can rename it")).hint(format!("keep using {have}")));
        }
        None => {
            // QA Run 11b: the name is a session's that left and can still
            // resume (a drop, or a goodbye with a transaction open): said
            // plainly, never as another agent's.
            if let Some((left, until)) = holder_of_name(sessions, &name, Some(token), now).and_then(|t| sessions.get(t)).and_then(|s| s.left()) {
                let (left, until) = (super::sessions::ist(left), super::sessions::ist(until));
                return Err(err(Code::NameTaken, format!("{name} left at {left} and can resume until {until}; call resume with its session token"))
                    .hint("resume { session } with the token open_terminal gave; list_tabs with resumable: true if you lost it")
                    .with(json!({ "left_at": left, "resumable_until": until })));
            }
            if holder_of_name(sessions, &name, Some(token), now).is_some() {
                let free = suggest(&name, |n| holder_of_name(sessions, n, Some(token), now).is_some());
                return Err(err(Code::NameTaken, format!("{name} is another agent session's name")).hint(format!("use another name, e.g. {free}")).with(json!({ "suggestion": free })));
            }
        }
    }
    let s = sessions.get_mut(token).expect("checked above");
    let registered = s.identity.name.get_or_insert(name).clone();
    if purpose.is_some() {
        s.identity.purpose = purpose;
    }
    Ok(json!({ "status": "registered", "name": registered, "session": token }))
}

/// The user renames session `token` to `name` (AgentDetails' Rename…).
/// The reason it can't, in the user's words.
pub fn rename(sessions: &mut Sessions, token: &str, name: &str, now: DateTime<Utc>) -> Result<(), String> {
    let name = name.trim();
    if !valid_name(name) {
        return Err(format!("{RULE}, e.g. RaviBot"));
    }
    if holder_of_name(sessions, name, Some(token), now).is_some() {
        return Err(format!("{name} is another agent session's name"));
    }
    let Some(s) = sessions.get_mut(token) else { return Err("That agent session has ended".into()) };
    let Some(old) = s.identity.name.clone() else { return Err("That agent hasn't registered a name yet".into()) };
    if old == name {
        return Ok(());
    }
    // Renamed twice before its next answer: told from the first name.
    let from = s.identity.renamed.take().map(|r| r.from).unwrap_or(old);
    s.identity.name = Some(name.to_string());
    s.identity.renamed = (from != name).then(|| Renamed { from, to: name.to_string(), at: now });
    Ok(())
}

/// The rename session `token` hasn't been told of, taken (told once).
pub fn take_renamed(sessions: &mut Sessions, token: &str) -> Option<Value> {
    sessions.get_mut(token)?.identity.renamed.take().map(|r| r.to_json())
}

/// `register`'s schema, for `tools/list`.
pub fn tool_list() -> Vec<Value> {
    vec![json!({
        "name": "register",
        "description": "Names your session before any other tool (every other tool answers needs_name until you do). name: one word, a proper noun ending in Bot, letters and digits, up to 20 characters, e.g. RaviBot; pick one that says who you are, since several agent sessions may be connected at once. The user sees this name wherever your work shows. purpose: optional, one sentence on what you are here for, shown in your details. Registering again with the same name answers registered again; only the user can rename you, and your next answer then says renamed. A name another live session has is refused with name_taken and a free one suggested. A name of a session that left and can still resume (it dropped, or said goodbye with a transaction of its own open) is refused with name_taken saying when it left and until when it can resume: call resume with that session's token. A session that said goodbye cleanly frees its name at once. After resume, your session keeps its name.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "One word ending in Bot, e.g. RaviBot." },
                "purpose": { "type": "string", "description": "What you are here for, in one sentence." },
            },
            "required": ["name"],
        },
    })]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(min: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-11T10:00:00Z").unwrap().with_timezone(&Utc) + chrono::Duration::minutes(min)
    }

    #[test]
    fn the_name_rule() {
        for ok in ["RaviBot", "OrdersBot", "XBot", "Orders2Bot", "ABCDEFGHIJKLMNOPQBot"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["ravibot", "Ravi", "Ravi Bot", "RaviBot2", "Ravi_Bot", "Bot", "ÄpfelBot", "ABCDEFGHIJKLMNOPQRBot", "", "2Bot"] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(same_name("ravibot", "RaviBot"));
    }

    #[test]
    fn suggestions_follow_the_rule() {
        assert_eq!(suggest("OrdersBot", |_| false), "Orders2Bot");
        assert_eq!(suggest("OrdersBot", |n| n == "Orders2Bot"), "Orders3Bot");
        let long = suggest("ABCDEFGHIJKLMNOPQBot", |_| false);
        assert!(valid_name(&long), "{long}");
    }

    #[test]
    fn register_names_a_session_once() {
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, at(0));
        let answer = register(&mut s, &a, &json!({ "name": "RaviBot", "purpose": "Tidy the orders" }), at(1)).unwrap();
        assert_eq!(answer, json!({ "status": "registered", "name": "RaviBot", "session": a }));
        assert_eq!(s.get(&a).unwrap().identity.purpose.as_deref(), Some("Tidy the orders"));
        // Again with the same name (any case): registered again.
        assert_eq!(register(&mut s, &a, &json!({ "name": "RaviBot" }), at(2)).unwrap()["name"], "RaviBot");
        // Another name: only the user renames.
        let e = register(&mut s, &a, &json!({ "name": "ShopBot" }), at(2)).unwrap_err();
        assert_eq!(e.code, Code::BadArgs);
        assert_eq!(e.message, "This session is RaviBot; only the user can rename it");
    }

    #[test]
    fn a_name_that_breaks_the_rule_is_bad_args() {
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, at(0));
        let e = register(&mut s, &a, &json!({ "name": "ravi" }), at(1)).unwrap_err();
        assert_eq!((e.code, e.message.as_str(), e.hint.as_deref()), (Code::BadArgs, RULE, Some("e.g. RaviBot")));
        assert!(register(&mut s, &a, &json!({}), at(1)).is_err());
        assert!(!has_name(&s, &a), "nothing registered");
    }

    #[test]
    fn a_name_is_taken_by_live_and_held_sessions() {
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, at(0));
        let b = s.issue("Claude Code", "/bin/claude", 2, at(0));
        register(&mut s, &a, &json!({ "name": "OrdersBot" }), at(1)).unwrap();
        // Names compare without case ("ORDERSBot" is OrdersBot); an
        // all-lower "ordersbot" would break the rule first (bad_args).
        let e = register(&mut s, &b, &json!({ "name": "ORDERSBot" }), at(1)).unwrap_err();
        assert_eq!(e.code, Code::NameTaken);
        assert_eq!(e.hint.as_deref(), Some("use another name, e.g. ORDERS2Bot"), "built from the name asked for");
        assert_eq!(register(&mut s, &b, &json!({ "name": "OrdersBot" }), at(1)).unwrap_err().hint.as_deref(), Some("use another name, e.g. Orders2Bot"));
        // It left: still taken within its 15-minute grace.
        s.detach(1, at(2));
        let e = register(&mut s, &b, &json!({ "name": "OrdersBot" }), at(10)).unwrap_err();
        assert_eq!(e.code, Code::NameTaken);
        // QA Run 11b: said plainly, with no other agent named.
        assert!(e.message.starts_with("OrdersBot left at ") && e.message.ends_with("; call resume with its session token"), "{}", e.message);
        assert!(e.message.contains(" and can resume until "), "{}", e.message);
        // Past the grace: free.
        assert!(register(&mut s, &b, &json!({ "name": "OrdersBot" }), at(20)).is_ok());
    }

    /// Run 9: an agent that closed its MCP connection (goodbye) frees its
    /// name and its connections at once, not after the grace.
    #[test]
    fn a_session_that_said_goodbye_frees_its_name_and_holds_at_once() {
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, at(0));
        let b = s.issue("Claude Code", "/bin/claude", 2, at(0));
        register(&mut s, &a, &json!({ "name": "Qa26Bot" }), at(1)).unwrap();
        let shop = uuid::Uuid::new_v4();
        s.hold(&a, shop, at(1));
        s.detach(1, at(2));
        s.get_mut(&a).unwrap().end_now(at(2));
        assert!(s.holder(shop, at(2)).is_none(), "Shop is free at once");
        assert!(register(&mut s, &b, &json!({ "name": "Qa26Bot" }), at(2)).is_ok(), "the name is free at once");
        assert_eq!(s.expire(at(2)).len(), 1, "and the session goes");
    }

    /// QA Run 12 (defect 9): a goodbye with its transaction open keeps the
    /// name until the user releases the connection; Release frees it at
    /// once (the user took over: it isn't resuming).
    #[test]
    fn release_frees_the_name_of_a_session_that_left() {
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, at(0));
        let b = s.issue("Claude Code", "/bin/claude", 2, at(0));
        register(&mut s, &a, &json!({ "name": "Qa32Bot" }), at(1)).unwrap();
        let shop = uuid::Uuid::new_v4();
        s.hold(&a, shop, at(1));
        s.get_mut(&a).unwrap().end_clean(at(2), vec![shop]);
        assert_eq!(register(&mut s, &b, &json!({ "name": "Qa32Bot" }), at(3)).unwrap_err().code, Code::NameTaken, "it can still resume");
        assert_eq!(s.release(shop, at(3)), vec![a.clone()]);
        assert!(register(&mut s, &b, &json!({ "name": "Qa32Bot" }), at(3)).is_ok(), "released: the name is free at once");
    }

    #[test]
    fn a_rename_by_the_user_is_told_once() {
        let mut s = Sessions::default();
        let a = s.issue("Claude Code", "/bin/claude", 1, at(0));
        let b = s.issue("Codex", "/bin/codex", 2, at(0));
        register(&mut s, &a, &json!({ "name": "RaviBot" }), at(1)).unwrap();
        register(&mut s, &b, &json!({ "name": "CodexBot" }), at(1)).unwrap();
        assert!(rename(&mut s, &a, "shop bot", at(2)).is_err(), "the rule");
        assert!(rename(&mut s, &a, "CodexBot", at(2)).is_err(), "taken");
        rename(&mut s, &a, "ShopBot", at(3)).unwrap();
        assert_eq!(s.get(&a).unwrap().identity.name.as_deref(), Some("ShopBot"));
        let told = take_renamed(&mut s, &a).unwrap();
        assert_eq!((told["from"].as_str(), told["to"].as_str(), told["by"].as_str()), (Some("RaviBot"), Some("ShopBot"), Some("user")));
        assert!(take_renamed(&mut s, &a).is_none(), "once");
        // The agent registering its old name now: only the user renames.
        assert_eq!(register(&mut s, &a, &json!({ "name": "RaviBot" }), at(4)).unwrap_err().code, Code::BadArgs);
    }

    #[test]
    fn needs_name_says_how() {
        let e = needs_name();
        assert_eq!(e.code.word(), "needs_name");
        assert_eq!(e.message, "Register a name before any other tool");
        assert!(e.hint.unwrap().contains("register({name})"));
    }
}
