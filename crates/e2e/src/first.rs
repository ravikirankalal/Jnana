//! "first": the first use of the app. Each case starts it on a made-up HOME
//! with discovery on and checks that the window answers within 2 s and all
//! through the scan, that what is listed is what the HOME holds, each once,
//! and that nothing panics.
//!
//! Not here: what the HOME folders hold (`first_home.rs`), the reviewer's odd
//! files and counted servers (`first/odd.rs`), the app's process (`app.rs`),
//! the scenarios of a connected app (`scenarios.rs`).

mod odd;

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jnana_db::Engine;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::app::{App, FirstUse, POLL};
use crate::ctx::{Step, Stop, expect, failed};
use crate::databases::{Database, Side};
use crate::dialect::Dialect;
use crate::first_home::{self, Home, Listed, folders};
use crate::report::{Cell, Report};

/// The column of the cases that need no server.
pub const HERE: &str = "fixtures";

const LIMIT: Duration = Duration::from_secs(10);
/// The window answers this soon, at the start and all through a scan.
const ANSWERS: Duration = Duration::from_secs(2);
/// The connections file unchanged for this long: the scan is over.
const QUIET: Duration = Duration::from_secs(3);
const SCAN_WAIT: Duration = Duration::from_secs(90);

const MANY: usize = 300;
const LARGE: usize = 20 * 1024 * 1024;

/// Cases run once, whatever databases are chosen.
const HERE_CASES: [&str; 9] = ["nothing", "all-tools", "same-database", "300", "bad-files", "read-only", "quit-scanning", "not-here", "docker"];
/// Cases run on each database.
const SERVER_CASES: [&str; 8] = ["paste", "typos", "switched-off", "refused", "asks", "empty-database", "first-run", "read-only-open"];

pub fn names(only: &[String]) -> Vec<String> {
    let tools = first_home::TOOLS.iter().map(|t| format!("only-{t}"));
    let all = HERE_CASES.iter().chain(odd::CASES.iter()).map(|s| s.to_string()).chain(tools).chain(SERVER_CASES.iter().map(|s| s.to_string()));
    all.filter(|name| only.is_empty() || only.contains(name)).collect()
}

/// One case's computer and app.
struct Case {
    bin: PathBuf,
    dir: PathBuf,
    home: Home,
    app: Option<App>,
    first_use: FirstUse,
    /// How long the last start took until the window answered.
    started_in: Duration,
}

impl Case {
    fn new(bin: &Path, dir: PathBuf) -> anyhow::Result<Self> {
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("h");
        std::fs::create_dir_all(&home)?;
        // Nothing of this computer's PATH: no docker unless the case makes one.
        let first_use = FirstUse { path: home.join("bin").display().to_string(), docker_elsewhere: true };
        Ok(Self { bin: bin.to_path_buf(), dir, home: Home(home), app: None, first_use, started_in: Duration::ZERO })
    }

    fn give(&self, tool: &str) -> Step {
        self.home.give(tool).map_err(|e| failed(format!("{tool}'s files made"), format!("{e:#}")))
    }

    fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) -> Step {
        self.home.write(rel, bytes.as_ref()).map_err(|e| failed(format!("{rel} written"), format!("{e:#}")))
    }

    fn start(&mut self) -> Step {
        let started = Instant::now();
        let app = App::start_first_use(&self.bin, &self.dir, self.first_use.clone()).map_err(|e| failed("the app started", format!("{e:#}")))?;
        self.started_in = started.elapsed();
        self.app = Some(app);
        Ok(())
    }

    /// A call that must be answered at once, the app scanning or not.
    fn call(&mut self, tool: &str, args: Value) -> Step<Value> {
        let app = self.app.as_mut().ok_or_else(|| failed("a running app", "none"))?;
        app.call(tool, args, LIMIT).map_err(|e| failed(format!("{tool} to answer"), e.to_string()))
    }

    fn answers(&mut self) -> Step<Value> {
        let started = Instant::now();
        let state = self.call("app_state", json!({}))?;
        expect(started.elapsed() < ANSWERS, "the window answering within 2 s", format!("{:?}", started.elapsed()))?;
        Ok(state)
    }

    /// The saved connections, as the app wrote them.
    fn saved(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.dir.join("c/connections.json")).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// Waits, the window answering all the while, until the scan and its
    /// sign-ins have stopped writing.
    fn settle(&mut self) -> Step {
        let started = Instant::now();
        let (mut last, mut since) = (String::new(), Instant::now());
        loop {
            self.answers()?;
            let now = std::fs::read_to_string(self.dir.join("c/connections.json")).unwrap_or_default();
            if now != last {
                (last, since) = (now, Instant::now());
            } else if since.elapsed() >= QUIET && !last.contains("\"trying\"") {
                return Ok(());
            }
            expect(started.elapsed() < SCAN_WAIT, "the scan to end", format!("still changing after {SCAN_WAIT:?}"))?;
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// What the scan found and saved, an open port alone left out: what
    /// this computer's own servers add is not the case's.
    fn found(&self) -> Vec<(String, Vec<String>, Value)> {
        self.saved()
            .into_iter()
            .filter_map(|p| {
                let origin = &p["origin"];
                let places: BTreeSet<String> = origin["sources"]
                    .as_array()?
                    .iter()
                    .filter_map(|s| s["place"].as_str())
                    .filter(|place| !matches!(*place, "ports" | "env"))
                    .map(str::to_string)
                    .collect();
                let key = origin["key"].as_str()?.to_string();
                (!places.is_empty()).then(|| (key, places.into_iter().collect(), p.clone()))
            })
            .collect()
    }

    /// Exactly `expected` is listed, each once, with the places that know it.
    fn lists(&mut self, expected: &[Listed]) -> Step {
        let found = self.found();
        let mut got: BTreeMap<&str, Vec<Vec<&str>>> = BTreeMap::new();
        for (key, places, _) in &found {
            got.entry(key).or_default().push(places.iter().map(String::as_str).collect());
        }
        let mut wrong = Vec::new();
        for (key, places) in expected {
            let mut places = places.clone();
            places.sort_unstable();
            match got.remove(key.as_str()) {
                Some(entries) if entries.len() == 1 && entries[0] == places => {}
                other => wrong.push(format!("{key}: expected once from {places:?}, got {other:?}")),
            }
        }
        wrong.extend(got.keys().map(|key| format!("{key}: listed, and not in the files")));
        expect(wrong.is_empty(), "what the files hold, each once", wrong.join("; "))?;
        // The window lists every saved one.
        let state = self.answers()?;
        let listed = state["connections"].as_array().map_or(0, Vec::len);
        let saved = self.saved().len();
        expect(listed == saved, format!("{saved} connections in the window").as_str(), listed)
    }

    /// Ends the app: no panic, and it quits by itself.
    fn end(&mut self) -> Step {
        let Some(app) = self.app.take() else { return Ok(()) };
        let log = std::fs::read_to_string(self.dir.join("app.log")).unwrap_or_default();
        let panic = log.lines().find(|l| l.contains("panicked")).map(str::to_string);
        let quit = app.quit();
        expect(panic.is_none(), "no panic in the log", panic.unwrap_or_default())?;
        expect(quit, "the app to quit by itself", "it did not")
    }

    /// The HOME as it is, scanned, lists exactly `expected`.
    fn scan_lists(&mut self, expected: &[Listed]) -> Step {
        self.start()?;
        self.settle()?;
        self.lists(expected)
    }

    /// Types `text` into the start page's field and presses Enter.
    fn enter(&mut self, text: &str) -> Step {
        self.call("dispatch_action", json!({ "name": "jnana::NewConnection" }))?;
        self.call("type_text", json!({ "text": text }))?;
        self.call("press", json!({ "keys": "enter" }))?;
        Ok(())
    }

    /// Enters `address` and waits for the connection to `db` it opens.
    fn connects(&mut self, address: &str, user: &str, database: &str) -> Step<String> {
        self.enter(address)?;
        let started = Instant::now();
        loop {
            let state = self.answers()?;
            let mine: Vec<String> = self
                .saved()
                .iter()
                .filter(|p| p["user"].as_str() == Some(user) && p["database"].as_str() == Some(database))
                .filter_map(|p| p["id"].as_str().map(str::to_string))
                .collect();
            let connected = state["connections"].as_array().into_iter().flatten().find(|c| {
                c["status"] == "connected" && c["id"].as_str().is_some_and(|id| mine.iter().any(|m| m == id))
            });
            if let Some(connected) = connected {
                expect(mine.len() == 1, "one saved connection", mine.len())?;
                return Ok(connected["id"].as_str().unwrap_or_default().to_string());
            }
            if started.elapsed() > Duration::from_secs(20) {
                return Err(failed("connected and saved", state["connections"].to_string()));
            }
            std::thread::sleep(POLL);
        }
    }
}

fn keys(list: &[(&str, &[&'static str])]) -> Vec<Listed> {
    list.iter().map(|(key, places)| (key.to_string(), places.to_vec())).collect()
}

/// Every tool's files, and 300 more in `.pgpass`'s stead when `many`.
fn many_pgpass(case: &Case) -> Step<Vec<Listed>> {
    let lines: String = (0..MANY).map(|n| format!("localhost:1:db{n:03}:app:fixture-pw\n")).collect();
    case.write(folders().pgpass, lines)?;
    Ok((0..MANY).map(|n| (format!("postgres://app@localhost:1/db{n:03}"), vec!["pg"])).collect())
}

fn here(case: &mut Case, name: &str) -> Step {
    if let Some(tool) = name.strip_prefix("only-") {
        let tool = first_home::TOOLS.iter().copied().find(|t| *t == tool).ok_or_else(|| failed("a tool", tool))?;
        case.give(tool)?;
        return case.scan_lists(&first_home::alone(tool));
    }
    if odd::CASES.contains(&name) {
        return odd::run(case, name);
    }
    match name {
        "nothing" => case.scan_lists(&[]),
        "all-tools" => {
            for tool in first_home::TOOLS {
                case.give(tool)?;
            }
            case.scan_lists(&first_home::together())
        }
        "same-database" => {
            case.write(folders().pgpass, "localhost:1:shop:app:fixture-pw\n")?;
            case.write(".pg_service.conf", "[shop]\nhost=localhost\nport=1\ndbname=shop\nuser=app\n")?;
            case.write("code/shop/.env", "DATABASE_URL=postgres://app@localhost:1/shop\n")?;
            case.write(".bash_history", "psql -h localhost -p 1 -U app -d shop\n")?;
            case.scan_lists(&keys(&[("postgres://app@localhost:1/shop", &["pg", "projects", "shell_history"])]))
        }
        "300" => {
            let expected = many_pgpass(case)?;
            case.scan_lists(&expected)
        }
        "bad-files" => bad_files(case),
        "read-only" => read_only(case),
        "quit-scanning" => {
            for tool in first_home::TOOLS {
                case.give(tool)?;
            }
            case.start()?;
            case.end()?;
            case.start()?;
            case.settle()?;
            case.lists(&first_home::together())
        }
        "not-here" => not_here(case),
        "docker" => docker(case),
        other => Err(failed("a case", other)),
    }
}

/// Broken, empty, unreadable and very large files around one good one.
fn bad_files(case: &mut Case) -> Step {
    let f = folders();
    case.write("code/bad/config/database.yml", "development:\n  adapter: postgresql\n  database: [c_bad_yaml\n")?;
    case.write("code/env/.env", "DB_CONNECTION=pgsql\nDB_HOST=localhost\nDB_DATABASE=[c_bad\nPGHOST=\"localhost\nMYSQL_HOST=$(hostname)\n")?;
    case.write(&format!("{}/system24/o.jdeveloper.db.connection/connections.json", f.sqldeveloper), "{\"connections\":[")?;
    case.write(&format!("{}/connections.xml", f.workbench), "<?xml version=\"1.0\"?>\n<data><value>")?;
    for empty in [f.pgpass, f.pgcli, ".pg_service.conf", ".myclirc", ".mylogin.cnf", ".usqlpass", ".ssh/config", "code/empty/.env", "code/empty/compose.yaml"] {
        case.write(empty, "")?;
    }
    case.write(f.pgadmin, "this is no database")?;
    let large = "# a line of nothing\n".repeat(LARGE / 20);
    case.write("code/large/.env", &large)?;
    case.write(".bash_history", &large)?;
    // As root this is still read: it holds no database either way.
    case.write("code/locked/.env", "# locked\n")?;
    set_mode(&case.home.0.join("code/locked/.env"), 0o000)?;
    case.write("code/ok/.env", "DATABASE_URL=postgres://app@localhost:1/ok\n")?;
    case.scan_lists(&keys(&[("postgres://app@localhost:1/ok", &["projects"])]))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Step {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| failed("the mode set", e.to_string()))
}

/// The config folder stops taking writes, then a database appears.
fn read_only(case: &mut Case) -> Step {
    case.start()?;
    case.settle()?;
    let config = case.dir.join("c");
    set_mode(&config, 0o500)?;
    if std::fs::write(config.join("probe"), "").is_ok() {
        set_mode(&config, 0o700)?;
        return Err(Stop::NotPossible("this user writes to a read-only folder (root)".into()));
    }
    let outcome = (|| {
        case.write("code/late/.env", "DATABASE_URL=postgres://app@localhost:1/late\n")?;
        case.call("palette_open", json!({ "scope": "Actions", "query": "Look for databases" }))?;
        case.call("palette_pick", json!({ "label": "Look for databases" }))?;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(8) {
            case.answers()?;
            std::thread::sleep(Duration::from_millis(200));
        }
        case.end()
    })();
    set_mode(&config, 0o700)?;
    outcome
}

/// Files naming this computer by its network address: listed, never tried.
fn not_here(case: &mut Case) -> Step {
    // Nothing is sent: a UDP "connect" only picks the address it would use.
    let address = UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()))
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
        .ok_or_else(|| Stop::NotPossible("this computer has no network address".into()))?;
    let listener = TcpListener::bind("0.0.0.0:0").map_err(|e| failed("a listener", e.to_string()))?;
    listener.set_nonblocking(true).map_err(|e| failed("a listener", e.to_string()))?;
    let port = listener.local_addr().map_err(|e| failed("a listener", e.to_string()))?.port();
    case.write(folders().pgpass, format!("{address}:{port}:shop:app:fixture-pw\n"))?;
    case.write("code/far/.env", format!("DATABASE_URL=postgres://app:fixture-pw@{address}:{port}/other\n"))?;
    case.write(".pg_service.conf", format!("[far]\nhost={address}\nport={port}\ndbname=service\nuser=app\n"))?;
    case.scan_lists(&[
        (format!("postgres://app@{address}:{port}/shop"), vec!["pg"]),
        (format!("postgres://app@{address}:{port}/other"), vec!["projects"]),
        (format!("postgres://app@{address}:{port}/service"), vec!["pg"]),
    ])?;
    match listener.accept() {
        Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(()),
        other => Err(failed("no connection to a host that isn't named as this computer", format!("{other:?}"))),
    }
}

/// A `docker` of the case's own, answering for one container.
fn docker(case: &mut Case) -> Step {
    case.first_use.docker_elsewhere = false;
    let script = "#!/bin/sh\ncase \"$1\" in\ncontext) echo 'unix:///var/run/docker.sock' ;;\n\
        ps) printf 'app-db-1\\tpostgres:alpine\\t0.0.0.0:1->5432/tcp\\n' ;;\n\
        inspect) echo db; echo /nowhere; echo POSTGRES_DB=example; echo POSTGRES_PASSWORD=fixture-pw ;;\nesac\n";
    case.write("bin/docker", script)?;
    for path in [case.home.0.join("bin/docker"), case.home.0.join("bin")] {
        set_mode(&path, 0o755)?;
    }
    case.scan_lists(&keys(&[("postgres://postgres@localhost:1/example", &["docker"])]))
}

fn url(db: &Database, scheme: &str, password: &str, database: &str) -> String {
    format!("{scheme}://{}:{password}@{}:{}/{database}", db.user, db.host, db.port)
}

/// The common forms of `db`'s address.
fn forms(db: &Database) -> Vec<(&'static str, String)> {
    let Database { host, port, user, password, database, .. } = db;
    match db.engine {
        Engine::Postgres => vec![
            ("url", url(db, "postgres", password, database)),
            ("postgresql url", url(db, "postgresql", password, database)),
            ("jdbc", format!("jdbc:postgresql://{host}:{port}/{database}?user={user}&password={password}")),
            ("conninfo", format!("host={host} port={port} dbname={database} user={user} password={password}")),
            ("psql", format!("PGPASSWORD={password} psql -h {host} -p {port} -U {user} -d {database}")),
            (".env line", format!("DATABASE_URL={}", url(db, "postgres", password, database))),
        ],
        Engine::MySql => vec![
            ("url", url(db, "mysql", password, database)),
            ("mariadb url", url(db, "mariadb", password, database)),
            ("jdbc", format!("jdbc:mysql://{host}:{port}/{database}?user={user}&password={password}")),
            ("mysql", format!("mysql -h {host} -P {port} -u {user} -p{password} {database}")),
            (".env line", format!("DATABASE_URL={}", url(db, "mysql", password, database))),
        ],
        Engine::Oracle => vec![
            ("url", url(db, "oracle", password, database)),
            ("easy connect", format!("{user}/{password}@//{host}:{port}/{database}")),
            ("easy connect, no slashes", format!("{user}/{password}@{host}:{port}/{database}")),
            ("jdbc", format!("jdbc:oracle:thin:{user}/{password}@//{host}:{port}/{database}")),
            ("sqlplus", format!("sqlplus {user}/{password}@//{host}:{port}/{database}")),
        ],
    }
}

/// Each form on a computer of its own, so none finds the last one's.
fn paste(bin: &Path, dir: &Path, db: &Database) -> Step {
    let mut wrong = Vec::new();
    for (form, address) in forms(db) {
        let mut case = Case::new(bin, dir.to_path_buf()).map_err(|e| failed("a home", e.to_string()))?;
        let outcome = case.start().and_then(|()| case.settle()).and_then(|()| case.connects(&address, &db.user, &db.database)).and_then(|_| case.end());
        if let Err(stop) = outcome {
            wrong.push(format!("{form}: {}", words(&stop)));
        }
    }
    expect(wrong.is_empty(), "every form connecting", wrong.join("; "))
}

fn words(stop: &Stop) -> String {
    match stop {
        Stop::Failed { expected, got } => format!("expected {expected}, got {got}"),
        Stop::NotPossible(why) => why.clone(),
    }
}

/// Five addresses with a slip in each: nothing is saved, nothing breaks.
fn typos(case: &mut Case, db: &Database) -> Step {
    let engine = match db.engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    };
    let Database { host, port, user, database, .. } = db;
    let slips = [
        format!("{engine}x://{user}@{host}:{port}/{database}"),
        format!("{engine}:/{user}@{host}:{port}/{database}"),
        format!("{engine}://{user}@{host}:{port}x/{database}"),
        format!("{engine}://{user}@{host}:99999/{database}"),
        format!("{engine}//{host}:{port}/{database}"),
    ];
    case.start()?;
    case.settle()?;
    for slip in slips {
        case.enter(&slip)?;
        std::thread::sleep(Duration::from_secs(1));
        case.answers()?;
        let added = case.saved().iter().filter(|p| p["origin"].is_null()).count();
        expect(added == 0, format!("nothing saved for {slip}").as_str(), added)?;
        case.call("press", json!({ "keys": "escape" }))?;
    }
    Ok(())
}

/// Jnana's own rule, over this computer's ports as a case's app sees them:
/// with no port named, no container engine is asked.
fn signs_in_by_itself(case: &Case, db: &Database, port: u16, password: Option<&str>) -> bool {
    let mut profile = jnana_db::ConnectionProfile::new(db.engine);
    profile.host = db.host.clone();
    profile.port = port;
    profile.password = password.unwrap_or_default().to_string();
    jnana_db::found::may_sign_in(&profile, &jnana_db::found::listening_now(&case.home.0, &[]))
}

/// One found server in a given state: listed once, with what became of the
/// sign-in kept.
fn found_server(case: &mut Case, db: &Database, port: u16, password: Option<&str>, kind: Option<&str>) -> Step {
    let engine = match db.engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    };
    if !matches!(db.host.as_str(), "localhost" | "127.0.0.1") {
        return Err(Stop::NotPossible("Jnana signs in by itself only to this computer".into()));
    }
    let secret = password.map(|p| format!(":{p}")).unwrap_or_default();
    case.write("code/shop/.env", format!("DATABASE_URL={engine}://{}{secret}@{}:{port}/{}\n", db.user, db.host, db.database))?;
    // A person is told of a sign-in only where Jnana signs in by itself: a
    // database server this computer runs, not one behind a port that only a
    // container engine carries (decision 13; a case's Docker is elsewhere, so
    // no container is named to Jnana here), and never Oracle without a
    // password. Elsewhere the row is found and waits for a click.
    let kind = kind.filter(|_| signs_in_by_itself(case, db, port, password));
    case.start()?;
    case.settle()?;
    let found = case.found();
    expect(found.len() == 1, "one found connection", found.len())?;
    let said = found[0].2["origin"]["last_sign_in"][0].clone();
    // None: nothing was contacted, so no sign-in is kept.
    let as_expected = kind.map_or_else(|| said.is_null(), |kind| said == kind);
    expect(as_expected, format!("the sign-in kept as {kind:?}").as_str(), &said)?;
    case.answers().map(|_| ())
}

/// A database with nothing in it: connected, and the panel says so.
fn empty_database(case: &mut Case, db: &Database, side: &Side) -> Step {
    const NAME: &str = "jnana_e2e_empty";
    if db.engine == Engine::Oracle {
        return Err(Stop::NotPossible("an empty schema needs a user of its own".into()));
    }
    if let Err(e) = side.execute(&format!("CREATE DATABASE {NAME}")) {
        return Err(Stop::NotPossible(format!("{} may not create a database: {e:#}", db.user)));
    }
    let outcome = (|| {
        let scheme = if db.engine == Engine::Postgres { "postgres" } else { "mysql" };
        case.start()?;
        case.settle()?;
        let id = case.connects(&url(db, scheme, &db.password, NAME), &db.user, NAME)?;
        let read = case.call("explorer_read", json!({ "connection": id }))?;
        let own = read["schemas"].as_array().into_iter().flatten().filter(|s| s["schema"] == "public" || s["schema"] == NAME);
        let objects: usize = own.map(|s| s["objects"].as_array().map_or(0, Vec::len)).sum();
        expect(objects == 0, "no objects", objects)?;
        case.end()
    })();
    let force = if db.engine == Engine::Postgres { " WITH (FORCE)" } else { "" };
    let _ = side.execute(&format!("DROP DATABASE {NAME}{force}"));
    outcome
}

/// A found database, a first query, a first table, quit and start again.
fn first_run(case: &mut Case, db: &Database, side: &Side) -> Step {
    let dialect = Dialect::new(db);
    let table = dialect.table("first");
    side.execute(&format!("CREATE TABLE {table} (id integer)")).map_err(|e| failed("a table made", format!("{e:#}")))?;
    let outcome = (|| {
        let scheme = match db.engine {
            Engine::Postgres => "postgres",
            Engine::MySql => "mysql",
            Engine::Oracle => "oracle",
        };
        case.write("code/shop/.env", format!("DATABASE_URL={}\n", url(db, scheme, &db.password, &db.database)))?;
        case.start()?;
        case.settle()?;
        let found = case.found();
        expect(found.len() == 1, "one found connection", found.len())?;
        let id = found[0].2["id"].as_str().unwrap_or_default().to_string();
        case.call("connect", json!({ "connection": id }))?;
        let run = case.call("new_query_tab", json!({ "connection": id, "sql": dialect.one_value("41 + 1"), "run": true, "mode": "statement" }))?;
        expect(run["grid"]["rows"][0]["cells"][0] == "42", "42", &run["messages"])?;
        case.call("explorer_open", json!({ "connection": id, "schema": dialect.schema, "table": table }))?;
        case.answers()?;
        let before: Vec<String> = case.found().into_iter().map(|f| f.0).collect();
        let count = case.saved().len();
        case.end()?;
        case.start()?;
        case.settle()?;
        let after: Vec<String> = case.found().into_iter().map(|f| f.0).collect();
        expect(after == before && case.saved().len() == count, "nothing found twice", format!("{before:?} then {after:?}"))?;
        case.end()
    })();
    dialect.drop_table(side, &table);
    outcome
}

fn on_server(case: &mut Case, name: &str, db: &Database, side: &Side) -> Step {
    match name {
        "paste" => paste(&case.bin.clone(), &case.dir.clone(), db),
        "typos" => typos(case, db),
        // Nobody listens: known without contact, so no sign-in is tried (the
        // row says "Not answering", which only the window shows).
        "switched-off" => found_server(case, db, 1, Some(&db.password), None),
        "refused" => found_server(case, db, db.port, Some("not-the-password"), Some("refused")),
        "asks" => found_server(case, db, db.port, None, Some("no_password")),
        "empty-database" => empty_database(case, db, side),
        "first-run" => first_run(case, db, side),
        "read-only-open" => {
            let scheme = match db.engine {
                Engine::Postgres => "postgres",
                Engine::MySql => "mysql",
                Engine::Oracle => "oracle",
            };
            odd::read_only_open(case, db, &url(db, scheme, &db.password, &db.database))
        }
        other => Err(failed("a case", other)),
    }
}

/// Runs one case and writes its cell.
fn record(report: &mut Report, name: &str, column: &str, bin: &Path, run: impl FnOnce(&mut Case) -> Step) {
    let dir = std::env::temp_dir().join(format!("je-first-{}", std::process::id()));
    let started = Instant::now();
    let mut case = match Case::new(bin, dir) {
        Ok(case) => case,
        Err(e) => return report.note(format!("{name} / {column}: {e:#}")),
    };
    let mut result = run(&mut case).and_then(|()| case.end());
    // Checked last, so a slow start doesn't hide what else is wrong.
    if result.is_ok() && case.started_in >= ANSWERS {
        result = Err(failed("the window answering within 2 s of starting", format!("{:?}", case.started_in)));
    }
    let cell = match result {
        Ok(()) => Cell::Passed,
        Err(Stop::NotPossible(why)) => {
            report.note(format!("{name} / {column}: not possible: {why}"));
            Cell::NotPossible
        }
        Err(Stop::Failed { expected, got }) => {
            let log = case.app.as_ref().map(|a| a.log_tail(12)).unwrap_or_default();
            report.note(format!("FAILED {name} / {column}\n  expected: {expected}\n  got: {got}\n  app log:\n    {}", log.replace('\n', "\n    ")));
            Cell::Failed
        }
    };
    report.set(name, column, cell, started.elapsed());
    eprintln!("  {name}: {cell:?} in {:.1} s", started.elapsed().as_secs_f64());
    // Dropping it kills what is still running.
    let dir = case.dir.clone();
    drop(case);
    let _ = std::fs::remove_dir_all(dir);
}

pub fn run(runtime: &Runtime, bin: &Path, databases: &[&Database], only: &[String], report: &mut Report) {
    report.gap("first use: whether the page has a next step is not read (no tool reads the start page off macOS)".into());
    report.gap("first use: a deleted connection staying deleted (Delete is in a row's right-click menu only)".into());
    report.gap("first use: a row's \"Not answering\" words are not read (no tool reads the start page off macOS)".into());
    for name in names(only) {
        if SERVER_CASES.contains(&name.as_str()) {
            for db in databases {
                match Side::open(runtime, db) {
                    Ok(side) => record(report, &name, &db.name, bin, |case| on_server(case, &name, db, &side)),
                    Err(e) => {
                        report.set(&name, &db.name, Cell::NotPossible, Duration::ZERO);
                        report.note(format!("{}: not reachable: {e:#}", db.name));
                    }
                }
            }
        } else {
            record(report, &name, HERE, bin, |case| here(case, &name));
        }
    }
}
