//! "ssh": a connection through an SSH server of the group's own, in a HOME
//! made for the case (never the user's `~/.ssh`). An SSH card can't be
//! answered through automation, on purpose, so the cases cover what is around
//! one: a saved key and a known host, a new server, a refused saved password,
//! a server that closes or falls silent under an open change, tabs restored at
//! once, and a ProxyCommand not allowed yet. What reached the server is
//! counted at the server.
//!
//! Not here: the server (`ssh/server.rs`), answering a card (only a person
//! does).

mod server;

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jnana_db::{ConnectionProfile, PasswordStorage, SshAuth, SshTunnel, Store};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use self::server::{PASSWORD, SshServer};
use crate::app::{App, POLL};
use crate::ctx::{Step, Stop, expect, failed};
use crate::databases::{Database, Side};
use crate::dialect::Dialect;
use crate::report::{Cell, Report};
use crate::silence;

const CASES: [&str; 8] = [
    "ssh-saved-key",
    "ssh-new-server",
    "ssh-refused-password",
    "ssh-server-closes",
    "ssh-server-silent",
    "ssh-long-silence",
    "ssh-restored-tabs",
    "ssh-proxy-command",
];

const NAME: &str = "ssh e2e";
/// Longer than the app's own wait for a connect.
const LIMIT: Duration = Duration::from_secs(45);
/// The words automation is refused with while a card is up.
const ONLY_THE_PERSON: &str = "Only the person at the computer";

pub fn names(only: &[String]) -> Vec<String> {
    CASES.iter().map(|s| s.to_string()).filter(|name| only.is_empty() || only.contains(name)).collect()
}

/// How the saved connection signs in to the SSH server.
enum Sign {
    Key,
    Password(&'static str),
}

struct Case<'a> {
    bin: &'a Path,
    dir: PathBuf,
    db: &'a Database,
    side: &'a Side<'a>,
    dialect: Dialect,
    /// The case's table.
    table: String,
    server: SshServer,
    app: Option<App>,
}

/// Writes `text` to `path` as ssh wants its files.
fn private(path: &Path, text: &str) -> Step {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        std::fs::write(path, text)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    };
    write().map_err(|e| failed(format!("{} written", path.display()), e.to_string()))
}

impl Case<'_> {
    fn home_ssh(&self, name: &str) -> PathBuf {
        self.dir.join("h/.ssh").join(name)
    }

    fn profile(&self, host: &str, port: u16, sign: &Sign) -> ConnectionProfile {
        let mut ssh = SshTunnel::new(host, "me");
        if port != 22 {
            ssh.port = port;
            ssh.port_given = Some(true);
        }
        match sign {
            Sign::Key => ssh.auth = SshAuth::KeyFile(self.home_ssh("id_e2e")),
            Sign::Password(secret) => {
                ssh.auth = SshAuth::Password;
                ssh.secret = secret.to_string();
            }
        }
        let mut p = ConnectionProfile::new(self.db.engine);
        p.name = NAME.into();
        p.host = self.db.host.clone();
        p.port = self.db.port;
        p.user = self.db.user.clone();
        p.password = self.db.password.clone();
        p.database = self.db.database.clone();
        p.ssh = Some(ssh);
        p
    }

    /// Saves `profile` as the app would have, before it starts.
    fn save(&self, profile: &ConnectionProfile) -> Step {
        let config = self.dir.join("c");
        std::fs::create_dir_all(&config).map_err(|e| failed("a config folder", e.to_string()))?;
        Store::at(config)
            .with_password_storage(PasswordStorage::File)
            .save_profiles(std::slice::from_ref(profile))
            .map_err(|e| failed("the connection saved", format!("{e:#}")))
    }

    /// The HOME's key, the server's key where `known`, and a connection to
    /// the server that signs in by `sign`.
    fn prepare(&mut self, known: bool, sign: Sign) -> Step {
        private(&self.home_ssh("id_e2e"), &self.server.client_key)?;
        if known {
            private(&self.home_ssh("known_hosts"), &self.server.known_hosts)?;
        }
        let profile = self.profile("127.0.0.1", self.server.port, &sign);
        self.save(&profile)
    }

    fn start(&mut self) -> Step {
        let app = App::start(self.bin, &self.dir).map_err(|e| failed("the app started", format!("{e:#}")))?;
        self.app = Some(app);
        Ok(())
    }

    fn app(&mut self) -> Step<&mut App> {
        self.app.as_mut().ok_or_else(|| failed("a running app", "none"))
    }

    fn call(&mut self, tool: &str, args: Value) -> Step<Value> {
        self.app()?.call(tool, args, LIMIT).map_err(|e| failed(format!("{tool} to answer"), e.to_string()))
    }

    fn wait(&mut self, what: &str, limit: Duration, tool: &str, args: Value, done: impl Fn(&Value) -> bool) -> Step<Value> {
        let started = Instant::now();
        loop {
            let got = self.call(tool, args.clone())?;
            if done(&got) {
                return Ok(got);
            }
            if started.elapsed() > limit {
                return Err(failed(what, got.to_string().chars().take(600).collect::<String>()));
            }
            std::thread::sleep(POLL);
        }
    }

    fn connect(&mut self) -> Step<Value> {
        // Standing for the person: the tunnel may ask.
        self.call("connect", json!({ "connection": NAME, "as_person": true }))
    }

    fn connected(&mut self) -> Step {
        let out = self.connect()?;
        expect(out["status"] == "connected", "connected through the tunnel", &out)
    }

    /// Runs `sql` in a new tab, with no error.
    fn run(&mut self, sql: &str, mode: &str) -> Step<Value> {
        let out = self.call("new_query_tab", json!({ "connection": NAME, "sql": sql, "run": true, "mode": mode, "rows": 10 }))?;
        let errors: Vec<&Value> = out["messages"].as_array().into_iter().flatten().filter(|m| m["tone"] == "Error").collect();
        expect(out["timed_out"] == false && errors.is_empty(), "the run to end with no error", &out["messages"])?;
        Ok(out)
    }

    fn rows_on_server(&self, want: &str) -> Step {
        let sql = format!("SELECT COUNT(*) FROM {}", self.table);
        let started = Instant::now();
        loop {
            let got = self.side.value(&sql).map_err(|e| failed(sql.as_str(), format!("{e:#}")))?.unwrap_or_default();
            if got == want {
                return Ok(());
            }
            if started.elapsed() > Duration::from_secs(10) {
                return Err(failed(format!("the server holding {want} rows"), got));
            }
            std::thread::sleep(POLL);
        }
    }

    /// A terminal holding one change that is not committed.
    fn open_change(&mut self) -> Step<Value> {
        let out = self.call("new_terminal", json!({ "connection": NAME }))?;
        expect(out["connected"] == true, "a terminal connected", &out)?;
        let terminal = out["terminal"].clone();
        if let Some(begin) = self.dialect.begin() {
            self.send(&terminal, begin)?;
        }
        let out = self.send(&terminal, &format!("INSERT INTO {} VALUES (1);", self.table))?;
        expect(!out["transaction"].is_null(), "an open transaction", &out)?;
        Ok(terminal)
    }

    fn send(&mut self, terminal: &Value, text: &str) -> Step<Value> {
        let out = self.call("terminal_send", json!({ "terminal": terminal, "text": text, "wait_ms": 20000 }))?;
        expect(out["timed_out"] == false, "the command to end", text)?;
        Ok(out)
    }

    /// The terminal as `app_state` tells it: its link and its words.
    fn tab(&mut self, terminal: &Value) -> Step<Value> {
        let state = self.call("app_state", json!({}))?;
        state["open"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|o| o["tabs"].as_array().into_iter().flatten())
            .find(|t| t["kind"] == "terminal" && t["id"] == *terminal)
            .cloned()
            .ok_or_else(|| failed("the terminal listed", state.to_string()))
    }

    fn wait_tab(&mut self, what: &str, limit: Duration, terminal: &Value, done: impl Fn(&Value) -> bool) -> Step<Value> {
        let started = Instant::now();
        loop {
            let tab = self.tab(terminal)?;
            if done(&tab) {
                return Ok(tab);
            }
            if started.elapsed() > limit {
                return Err(failed(what, tab.to_string()));
            }
            std::thread::sleep(POLL);
        }
    }

    /// The query tabs open, by id.
    fn query_tabs(&mut self) -> Step<Vec<Value>> {
        let state = self.call("app_state", json!({}))?;
        Ok(state["open"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|o| o["tabs"].as_array().into_iter().flatten())
            .filter(|t| t["kind"] == "query")
            .map(|t| t["id"].clone())
            .collect())
    }

    /// The app is alive and its log holds no panic.
    fn well(&mut self) -> Step {
        self.call("app_state", json!({}))?;
        let log = std::fs::read_to_string(self.dir.join("app.log")).unwrap_or_default();
        let panic = log.lines().find(|l| l.contains("panicked")).unwrap_or_default();
        expect(panic.is_empty(), "no panic in the log", panic)
    }

    /// A tool that presses is refused, in words, while a card is up.
    fn refused_a_press(&mut self) -> Step {
        for (tool, args) in [("press", json!({ "keys": "enter" })), ("dispatch_action", json!({ "name": "jnana::OpenPalette" }))] {
            let answer = self.app()?.call(tool, args, LIMIT);
            let said = match answer {
                Ok(v) => format!("accepted: {v}"),
                Err(e) => e.to_string(),
            };
            expect(said.contains(ONLY_THE_PERSON), format!("{tool} refused, saying only the person can answer").as_str(), said)?;
        }
        Ok(())
    }
}

fn saved_key(case: &mut Case) -> Step {
    case.prepare(true, Sign::Key)?;
    case.start()?;
    case.connected()?;
    case.run(&format!("SELECT id FROM {}", case.table), "statement")?;
    let (schema, table) = (case.dialect.schema.clone(), case.table.clone());
    let opened = case.call("explorer_open", json!({ "connection": NAME, "schema": schema, "table": table }))?;
    let query = opened["query"].clone();
    case.wait("the table tab's rows", LIMIT, "query_read", json!({ "query": query, "rows": 1 }), |v| v["running"] == false && !v["grid"].is_null())?;
    case.run(&format!("INSERT INTO {table} VALUES (1){}", case.dialect.script_end()), "script")?;
    case.rows_on_server("1")?;
    expect(case.server.keys() >= 1 && case.server.passwords() == 0, "signed in with the key alone", format!("{} keys, {} passwords", case.server.keys(), case.server.passwords()))?;
    case.well()
}

fn new_server(case: &mut Case) -> Step {
    case.prepare(false, Sign::Key)?;
    case.start()?;
    // The connect waits for the person; the call gives up first.
    let out = case.connect()?;
    expect(out["status"] != "connected", "not connected before the server is trusted", &out)?;
    let state = case.call("app_state", json!({}))?;
    let status = state["connections"].as_array().into_iter().flatten().find(|c| c["name"] == NAME).cloned().unwrap_or_default();
    let waiting = status["status"] == "connecting" || status["error"].as_str().is_some_and(|e| e.to_lowercase().contains("wait"));
    expect(waiting, "the connection reading as waiting", &status)?;
    case.refused_a_press()?;
    expect(case.server.keys() == 0 && case.server.passwords() == 0, "nothing sent to a server not yet trusted", format!("{} keys, {} passwords", case.server.keys(), case.server.passwords()))?;
    expect(!case.home_ssh("known_hosts").exists(), "nothing recorded", "known_hosts written")?;
    case.well()
}

/// Whether the buttons of the box could be found and pressed here.
fn press_what_is_there(case: &mut Case) -> Step<bool> {
    let Ok(tree) = case.app()?.call("ui_read", json!({ "limit": 2000 }), LIMIT) else { return Ok(false) };
    let buttons: Vec<String> = tree["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["role"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("button")))
        .filter_map(|n| n["id"].as_str())
        .filter(|id| ["ssh", "connect", "retry", "again"].iter().any(|part| id.contains(part)) && !id.contains("disconnect"))
        .map(str::to_string)
        .collect();
    if buttons.is_empty() {
        return Ok(false);
    }
    for id in buttons {
        // Gone by now, refused under a card, or done: the app must go on.
        if case.app()?.call("click", json!({ "id": id }), LIMIT).is_err_and(|e| e.to_string().contains("macOS")) {
            return Ok(false);
        }
        case.well()?;
    }
    Ok(true)
}

fn refused_password(case: &mut Case, gaps: &mut Vec<String>) -> Step {
    case.prepare(true, Sign::Password("not-the-password"))?;
    case.start()?;
    let out = case.connect()?;
    let why = out["error"].as_str().unwrap_or_default().to_string();
    expect(out["status"] == "failed" && why.contains("password"), "failed, saying the password was refused", &out)?;
    expect(case.server.passwords() == 1, "the password sent once", case.server.passwords())?;
    // "Try again" (`connect` presses it on a failed connection).
    case.connect()?;
    std::thread::sleep(Duration::from_secs(1));
    expect(case.server.passwords() == 2, "Try again sending it exactly once more", case.server.passwords())?;
    case.well()?;
    if !press_what_is_there(case)? {
        gaps.push("ssh-refused-password: the box's buttons and steps are not read or pressed here (ui_read and a click by element work on macOS)".into());
    }
    case.well()
}

fn server_closes(case: &mut Case) -> Step {
    case.prepare(true, Sign::Key)?;
    case.start()?;
    case.connected()?;
    let terminal = case.open_change()?;
    case.server.close();
    case.wait_tab("the terminal's link lost within 5 s", Duration::from_secs(5), &terminal, |t| t["link_state"] != "open")?;
    let watched = Instant::now();
    while watched.elapsed() < Duration::from_secs(5) {
        let tab = case.tab(&terminal)?;
        expect(tab["connected"] != true, "never Connected with the server gone", &tab)?;
        std::thread::sleep(Duration::from_millis(500));
    }
    case.wait("the change told as undone", Duration::from_secs(10), "terminal_read", json!({ "terminal": terminal }), |v| {
        v["rolled_back"].as_str().is_some_and(|note| note.contains("undo") || note.contains("Rolled back"))
    })?;
    case.rows_on_server("0")?;
    case.server.reopen();
    case.connected()?;
    case.run(&format!("INSERT INTO {} VALUES (2){}", case.table, case.dialect.script_end()), "script")?;
    case.rows_on_server("1")?;
    case.well()
}

fn server_silent(case: &mut Case) -> Step {
    case.prepare(true, Sign::Key)?;
    case.start()?;
    case.connected()?;
    let terminal = case.open_change()?;
    case.server.freeze(true);
    let frozen = Instant::now();
    let silent = |t: &Value| t["state_words"].to_string().to_lowercase().contains("not answering");
    // Three questions in a row unanswered, one every 10 s with 5 s to answer.
    case.wait_tab("\"Not answering\" within 60 s", Duration::from_secs(60), &terminal, silent)?;
    while frozen.elapsed() < Duration::from_secs(70) {
        let tab = case.tab(&terminal)?;
        expect(tab["link_state"] != "lost", "a silent server's sessions not closed", &tab)?;
        std::thread::sleep(Duration::from_secs(1));
    }
    case.server.freeze(false);
    case.wait_tab("answering again", Duration::from_secs(40), &terminal, |t| t["link_state"] == "open" && !silent(t))?;
    case.send(&terminal, "COMMIT;")?;
    case.rows_on_server("1")?;
    case.well()
}

fn long_silence(case: &mut Case) -> Step {
    case.prepare(true, Sign::Key)?;
    case.start()?;
    case.connected()?;
    let (dialect, table) = (Dialect::new(case.db), case.table.clone());
    let open = silence::open(&mut |tool, args| case.call(tool, args), NAME, &dialect, &table)?;
    case.server.freeze(true);
    let watched = silence::through(&mut |tool, args| case.call(tool, args), &open);
    case.server.freeze(false);
    watched?;
    silence::after(&mut |tool, args| case.call(tool, args), &open)?;
    case.rows_on_server("3")?;
    case.well()
}

fn restored_tabs(case: &mut Case) -> Step {
    case.prepare(true, Sign::Password(PASSWORD))?;
    case.start()?;
    case.connected()?;
    let sql = case.dialect.one_value("1");
    for _ in 0..6 {
        case.call("new_query_tab", json!({ "connection": NAME, "sql": sql }))?;
    }
    let quit = case.app.take().is_some_and(App::quit);
    expect(quit, "the app to quit by itself", "it did not")?;
    // The saved password is now one the server refuses.
    let profile = case.profile("127.0.0.1", case.server.port, &Sign::Password("not-the-password"));
    let saved = std::fs::read_to_string(case.dir.join("c/connections.json")).unwrap_or_default();
    let id = serde_json::from_str::<Value>(&saved).ok().and_then(|v| v[0]["id"].as_str().and_then(|id| id.parse().ok()));
    let profile = ConnectionProfile { id: id.ok_or_else(|| failed("the saved connection's id", saved.clone()))?, ..profile };
    case.save(&profile)?;
    case.server.reset_counts();
    case.start()?;
    let tabs = case.query_tabs()?;
    expect(tabs.len() >= 6, "the six tabs back", tabs.len())?;
    // All six ask for a session at once.
    // Held, so that runs can wait on a connect still under way; one that
    // ended before them leaves the refusal in place for them too.
    case.server.freeze(true);
    for tab in tabs.iter().take(6) {
        case.call("run", json!({ "query": tab, "wait_ms": 1 }))?;
    }
    case.server.freeze(false);
    std::thread::sleep(Duration::from_secs(5));
    expect(case.server.passwords() == 1, "one attempt at the server for all of them", case.server.passwords())?;
    case.well()
}

fn proxy_command(case: &mut Case) -> Step {
    const HOST: &str = "jnana-e2e-far";
    let ran = case.dir.join("proxy-ran");
    private(&case.home_ssh("config"), &format!("Host {HOST}\n  ProxyCommand sh -c 'touch {}; exit 1'\n", ran.display()))?;
    let profile = case.profile(HOST, 22, &Sign::Password(PASSWORD));
    case.save(&profile)?;
    case.start()?;
    let out = case.connect()?;
    expect(out["status"] != "connected", "not connected", &out)?;
    std::thread::sleep(Duration::from_secs(1));
    expect(!ran.exists(), "nothing run before it is allowed", "the command ran")?;
    expect(case.server.keys() == 0 && case.server.passwords() == 0, "nothing sent", format!("{} keys, {} passwords", case.server.keys(), case.server.passwords()))?;
    case.well()
}

/// Makes the case's table, runs it and drops the table and the app.
fn one(runtime: &Runtime, bin: &Path, db: &Database, side: &Side, name: &str, gaps: &mut Vec<String>) -> (Step, String) {
    let dir = std::env::temp_dir().join(format!("je-ssh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let server = match SshServer::start(runtime) {
        Ok(server) => server,
        Err(e) => return (Err(Stop::NotPossible(format!("no SSH server: {e:#}"))), String::new()),
    };
    let dialect = Dialect::new(db);
    let table = dialect.table("ssh");
    if let Err(e) = side.execute(&format!("CREATE TABLE {table} (id INTEGER)")) {
        return (Err(Stop::NotPossible(format!("no table: {e:#}"))), String::new());
    }
    let mut case = Case { bin, dir: dir.clone(), db, side, dialect, table: table.clone(), server, app: None };
    let result = match name {
        "ssh-saved-key" => saved_key(&mut case),
        "ssh-new-server" => new_server(&mut case),
        "ssh-refused-password" => refused_password(&mut case, gaps),
        "ssh-server-closes" => server_closes(&mut case),
        "ssh-server-silent" => server_silent(&mut case),
        "ssh-long-silence" => long_silence(&mut case),
        "ssh-restored-tabs" => restored_tabs(&mut case),
        "ssh-proxy-command" => proxy_command(&mut case),
        other => Err(failed("a case", other)),
    };
    let log = case.app.as_ref().map(|a| a.log_tail(12)).unwrap_or_default();
    // Killed, not quit: with a card up, a quit is the person's to press. Its
    // end also frees what it holds on the server, so the table can be dropped.
    drop(case);
    Dialect::new(db).drop_table(side, &table);
    let _ = std::fs::remove_dir_all(dir);
    (result, log)
}

pub fn run(runtime: &Runtime, bin: &Path, databases: &[&Database], only: &[String], report: &mut Report) {
    let mut gaps = Vec::new();
    for db in databases {
        eprintln!("== {}", db.name);
        let side = match Side::open(runtime, db) {
            Ok(side) => side,
            Err(e) => {
                for name in names(only) {
                    report.set(&name, &db.name, Cell::NotPossible, Duration::ZERO);
                }
                report.note(format!("{}: not reachable: {e:#}", db.name));
                continue;
            }
        };
        for name in names(only) {
            let started = Instant::now();
            let (result, log) = one(runtime, bin, db, &side, &name, &mut gaps);
            let cell = match result {
                Ok(()) => Cell::Passed,
                Err(Stop::NotPossible(why)) => {
                    report.note(format!("{name} / {}: not possible: {why}", db.name));
                    Cell::NotPossible
                }
                Err(Stop::Failed { expected, got }) => {
                    report.note(format!("FAILED {name} / {}\n  expected: {expected}\n  got: {got}\n  app log:\n    {}", db.name, log.replace('\n', "\n    ")));
                    Cell::Failed
                }
            };
            report.set(&name, &db.name, cell, started.elapsed());
            eprintln!("  {name}: {cell:?} in {:.1} s", started.elapsed().as_secs_f64());
        }
    }
    gaps.sort();
    gaps.dedup();
    gaps.into_iter().for_each(|gap| report.gap(gap));
}
