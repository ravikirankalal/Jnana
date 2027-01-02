//! AI agents over MCP, in every build (docs/AGENTS.md). Off until the user
//! turns on Preferences › Agents › Let agents connect.
//!
//! - `jnana --mcp` ([`bridge`]) is the MCP server an agent starts. It keeps
//!   one connection to the running Jnana on `<config dir>/agent.sock`
//!   (mode 0600) and introduces the client by the name it gave.
//! - Jnana knows the program on the other end from the operating system
//!   ([`peer`]). A client it doesn't know by name and program is shown to the
//!   user, who allows it or not; allowed clients are kept in Preferences.
//! - Each request runs on the UI thread ([`tools`]): an agent sees the
//!   connections its access allows and works in terminal tabs of its own,
//!   whose sessions carry its name (Activity) and are read-only where its
//!   access is.
//!
//! This file owns the hub's data (`Hub`, `Client`, `Live`) and re-exports
//! what the rest of the app uses; each responsibility lives in a child:
//! - `hub_clients.rs`: clients and sessions (come in, resume, leave, expire).
//! - `hub_tabs.rs`: a session's terminals, files and handles.
//! - `hub_holds.rs`: which session holds which connection.
//! - `hold_api.rs`: the hold functions the rest of the app calls.
//! - `labels.rs`: the names the user knows agents by.
//! - `socket.rs`: the socket, its threads and protocol lines.
//! - `service.rs`: start, the Preferences switch and the job loop.
//! - `hello.rs`: a client coming in (its hello, the allow dialog, the
//!   connect news).
//! - `status_pill.rs`: the status bar's connected pill.
//! - `tab_return.rs`: a tab a call needs that isn't there, brought back.
//! - `test_hooks.rs`: headless-test hooks (test builds only).
//!
//! Not here: any of the above's code; add new behaviour to the child that
//! owns it, or a new child, not to this file.

pub mod access;
mod activity;
mod answers;
pub(crate) mod allow;
mod approval;
mod attention;
pub mod bridge;
mod check_tools;
pub(crate) mod closing;
pub(crate) mod asks;
mod catalog_tools;
pub mod code;
pub(crate) mod details;
mod collab_tools;
pub mod errors;
mod file_tools;
mod guides;
mod halt;
mod handles;
mod hello;
mod hold;
mod hold_api;
mod hub_clients;
mod hub_holds;
mod hub_tabs;
mod labels;
pub(crate) mod lock_wait;
pub mod identity;
mod names;
mod object_tools;
mod result_tools;
mod schema_tabs;
mod table_tools;
pub mod tab_state;
pub mod table_end;
mod peer;
mod prompts;
mod record;
pub mod reconnect;
pub(crate) mod release;
mod resume;
mod requests;
mod service;
mod session_state;
pub mod sessions;
mod socket;
mod status_pill;
pub(crate) mod tab_return;
#[cfg(any(test, feature = "test-support"))]
mod test_hooks;
mod unknown_args;
pub mod tools;
mod unsaved;
mod wait_tools;
pub(crate) mod wait_notify;

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui_kit::{AnyWindowHandle, Entity, Global, WeakEntity};
use jnana_terminal::TerminalTab;
use serde_json::Value;

use crate::Startup;

pub use hello::{ConnectedNews, connected_line};
pub use hold_api::{forget_terminal, holder, holds_terminal, is_finished, release, sync_holds, tabs_closed};
pub(crate) use hold_api::{check_hold, claim_file, hold_of, release_files_of};
pub(crate) use hub_tabs::file_held;
pub use labels::{rename_agent, shown_name};
pub(crate) use labels::{name_guest, name_of_agent, owner_name, register_call, terminal_owner};
pub use service::start;
pub(crate) use socket::GOODBYE;
pub(crate) use wait_tools::zero_is_unknown;
pub use status_pill::{any_connected, connected_elsewhere, disconnect, ever_connected, is_connected, status_pill};
pub(crate) use table_tools::user_stop;
#[cfg(test)]
pub(crate) use status_pill::status_wait_words;
pub use resume::retag;
pub(crate) use approval::cancel_approvals;

#[cfg(test)]
use hello::{ShownAs, dialog_words};
#[cfg(test)]
use hold_api::busy_line;
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub use status_pill::set_ever_connected_for_test;
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub use test_hooks::{
    answer_for_test, give_terminal_for_test, goodbye_for_test, hold_for_test, leave_for_test, next_answer_for_test, not_connected_for_test, note_commit_for_test,
    reconnect_connection_for_test, register_name_for_test, saved_step_for_test, app_state_for_test, run_state_for_test, tab_not_connected_for_test,
    call_tool_for_test, call_tool_told_for_test, connect_for_test, follow_registry_for_test, hold_by_another_for_test,
};

/// `<config dir>/agent.sock` (the config dir honours `JNANA_CONFIG_DIR`).
pub fn socket_path() -> anyhow::Result<PathBuf> {
    Ok(jnana_db::Store::default_dir()?.join("agent.sock"))
}

/// A connected client, numbered from 1 for this run of Jnana.
pub type ClientId = u64;

/// What a tool runs against.
#[derive(Clone)]
pub(crate) struct Target {
    pub window: AnyWindowHandle,
    pub startup: Entity<Startup>,
}

// ---------------------------------------------------------------------------
// The hub: the connected clients and their terminals (UI thread)
// ---------------------------------------------------------------------------

struct Client {
    id: ClientId,
    name: String,
    /// The program on the other end (its session is bound to it, 14j).
    path: String,
    /// A handle on its socket, to disconnect it.
    stream: UnixStream,
}

/// A session's open tabs (14j): its terminals, and the files it opened
/// (phase 9b: the tabs carry its strip).
#[derive(Default)]
struct Live {
    terminals: Vec<WeakEntity<TerminalTab>>,
    files: Vec<WeakEntity<jnana_query::QueryTab>>,
    /// 14g: its short handles (t1, f1…).
    book: handles::HandleBook,
}

/// The agents connected now, and their sessions (14j): terminals, files
/// and requests are the session's, not the socket's.
#[derive(Default)]
pub struct Hub {
    clients: Vec<Client>,
    next: ClientId,
    /// Set while Jnana listens; setting it to true stops the listener.
    stop: Option<Arc<AtomicBool>>,
    sessions: sessions::Sessions,
    /// Each session's tabs open now, by token.
    live: std::collections::HashMap<String, Live>,
    /// Tool calls running now (14m counts them with the clients).
    running: usize,
    /// 14m: the macOS activity while agents work.
    activity: Option<activity::ActivityGuard<Box<dyn activity::Activity>>>,
    /// A resumed session's answer, for the client's next tool answer.
    resumed: std::collections::HashMap<ClientId, Value>,
    /// The clients already told `app_state` (each connection of a session
    /// is a new client, so one is told again after a reconnect).
    told_state: std::collections::HashSet<ClientId>,
    /// 14b: requests started with `async: true`, by session.
    requests: requests::Requests,
    /// The terminals an agent opened (by entity id), and which agent: a
    /// released or left terminal still says who opened it (live retest 5:
    /// Release rewrote opened_by to "the user").
    opened_by_agent: std::collections::HashMap<u64, String>,
    /// QA D-A2: merges that moved a session's hold (and its tabs) since its
    /// last answer, by session token: (merged-away id, kept id). The next
    /// answer to that session says so, whatever handle it used.
    merged_since: std::collections::HashMap<String, Vec<(uuid::Uuid, uuid::Uuid)>>,
    /// Run 10: the registered name of a session that ended, by its program
    /// and each connection it held (and `None`): its rows keep that name
    /// after it left, never the program's ("Claude Code connected").
    left_names: std::collections::HashMap<(String, Option<uuid::Uuid>), String>,
    /// Board AG: an agent has connected since Jnana started. From then the
    /// Agent icon and panel stay on every connection for the rest of the
    /// run (grey while none is connected).
    ever_connected: bool,
    /// The client saying goodbye now (its leave is clean, not a drop).
    ending: Option<ClientId>,
}

struct GlobalHub(Entity<Hub>);
impl Global for GlobalHub {}

/// The schema a table name alone means on a connection with no session
/// (Postgres `public`, Oracle the user, MariaDB the database).
pub(crate) fn default_schema(p: &jnana_db::ConnectionProfile) -> String {
    file_tools::default_schema(p)
}

/// When this run of Jnana started (14j's "Jnana restarted at 16:49").
pub(crate) fn started_at() -> chrono::DateTime<chrono::Utc> {
    static START: std::sync::OnceLock<chrono::DateTime<chrono::Utc>> = std::sync::OnceLock::new();
    *START.get_or_init(chrono::Utc::now)
}

#[cfg(test)]
mod tests {
    /// 14i (canvas Busy): the Activity line when an agent is refused.
    #[test]
    fn a_refused_agent_leaves_the_busy_line() {
        let since = chrono::DateTime::parse_from_rfc3339("2026-12-08T11:22:00Z").unwrap().with_timezone(&chrono::Utc);
        let local = |min: i64| (since + chrono::Duration::minutes(min)).with_timezone(&chrono::Local).format("%H:%M %:z").to_string();
        assert_eq!(super::busy_line("Codex", "Claude Code", "Local Postgres", since, None), format!("Claude Code holds Local Postgres since {}, so nothing Codex asked ran here.", local(0)));
        // A holder that left: when it left and when it frees.
        let left = Some((since + chrono::Duration::minutes(1), since + chrono::Duration::minutes(16)));
        assert_eq!(
            super::busy_line("Claude Code", "Claude Code", "Local Oracle", since, left),
            format!("A Claude Code session that left at {} still holds Local Oracle (it frees at {}), so nothing Claude Code asked ran here.", local(1), local(16))
        );
    }

    /// 17g (decision 38): the first-connection dialog names an agent that
    /// registered first, with its program and folder; else the program.
    #[test]
    fn the_first_connection_dialog_names_a_registered_agent() {
        let named = super::dialog_words("Claude Code", &super::ShownAs { agent: Some("RaviBot".into()), folder: Some("/home/ravi/shop".into()) });
        assert_eq!(named.title, "Allow RaviBot to use Jnana?");
        assert_eq!(named.program_name, "Claude Code");
        // Board AN2: one sentence; the rest in the title's ⓘ.
        assert_eq!(named.what, "It can read any connection; each write asks you.");
        assert!(named.info.contains("It works in /home/ravi/shop."));
        assert!(named.info.contains("Change this later in Preferences › Agents."));
        assert!(!named.info.contains("agent mode") && !named.what.contains("agent mode"), "no agent mode anywhere");
        let plain = super::dialog_words("Claude Code", &super::ShownAs { agent: None, folder: None });
        assert_eq!(plain.title, "Allow Claude Code to use Jnana?");
        assert!(!plain.info.contains("It works in"));
    }

    /// Board AN3: every connect is told once, except the one right after
    /// the first connect's Allow (the dialog told it).
    #[test]
    fn each_connect_is_told_once_but_not_right_after_allow() {
        let mut news = super::ConnectedNews::default();
        news.connected("Claude Code", "/usr/local/bin/claude", "Qa21Bot".into());
        assert_eq!(news.take(), vec!["Qa21Bot".to_string()]);
        assert!(news.take().is_empty(), "told once");
        news.skip_next("Claude Code", "/usr/local/bin/claude");
        news.connected("Claude Code", "/usr/local/bin/claude", "Qa21Bot".into());
        assert!(news.take().is_empty(), "the Allow was the notice");
        news.connected("Claude Code", "/usr/local/bin/claude", "Qa21Bot".into());
        assert_eq!(news.take().len(), 1, "every connect after that");
        assert_eq!(super::connected_line("Qa21Bot"), "Qa21Bot connected");
    }
}
