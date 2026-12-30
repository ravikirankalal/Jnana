//! Which server the check runs on, from the environment.
//!
//! Not here: connecting (`db`).

use jnana_db::{ConnectionProfile, Engine};

pub struct Server {
    /// `postgres`, `mysql`, `mariadb` or `oracle`.
    pub engine_word: String,
    pub profile: ConnectionProfile,
}

pub fn server() -> Server {
    let var = |name: &str| std::env::var(format!("JNANA_TYPES_{name}")).ok().filter(|v| !v.is_empty());
    let word = var("ENGINE").unwrap_or_else(|| "postgres".into()).to_ascii_lowercase();
    let (engine, host, port, user, database) = match word.as_str() {
        "postgres" => (Engine::Postgres, "localhost", 5432, "postgres", "shop"),
        "mysql" | "mariadb" => (Engine::MySql, "127.0.0.1", 3306, "jnana", "shop"),
        "oracle" => (Engine::Oracle, "localhost", 1521, "jnana", "FREEPDB1"),
        other => panic!("JNANA_TYPES_ENGINE={other}: postgres, mysql, mariadb or oracle"),
    };
    let mut p = ConnectionProfile::new(engine);
    p.name = "data types".into();
    p.host = var("HOST").unwrap_or_else(|| host.into());
    p.port = var("PORT").map(|v| v.parse().expect("JNANA_TYPES_PORT")).unwrap_or(port);
    p.user = var("USER").unwrap_or_else(|| user.into());
    p.password = var("PASSWORD").unwrap_or_else(|| "jnana".into());
    p.database = var("DATABASE").unwrap_or_else(|| database.into());
    Server { engine_word: word, profile: p }
}
