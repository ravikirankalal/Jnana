//! Phase 20 (EP5): a macOS notification when an agent waits for the user
//! while Jnana is in the background: a write to approve, a commit it waits
//! on (wait_transaction, a held write), a dialog. One per waiting step (a
//! step that waits again later gets a new one), none while Jnana is in
//! front, withdrawn once it is answered or cancelled or the agent leaves.
//! No sound. Preferences › Agents › "Notify me when an agent waits for
//! me", on by default.
//!
//! Pure: the workspace gathers the [`Wait`]s every second and posts and
//! withdraws what [`Notices::step`] says, through GPUI's system
//! notifications (UNUserNotificationCenter on macOS; nothing is posted
//! where the platform has none).

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

/// The tag of every wait notification starts with this.
pub const TAG: &str = "jnana-wait:";

/// Something an agent waits on the user for now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    /// Unique per wait: what waits, and since when (so waiting again later
    /// is a new wait).
    pub key: String,
    pub connection: Uuid,
    /// Its step's entry in the Agent panel, to select on a click.
    pub entry: Option<usize>,
    pub title: String,
    pub body: String,
    /// What it waits for (header line 2 says it, board LN).
    pub kind: WaitKind,
    /// The agent that waits, by its shown name (none for a client).
    pub agent: Option<String>,
}

/// What an agent waits on the user for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaitKind {
    /// Allow or Deny a write (its card).
    Ok,
    /// Commit or Roll back (the Commit bar).
    Commit,
    /// A dialog: agent mode, a client asking to connect.
    #[default]
    Dialog,
}

impl Wait {
    pub fn tag(&self) -> String {
        format!("{TAG}{}", self.key)
    }
}

/// What to do now.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub post: Vec<Wait>,
    /// Tags to withdraw.
    pub withdraw: Vec<String>,
}

/// The notifications posted, and the waits the user already saw (they
/// began or went on while Jnana was in front: never posted later).
#[derive(Default)]
pub struct Notices {
    posted: HashMap<String, Wait>,
    seen: HashSet<String>,
}

impl Notices {
    /// The waits now, whether Jnana's window is the active one, and the
    /// preference: what to post and what to withdraw.
    pub fn step(&mut self, waits: &[Wait], active: bool, enabled: bool) -> Step {
        let now: HashSet<&str> = waits.iter().map(|w| w.key.as_str()).collect();
        let mut step = Step::default();
        // Answered, cancelled, the agent left (or the preference went off):
        // its notification goes.
        let gone: Vec<String> = self.posted.keys().filter(|k| !enabled || !now.contains(k.as_str())).cloned().collect();
        for key in gone {
            if let Some(w) = self.posted.remove(&key) {
                step.withdraw.push(w.tag());
            }
        }
        self.seen.retain(|k| now.contains(k.as_str()));
        for w in waits {
            if active {
                // In front: the user sees it in Jnana.
                self.seen.insert(w.key.clone());
                continue;
            }
            if enabled && !self.posted.contains_key(&w.key) && !self.seen.contains(&w.key) {
                self.posted.insert(w.key.clone(), w.clone());
                step.post.push(w.clone());
            }
        }
        step
    }

    /// The wait a clicked notification is for, by its tag.
    pub fn wait_of(&self, tag: &str) -> Option<&Wait> {
        let key = tag.strip_prefix(TAG)?;
        self.posted.get(key)
    }
}

/// "RaviBot is waiting for your OK" / "Hold orders past due (step 16), a
/// write on postgres on localhost. Allow or Deny in Terminal 2." (EP5).
pub fn ok_words(agent: &str, what: &str, step: Option<u32>, dry: bool, connection: &str, place: &str) -> (String, String) {
    let step = step.map(|s| format!(" (step {s})")).unwrap_or_default();
    let kind = if dry { "a dry run" } else { "a write" };
    (format!("{agent} is waiting for your OK"), format!("{what}{step}, {kind} on {connection}. Allow or Deny in {place}."))
}

/// "RaviBot is waiting for your Commit" / "Its transaction on postgres on
/// localhost is open (1 write). Commit or Roll back in Terminal 2." (EP5).
pub fn commit_words(agent: &str, connection: &str, writes: Option<usize>, place: &str) -> (String, String) {
    let writes = match writes {
        Some(1) => " (1 write)".to_string(),
        Some(n) if n > 0 => format!(" ({n} writes)"),
        _ => String::new(),
    };
    (format!("{agent} is waiting for your Commit"), format!("Its transaction on {connection} is open{writes}. Commit or Roll back in {place}."))
}

/// "RaviBot asks to turn on agent mode" / "On postgres on localhost.
/// Answer in Jnana." (EP5).
pub fn agent_mode_words(agent: &str, connection: &str) -> (String, String) {
    (format!("{agent} asks to turn on agent mode"), format!("On {connection}. Answer in Jnana."))
}

/// A client asking to connect (the allow-client dialog).
pub fn client_words(client: &str) -> (String, String) {
    (format!("{client} asks to connect to Jnana"), "Allow or Don’t allow in Jnana.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(key: &str) -> Wait {
        Wait { key: key.into(), connection: Uuid::nil(), entry: Some(3), title: "RaviBot is waiting for your OK".into(), body: "b".into(), kind: WaitKind::Ok, agent: Some("RaviBot".into()) }
    }

    #[test]
    fn one_per_wait_only_in_the_background_and_withdrawn_when_answered() {
        let mut n = Notices::default();
        let a = wait("ok:16@18:20:01");
        // In front: nothing posted, and it stays unposted once Jnana goes
        // behind (the user saw it).
        assert_eq!(n.step(std::slice::from_ref(&a), true, true), Step::default());
        assert_eq!(n.step(std::slice::from_ref(&a), false, true), Step::default());
        // Answered: nothing to withdraw (none was posted).
        assert_eq!(n.step(&[], false, true), Step::default());
        // A new wait while behind: posted once.
        let b = wait("ok:17@18:25:00");
        let s = n.step(std::slice::from_ref(&b), false, true);
        assert_eq!(s.post, vec![b.clone()]);
        assert!(n.step(std::slice::from_ref(&b), false, true).post.is_empty(), "one per wait");
        assert!(n.step(std::slice::from_ref(&b), true, true).withdraw.is_empty(), "coming forward withdraws nothing by itself");
        assert_eq!(n.wait_of(&b.tag()).and_then(|w| w.entry), Some(3), "a click finds its step");
        // Answered (or cancelled, or the agent left): withdrawn.
        let s = n.step(&[], false, true);
        assert_eq!(s.withdraw, vec![b.tag()]);
        assert!(n.wait_of(&b.tag()).is_none());
        // The same step waiting again later is a new wait: a new one.
        let again = wait("ok:17@18:40:00");
        assert_eq!(n.step(std::slice::from_ref(&again), false, true).post.len(), 1);
    }

    #[test]
    fn the_preference_off_posts_none_and_withdraws_what_was_posted() {
        let mut n = Notices::default();
        let a = wait("commit:t2@18:20");
        assert_eq!(n.step(std::slice::from_ref(&a), false, true).post.len(), 1);
        let s = n.step(std::slice::from_ref(&a), false, false);
        assert_eq!(s.withdraw, vec![a.tag()]);
        assert!(s.post.is_empty());
        let b = wait("commit:t2@18:30");
        assert!(n.step(std::slice::from_ref(&b), false, false).post.is_empty());
    }

    #[test]
    fn the_words_are_the_canvas() {
        assert_eq!(
            ok_words("RaviBot", "Hold orders past due", Some(16), false, "postgres on localhost", "Terminal 2"),
            ("RaviBot is waiting for your OK".to_string(), "Hold orders past due (step 16), a write on postgres on localhost. Allow or Deny in Terminal 2.".to_string())
        );
        assert_eq!(
            commit_words("RaviBot", "postgres on localhost", Some(1), "Terminal 2"),
            ("RaviBot is waiting for your Commit".to_string(), "Its transaction on postgres on localhost is open (1 write). Commit or Roll back in Terminal 2.".to_string())
        );
        assert_eq!(agent_mode_words("RaviBot", "postgres on localhost"), ("RaviBot asks to turn on agent mode".to_string(), "On postgres on localhost. Answer in Jnana.".to_string()));
    }
}
