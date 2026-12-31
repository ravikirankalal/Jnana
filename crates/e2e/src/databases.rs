//! The one table of databases a run can use, and a session of our own on one
//! (the app's drivers, not the app) to make and drop the fixtures.
//!
//! Not here: what SQL each engine takes (`dialect.rs`).

use std::cell::RefCell;
use std::sync::Arc;

use jnana_db::{ActivityLog, Connection, ConnectionProfile, Engine, Gated, Outcome, RunRequest, SessionId};
use tokio::runtime::Runtime;

#[derive(Clone)]
pub struct Database {
    pub name: String,
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    /// The database, or Oracle's service.
    pub database: String,
}

fn database(name: &str, engine: Engine, port: u16, user: &str, password: &str, database: &str) -> Database {
    Database { name: name.into(), engine, host: "127.0.0.1".into(), port, user: user.into(), password: password.into(), database: database.into() }
}

/// The local throwaway databases of `dev/` (CLAUDE.md).
pub fn defaults() -> Vec<Database> {
    vec![
        database("postgres", Engine::Postgres, 5432, "postgres", "jnana", "shop"),
        database("mariadb", Engine::MySql, 3306, "jnana", "jnana", "shop"),
        database("oracle", Engine::Oracle, 1521, "jnana", "jnana", "FREEPDB1"),
    ]
}

pub fn engine_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    }
}

/// `name,engine,host,port,user,password,database`. The error never repeats
/// the password.
pub fn parse(spec: &str) -> anyhow::Result<Database> {
    let parts: Vec<&str> = spec.trim().split(',').collect();
    let [name, engine, host, port, user, password, database] = parts.as_slice() else {
        anyhow::bail!("a database is name,engine,host,port,user,password,database ({} fields given)", parts.len());
    };
    let engine = match *engine {
        "postgres" => Engine::Postgres,
        "mysql" | "mariadb" => Engine::MySql,
        "oracle" => Engine::Oracle,
        other => anyhow::bail!("engine {other}: postgres, mysql, mariadb or oracle"),
    };
    Ok(Database {
        name: name.to_string(),
        engine,
        host: host.to_string(),
        port: port.parse().map_err(|_| anyhow::anyhow!("port {port} is not a number"))?,
        user: user.to_string(),
        password: password.to_string(),
        database: database.to_string(),
    })
}

/// Our own session on a database.
pub struct Side<'a> {
    runtime: &'a Runtime,
    engine: Engine,
    profile: ConnectionProfile,
    /// Opened again when its session has been given up, idle too long.
    connection: RefCell<Arc<Connection>>,
}

fn connect(runtime: &Runtime, profile: ConnectionProfile) -> anyhow::Result<Arc<Connection>> {
    Ok(runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(30), Connection::open(profile, ActivityLog::default())).await
    })??)
}

impl<'a> Side<'a> {
    pub fn open(runtime: &'a Runtime, db: &Database) -> anyhow::Result<Self> {
        let mut profile = ConnectionProfile::new(db.engine);
        profile.name = "jnana-e2e".into();
        profile.host = db.host.clone();
        profile.port = db.port;
        profile.database = db.database.clone();
        profile.user = db.user.clone();
        profile.password = db.password.clone();
        let connection = RefCell::new(connect(runtime, profile.clone())?);
        Ok(Self { runtime, engine: db.engine, profile, connection })
    }

    /// The first value of the first row `sql` answers with.
    pub fn value(&self, sql: &str) -> anyhow::Result<Option<String>> {
        let value = self.one(sql);
        match &value {
            Err(_) => drop(self.one("ROLLBACK")),
            // With autocommit off a read opens a snapshot on MySQL: ended, so
            // the next read sees what the app committed since.
            Ok(_) if self.engine == Engine::MySql => drop(self.one("COMMIT")),
            Ok(_) => {}
        }
        value
    }

    fn one(&self, sql: &str) -> anyhow::Result<Option<String>> {
        let held = self.connection.borrow().session(SessionId::FIRST);
        let session = match held {
            Some(session) => session,
            None => {
                let connection = connect(self.runtime, self.profile.clone())?;
                let session = connection.session(SessionId::FIRST);
                *self.connection.borrow_mut() = connection;
                session.ok_or_else(|| anyhow::anyhow!("no session"))?
            }
        };
        let run = |request: RunRequest| {
            self.runtime.block_on(async {
                let (handle, done) = session.start_script(sql, 10, request);
                let results = tokio::time::timeout(std::time::Duration::from_secs(60), done).await;
                drop(handle);
                results
            })
        };
        let mut results = run(RunRequest::default());
        // The gate asks before a fixture is made or dropped: answered yes, as
        // the person running this would. A refusal stays one.
        if let Ok(Ok(Gated::NeedsConfirmation(asked))) = results {
            results = run(RunRequest { token: Some(asked.token), ..RunRequest::default() });
        }
        match results.map_err(|_| anyhow::anyhow!("no answer in 60 s: {sql}"))? {
            Ok(Gated::Ran(results)) => match results.iter().find_map(|r| match &r.outcome {
                Outcome::Error(e) | Outcome::Unknown(e) => Some(e.clone()),
                _ => None,
            }) {
                Some(e) => anyhow::bail!("{e}: {sql}"),
                None => Ok(results.iter().find_map(|r| match &r.outcome {
                    Outcome::Rows(rows) => rows.cells.first().and_then(|c| c.as_deref()).map(str::to_string),
                    _ => None,
                })),
            },
            Ok(_) => anyhow::bail!("not sent (refused, or asked about twice): {sql}"),
            Err(_) => anyhow::bail!("the run was dropped: {sql}"),
        }
    }

    /// Runs one statement and keeps it: every write waits for a COMMIT, on
    /// every engine. A refused one is rolled back.
    pub fn execute(&self, sql: &str) -> anyhow::Result<()> {
        if let Err(e) = self.one(sql) {
            let _ = self.one("ROLLBACK");
            return Err(e);
        }
        self.one("COMMIT")?;
        Ok(())
    }
}
