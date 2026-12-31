//! A new user's computer, made up: the HOME folders a first-use case starts
//! with, from the readers' own fixtures (`crates/db/tests/fixtures/clients`),
//! and what the app must list for each.
//!
//! Not here: what a case does with the app (`first.rs`).

use std::path::{Path, PathBuf};

/// A database the app must list: its key, and the places that know it.
pub type Listed = (String, Vec<&'static str>);

/// What `every_tool` holds (`crates/db/tests/found_scan.rs`, with usql's
/// local Oracle moved to a closed port: a real listener is never signed in
/// to with a made-up password).
const ALL: &[(&str, &[&str])] = &[
    ("mysql://app@localhost:3307/crm", &["dbeaver"]),
    ("mysql://blog@maria.example.com:3306/blog", &["dbeaver"]),
    ("oracle://sales@ora.example.com:1521/sales", &["dbeaver"]),
    ("postgres://shop_ro@db.example.com:5433/shop", &["dbeaver", "shell_history"]),
    ("mysql://root@game.example.net:2022~ssh:42069/levels?via=game.example.net:2022", &["jetbrains"]),
    ("postgres://orders_ro@orders-db.example.com:5433/orders?via=bastion.example.com:2222", &["pgadmin"]),
    ("postgres://postgres@localhost:5432/postgres", &["pgadmin", "usql"]),
    ("mysql://root@localhost:3306/", &["mysql", "usql", "workbench"]),
    ("mysql://scoresuser@scores-copy.cluster-example.us-east-1.rds.amazonaws.com:3306/scores", &["workbench"]),
    ("mysql://reader@reports.cluster-ro-example.us-east-1.rds.amazonaws.com:3306/", &["workbench"]),
    ("oracle://system@localhost:1521/orcl", &["sqldeveloper"]),
    ("postgres://postgres@localhost:50000/AutoServiceDb", &["vscode"]),
    ("mysql://booker@localhost:3306/Booker", &["vscode"]),
    ("postgres://booker@db-booker.example.cloud:26257/booker", &["vscode"]),
    ("postgres://app@10.0.0.5:5432/app?via=bastion.example.com:2222", &["vscode"]),
    ("postgres://postgres@db:5432/postgres", &["pg"]),
    ("postgres://reader@reports.example.com:6432/reports", &["pg"]),
    ("postgres://jnana@localhost:5432/shop", &["pg"]),
    ("postgres://dbuser_dba@localhost:5432/meta", &["pg"]),
    ("postgres://dbuser_dba@pg-test.example.internal:5433/test", &["pg"]),
    ("postgres://app@10.0.0.11:5432/app", &["pg"]),
    ("postgres://billing_ro@billing-db.example.com:5432/billing", &["pg"]),
    ("mysql://inv@inventory-db.example.com:3306/inventory", &["mysql"]),
    ("mysql://app@db-staging.example.com:3307/", &["mysql"]),
    ("mysql://reader@reports.example.com:3306/", &["mysql"]),
    ("mysql://local@localhost:3306/", &["mysql"]),
    ("oracle://ops@ora-rac.example.com:1525/racdb", &["oracle"]),
    ("oracle://sys@ora-old.example.com:1522/orcl", &["oracle"]),
    ("oracle://hr@ora-hr.example.com:1521/hrpdb", &["oracle"]),
    ("oracle://sales@localhost:1521/tns:sales.example.com", &["oracle"]),
    ("oracle://@ora-fin.example.com:1521/finpdb", &["oracle"]),
    ("oracle://@ora-dw.example.com:1521/dw", &["oracle"]),
    ("oracle://system@localhost:1/free", &["usql"]),
    ("oracle://system@ora-prod.example.com:1521/free", &["usql"]),
    ("oracle://system@localhost:1522/db1", &["usql"]),
    ("postgres://app@db.example.com:5432/postgres", &["usql"]),
    ("postgres://me@localhost:5434/shop_dev", &["shell_history"]),
    ("mysql://crm@crm-db.example.com:3307/crm", &["shell_history"]),
    ("mysql://reader@reports.example.com:3306/reports", &["shell_history"]),
    ("oracle://hr@ora-hr.example.com:1521/hr", &["shell_history"]),
    ("oracle://scott@localhost:1521/tns:orcl", &["shell_history"]),
    ("postgres://multi@multi.example.com:5432/lines", &["shell_history"]),
    ("mysql://root@localhost:3310/laravel", &["projects"]),
    ("postgres://sail@localhost:5436/laravel", &["projects"]),
    ("mysql://petclinic@localhost:3306/petclinic", &["projects"]),
    ("postgres://petclinic@localhost:5432/petclinic", &["projects"]),
    ("postgres://postgres@localhost:5432/shop_development", &["projects"]),
    ("postgres://postgres@localhost:5432/shop_test", &["projects"]),
    ("postgres://shop@localhost:5432/shop_production", &["projects"]),
    ("postgres://postgres@db.internal.example.com:5432/postgres?via=jump.example.com:22,bastion.example.com:2222", &["ssh"]),
    ("mysql://root@bastion.example.com:2222~ssh:3306/?via=jump.example.com:22,bastion.example.com:2222", &["ssh"]),
    ("postgres://postgres@warehouse.internal.example.com:5433/postgres?via=analytics-gw.example.com:22", &["ssh"]),
];

/// The tools a case can give the computer, as the scan names its places.
pub const TOOLS: [&str; 13] =
    ["dbeaver", "jetbrains", "pgadmin", "workbench", "sqldeveloper", "vscode", "pg", "mysql", "oracle", "usql", "shell_history", "projects", "ssh"];

/// What the app must list when only `tool` is there.
pub fn alone(tool: &'static str) -> Vec<Listed> {
    ALL.iter().filter(|(_, places)| places.contains(&tool)).map(|(key, _)| (key.to_string(), vec![tool])).collect()
}

/// What the app must list when every tool is there.
pub fn together() -> Vec<Listed> {
    ALL.iter().map(|(key, places)| (key.to_string(), places.to_vec())).collect()
}

/// A made-up HOME.
pub struct Home(pub PathBuf);

impl Home {
    pub fn write(&self, rel: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
        as_its_tool_writes(&path)
    }

    /// Puts the fixture (a file or a folder) at `rel`.
    fn put(&self, fixture: &str, rel: &str) -> anyhow::Result<()> {
        fn walk(from: &Path, to: &Path) -> anyhow::Result<()> {
            if from.is_dir() {
                std::fs::create_dir_all(to)?;
                for entry in std::fs::read_dir(from)? {
                    let entry = entry?;
                    walk(&entry.path(), &to.join(entry.file_name()))?;
                }
            } else {
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(from, to)?;
                as_its_tool_writes(to)?;
            }
            Ok(())
        }
        walk(&fixtures().join(fixture), &self.0.join(rel))
    }

    /// Gives this computer `tool`'s settings.
    pub fn give(&self, tool: &str) -> anyhow::Result<()> {
        let f = folders();
        match tool {
            "dbeaver" => {
                let at = format!("{}/workspace6/General/.dbeaver", f.dbeaver);
                self.put("dbeaver/desktop-26/data-sources.json", &format!("{at}/data-sources.json"))?;
                self.write(&format!("{at}/credentials-config.json"), &base64("dbeaver/desktop-26/credentials-config.json.b64")?)
            }
            "jetbrains" => {
                self.put("datagrip/options-ssh/options", &format!("{}/JetBrains/DataGrip2025.3/options", f.config))?;
                self.put("datagrip/idea-2025-mariadb/.idea", "code/game/.idea")
            }
            "pgadmin" => {
                let db = self.0.join(f.pgadmin);
                if let Some(parent) = db.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                rusqlite::Connection::open(&db)?.execute_batch(&std::fs::read_to_string(fixtures().join("pgadmin/pgadmin4-v9.sql"))?)?;
                Ok(())
            }
            "workbench" => self.put("mysql-workbench/macos-8.0/connections.xml", &format!("{}/connections.xml", f.workbench)),
            "sqldeveloper" => self.put(
                "sql-developer/connections-24.3.json",
                &format!("{}/system24.3.1.347.1826/o.jdeveloper.db.connection/connections.json", f.sqldeveloper),
            ),
            "vscode" => self.put("vscode/project/.vscode", "code/booker/.vscode"),
            "pg" => {
                self.put("libpq/pgpass-hosts", f.pgpass)?;
                self.put("libpq/pg_service.conf", ".pg_service.conf")?;
                self.put("pgcli/config-first-start", f.pgcli)
            }
            "mysql" => {
                self.put("mycli/myclirc-first-start", ".myclirc")?;
                self.write(".mylogin.cnf", &base64("mysql/mylogin.cnf.b64")?)
            }
            "oracle" => {
                self.put("oracle/sqlcl-26", ".dbtools/connections")?;
                self.put("oracle/tns/ifile", "oracle/network/admin")
            }
            "usql" => {
                let text = std::fs::read_to_string(fixtures().join("usql/config.yaml"))?;
                let closed = text.replacen("hostname: localhost\n    port: 1521", "hostname: localhost\n    port: 1", 1);
                anyhow::ensure!(closed != text, "usql's fixture has no local Oracle where it was");
                self.write(&format!("{}/usql/config.yaml", f.config), closed.as_bytes())?;
                self.put("usql/usqlpass", ".usqlpass")
            }
            "shell_history" => {
                self.put("shell-history/bash_history", ".bash_history")?;
                self.put("shell-history/zsh_history", ".zsh_history")?;
                self.put("shell-history/fish_history", ".local/share/fish/fish_history")
            }
            "projects" => {
                for (fixture, rel) in [
                    ("laravel.env", "shop/.env"),
                    ("laravel.env.example", "shop/.env.example"),
                    ("laravel.env.example", "fresh/.env"),
                    ("sail.env", "sail/.env"),
                    ("sail-compose.yaml", "sail/compose.yaml"),
                    ("petclinic-compose.yml", "petclinic/docker-compose.yml"),
                    ("awesome-compose.yaml", "awesome/compose.yaml"),
                    ("rails-database.yml", "rails/config/database.yml"),
                    ("prisma.env", "prisma/.env"),
                ] {
                    self.put(&format!("project-files/{fixture}"), &format!("code/{rel}"))?;
                }
                Ok(())
            }
            "ssh" => self.put("ssh", ".ssh"),
            other => anyhow::bail!("no tool {other}"),
        }
    }
}

/// Password files are the user's alone, as the tools write them: a reader may
/// pass over one that others can read.
fn as_its_tool_writes(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if matches!(name, ".pgpass" | ".mylogin.cnf") {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../db/tests/fixtures/clients")
}

/// Binary files are kept as base64 text.
fn base64(fixture: &str) -> anyhow::Result<Vec<u8>> {
    let text = std::fs::read_to_string(fixtures().join(fixture))?;
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Ok(out)
}

/// Where each tool keeps its files, on this platform.
pub struct Folders {
    pub config: &'static str,
    pub dbeaver: &'static str,
    pub pgpass: &'static str,
    pub pgcli: &'static str,
    pub pgadmin: &'static str,
    pub workbench: &'static str,
    pub sqldeveloper: &'static str,
}

pub fn folders() -> Folders {
    if cfg!(target_os = "macos") {
        Folders {
            config: "Library/Application Support",
            dbeaver: "Library/DBeaverData",
            pgpass: ".pgpass",
            pgcli: ".config/pgcli/config",
            pgadmin: ".pgadmin/pgadmin4.db",
            workbench: "Library/Application Support/MySQL/Workbench",
            sqldeveloper: ".sqldeveloper",
        }
    } else {
        Folders {
            config: ".config",
            dbeaver: ".local/share/DBeaverData",
            pgpass: ".pgpass",
            pgcli: ".config/pgcli/config",
            pgadmin: ".pgadmin/pgadmin4.db",
            workbench: ".mysql/workbench",
            sqldeveloper: ".sqldeveloper",
        }
    }
}
