//! The driver's tools (docs/AUTOMATION.md): the window and connections,
//! terminals, keys and actions here; query tabs in [`super::query`], the
//! explorer, palette, Preferences and Activity in
//! [`super::views`], and the generic ones (accessibility tree, clicks,
//! menus, typing, screenshots) in [`super::ui`]. Each runs on the UI thread
//! through the app's own entry points.

use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Entity, KeyUpEvent, Keystroke, OperatingSystem, PlatformInput, Window};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore};
use jnana_db::console::{SettingInfo, SettingValue};
use jnana_db::{ConnectionProfile, Engine, Environment};
use jnana_schema::{EditSchemaTab, SchemaTab};
use jnana_terminal::{Block, TerminalTab};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Target, query, ui, views};
use crate::Workspace;

/// How long `connect` and `new_terminal` wait.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// `terminal_send`'s default wait for the run to end.
const SEND_TIMEOUT_MS: u64 = 30_000;
/// How long `terminal_send` shows the text before submitting it.
const SHOW_TEXT: Duration = Duration::from_millis(400);
const POLL: Duration = Duration::from_millis(50);

pub(super) type Res = Result<Value, String>;

pub(super) async fn run(tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // The generic tools can aim at another window (the Mocks window, a
    // dialog window): `window` is its number in `windows`.
    let aimed;
    let t = if matches!(tool, "ui_read" | "click" | "type_text" | "menu_read" | "menu_pick") && args.get("window").is_some() {
        aimed = aim_at_window(args, t, cx)?;
        &aimed
    } else {
        t
    };
    // An SSH question's card is the person's alone to answer: nothing that
    // presses, clicks or types works while one is up.
    let presses = matches!(tool, "press" | "click" | "type_text" | "dispatch_action" | "menu_pick" | "palette_pick" | "grid_action" | "terminal_send")
        || tool == "connect" && as_person(args);
    if presses
        && cx.update(|cx| jnana_connections::SshAsks::try_global(cx).is_some_and(|asks| asks.read(cx).card_is_open()))
    {
        return Err("An SSH question is open in Jnana. Only the person at the computer can answer it.".into());
    }
    match tool {
        "windows" => windows(cx),
        "app_state" => app_state(t, cx),
        "add_connection" => add_connection(args, cx),
        "connect" => connect(args, t, cx).await,
        "new_terminal" => new_terminal(args, t, cx).await,
        "terminal_type" => terminal_type(args, t, cx),
        "terminal_send" => terminal_send(args, t, cx).await,
        "terminal_read" => terminal_read(args, t, cx),
        "press" => press(args, t, cx),
        "focus_terminal" => focus_terminal(args, t, cx),
        "terminal_settings" => terminal_settings(args, t, cx),
        "dispatch_action" => dispatch_action(args, t, cx),
        "wait_idle" => wait_idle(args, t, cx).await,
        // Query tabs.
        "new_query_tab" => query::new_query_tab(args, t, cx).await,
        "editor_set" => query::editor_set(args, t, cx),
        "run" => query::run(args, t, cx).await,
        "query_read" => query::query_read(args, t, cx),
        "grid_action" => query::grid_action(args, t, cx).await,
        // The views around the tabs.
        "explorer_read" => views::explorer_read(args, t, cx).await,
        "explorer_open" => views::explorer_open(args, t, cx).await,
        "inspector_read" => views::inspector_read(t, cx),
        "edit_schema" => views::edit_schema(args, t, cx).await,
        "palette_open" => views::palette_open(args, t, cx).await,
        "palette_read" => views::palette_read(cx),
        "palette_pick" => views::palette_pick(args, t, cx).await,
        "preferences_read" => views::preferences_read(cx),
        "preferences_set" => views::preferences_set(args, t, cx),
        "activity_read" => views::activity_read(args, cx),
        // Generic.
        "ui_read" => ui::ui_read(args, t, cx).await,
        "click" => ui::click(args, t, cx).await,
        "type_text" => ui::type_text(args, t, cx),
        "menu_read" => ui::menu_read(t, cx).await,
        "menu_pick" => ui::menu_pick(args, t, cx).await,
        "screenshot" => ui::screenshot(args, t, cx).await,
        other => Err(format!("unknown tool {other}")),
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub(super) fn workspace(t: &Target, cx: &mut AsyncApp) -> Result<Entity<Workspace>, String> {
    cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(|| "the window is still opening; try again".to_string())
}

/// The open windows, numbered as the `window` argument takes them.
fn windows(cx: &mut AsyncApp) -> Res {
    let handles = cx.update(|cx| cx.windows());
    let list: Vec<Value> = handles
        .iter()
        .enumerate()
        .map(|(ix, handle)| {
            let title = cx.update_window(*handle, |_, window, _| window.window_title()).unwrap_or_default();
            json!({ "window": ix, "title": title })
        })
        .collect();
    Ok(json!({ "windows": list }))
}

/// The same target with another window: `window` is a number from `windows`.
fn aim_at_window(args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Target, String> {
    let ix = args.get("window").and_then(Value::as_u64).ok_or("\"window\" is a number from the windows tool")? as usize;
    let handle = cx.update(|cx| cx.windows().get(ix).copied()).ok_or_else(|| format!("no window {ix}; the windows tool lists them"))?;
    Ok(Target { window: handle, startup: t.startup.clone() })
}

/// Runs `f` with the window (actions that focus or edit need it).
pub(super) fn in_window<R>(t: &Target, cx: &mut AsyncApp, f: impl FnOnce(&mut Window, &mut App) -> R) -> Result<R, String> {
    cx.update_window(t.window, |_, window, cx| f(window, cx)).map_err(|e| format!("the window is gone: {e}"))
}

pub(super) async fn sleep(cx: &mut AsyncApp, d: Duration) {
    cx.background_executor().timer(d).await;
}

pub(super) fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

pub(super) fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    str_arg(args, key).ok_or_else(|| format!("\"{key}\" is required"))
}

fn engine_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    }
}

fn parse_engine(s: &str) -> Result<Engine, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" | "pg" | "psql" => Ok(Engine::Postgres),
        "mysql" | "mariadb" | "maria" => Ok(Engine::MySql),
        "oracle" | "ora" => Ok(Engine::Oracle),
        other => Err(match closest(other, &["postgres", "mysql", "oracle"]) {
            Some(near) => format!("engine {other}: did you mean \"{near}\"? Use postgres, mysql or oracle"),
            None => format!("engine {other}: use postgres, mysql or oracle"),
        }),
    }
}

/// Environments by name, with the usual short forms (dev, prod, …).
fn parse_environment(s: &str) -> Result<Environment, String> {
    let word = s.trim().to_ascii_lowercase();
    let alias = match word.as_str() {
        "prod" | "prd" | "live" => Some(Environment::Production),
        "stage" | "stg" | "staging" | "uat" => Some(Environment::Staging),
        "dev" | "develop" => Some(Environment::Development),
        "localhost" => Some(Environment::Local),
        _ => None,
    };
    alias.or_else(|| Environment::ALL.into_iter().find(|e| e.label().eq_ignore_ascii_case(&word))).ok_or_else(|| {
        match closest(&word, &["production", "staging", "development", "local"]) {
            Some(near) => format!("environment {s}: did you mean \"{near}\"? Use production, staging, development or local"),
            None => format!("environment {s}: use production, staging, development or local"),
        }
    })
}

/// The choice `word` is a likely slip for: one it starts, or within two
/// edits of it.
fn closest<'a>(word: &str, choices: &[&'a str]) -> Option<&'a str> {
    if word.len() < 2 {
        return None;
    }
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, cb) in b.iter().enumerate() {
                let next = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(row[j + 1] + 1);
                prev = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[b.len()]
    };
    choices
        .iter()
        .copied()
        .filter(|c| c.starts_with(word) || distance(word, c) <= 2)
        .min_by_key(|c| distance(word, c))
}

fn status_word(status: &ConnStatus) -> (String, Option<String>) {
    match status {
        ConnStatus::Idle => ("idle".into(), None),
        ConnStatus::Connecting => ("connecting".into(), None),
        ConnStatus::Connected => ("connected".into(), None),
        ConnStatus::Failed(e) => ("failed".into(), Some(e.clone())),
    }
}

/// A connection by id, else by name (any case).
pub(super) fn resolve_connection(arg: &str, cx: &App) -> Result<Uuid, String> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    if let Ok(id) = Uuid::parse_str(arg)
        && registry.profile(id).is_some()
    {
        return Ok(id);
    }
    registry
        .profiles()
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(arg))
        .map(|p| p.id)
        .ok_or_else(|| format!("no connection {arg}"))
}

/// The terminal named by `terminal` (its tab id from app_state, its uuid or
/// its title), else the one in front.
fn resolve_terminal(args: &Value, ws: &Entity<Workspace>, cx: &App) -> Result<Entity<TerminalTab>, String> {
    let ws = ws.read(cx);
    match args.get("terminal") {
        None | Some(Value::Null) => ws.front_terminal().ok_or_else(|| "no terminal in front; pass \"terminal\"".to_string()),
        Some(Value::Number(n)) => {
            let n = n.as_u64().unwrap_or(u64::MAX);
            ws.terminal_tabs().into_iter().find(|t| t.entity_id().as_u64() == n).ok_or_else(|| format!("no terminal {n}"))
        }
        Some(Value::String(s)) => {
            let s = s.trim();
            if let Ok(n) = s.parse::<u64>()
                && let Some(t) = ws.terminal_tabs().into_iter().find(|t| t.entity_id().as_u64() == n)
            {
                return Ok(t);
            }
            ws.terminal_tabs()
                .into_iter()
                .find(|t| {
                    let t = t.read(cx);
                    t.id().to_string() == s || t.title().as_ref() == s
                })
                .ok_or_else(|| format!("no terminal {s}"))
        }
        Some(other) => Err(format!("\"terminal\" must be an id or a title, not {other}")),
    }
}

fn block_json(b: &Block) -> Value {
    let (_, hidden) = b.visible();
    json!({
        "id": b.id,
        "prompt": b.prompt,
        "at": b.at,
        "input": b.input,
        "mark": b.mark,
        "lines": b.lines.iter().map(|l| json!({ "kind": l.kind, "text": l.text, "link": l.link })).collect::<Vec<_>>(),
        "statements": b.statements,
        "elapsed_ms": b.elapsed.as_millis() as u64,
        "server_ms": b.server.map(|d| d.as_millis() as u64),
        "took": b.took,
        "finished": b.finished.map(|f| f.to_rfc3339()),
        "from_settings": b.from_settings,
        "hidden": hidden,
    })
}

/// What `terminal_read` returns: the blocks after `since` (all with none),
/// the live prompt and input, whether it runs, the transaction, the
/// settings changed count, the server pid.
fn read_terminal(tab: &Entity<TerminalTab>, since: Option<u64>, cx: &App) -> Value {
    let mut out = read_terminal_fields(tab, since, cx);
    with_link(&mut out, tab, cx);
    out
}

/// The terminal's link as it is (defect-1 gate): `link_state` (open, lost,
/// reconnecting, connecting, failed, closed), `lost_since_ms` while lost,
/// the shared state words and their actions (board CS), and its agent:
/// who, whether that agent is connected. `connected` means the link is
/// open: a lost session is still there, so `session().is_some()` is not.
fn with_link(out: &mut Value, tab: &Entity<TerminalTab>, cx: &App) {
    let t = tab.read(cx);
    let link = t.link_state();
    let state = t.conn_state(cx);
    out["connected"] = json!(link == jnana_terminal::LinkState::Open);
    out["link_state"] = json!(link_word(&link, &state));
    out["lost_since_ms"] = json!(t.lost_since().map(|s| s.elapsed().as_millis() as u64));
    // An open link through a tunnel that says nothing, as the agents' tools
    // and the header tell it.
    let silent = link == jnana_terminal::LinkState::Open && ConnectionRegistry::global(cx).read(cx).tunnel_silent(t.connection());
    out["state_words"] = json!(if silent { "Not answering".to_string() } else { t.state_words(cx).to_string() });
    out["state_actions"] = json!(t.conn_actions(&state).iter().map(|a| a.label()).collect::<Vec<_>>());
    out["stopped_by_user"] = json!(t.stopped_by_user());
    // Run 12d: its registered name, as every surface shows it ("Qa32Bot"),
    // also after a goodbye; the program's name only as `agent_program`.
    out["agent"] = json!(t.agent_name().map(|p| crate::agents::shown_name(Some(t.connection()), p, cx)));
    out["agent_program"] = json!(t.agent_name());
    out["agent_connected"] = json!(t.agent_connected());
}

/// [`super::terminal_read_for_test`].
pub(super) fn read_terminal_for_test(tab: &Entity<TerminalTab>, cx: &App) -> Value {
    read_terminal(tab, None, cx)
}

/// `link_state`'s word: the terminal's own link, with Reconnecting told
/// apart from a first connect as every surface tells it.
fn link_word(link: &jnana_terminal::LinkState, state: &jnana_ui::status::ConnState) -> &'static str {
    use jnana_terminal::LinkState;
    match link {
        LinkState::Open => "open",
        LinkState::Lost => "lost",
        LinkState::Connecting { .. } if *state == jnana_ui::status::ConnState::Reconnecting => "reconnecting",
        LinkState::Connecting { .. } => "connecting",
        LinkState::Failed(_) => "failed",
        LinkState::Closed => "closed",
    }
}

/// The agent status on `connection` as the Agent page header draws it:
/// its title, tone (idle, working, waiting, left, not connected as Idle
/// with the chip "Not connected"…), and the strips' chip.
fn agent_status_json(ws: &Entity<Workspace>, connection: Uuid, cx: &App) -> Value {
    let (title, tone, ring, chip) = ws.read(cx).agent_status_for_test(connection, cx);
    json!({ "title": title, "tone": tone.map(|t| format!("{t:?}").to_lowercase()), "ring": ring, "chip": chip })
}

fn read_terminal_fields(tab: &Entity<TerminalTab>, since: Option<u64>, cx: &App) -> Value {
    let t = tab.read(cx);
    // Uncounted (phase 14n): writes null, never "0 writes".
    let txn = t.txn(cx).map(|x| {
        let writes = if x.uncounted { Value::Null } else { json!(x.writes) };
        json!({ "writes": writes, "uncounted": x.uncounted, "rows": x.rows, "first_write": x.first_write, "pid": x.pid })
    });
    let (pills, collapse, columns) = t.prompt_pills(cx);
    json!({
        "terminal": tab.entity_id().as_u64(),
        "uuid": t.id().to_string(),
        "title": t.title().to_string(),
        "connection": t.connection().to_string(),
        "engine": engine_word(t.engine()),
        "open_error": t.open_error(),
        "held": t.is_held(),
        "prompt": t.native_prompt(cx),
        // What the prompt draws (variant D): its pills after collapse (an
        // empty text is an icon alone), then ❯; the collapse level (0 all,
        // 1 the database alone, 2 who as an icon) and the columns measured.
        "prompt_pills": pills.iter().map(|p| json!({ "kind": format!("{:?}", p.kind), "text": p.text, "icon": p.icon })).collect::<Vec<_>>(),
        "prompt_collapse": collapse,
        "prompt_columns": columns,
        "colour_results": t.colour_results(),
        "input": t.input(cx),
        "running": t.is_running(),
        "transaction": txn,
        "rolled_back": t.rolled_back_note().map(|note| note.text.clone()),
        "settings_changed": t.changed_settings(),
        "pid": t.pid(cx),
        "blocks": t.blocks().iter().filter(|b| since.is_none_or(|s| b.id > s)).map(block_json).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

fn app_state(t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    Ok(cx.update(|cx| state_of(&ws, cx)))
}

/// What `app_state` answers about `ws`.
pub(super) fn state_of(ws: &Entity<Workspace>, cx: &App) -> Value {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let w = ws.read(cx);
    let front_id = w
        .front_terminal()
        .map(|t| t.entity_id().as_u64())
        .or_else(|| w.front_query().map(|q| q.entity_id().as_u64()))
        .or_else(|| w.front_schema().map(|t| t.entity_id().as_u64()))
        .or_else(|| w.front_edit().map(|t| t.entity_id().as_u64()));
    let connections: Vec<Value> = registry
        .profiles()
        .iter()
        .map(|p| {
            let (status, error) = status_word(&registry.status(p.id));
            json!({
                "id": p.id.to_string(),
                "name": p.name,
                // QA D-H: what the UI shows (an unnamed one, as a merge's
                // Undo restores it, is "postgres@localhost").
                "display_name": p.display_name(),
                "engine": engine_word(p.engine),
                "environment": p.environment.map(|e| e.label()),
                "status": status,
                "error": error,
            })
        })
        .collect();
    let queries = w.all_query_tabs();
    let open: Vec<Value> = w
        .open_connections()
        .into_iter()
        .map(|id| {
            let mut tabs: Vec<Value> = queries
                .iter()
                .filter(|q| q.read(cx).connection(cx) == Some(id))
                .map(|q| {
                    let n = q.entity_id().as_u64();
                    json!({ "id": n, "kind": "query", "title": q.read(cx).title().to_string(), "front": front_id == Some(n) })
                })
                .collect();
            tabs.extend(w.terminals_of(id).into_iter().map(|tab| {
                let n = tab.entity_id().as_u64();
                let mut out = json!({ "id": n, "kind": "terminal", "title": tab.read(cx).title().to_string(), "front": front_id == Some(n) });
                // Its real link (lost, failed…), never "has a session".
                with_link(&mut out, &tab, cx);
                out
            }));
            let pages = w.schemas_of(id).into_iter().map(|tab| schema_json(&tab, cx));
            let pages = pages.chain(w.edits_of(id).into_iter().map(|tab| edit_json(&tab, cx)));
            tabs.extend(pages.map(|mut page| {
                page["front"] = json!(page["id"].as_u64() == front_id);
                page
            }));
            json!({ "connection": id.to_string(), "tabs": tabs, "agent_status": agent_status_json(ws, id, cx) })
        })
        .collect();
    json!({
        "connections": connections,
        "active": w.front_connection().map(|id| id.to_string()),
        "open": open,
    })
}

/// A schema tab, as the driver names it.
pub(super) fn schema_json(tab: &Entity<SchemaTab>, cx: &App) -> Value {
    let t = tab.read(cx);
    json!({ "id": tab.entity_id().as_u64(), "kind": "schema", "title": t.title().to_string(), "table": format!("{}.{}", t.schema(), t.name()) })
}

/// An Edit schema tab: how many changes wait and whether they are being
/// applied. No `table` before a new one has been created.
pub(super) fn edit_json(tab: &Entity<EditSchemaTab>, cx: &App) -> Value {
    let t = tab.read(cx);
    let mut out = json!({
        "id": tab.entity_id().as_u64(),
        "kind": "edit_schema",
        "title": t.title().to_string(),
        "changes": t.changes(),
        "applying": t.is_applying(),
    });
    if !t.name().is_empty() {
        out["table"] = json!(format!("{}.{}", t.schema(), t.name()));
    }
    out
}

fn add_connection(args: &Value, cx: &mut AsyncApp) -> Res {
    let name = required(args, "name")?.to_string();
    let engine = parse_engine(required(args, "engine")?)?;
    let mut profile = ConnectionProfile::new(engine);
    profile.name = name;
    profile.host = str_arg(args, "host").unwrap_or("localhost").to_string();
    if let Some(port) = args.get("port") {
        profile.port = port
            .as_u64()
            .or_else(|| port.as_str().and_then(|s| s.trim().parse().ok()))
            .and_then(|p| u16::try_from(p).ok())
            .ok_or_else(|| format!("port {port} is not a port number"))?;
    }
    profile.database = str_arg(args, "database").or_else(|| str_arg(args, "service")).unwrap_or_default().to_string();
    profile.user = str_arg(args, "user").unwrap_or_default().to_string();
    // Saved as the connection dialog saves it: to the keychain.
    profile.password = args.get("password").and_then(Value::as_str).unwrap_or_default().to_string();
    if let Some(env) = str_arg(args, "environment") {
        profile.environment = Some(parse_environment(env)?);
    }
    let id = profile.id;
    let error = cx.update(|cx| {
        let store = ProfileStore::global(cx);
        store.update(cx, |s, cx| s.save(profile, cx));
        store.read(cx).store_error().map(|e| e.to_string())
    });
    match error {
        Some(e) => Err(e),
        None => Ok(json!({ "id": id.to_string() })),
    }
}

/// Whether the caller said this connect stands for the person's own press.
fn as_person(args: &Value) -> bool {
    args.get("as_person").and_then(Value::as_bool).unwrap_or(false)
}

async fn connect(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let arg = required(args, "connection")?.to_string();
    let id = cx.update(|cx| resolve_connection(&arg, cx))?;
    let had_failed = cx.update(|cx| matches!(ConnectionRegistry::global(cx).read(cx).status(id), ConnStatus::Failed(_)));
    if !as_person(args) && cx.update(|cx| jnana_connections::password_prompt::waits_for_the_user(id, cx)) {
        return Ok(json!({ "connection": id.to_string(), "status": "waits_for_user" }));
    }
    // A refused secret is sent again, and a tunnel may ask, only for a press
    // the caller says is the person's.
    let asked = if as_person(args) { jnana_connections::Asked::ByPerson } else { jnana_connections::Asked::ByItself };
    in_window(t, cx, |window, cx| {
        ws.update(cx, |w, cx| {
            if asked == jnana_connections::Asked::ByPerson {
                w.pressed_to_open(id, cx);
                w.open_connection(id, window, cx);
            } else {
                w.open_connection_unasked(id, window, cx);
            }
        })
    })?;
    // Opening keeps a failed connection as it is, for its "Try again": this
    // call asked to connect, so it presses that.
    if had_failed {
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connect(id, asked, cx)));
    }
    let started = Instant::now();
    let mut nudged = false;
    loop {
        let status = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
        match &status {
            ConnStatus::Connected | ConnStatus::Failed(_) => {
                let (status, error) = status_word(&status);
                return Ok(json!({ "connection": id.to_string(), "status": status, "error": error }));
            }
            // A Production connection opens held: this call asked to connect.
            ConnStatus::Idle if !nudged && started.elapsed() > Duration::from_millis(200) => {
                nudged = true;
                cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connect(id, jnana_connections::Asked::ByItself, cx)));
            }
            _ => {}
        }
        if started.elapsed() > OPEN_TIMEOUT {
            let (status, _) = status_word(&status);
            return Ok(json!({ "connection": id.to_string(), "status": status, "timed_out": true }));
        }
        sleep(cx, Duration::from_millis(100)).await;
    }
}

async fn new_terminal(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let connection = match str_arg(args, "connection") {
        Some(arg) => {
            let arg = arg.to_string();
            cx.update(|cx| resolve_connection(&arg, cx))?
        }
        None => cx.update(|cx| ws.read(cx).front_connection()).ok_or("no connection in front; pass \"connection\"")?,
    };
    let before: Vec<u64> = cx.update(|cx| ws.read(cx).terminals_of(connection).iter().map(|t| t.entity_id().as_u64()).collect());
    if cx.update(|cx| jnana_connections::password_prompt::waits_for_the_user(connection, cx)) {
        return Err("The connection waits for the user: they connect it in Jnana (connect with as_person: true stands for them).".into());
    }
    in_window(t, cx, |window, cx| ws.update(cx, |w, cx| w.open_terminal(Some(connection), window, cx)))?;
    let tab = cx
        .update(|cx| ws.read(cx).terminals_of(connection).into_iter().find(|t| !before.contains(&t.entity_id().as_u64())))
        .ok_or("no terminal opened (is the connection saved?)")?;
    let started = Instant::now();
    let timed_out = loop {
        let done = cx.update(|cx| {
            let t = tab.read(cx);
            t.session().is_some() || t.open_error().is_some() || t.is_held()
        });
        if done {
            break false;
        }
        if started.elapsed() > OPEN_TIMEOUT {
            break true;
        }
        sleep(cx, Duration::from_millis(100)).await;
    };
    Ok(cx.update(|cx| {
        let t = tab.read(cx);
        let mut out = json!({
            "terminal": tab.entity_id().as_u64(),
            "uuid": t.id().to_string(),
            "title": t.title().to_string(),
            "prompt": t.native_prompt(cx),
            "pid": t.pid(cx),
            "error": t.open_error(),
            "held": t.is_held(),
            "timed_out": timed_out,
        });
        // `connected` from the link, never `session().is_some()`.
        with_link(&mut out, &tab, cx);
        out
    }))
}

fn terminal_type(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let text = args.get("text").and_then(Value::as_str).ok_or("\"text\" is required")?.to_string();
    let tab = cx.update(|cx| resolve_terminal(args, &ws, cx))?;
    in_window(t, cx, |window, cx| tab.update(cx, |tab, cx| tab.type_input(&text, window, cx)))?;
    Ok(cx.update(|cx| json!({ "input": tab.read(cx).input(cx) })))
}

async fn terminal_send(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let text = args.get("text").and_then(Value::as_str).ok_or("\"text\" is required")?.to_string();
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(SEND_TIMEOUT_MS));
    let tab = cx.update(|cx| resolve_terminal(args, &ws, cx))?;
    let (running, last) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.is_running(), t.blocks().last().map_or(0, |b| b.id))
    });
    if running {
        return Err("the terminal is still running a block; press escape or wait".into());
    }
    // Shown in the prompt for a moment so whoever watches can read it.
    in_window(t, cx, |window, cx| tab.update(cx, |tab, cx| tab.type_input(&text, window, cx)))?;
    sleep(cx, SHOW_TEXT).await;
    in_window(t, cx, |window, cx| tab.update(cx, |tab, cx| tab.enter(window, cx)))?;
    let started = Instant::now();
    let timed_out = loop {
        if !cx.update(|cx| tab.read(cx).is_running()) {
            break false;
        }
        if started.elapsed() > wait {
            break true;
        }
        sleep(cx, POLL).await;
    };
    let mut out = cx.update(|cx| read_terminal(&tab, Some(last), cx));
    out["timed_out"] = json!(timed_out);
    Ok(out)
}

fn terminal_read(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let since = args.get("since_block").and_then(Value::as_u64);
    let tab = cx.update(|cx| resolve_terminal(args, &ws, cx))?;
    Ok(cx.update(|cx| {
        let mut out = read_terminal(&tab, since, cx);
        out["agent_status"] = agent_status_json(&ws, tab.read(cx).connection(), cx);
        out
    }))
}

/// The keys of `press`: one or more keystrokes, separated by spaces
/// ("ctrl-c", "escape", "cmd-k", "secondary-k", "up up enter").
pub(super) fn parse_keys(keys: &str) -> Result<Vec<Keystroke>, String> {
    let os = if cfg!(target_os = "macos") { OperatingSystem::Mac } else { OperatingSystem::Linux };
    let keys: Vec<&str> = keys.split_whitespace().collect();
    if keys.is_empty() {
        return Err("\"keys\" is empty".into());
    }
    keys.into_iter().map(|k| Keystroke::parse_with_os(k, os).map_err(|e| format!("key {k}: {e}"))).collect()
}

/// A key as a keyboard sends it: down, then up (a focused button acts on the
/// release, so a key that only goes down presses nothing). Returns whether
/// the key down was handled.
pub(super) fn keystroke(window: &mut Window, key: Keystroke, cx: &mut App) -> bool {
    let handled = window.dispatch_keystroke(key.clone(), cx);
    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
    handled
}

fn press(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let keys = parse_keys(required(args, "keys")?)?;
    // Each key also reports where it landed: the focused key contexts and the
    // bindings it resolved to there, in the order dispatch tries them.
    let pressed = in_window(t, cx, |window, cx| {
        keys.into_iter()
            .map(|k| {
                let contexts = window.context_stack();
                let (bindings, _) = cx.key_bindings().borrow().bindings_for_input(std::slice::from_ref(&k), &contexts);
                let bindings: Vec<String> = bindings
                    .iter()
                    .map(|b| format!("{} in {}", b.action().name(), b.predicate().map_or("any".to_string(), |p| p.to_string())))
                    .collect();
                let contexts: Vec<String> = contexts.iter().map(|c| format!("{c:?}")).collect();
                let handled = keystroke(window, k, cx);
                (handled, json!({ "handled": handled, "contexts": contexts, "bindings": bindings }))
            })
            .collect::<Vec<_>>()
    })?;
    let handled: Vec<bool> = pressed.iter().map(|(h, _)| *h).collect();
    let keys: Vec<Value> = pressed.into_iter().map(|(_, k)| k).collect();
    Ok(json!({ "handled": handled, "keys": keys }))
}

fn focus_terminal(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    if args.get("terminal").is_none_or(Value::is_null) {
        return Err("\"terminal\" is required".into());
    }
    let tab = cx.update(|cx| resolve_terminal(args, &ws, cx))?;
    in_window(t, cx, |window, cx| ws.update(cx, |w, cx| w.focus_terminal(&tab, window, cx)))?;
    Ok(cx.update(|cx| json!({ "terminal": tab.entity_id().as_u64(), "title": tab.read(cx).title().to_string() })))
}

/// A setting value as plain JSON: a bool, a number or the word.
fn setting_value_json(v: &SettingValue) -> Value {
    match v {
        SettingValue::Bool(b) => json!(b),
        SettingValue::Int(n) => json!(n),
        SettingValue::Text(s) => json!(s),
        SettingValue::Choice { value, .. } => json!(value),
    }
}

/// One row of `terminal_settings`.
fn setting_json(s: &SettingInfo) -> Value {
    json!({
        "key": s.key,
        "group": format!("{:?}", s.group),
        "label": s.label,
        "value": setting_value_json(&s.value),
        "default": setting_value_json(&s.default),
        // As the sheet's "N changed" counts it: never a read-only value or
        // an output file; a COLUMN format or variable always.
        "changed": s.is_changed(),
        "command": s.command,
        "read_only": s.read_only,
    })
}

fn terminal_settings(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let tab = cx.update(|cx| resolve_terminal(args, &ws, cx))?;
    if args.get("open").and_then(Value::as_bool) == Some(true) {
        in_window(t, cx, |window, cx| {
            ws.update(cx, |w, cx| w.focus_terminal(&tab, window, cx));
            tab.update(cx, |tab, cx| tab.open_settings(window, cx));
        })?;
    }
    Ok(cx.update(|cx| {
        let t = tab.read(cx);
        json!({
            "terminal": tab.entity_id().as_u64(),
            "settings": t.console().setting_list().iter().map(setting_json).collect::<Vec<_>>(),
            "colour_results": t.colour_results(),
            "changed": t.changed_settings(),
            "open": t.settings_open(),
        })
    }))
}

/// The action's registered name: "jnana::OpenPalette" (a bare name gets
/// the `jnana::` namespace).
fn action_name(name: &str) -> String {
    if name.contains("::") { name.to_string() } else { format!("jnana::{name}") }
}

fn dispatch_action(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let name = action_name(required(args, "name")?);
    in_window(t, cx, |window, cx| {
        let action = cx.build_action(&name, None).map_err(|e| format!("no action {name}: {e}"))?;
        window.dispatch_action(action, cx);
        Ok(json!({ "dispatched": name }))
    })?
}

/// `wait_idle`'s wait when no `timeout_ms` is given.
const IDLE_TIMEOUT_MS: u64 = 30_000;

async fn wait_idle(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let wait = Duration::from_millis(args.get("timeout_ms").and_then(Value::as_u64).unwrap_or(IDLE_TIMEOUT_MS));
    // A query tab: until it neither runs, waits for a connection nor explains.
    if args.get("query").is_some_and(|q| !q.is_null()) {
        let tab = cx.update(|cx| query::resolve_query(args, &ws, cx))?;
        let started = Instant::now();
        let timed_out = query::wait_done(&tab, wait, cx).await;
        return Ok(json!({ "query": tab.entity_id().as_u64(), "timed_out": timed_out, "elapsed_ms": started.elapsed().as_millis() as u64 }));
    }
    let tab = cx.update(|cx| resolve_terminal(args, &ws, cx))?;
    let started = Instant::now();
    let timed_out = loop {
        if !cx.update(|cx| tab.read(cx).is_running()) {
            break false;
        }
        if started.elapsed() > wait {
            break true;
        }
        sleep(cx, POLL).await;
    };
    Ok(json!({ "terminal": tab.entity_id().as_u64(), "timed_out": timed_out, "elapsed_ms": started.elapsed().as_millis() as u64 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::console::SettingGroup;

    /// Defect-1 gate: `link_state` says a reconnect (a lost session being
    /// brought back, an agent's reconnect, Retry) as "reconnecting", a
    /// first connect as "connecting".
    #[test]
    fn link_state_tells_a_reconnect_from_a_connect() {
        use jnana_terminal::LinkState;
        use jnana_ui::status::ConnState;
        let connecting = LinkState::Connecting { since: Instant::now() };
        assert_eq!(link_word(&connecting, &ConnState::Reconnecting), "reconnecting");
        assert_eq!(link_word(&connecting, &ConnState::Connecting), "connecting");
        assert_eq!(link_word(&LinkState::Lost, &ConnState::Lost), "lost");
        assert_eq!(link_word(&LinkState::Open, &ConnState::Connected), "open");
        assert_eq!(link_word(&LinkState::Failed("x".into()), &ConnState::Idle), "failed");
        assert_eq!(link_word(&LinkState::Closed, &ConnState::Idle), "closed");
    }

    #[test]
    fn actions_are_named_with_their_namespace() {
        assert_eq!(action_name("jnana::OpenPalette"), "jnana::OpenPalette");
        assert_eq!(action_name("OpenPalette"), "jnana::OpenPalette");
        assert_eq!(action_name("zed::NoAction"), "zed::NoAction");
    }

    #[test]
    fn a_setting_reads_as_plain_json_with_its_changed_flag() {
        let info = SettingInfo {
            key: "linesize".into(),
            group: SettingGroup::Display,
            label: "Line size".into(),
            value: SettingValue::Int(200),
            default: SettingValue::Int(32767),
            command: "SET LINESIZE 200".into(),
            read_only: None,
        };
        let row = setting_json(&info);
        assert_eq!((row["value"].clone(), row["default"].clone(), row["changed"].clone()), (json!(200), json!(32767), json!(true)));
        assert_eq!(row["group"], "Display");
        let same = SettingInfo { value: SettingValue::Int(32767), ..info.clone() };
        assert_eq!(setting_json(&same)["changed"], false);
        // Jnana's read-only values and output files never count, as in the sheet.
        let fixed = SettingInfo { read_only: Some("Set by Jnana".into()), ..info.clone() };
        assert_eq!(setting_json(&fixed)["changed"], false);
        let spool = SettingInfo { key: "spool:/tmp/out.lst".into(), value: SettingValue::Text("/tmp/out.lst".into()), default: SettingValue::Text(String::new()), ..info };
        assert_eq!(setting_json(&spool)["changed"], false);
        assert_eq!(setting_value_json(&SettingValue::Choice { value: "auto".into(), options: vec![] }), json!("auto"));
        assert_eq!(setting_value_json(&SettingValue::Bool(true)), json!(true));
    }

    #[test]
    fn arguments_parse() {
        assert_eq!(parse_engine("MariaDB"), Ok(Engine::MySql));
        assert!(parse_engine("sqlite").is_err());
        assert_eq!(parse_environment("production"), Ok(Environment::Production));
        assert_eq!(parse_environment("dev"), Ok(Environment::Development));
        assert_eq!(parse_environment("Prod"), Ok(Environment::Production));
        assert!(parse_environment("devlopment").unwrap_err().contains("did you mean \"development\""));
        assert!(parse_engine("orcale").unwrap_err().contains("did you mean \"oracle\""));
        assert!(parse_engine("sqlite").unwrap_err().starts_with("engine sqlite: use"));
        assert_eq!(parse_keys("ctrl-c escape").map(|k| k.len()), Ok(2));
        assert!(parse_keys("  ").is_err());
    }
}
