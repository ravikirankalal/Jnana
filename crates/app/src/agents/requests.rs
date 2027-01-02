//! Phase 14b: requests. With `async: true`, a tool that waits for the user
//! (`ask_to_run`, `run` waiting for an approval,
//! `table_edit`, `wait_transaction`) answers at once with `{ request: "r7", status:
//! "pending" }` and goes on waiting in Jnana; `wait { request }` collects its
//! normal answer, and `requests {}` lists the open ones.
//!
//! A request belongs to the agent session (14j), not to the socket: it
//! keeps waiting while the agent is disconnected within the grace, and the
//! session's next client (resumed, or through `resume`) collects it. It
//! goes with the session when the session expires, and with Jnana when it
//! quits (requests aren't saved).

use chrono::{DateTime, Utc};
use gpui_kit::WeakEntity;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

use super::errors::{AgentError, Code, bad_args, err};
use super::sessions::clock;

/// The tools that may run as a request.
pub const ASYNC_TOOLS: [&str; 4] = ["ask_to_run", "run", "table_edit", "wait_transaction"];

/// Whether `tool` with `args` runs as a request.
pub fn wants_request(tool: &str, args: &Value) -> bool {
    ASYNC_TOOLS.contains(&tool) && args.get("async").and_then(Value::as_bool) == Some(true)
}

/// The `async` property of those tools' schemas.
pub fn async_schema() -> Value {
    json!({ "type": "boolean", "description": "Return a request at once while it waits for the user in Jnana; collect its answer with wait { request }. Default false: the call waits." })
}

/// One request.
#[derive(Clone, Debug)]
pub struct Request {
    pub id: String,
    /// The agent session it belongs to.
    pub token: String,
    pub tool: String,
    pub started: DateTime<Utc>,
    /// Its answer, once the tool finished.
    pub done: Option<Result<Value, AgentError>>,
    /// Its statement is known to have been sent. Without this it is never
    /// said to have been: it waits (a card, the Run box, the user's
    /// transaction, a dialog) or never got that far.
    pub sent: bool,
    /// The terminal and statement an `ask_to_run` was put in the prompt as.
    pub asked: Option<(WeakEntity<TerminalTab>, String)>,
}

/// What `wait` finds.
#[derive(Debug, PartialEq)]
pub enum Found {
    Pending,
    Done(Result<Value, AgentError>),
}

/// The open (and finished, not yet collected) requests of every session.
#[derive(Default, Debug)]
pub struct Requests {
    next: u64,
    list: Vec<Request>,
}

impl Requests {
    /// A new request of session `token` for `tool`: its id ("r1", "r2"…).
    pub fn open(&mut self, token: &str, tool: &str, now: DateTime<Utc>) -> String {
        self.next += 1;
        let id = format!("r{}", self.next);
        self.list.push(Request { id: id.clone(), token: token.to_string(), tool: tool.to_string(), started: now, done: None, sent: false, asked: None });
        id
    }

    /// The tool behind request `id` finished.
    pub fn finish(&mut self, id: &str, answer: Result<Value, AgentError>) {
        if let Some(r) = self.list.iter_mut().find(|r| r.id == id) {
            r.done = Some(answer);
        }
    }

    /// Request `id`, while it is not collected (with it goes what is noted
    /// of it, and with its session).
    pub fn get(&self, id: &str) -> Option<&Request> {
        self.list.iter().find(|r| r.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Request> {
        self.list.iter_mut().find(|r| r.id == id)
    }

    /// Request `id` for session `token`: still pending, or its answer
    /// (collected: it goes). Unknown, or another session's: refused.
    pub fn take(&mut self, id: &str, token: &str) -> Result<Found, AgentError> {
        let Some(at) = self.list.iter().position(|r| r.id == id) else {
            return Err(bad_args("request", format!("no request {id}: it was collected already, or Jnana restarted (requests don't survive a restart)"))
                .hint("argument: request; requests lists your open ones"));
        };
        if self.list[at].token != token {
            return Err(err(Code::NotYours, format!("request {id} is another agent session's")));
        }
        if self.list[at].done.is_none() {
            return Ok(Found::Pending);
        }
        let r = self.list.remove(at);
        Ok(Found::Done(r.done.expect("done")))
    }

    /// Session `token`'s requests, for `requests {}` and the resume answer.
    pub fn of_session(&self, token: &str) -> Vec<Value> {
        self.list
            .iter()
            .filter(|r| r.token == token)
            .map(|r| json!({ "request": r.id, "tool": r.tool, "status": if r.done.is_some() { "done" } else { "pending" }, "since": clock(r.started) }))
            .collect()
    }

    /// `resume` moved the client from session `from` into `to`.
    pub fn move_session(&mut self, from: &str, to: &str) {
        for r in self.list.iter_mut().filter(|r| r.token == from) {
            r.token = to.to_string();
        }
    }

    /// Session `token` expired: its requests go.
    pub fn drop_session(&mut self, token: &str) {
        self.list.retain(|r| r.token != token);
    }
}

/// The answer a tool gives at once when it runs as a request.
pub fn pending(id: &str) -> Value {
    json!({ "request": id, "status": "pending", "hint": "collect it with wait { request }" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(min: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-08T11:00:00Z").unwrap().with_timezone(&Utc) + chrono::Duration::minutes(min)
    }

    #[test]
    fn a_request_is_pending_then_collected_once() {
        let mut r = Requests::default();
        let id = r.open("as_a", "ask_to_run", at(0));
        assert_eq!(id, "r1");
        assert_eq!(r.open("as_a", "run", at(0)), "r2");
        assert_eq!(r.take(&id, "as_a").unwrap(), Found::Pending);
        assert_eq!(r.of_session("as_a")[0]["status"], "pending");
        r.finish(&id, Ok(json!({ "answer": "yes" })));
        assert_eq!(r.of_session("as_a")[0]["status"], "done");
        assert_eq!(r.take(&id, "as_a").unwrap(), Found::Done(Ok(json!({ "answer": "yes" }))));
        assert_eq!(r.take(&id, "as_a").unwrap_err().code, Code::BadArgs, "collected once");
    }

    #[test]
    fn a_request_is_its_session_s() {
        let mut r = Requests::default();
        let id = r.open("as_a", "ask_to_run", at(0));
        assert_eq!(r.take(&id, "as_b").unwrap_err().code, Code::NotYours);
        // resume moves it with the client.
        r.move_session("as_a", "as_b");
        assert_eq!(r.take(&id, "as_b").unwrap(), Found::Pending);
        assert!(r.of_session("as_a").is_empty());
        // The session expired: it goes.
        r.drop_session("as_b");
        assert!(r.take(&id, "as_b").is_err());
    }

    #[test]
    fn only_the_waiting_tools_run_as_requests() {
        assert!(wants_request("ask_to_run", &json!({ "async": true })));
        assert!(wants_request("wait_transaction", &json!({ "async": true })));
        assert!(!wants_request("ask_to_run", &json!({})), "blocking by default (decision 3)");
        assert!(!wants_request("ask_user", &json!({ "async": true })), "ask_user is gone (17-0)");
        assert!(!wants_request("describe", &json!({ "async": true })));
        assert_eq!(pending("r3")["status"], "pending");
    }
}
