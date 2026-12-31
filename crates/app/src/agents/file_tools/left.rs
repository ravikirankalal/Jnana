//! What a file run's answer says when the user closed its tab (or
//! disconnected) while it went on: what became of each statement, what wasn't
//! sent and what to do next, with the status and the counts agreeing.
//!
//! Not here: noticing it (`segments.rs`), the list of what wasn't sent
//! (`unsent.rs`), a tab closed before the run began (`run_file.rs`).

use gpui_kit::{App, Entity};
use jnana_query::{Left, QueryTab};
use serde_json::{Value, json};

use super::file_run::FileRun;
use crate::agents::Target;
use crate::agents::errors::Code;

/// What the user did, as a sentence's start.
fn did(left: Left) -> &'static str {
    match left {
        Left::TabClosed => "The user closed the file's tab",
        Left::Disconnected => "The user closed the connection, which closed the file's tab,",
    }
}

/// What the agent can do now.
fn next(left: Left) -> &'static str {
    match left {
        Left::TabClosed => "The tab is closed: open_file opens the file again. Check the data before you run again anything that changes it.",
        Left::Disconnected => "The tab and the connection are closed: ask the user before you go on there, and check the data before you run again anything that changes it.",
    }
}

/// Each `why` in `not_run` after the user left.
pub(super) fn not_sent_why(left: Option<Left>) -> &'static str {
    match left {
        Some(Left::Disconnected) => "not sent: the user closed the connection before its turn",
        _ => "not sent: the user closed the file's tab before its turn",
    }
}

/// Whether the user's window no longer holds `file`: they closed its tab or
/// disconnected its connection.
pub(super) fn tab_closed(file: &Entity<QueryTab>, t: &Target, cx: &App) -> bool {
    t.startup.read(cx).workspace().is_some_and(|w| !w.read(cx).shared_files(cx).contains(file))
}

/// Why a card asked for a file was withdrawn when its tab closed.
pub(super) const TAB_CLOSED_WHY: &str = "the user closed the file's tab";

/// The answer when the tab closed after the card and before the run: `chosen`
/// are the statements asked for.
pub(super) fn closed_before_the_run(chosen: Vec<Value>) -> Value {
    json!({
        "status": "cancelled",
        "message": "The user closed the file's tab (or its connection) before anything in the file was sent: nothing reached the server, and nothing will be sent later.",
        "not_run": chosen,
        "next": next(Left::TabClosed),
    })
}

/// Whether `error` is the server's answer to a cancel.
fn cancelled(error: &str) -> bool {
    let lower = error.to_lowercase();
    ["57014", "canceling statement due to user request", "1317", "query execution was interrupted", "ora-01013", "user requested cancel"].iter().any(|m| lower.contains(m))
}

/// Rewrites `out`, the answer built from `all`, for a run the user cut short.
/// `had_txn`: a transaction was open in the tab when the run began.
pub(super) fn say_left(out: &mut Value, left: Left, all: &FileRun, had_txn: bool) {
    // A dropped connection says it in its messages, not in the receipt.
    let lost = all.messages.iter().any(|m| m["tone"] == "unknown");
    let (mut stopped, mut unknown, mut failed) = (Vec::new(), Vec::new(), 0);
    if let Some(statements) = out["statements"].as_array_mut() {
        for (s, ran) in statements.iter_mut().zip(&all.ran) {
            let number = ran.statement.map_or(1, |ix| ix + 1);
            let error = ran.error_text.as_deref().unwrap_or_default();
            match ran.body {
                // A COMMIT stopped with its outcome unknown: never "cancelled".
                "error" if jnana_db::commit_is_unknown(error) => {
                    s["status"] = json!("unknown");
                    s["message"] = json!(error);
                    unknown.push(number);
                }
                "error" if ran.cancelled_here || cancelled(error) => {
                    s["status"] = json!("cancelled");
                    s["message"] = match ran.cancelled_here {
                        // Jnana's own words: the server was told nothing.
                        true => json!(format!("{error} The user closed its tab.")),
                        false => json!("Cancelled on the server: the user closed its tab."),
                    };
                    stopped.push(number);
                }
                "error" if !lost => failed += 1,
                "pending" | "error" => {
                    s["status"] = json!("unknown");
                    s["message"] = json!("Jnana asked the server to cancel it and has no answer: it may still be running, or have taken effect.");
                    unknown.push(number);
                }
                _ => {}
            }
        }
    }
    let not_run = out["not_run"].as_array().map_or(0, Vec::len);
    let mut said = match (unknown.first(), stopped.first()) {
        (Some(n), _) => format!("{} while statement {n} was running. Jnana asked the server to cancel it, but how it ended isn't known.", did(left)),
        (None, Some(n)) => format!("{} while statement {n} was running, and the server cancelled it.", did(left)),
        (None, None) if all.ran.is_empty() => format!("{} before anything was sent: nothing reached the server.", did(left)),
        (None, None) => format!("{} while the file ran. The statements listed had ended before a cancel reached them.", did(left)),
    };
    if not_run > 0 {
        said.push_str(" The statements in not_run were not sent and won't be.");
    }
    if had_txn {
        said.push_str(" A transaction was open in the tab: closing it ends the transaction, by the user's Commit or Roll back. Check what is saved.");
    }
    if !unknown.is_empty() {
        out["status"] = json!("unknown");
        // Never read as a success.
        out["error"] = json!({ "code": Code::Disconnected.word(), "message": said });
    } else if !stopped.is_empty() || not_run > 0 {
        out["status"] = json!("cancelled");
    }
    if unknown.is_empty() && failed == 0
        && let Some(o) = out.as_object_mut()
    {
        o.remove("error");
    }
    out["running"] = json!(false);
    if all.ran.is_empty() {
        out["nothing_sent"] = json!(true);
    }
    out["failed"] = json!(failed);
    out["cancelled"] = json!(stopped.len());
    out["message"] = json!(said);
    out["next"] = json!(next(left));
}
