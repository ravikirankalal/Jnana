//! What the agent does to a file on disk: `delete_file` (asks the user),
//! `move_file` and `rename_file`, and the one rule for where a file name may
//! point (`file_in`, inside the connection's Jnana folder).
//!
//! Not here: opening a file or table into a tab (`open.rs`), editing, saving
//! or running its text (the parent `file_tools.rs`, `run_file.rs`).

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_query::QueryTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{begin_step, calm_strip, changed_on_disk, file_connection_gone, finish, readable_file, show, tab_connection};
use crate::agent_steps::AgentState;
use crate::agents::errors::{AgentError, Code, bad_args, busy, err, still_opening, window_gone};
use crate::agents::tools::{Res, own_terminal, sleep, str_arg};
use crate::agents::{ClientId, Hub, Target};

/// 17l `delete_file`: asks the user, like a write, in the file's tab (opened
/// to ask when it isn't open): Don't delete (focused; Esc) or Delete, which
/// moves it to the system Trash. Always allow never covers it.
pub(super) async fn delete_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(120_000));
    // The file: one of its tabs, or a path in the connection's Jnana folder.
    let file = match str_arg(args, "path") {
        Some(name) if args.get("file").is_none_or(Value::is_null) => {
            let terminal = cx.update(|cx| own_terminal(client, args, cx))?;
            let connection: Uuid = cx.update(|cx| terminal.read(cx).connection());
            cx.update(|cx| crate::agents::check_hold(client, connection, cx))?;
            let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
            let path = file_in(&folder, name)?;
            if !path.exists() {
                return Err(err(Code::NoFile, format!("{name} doesn't exist in the connection's Jnana folder")));
            }
            let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
            cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &path, window, cx)))
                .map_err(window_gone)?
                .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?
        }
        _ => readable_file(client, args, t, cx)?,
    };
    show(&file, t, cx)?;
    if cx.update(|cx| file.read(cx).changed_on_disk()) {
        return Err(changed_on_disk(&file, "nothing was deleted", cx));
    }
    let (agent, label) = cx.update(|cx| {
        let h = Hub::global(cx).read(cx);
        (h.client_name(client).unwrap_or_default(), h.agent_label(client).unwrap_or_default())
    });
    let (shown, connection) = cx.update(|cx| {
        let tab = file.read(cx);
        let path = tab.file_path().map(Path::to_path_buf);
        let connection = tab.connection(cx);
        let shown = match (&path, connection) {
            (Some(p), Some(c)) => {
                let folder = crate::scripts::jnana_folder(c, cx);
                p.strip_prefix(&folder).unwrap_or(p).display().to_string()
            }
            (Some(p), None) => p.display().to_string(),
            _ => String::new(),
        };
        (shown, connection)
    });
    if let Some(c) = connection {
        cx.update(|cx| crate::agents::check_hold(client, c, cx))?;
    }
    let asked_at = Instant::now();
    let (tx, rx) = futures::channel::oneshot::channel::<jnana_query::DeleteAnswer>();
    let asked = cx
        .update_window(t.window, |_, window, cx| {
            file.update(cx, |f, cx| {
                f.ask_delete(&label, &shown, &reason, move |answer, _| {
                    let _ = tx.send(answer);
                }, window, cx)
            })
        })
        .map_err(window_gone)?;
    if let Err(refusal) = asked {
        let code = match refusal.code() {
            "unsaved_changes" => Code::UnsavedChanges,
            "no_file" => Code::NoFile,
            _ => Code::Busy,
        };
        return Err(err(code, refusal.message()));
    }
    let file_name = Path::new(&shown).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| shown.clone());
    let waiting = AgentState::Waiting(format!("Wants to delete {file_name}"));
    let (step, ix) = begin_step(client, &file, &format!("Wants to delete {file_name}"), &reason, "wants to delete this file. Delete or Don't delete.", waiting, cx)?;
    let _ = agent;
    // Waits as for a write; a tab closed while asking is no answer.
    let answer = {
        let mut rx = rx;
        let begun = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(Some(a)) => break a,
                Ok(None) => {}
                Err(_) => break jnana_query::DeleteAnswer::NoAnswer,
            }
            if begun.elapsed() > wait || cx.update(|cx| crate::agents::halt::run_over(args, cx)).is_some() {
                cx.update(|cx| file.update(cx, |f, cx| f.cancel_delete_ask(cx)));
                break rx.try_recv().ok().flatten().unwrap_or(jnana_query::DeleteAnswer::NoAnswer);
            }
            sleep(cx, Duration::from_millis(50)).await;
        }
    };
    // The connection went while the card waited: the user never answered it.
    if let Some(gone) = connection.and_then(|c| cx.update(|cx| crate::agents::closing::gone_since(c, asked_at, cx))) {
        finish(&file, ix, Some(format!("not run: {}", gone.why())), cx);
        return Ok(json!({ "step": step, "status": "not_run", "path": shown, "message": format!("The file was not deleted: {}.", gone.why()) }));
    }
    // Nor is a Delete taken for a code run that stopped or ended.
    if let Some(why) = cx.update(|cx| crate::agents::halt::run_over(args, cx))
        && !matches!(answer, jnana_query::DeleteAnswer::Deleted)
    {
        finish(&file, ix, Some(format!("not run: {why}")), cx);
        return Ok(json!({ "step": step, "status": "not_run", "path": shown, "message": format!("The file was not deleted: {why}.") }));
    }
    let status = answer.status();
    // The page says it in words ("No answer", not "No_answer"); the agent
    // gets the status. Lower case: the page matches "declined".
    finish(&file, ix, Some(answer.words().to_lowercase()), cx);
    let mut out = json!({ "step": step, "status": status, "path": shown });
    if let jnana_query::DeleteAnswer::Failed(why) = &answer {
        out["error"] = json!(why);
    }
    if let jnana_query::DeleteAnswer::Kept(why) = &answer {
        out["message"] = json!(format!("The user chose Delete, but {why}, so nothing was deleted. Look at it again (read_file), then call delete_file again if it should still go."));
    }
    Ok(out)
}

/// What `move_file` and `rename_file` change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Move,
    Rename,
}

/// Phase 23 `move_file { file | path, folder }` and `rename_file { file |
/// path, new_name }`: what the user's Move to… and Rename in Scripts do,
/// and refused where those refuse, plus where only an agent is refused:
/// outside the connection's Jnana folder, a name already taken there, a
/// file another agent works in, a file that is running. The file shows in
/// its tab, in front, and the change is a step there; open tabs follow it.
pub(super) fn move_or_rename(client: ClientId, args: &Value, t: &Target, change: Change, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let (arg, what) = match change {
        Change::Move => ("folder", "\"folder\" is required: a folder in the connection's Jnana folder, like reports/daily (\"\" for the Jnana folder itself)"),
        Change::Rename => ("new_name", "\"new_name\" is required: the file's new name, like weekly_totals.sql (.sql is added when you leave it out)"),
    };
    let target = args.get(arg).and_then(Value::as_str).map(str::trim).map(str::to_string).ok_or_else(|| bad_args(arg, what))?;
    // The file: a path in the Jnana folder, or one of the open tabs.
    let (from, connection, open) = match str_arg(args, "path") {
        Some(name) if args.get("file").is_none_or(Value::is_null) => {
            let (connection, _) = tab_connection(client, args, cx)?;
            let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
            let path = file_in(&folder, name)?;
            if !path.is_file() {
                return Err(err(Code::NoFile, format!("{name} doesn't exist in the connection's Jnana folder")));
            }
            (path, connection, None)
        }
        _ => {
            let file = readable_file(client, args, t, cx)?;
            if cx.update(|cx| file.read(cx).is_table_tab()) {
                return Err(bad_args("file", "a table tab is named after its table and has no file to move or rename"));
            }
            let (path, connection) = cx.update(|cx| (file.read(cx).file_path().map(Path::to_path_buf), file.read(cx).connection(cx)));
            let path = path.ok_or_else(|| err(Code::NoFile, "this tab has no file yet: save_file it with a path first"))?;
            (path, connection.ok_or_else(file_connection_gone)?, Some(file))
        }
    };
    cx.update(|cx| crate::agents::check_hold(client, connection, cx))?;
    let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
    let shown = |p: &Path| p.strip_prefix(&folder).unwrap_or(p).display().to_string();
    if !jnana_scripts::paths::is_inside(&from, &folder) {
        return Err(bad_args("file", format!("{} is outside the connection's Jnana folder ({}); the user can move it from Scripts", from.display(), folder.display())));
    }
    if jnana_scripts::read_table_header(&from).is_some() {
        return Err(bad_args("file", format!("{} is a table tab's script: it stays where its table's tab finds it", shown(&from))));
    }
    if let Some(other) = cx.update(|cx| Hub::global(cx).read(cx).file_held_by_other(client, &from, cx)) {
        return Err(err(Code::NotYours, format!("{other} is working in {}; it can be moved or renamed once {other} releases it", shown(&from))));
    }
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let tabs: Vec<Entity<QueryTab>> =
        cx.update(|cx| ws.read(cx).all_query_tabs().into_iter().filter(|q| q.read(cx).file_path().is_some_and(|p| p == from)).collect());
    if cx.update(|cx| tabs.iter().any(|q| q.read(cx).is_running())) {
        return Err(busy("the file is running; wait for it (or stop it) before moving or renaming it"));
    }
    // Both texts stay the user's to choose from, under the name they know; a
    // check still under way would not survive the path changing.
    if let Some(held) = cx.update(|cx| tabs.iter().find(|q| q.read(cx).changed_on_disk()).cloned()) {
        show(&held, t, cx)?;
        return Err(changed_on_disk(&held, "nothing was moved or renamed", cx));
    }
    // Where it goes, checked before anything shows.
    let dir = match change {
        Change::Move => {
            let rel = Path::new(target.trim_matches('/'));
            if rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
                return Err(bad_args("folder", format!("\"{target}\" isn't a folder inside the Jnana folder")));
            }
            let dir = folder.join(rel);
            if from.parent().is_some_and(|p| jnana_scripts::paths::same_path(p, &dir)) {
                return Err(bad_args("folder", format!("{} is already in {}", shown(&from), if dir == folder { "the Jnana folder".to_string() } else { shown(&dir) })));
            }
            if let Some(n) = from.file_name()
                && dir.join(n).exists()
            {
                return Err(bad_args("folder", format!("“{}” already exists in {}", n.to_string_lossy(), shown(&dir))));
            }
            Some(dir)
        }
        Change::Rename => {
            let new = jnana_scripts::paths::script_file_name(&target).ok_or_else(|| bad_args("new_name", "give a file name without slashes"))?;
            let to = from.with_file_name(&new);
            let case_only = to != from && to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase();
            if to == from {
                return Err(bad_args("new_name", format!("{} already has that name", shown(&from))));
            }
            if to.exists() && !case_only {
                return Err(bad_args("new_name", format!("“{new}” already exists in this folder")));
            }
            None
        }
    };
    // The file in front, in its tab (opened to show the change when it
    // isn't open): the agent never works out of sight.
    let file = match open.or_else(|| tabs.first().cloned()) {
        Some(file) => file,
        None => cx
            .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &from, window, cx)))
            .map_err(window_gone)?
            .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?,
    };
    show(&file, t, cx)?;
    let mine = cx.update(|cx| Hub::global(cx).read(cx).files(client).iter().any(|f| f.entity_id() == file.entity_id()));
    let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let title = match (&dir, change) {
        (Some(dir), _) => format!("Moved {name} to {}", if *dir == folder { "the Jnana folder".to_string() } else { shown(dir) }),
        (None, _) => format!("Renamed {name} to {}", jnana_scripts::paths::script_file_name(&target).unwrap_or_else(|| target.clone())),
    };
    let strip = match change {
        Change::Move => "is moving this file.",
        Change::Rename => "is renaming this file.",
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, strip, AgentState::Working(title.clone()), cx)?;
    let mut created_folder = false;
    let done = match &dir {
        Some(dir) => {
            if !dir.exists() {
                // As the picker's New folder… does.
                created_folder = std::fs::create_dir_all(dir).is_ok();
            }
            jnana_scripts::move_script(&from, dir)
        }
        None => jnana_scripts::rename_script(&from, &target),
    };
    let to = match done {
        Ok(to) => to,
        Err(why) => {
            finish(&file, ix, Some(format!("not {}: {why}", if change == Change::Move { "moved" } else { "renamed" })), cx);
            if mine { calm_strip(client, &file, step, cx) } else { cx.update(|cx| file.update(cx, |f, cx| f.set_agent_strip(None, cx))) }
            return Err(bad_args(arg, why).with(json!({ "step": step })));
        }
    };
    // Every Scripts view shows it there; its tabs follow; a session that
    // keeps it to resume keeps its new path.
    cx.update(|cx| {
        crate::agents::session_state::news::agent_did(client, jnana_connections::acts::Did::Renamed, file.entity_id(), cx);
        jnana_scripts::note_renamed(&from, &to, cx);
        ws.update(cx, |w, cx| w.file_renamed(&from, &to, cx));
        Hub::global(cx).update(cx, |h, _| h.file_moved(&from, &to));
    });
    finish(&file, ix, Some(if change == Change::Move { "moved".into() } else { "renamed".into() }), cx);
    if mine {
        calm_strip(client, &file, step, cx);
    } else {
        // The user's tab: the step stays in Activity, the strip goes.
        cx.update(|cx| file.update(cx, |f, cx| f.set_agent_strip(None, cx)));
    }
    let handle = cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.handle(client, crate::agents::handles::Kind::File, file.entity_id().as_u64())));
    let mut out = json!({
        "step": step,
        "status": if change == Change::Move { "moved" } else { "renamed" },
        "from": shown(&from),
        "to": shown(&to),
        "path": to.display().to_string(),
        "handle": handle,
        "file": file.entity_id().as_u64(),
    });
    if created_folder {
        out["created_folder"] = json!(true);
    }
    Ok(out)
}

/// `name` inside `folder`: relative, no `..`, ending in `.sql`. An absolute
/// path is taken only inside the folder.
pub(super) fn file_in(folder: &Path, name: &str) -> Result<PathBuf, AgentError> {
    let given = Path::new(name);
    let rel = if given.is_absolute() {
        given.strip_prefix(folder).map_err(|_| bad_args("path", format!("{name} is outside the connection's Jnana folder ({}); give a name inside it", folder.display())))?
    } else {
        given
    };
    if rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(bad_args("path", format!("\"{name}\" isn't a file name inside the Jnana folder")));
    }
    let mut path = folder.join(rel);
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("sql")) {
        path.as_mut_os_string().push(".sql");
    }
    Ok(path)
}
