//! The reviewer's first-use cases: odd files, and how often the app reaches a
//! server it found (a stand-in that counts, never a real account).
//!
//! Not here: the case's computer and checks (`first.rs`). Each states what is
//! right, whether or not the app does it yet.

use std::net::TcpListener;
use std::time::Duration;

use serde_json::json;

use super::{Case, keys, set_mode};
use crate::app::CallError;
use crate::ctx::{Step, Stop, expect, failed};
use crate::databases::Database;
use crate::first_home::folders;
use crate::stand_in::Server;

pub const CASES: [&str; 19] = [
    "stranger-listens",
    "proxy-listens",
    "nobody-listens",
    "wrong-login",
    "no-password-x4",
    "old-passwords",
    "pgpass-refused",
    "check-again",
    "sqlalchemy-url",
    "tns-latin1",
    "tns-utf16",
    "tns-dot-oracle",
    "socket-host",
    "fifo-history",
    "dbeaver-600",
    "pgadmin-wal",
    "host-db",
    "huge-mylogin",
    "tableplus",
];

fn io(what: &str) -> impl Fn(std::io::Error) -> Stop + '_ {
    move |e| failed(what, e.to_string())
}

/// The name a stand-in takes to pass for a database server: the app contacts
/// by itself only what listens under such a name (`found/listening.rs`).
const DATABASE: &str = "postgres";

fn stand_in(case: &Case, name: &str, port: u16) -> Step<Server> {
    Server::start(&case.dir, name, port).map_err(|e| failed("a stand-in server", format!("{e:#}")))
}

/// A found server where something that is no database listens: listed, and
/// never contacted.
fn left_alone(case: &mut Case, listener: &str) -> Step {
    let server = stand_in(case, listener, 0)?;
    case.write("code/x/.env", format!("DATABASE_URL=postgres://app:fixture-pw@127.0.0.1:{}/shop\n", server.port))?;
    case.start()?;
    case.settle()?;
    one_found(case)?;
    expect(server.connections() == 0, "no connection to it", format!("{} connections, {} sign-ins", server.connections(), server.sign_ins()))
}

/// One found connection, however many places know it.
fn one_found(case: &Case) -> Step<serde_json::Value> {
    let found = case.found();
    expect(found.len() == 1, "one found connection", found.len())?;
    Ok(found[0].2.clone())
}

const GOOD: &str = "postgres://app@localhost:1/ok";

/// A good file beside an odd one: the odd one stops nothing.
fn beside_a_good_one(case: &mut Case) -> Step {
    case.write("code/ok/.env", format!("DATABASE_URL={GOOD}\n"))?;
    case.scan_lists(&keys(&[(GOOD, &["projects"])]))
}

fn tns(case: &mut Case, rel: &str, bytes: Vec<u8>) -> Step {
    case.write(rel, bytes)?;
    case.start()?;
    case.settle()?;
    let found = one_found(case)?;
    expect(found["origin"]["key"].as_str().is_some_and(|k| k.contains("ora.example.com:1521")), "the alias's server", &found["origin"]["key"])
}

const TNS: &str = "SALES =\n  (DESCRIPTION =\n    (ADDRESS = (PROTOCOL = TCP)(HOST = ora.example.com)(PORT = 1521))\n    (CONNECT_DATA = (SERVICE_NAME = finpdb)))\n";

pub fn run(case: &mut Case, name: &str) -> Step {
    match name {
        "stranger-listens" => left_alone(case, "jnana-stranger"),
        // As the cloud's proxy is called: the system cuts the name short.
        "proxy-listens" => left_alone(case, "cloud-sql-proxy.linux.amd64"),
        "nobody-listens" => {
            let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(io("a port"))?.port();
            case.write("code/x/.env", format!("DATABASE_URL=postgres://app:fixture-pw@127.0.0.1:{port}/shop\n"))?;
            case.start()?;
            case.settle()?;
            let found = one_found(case)?;
            let said = &found["origin"]["last_sign_in"];
            expect(said.is_null(), "no sign-in", said)
        }
        "wrong-login" => {
            let server = match Server::start(&case.dir, DATABASE, 15432) {
                Ok(server) => server,
                Err(e) => return Err(Stop::NotPossible(format!("port 15432 is taken: {e:#}"))),
            };
            case.write("code/x/.env", "DATABASE_URL=postgres://a:b@127.0.0.1:15432/x\n")?;
            case.start()?;
            case.settle()?;
            one_found(case)?;
            expect(server.sign_ins() == 1, "one sign-in", server.sign_ins())
        }
        "no-password-x4" => {
            let server = stand_in(case, DATABASE, 0)?;
            case.write("code/x/.env", format!("DATABASE_URL=postgres://app@127.0.0.1:{}/shop\n", server.port))?;
            for _ in 0..4 {
                case.start()?;
                case.settle()?;
                case.end()?;
            }
            expect(server.sign_ins() <= 1, "at most one sign-in in four starts", server.sign_ins())
        }
        "old-passwords" => {
            let server = stand_in(case, DATABASE, 0)?;
            let port = server.port;
            case.write(folders().pgpass, format!("127.0.0.1:{port}:shop:app:old-one\n"))?;
            case.write(".pg_service.conf", format!("[shop]\nhost=127.0.0.1\nport={port}\ndbname=shop\nuser=app\npassword=old-two\n"))?;
            case.write("code/shop/.env", format!("DATABASE_URL=postgres://app:old-three@127.0.0.1:{port}/shop\n"))?;
            case.start()?;
            case.settle()?;
            one_found(case)?;
            expect(server.sign_ins() <= 1, "at most one try", server.sign_ins())
        }
        "pgpass-refused" => {
            let server = stand_in(case, DATABASE, 0)?;
            case.write(folders().pgpass, format!("127.0.0.1:{}:shop:app:wrong\n", server.port))?;
            case.start()?;
            case.settle()?;
            let found = one_found(case)?;
            let said = &found["origin"]["last_sign_in"][0];
            expect(said == "refused" && server.sign_ins() == 1, "refused, after one try", format!("{said}, {} tries", server.sign_ins()))
        }
        "check-again" => check_again(case),
        "sqlalchemy-url" => {
            case.write("code/shop/.env", "DATABASE_URL=postgresql+psycopg2://app:fixture-pw@localhost:1/shop\n")?;
            case.scan_lists(&keys(&[("postgres://app@localhost:1/shop", &["projects"])]))
        }
        "tns-latin1" => {
            let mut bytes = b"# caf".to_vec();
            bytes.extend([0xE9, b'\n']);
            bytes.extend(TNS.as_bytes());
            tns(case, "oracle/network/admin/tnsnames.ora", bytes)
        }
        "tns-utf16" => {
            let bytes = [0xFF, 0xFE].into_iter().chain(TNS.encode_utf16().flat_map(u16::to_le_bytes)).collect();
            tns(case, "oracle/network/admin/tnsnames.ora", bytes)
        }
        "tns-dot-oracle" => tns(case, ".oracle/tnsnames.ora", TNS.as_bytes().to_vec()),
        "socket-host" => {
            case.write(".pg_service.conf", "[shop]\nhost=/tmp\nport=1\ndbname=shop\nuser=app\n")?;
            case.start()?;
            case.settle()?;
            let found = one_found(case)?;
            expect(found["host"] == "/tmp", "the socket's folder as the host", &found["host"])
        }
        "fifo-history" => {
            let fifo = case.home.0.join(".psql_history");
            let made = std::process::Command::new("mkfifo").arg(&fifo).status().map_err(io("mkfifo"))?;
            expect(made.success(), "a FIFO made", made)?;
            beside_a_good_one(case)
        }
        "dbeaver-600" => {
            let connections: serde_json::Map<String, serde_json::Value> = (0..600)
                .map(|n| {
                    let entry = json!({ "provider": "postgresql", "driver": "postgres-jdbc", "name": format!("c{n}"),
                        "configuration": { "host": format!("h{n}.example.com"), "port": "5432", "database": "shop" } });
                    (format!("postgres-jdbc-{n}"), entry)
                })
                .collect();
            let file = json!({ "folders": {}, "connections": connections }).to_string();
            case.write(&format!("{}/workspace6/General/.dbeaver/data-sources.json", folders().dbeaver), file)?;
            case.start()?;
            case.settle()?;
            let found = case.found().len();
            expect(found == 600, "600 connections", found)
        }
        "pgadmin-wal" => pgadmin_wal(case),
        "host-db" => {
            case.write("code/app/.env", "POSTGRES_HOST=db\nPOSTGRES_USER=app\nPOSTGRES_DB=shop\nPOSTGRES_PASSWORD=fixture-pw\n")?;
            case.start()?;
            case.settle()?;
            let found = case.found().len();
            expect(found <= 1, "at most one entry", found)
        }
        "huge-mylogin" => {
            // Sparse: 8 GB long, nothing on disk.
            let file = std::fs::File::create(case.home.0.join(".mylogin.cnf")).map_err(io("a file"))?;
            file.set_len(8 << 30).map_err(io("a sparse file"))?;
            beside_a_good_one(case)?;
            let used = case.app.as_ref().and_then(|a| a.memory_mb()).unwrap_or(0);
            expect(used < 1024, "under 1 GB of memory", format!("{used} MB"))
        }
        "tableplus" => {
            for dir in ["Library/Application Support/com.tinyapp.TablePlus/Data", ".config/TablePlus"] {
                std::fs::create_dir_all(case.home.0.join(dir)).map_err(io("a folder"))?;
            }
            case.scan_lists(&[])
        }
        other => Err(failed("a case", other)),
    }
}

/// Two found servers that don't answer; "Check again" on one knocks there
/// alone, and never signs in. The button is pressed: ↵ on the row connects,
/// which signs in because the user asks.
fn check_again(case: &mut Case) -> Step {
    let free = || TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).map_err(io("a port"));
    let (a, b) = (free()?, free()?);
    for (dir, port) in [("a", a), ("b", b)] {
        case.write(&format!("code/{dir}/.env"), format!("DATABASE_URL=postgres://app:fixture-pw@127.0.0.1:{port}/far_{dir}\n"))?;
    }
    case.start()?;
    case.settle()?;
    let a = stand_in(case, DATABASE, a)?;
    let b = stand_in(case, DATABASE, b)?;
    let app = case.app.as_mut().ok_or_else(|| failed("a running app", "none"))?;
    // The first of the two rows' buttons.
    match app.call("click", json!({ "label": "Check again" }), Duration::from_secs(10)) {
        Ok(_) => {}
        Err(CallError::Tool(why)) => return Err(Stop::NotPossible(format!("the button can't be pressed here: {why}"))),
        Err(e) => return Err(failed("click to answer", e.to_string())),
    }
    std::thread::sleep(Duration::from_secs(3));
    case.answers()?;
    let mut knocked = [a.connections(), b.connections()];
    knocked.sort_unstable();
    let got = format!("{knocked:?} connections, {} sign-ins", a.sign_ins() + b.sign_ins());
    expect(knocked == [0, 1] && a.sign_ins() + b.sign_ins() == 0, "one knock, at one server, and no sign-in", got)
}

/// pgAdmin's database in WAL mode, held open by a writer: read, and its folder
/// left as it was.
fn pgadmin_wal(case: &mut Case) -> Step {
    case.give("pgadmin")?;
    let path = case.home.0.join(folders().pgadmin);
    let sql = |e: rusqlite::Error| failed("the database held open", e.to_string());
    let writer = rusqlite::Connection::open(&path).map_err(sql)?;
    writer.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(())).map_err(sql)?;
    writer.execute_batch("CREATE TABLE jnana_e2e (x INTEGER)").map_err(sql)?;
    let folder = path.parent().unwrap_or(&case.home.0).to_path_buf();
    let files = || -> Step<Vec<String>> {
        let mut names: Vec<String> = std::fs::read_dir(&folder).map_err(io("the folder"))?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        Ok(names)
    };
    let before = files()?;
    case.start()?;
    case.settle()?;
    let found = case.found().len();
    case.end()?;
    let after = files()?;
    drop(writer);
    expect(found == 2, "pgAdmin's two connections", found)?;
    expect(before == after, "the same files afterwards", format!("{before:?} then {after:?}"))
}

/// A connection opened while the config folder takes no writes: a usable tab,
/// or words saying why.
pub fn read_only_open(case: &mut Case, db: &Database, address: &str) -> Step {
    case.write("code/shop/.env", format!("DATABASE_URL={address}\n"))?;
    case.start()?;
    case.settle()?;
    let id = one_found(case)?["id"].as_str().unwrap_or_default().to_string();
    let config = case.dir.join("c");
    set_mode(&config, 0o500)?;
    if std::fs::write(config.join("probe"), "").is_ok() {
        set_mode(&config, 0o700)?;
        return Err(Stop::NotPossible("this user writes to a read-only folder (root)".into()));
    }
    let outcome = (|| {
        let app = case.app.as_mut().ok_or_else(|| failed("a running app", "none"))?;
        let said = match app.call("connect", json!({ "connection": id }), Duration::from_secs(30)) {
            Ok(_) => None,
            Err(CallError::Tool(why)) => Some(why),
            Err(e) => return Err(failed("connect to answer", e.to_string())),
        };
        let state = case.answers()?;
        let tab = state["open"].as_array().into_iter().flatten().any(|o| o["connection"] == id.as_str() && o["tabs"].as_array().is_some_and(|t| !t.is_empty()));
        let error = state["connections"].as_array().into_iter().flatten().any(|c| c["id"] == id.as_str() && c["error"].is_string());
        expect(tab || error || said.is_some_and(|w| !w.is_empty()), format!("a tab on {} or words saying why", db.name).as_str(), &state)?;
        case.end()
    })();
    set_mode(&config, 0o700)?;
    outcome
}
