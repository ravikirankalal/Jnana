//! The `jnana-db` phase 3 APIs the dialog uses, in one place: parsing,
//! discovery, `tnsnames.ora`, the staged connect, the database and schema
//! lists and the tunnel test. Mostly re-exports, plus the few conversions the
//! dialog wants (sentences for errors, short meta for list rows).

use std::path::{Path, PathBuf};

use jnana_db::{ConnectionProfile, Engine, OracleConnectBy};

pub use jnana_db::discover::Found;
pub use jnana_db::parse::ParsedConnection;
pub use jnana_db::tns::TnsAlias;
pub use jnana_db::{ConnectError, ConnectErrorKind, Fix, HopResult, Stage, StageState};

/// Reads a pasted connection string; the error is a sentence for the user.
pub fn connection_string(text: &str) -> Result<ParsedConnection, String> {
    jnana_db::parse::connection_string(text).map_err(|e| format!("{e:#}"))
}

/// The aliases of the `tnsnames.ora` Jnana reads (none when there is none).
pub fn aliases() -> Vec<TnsAlias> {
    jnana_db::tns::aliases(None)
}

/// The folder a `tnsnames.ora` is read from first: `$TNS_ADMIN` when set
/// (see [`jnana_db::tns::default_path`]).
pub fn tnsnames_folder() -> String {
    match std::env::var_os("TNS_ADMIN").filter(|v| !v.is_empty()) {
        Some(dir) => tilde(Path::new(&dir)),
        None => "~/oracle/network/admin".into(),
    }
}

/// Where `tnsnames.ora` is read from, for the hints (`~/…`).
pub fn tnsnames_label() -> String {
    match jnana_db::tns::default_path() {
        Some(p) => tilde(&p),
        None => "~/oracle/network/admin/tnsnames.ora".into(),
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// `~/…` for a path under the home folder, for display.
pub fn tilde(path: &Path) -> String {
    match home().and_then(|h| path.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// `~/x` → the home folder's `x`.
pub fn expand(text: &str) -> PathBuf {
    match text.strip_prefix("~/") {
        Some(rest) => home().unwrap_or_default().join(rest),
        None => PathBuf::from(text),
    }
}

/// The steps to show before anything is reported: the first host reached,
/// every SSH step when there is a tunnel, TLS, sign in, open.
pub fn stages(profile: &ConnectionProfile) -> Vec<Stage> {
    // Where the database is: a TNS alias stands for its host and port, and
    // for the service or SID the core will name.
    let (mut host, mut port, mut target) = (profile.host.clone(), profile.port, profile.database.clone());
    if let (Engine::Oracle, OracleConnectBy::Tns(alias)) = (profile.engine, &profile.engine_settings.oracle.connect_by) {
        match jnana_db::tns::find(alias, None) {
            Some(a) => {
                host = a.host;
                port = a.port;
                target = a.service.or(a.sid).unwrap_or(target);
            }
            None => (host, target) = (alias.clone(), alias.clone()),
        }
    }
    let mut steps = match &profile.ssh {
        Some(ssh) => {
            let (first_host, first_port) =
                ssh.hops().into_iter().next().map(|h| (h.host, h.port)).unwrap_or((ssh.host.clone(), ssh.port));
            let mut steps = vec![Stage::Reach { host: first_host, port: first_port }];
            steps.extend(Stage::tunnel_steps(ssh, &host, port));
            steps
        }
        None => vec![Stage::Reach { host, port }],
    };
    steps.extend([Stage::Tls, Stage::SignIn { user: profile.user.clone() }, Stage::Open { target }]);
    steps
}

/// A database or schema to pick, with a short size or count ("31 MB", "5 tables").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub meta: String,
    /// The session's current one.
    pub current: bool,
}

/// The databases on the server (PostgreSQL, MySQL).
/// `slot`: the dialog's latest-wins slot on the metadata lane.
pub async fn list_databases(conn: &jnana_db::Connection, slot: jnana_db::MetaSlot) -> Result<Vec<Listed>, String> {
    let list = conn.list_databases(jnana_db::MetaRequest::now(Some(slot))).await.map_err(|e| format!("{e:#}"))?;
    Ok(list
        .iter()
        .cloned()
        .map(|d| Listed { meta: d.size_bytes.map(|b| size(b.max(0) as u64)).unwrap_or_default(), name: d.name, current: d.current })
        .collect())
}

/// The schemas of `database` (PostgreSQL) or the users with objects (Oracle).
pub async fn list_schemas(conn: &jnana_db::Connection, database: &str, slot: jnana_db::MetaSlot) -> Result<Vec<Listed>, String> {
    let list = conn.list_schemas(database, jnana_db::MetaRequest::now(Some(slot))).await.map_err(|e| format!("{e:#}"))?;
    Ok(list.iter().cloned().map(|s| Listed { meta: s.summary(), name: s.name, current: s.current }).collect())
}

/// Bytes as "8 MB", "1.2 GB".
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 10.0 { format!("{value:.0} {}", UNITS[unit]) } else { format!("{value:.1} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(size(31 * 1024 * 1024), "31 MB");
        assert_eq!(size(1_288_490_189), "1.2 GB");
        assert_eq!(size(512), "512 B");
    }

    #[test]
    fn plans_the_checklist() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "db.prod.internal".into();
        p.user = "jnana".into();
        p.database = "shop".into();
        assert_eq!(
            stages(&p),
            vec![
                Stage::Reach { host: "db.prod.internal".into(), port: 5432 },
                Stage::Tls,
                Stage::SignIn { user: "jnana".into() },
                Stage::Open { target: "shop".into() },
            ]
        );
        p.ssh = Some(jnana_db::SshTunnel::new("bastion.nfs.internal", "deploy"));
        assert_eq!(stages(&p)[0], Stage::Reach { host: "bastion.nfs.internal".into(), port: 22 });
    }
}
