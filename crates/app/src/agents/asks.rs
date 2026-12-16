//! The questions Jnana has up for the user on an agent's behalf (phase 14b,
//! never silent): the tool doesn't wait on a dialog. It answers at once
//! with `{ status: "needs_user", needs, … }` while the dialog stays up;
//! calling again picks it up (allowed, declined, or still asking). With
//! another dialog in front, nothing is stacked on it: `needs: "dialog_open"`.
//! Since board AN (16 Dec) the only such question is the first connect's
//! "Allow {agent} to use Jnana?" (`needs: "allow_client"`): there is no
//! agent mode.

use std::collections::HashSet;

use gpui_kit::Global;
use serde_json::{Value, json};

use super::errors::{AgentError, Code, err};

/// How soon the agent should call again, in a `needs_user` answer.
pub const RETRY_AFTER_MS: u64 = 3_000;

/// `{ status: "needs_user", needs, message, retry_after_ms }` (14b).
pub fn needs_user(needs: &str, message: impl Into<String>) -> Value {
    json!({ "status": "needs_user", "needs": needs, "message": message.into(), "retry_after_ms": RETRY_AFTER_MS })
}

/// The hello's refusal while the user hasn't answered (its hint carries
/// `needs`); the bridge turns it back into [`needs_user`].
pub fn needs_error(needs: &str, message: impl Into<String>) -> AgentError {
    err(Code::NeedsUser, message).hint(format!("needs: {needs}; call again after {RETRY_AFTER_MS} ms"))
}

/// A hello's `needs_user` refusal as the agent hears it: the one answer
/// shape (`None` for any other refusal).
pub fn needs_answer(e: &AgentError) -> Option<Value> {
    if e.code != Code::NeedsUser {
        return None;
    }
    let needs = e.hint.as_deref()?.strip_prefix("needs: ")?.split(';').next()?.trim();
    Some(needs_user(needs, e.message.clone()))
}

/// What a question to the user is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Not asked (or answered yes, or the answer was collected).
    New,
    /// The dialog is up.
    Asking,
    /// The user said no; the next call hears it once.
    Declined,
}

/// The questions Jnana has up for the user, by key (`client:<name>\n<path>`).
#[derive(Default, Debug)]
pub struct Asks {
    asking: HashSet<String>,
    declined: HashSet<String>,
}

impl Global for Asks {}

impl Asks {
    /// Where `key` is at; a decline is collected (the next call asks again).
    pub fn check(&mut self, key: &str) -> Ask {
        if self.declined.remove(key) {
            Ask::Declined
        } else if self.asking.contains(key) {
            Ask::Asking
        } else {
            Ask::New
        }
    }

    pub fn start(&mut self, key: &str) {
        self.declined.remove(key);
        self.asking.insert(key.to_string());
    }

    /// The user answered `key`'s dialog.
    pub fn answered(&mut self, key: &str, yes: bool) {
        self.asking.remove(key);
        if !yes {
            self.declined.insert(key.to_string());
        }
    }

    /// The questions up now, by key (phase 20: a notification while Jnana
    /// is behind).
    pub fn asking(&self) -> impl Iterator<Item = &str> {
        self.asking.iter().map(String::as_str)
    }

    /// The dialog went without an answer (the window closed): ask again.
    pub fn forget(&mut self, key: &str) {
        self.asking.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_user_has_the_one_shape() {
        let v = needs_user("allow_client", "Jnana asks the user");
        assert_eq!(v["status"], "needs_user");
        assert_eq!(v["needs"], "allow_client");
        assert_eq!(v["message"], "Jnana asks the user");
        assert_eq!(v["retry_after_ms"], json!(RETRY_AFTER_MS));
    }

    #[test]
    fn the_hello_s_refusal_reads_back_as_needs_user() {
        let e = needs_error("allow_client", "Jnana asks the user to allow Claude Code");
        assert_eq!(e.code, Code::NeedsUser);
        // Through the socket and back, as the bridge reads it.
        let back = AgentError::from_text(&e.text());
        let v = needs_answer(&back).unwrap();
        assert_eq!(v["status"], "needs_user");
        assert_eq!(v["needs"], "allow_client");
        assert_eq!(v["message"], "Jnana asks the user to allow Claude Code");
        assert_eq!(needs_answer(&needs_error("dialog_open", "x")).unwrap()["needs"], "dialog_open");
        assert!(needs_answer(&err(Code::Declined, "no")).is_none());
        assert!(needs_answer(&err(Code::NeedsUser, "an earlier write waits")).is_none(), "a tab's needs_user stays a refusal");
    }

    #[test]
    fn asking_again_picks_the_dialog_up() {
        let mut a = Asks::default();
        let key = "client:Claude Code\n/usr/local/bin/claude";
        assert_eq!(a.check(key), Ask::New);
        a.start(key);
        assert_eq!(a.check(key), Ask::Asking, "no second dialog");
        assert_eq!(a.check(key), Ask::Asking);
        a.answered(key, false);
        assert_eq!(a.check(key), Ask::Declined, "the next call hears the no");
        assert_eq!(a.check(key), Ask::New, "once: after that Jnana may ask again");
        a.start(key);
        a.answered(key, true);
        assert_eq!(a.check(key), Ask::New, "a yes leaves nothing behind");
        a.start(key);
        a.forget(key);
        assert_eq!(a.check(key), Ask::New, "a dialog gone without an answer is asked again");
    }
}
