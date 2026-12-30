//! The readers, one per place, and the table that lists them in board order.

pub(crate) mod cli;
pub(crate) mod docker;
pub(crate) mod files;
pub(crate) mod gui;
pub(crate) mod local;
pub(crate) mod util;

use std::path::PathBuf;

use super::{PlaceGroup, ScanOptions, SourceRef};
use crate::ConnectionProfile;

/// One connection a place gave, before merging.
#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub profile: ConnectionProfile,
    pub source: SourceRef,
    pub needs_you: Vec<String>,
    pub scripts: usize,
    pub history: usize,
}

/// What one place gave.
#[derive(Debug, Clone, Default)]
pub(crate) struct Read {
    pub hits: Vec<Hit>,
    /// The count to show when it is not the number of hits (Ports: open ports).
    pub found: Option<usize>,
    pub note: Option<String>,
}

impl Read {
    pub fn note(note: impl Into<String>) -> Self {
        Self { note: Some(note.into()), ..Self::default() }
    }
}

pub(crate) enum Kind {
    /// File reading and CLI calls, on a blocking thread.
    Blocking(fn(&ScanOptions) -> Read),
    /// Port probes (async, after the others; see `scan`).
    Ports,
}

/// A row of "Where Jnana looks" and how it is read.
pub(crate) struct Reader {
    pub id: &'static str,
    pub label: &'static str,
    pub group: PlaceGroup,
    pub switchable: bool,
    /// Whether the place is listed on this platform at all.
    pub exists: fn(&ScanOptions) -> bool,
    pub paths: fn(&ScanOptions) -> Vec<PathBuf>,
    pub kind: Kind,
}

/// Environment variables by name.
pub(crate) type Vars = std::collections::BTreeMap<String, String>;

/// A variable that is set to something.
pub(crate) fn variable<'a>(vars: &'a Vars, name: &str) -> Option<&'a str> {
    vars.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

/// The scan's variables: this process's, unless the options give them.
fn vars(o: &ScanOptions) -> Vars {
    o.variables.clone().unwrap_or_else(|| {
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
    })
}

/// Place ids saved in older origins that are not rows (none yet).
pub(crate) const EXTRA_IDS: &[&str] = &[];

fn always(_: &ScanOptions) -> bool {
    true
}

fn no_paths(_: &ScanOptions) -> Vec<PathBuf> {
    Vec::new()
}

fn dbeaver(o: &ScanOptions) -> Read {
    gui::dbeaver_in(&gui::dbeaver_places(&o.home, o.dbeaver_data.as_deref()))
}
fn dbeaver_paths(o: &ScanOptions) -> Vec<PathBuf> {
    gui::dbeaver_places(&o.home, o.dbeaver_data.as_deref()).into_iter().map(|p| p.path).collect()
}
fn jetbrains(o: &ScanOptions) -> Read {
    gui::jetbrains(&o.home, &o.project_dirs)
}
fn jetbrains_paths(o: &ScanOptions) -> Vec<PathBuf> {
    gui::jetbrains_paths(&o.home)
}
fn pgadmin(o: &ScanOptions) -> Read {
    gui::pgadmin(&o.home)
}
fn pgadmin_paths(o: &ScanOptions) -> Vec<PathBuf> {
    vec![gui::pgadmin_path(&o.home)]
}
fn workbench(o: &ScanOptions) -> Read {
    gui::workbench(&o.home)
}
fn workbench_paths(o: &ScanOptions) -> Vec<PathBuf> {
    vec![gui::workbench_path(&o.home)]
}
fn sqldeveloper(o: &ScanOptions) -> Read {
    gui::sqldeveloper(&o.home)
}
fn sqldeveloper_paths(o: &ScanOptions) -> Vec<PathBuf> {
    vec![gui::sqldeveloper_root(&o.home)]
}
fn gui_others(o: &ScanOptions) -> Read {
    gui::others(&o.home)
}
fn gui_others_paths(o: &ScanOptions) -> Vec<PathBuf> {
    gui::others_paths(&o.home)
}
fn vscode(o: &ScanOptions) -> Read {
    gui::vscode(&o.home, &o.project_dirs)
}
fn vscode_paths(o: &ScanOptions) -> Vec<PathBuf> {
    gui::vscode_files(&o.home).into_iter().map(|(p, _)| p).collect()
}
fn native_clients_exist(o: &ScanOptions) -> bool {
    !installed_clients(o).is_empty()
}
/// TablePlus, Navicat, HeidiSQL, Postico and Sequel Ace keep their
/// connections in formats Jnana does not read yet (plists, the registry,
/// encrypted stores); they are listed where installed so the user knows.
/// The installed app (on macOS in either Applications folder), not its data:
/// a look inside another app's container would have macOS ask.
fn installed_clients(o: &ScanOptions) -> Vec<(&'static str, PathBuf)> {
    let h = &o.home;
    let apps: Vec<(&'static str, PathBuf)> = if cfg!(target_os = "macos") {
        let names = [
            ("TablePlus", "TablePlus.app"),
            ("Navicat", "Navicat Premium.app"),
            ("Postico", "Postico.app"),
            ("Postico", "Postico 2.app"),
            ("Sequel Ace", "Sequel Ace.app"),
        ];
        let folders = [PathBuf::from("/Applications"), h.join("Applications")];
        names.iter().flat_map(|(name, app)| folders.iter().map(move |f| (*name, f.join(app)))).collect()
    } else if cfg!(windows) {
        vec![
            ("TablePlus", h.join("AppData/Roaming/com.tinyapp.TablePlus")),
            ("HeidiSQL", h.join("AppData/Roaming/HeidiSQL")),
            ("Navicat", h.join("Documents/Navicat")),
        ]
    } else {
        Vec::new()
    };
    apps.into_iter().filter(|(_, path)| path.exists()).collect()
}
fn native_clients_paths(o: &ScanOptions) -> Vec<PathBuf> {
    installed_clients(o).into_iter().map(|(_, path)| path).collect()
}
fn native_clients(o: &ScanOptions) -> Read {
    let mut names: Vec<&str> = installed_clients(o).into_iter().map(|(name, _)| name).collect();
    names.dedup();
    let first = names.first().copied().unwrap_or("these");
    Read::note(format!("Jnana can’t read {} yet. Copy a connection there as a URL and paste it here.", names_list(&names, first)))
}
/// "TablePlus", "TablePlus and Postico", "TablePlus, Navicat and Postico".
fn names_list(names: &[&str], otherwise: &str) -> String {
    match names {
        [] => otherwise.to_string(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
fn pg(o: &ScanOptions) -> Read {
    cli::pg(&o.home, &vars(o))
}
fn pg_paths(o: &ScanOptions) -> Vec<PathBuf> {
    cli::pg_paths(&o.home, &vars(o))
}
fn mysql(o: &ScanOptions) -> Read {
    cli::mysql(&o.home, &vars(o))
}
fn mysql_paths(o: &ScanOptions) -> Vec<PathBuf> {
    cli::mysql_paths(&o.home, &vars(o))
}
fn oracle(o: &ScanOptions) -> Read {
    cli::oracle(&o.home, &vars(o))
}
fn oracle_paths(o: &ScanOptions) -> Vec<PathBuf> {
    cli::oracle_paths(&o.home, &vars(o))
}
fn usql(o: &ScanOptions) -> Read {
    cli::usql(&o.home)
}
fn usql_paths(o: &ScanOptions) -> Vec<PathBuf> {
    cli::usql_paths(&o.home)
}
fn shell_history(o: &ScanOptions) -> Read {
    files::shell_history(&o.home)
}
fn shell_history_paths(o: &ScanOptions) -> Vec<PathBuf> {
    files::history_files(&o.home).into_iter().map(|(p, _)| p).collect()
}
fn clients(o: &ScanOptions) -> Vec<PathBuf> {
    o.container_clients.clone().unwrap_or_else(|| docker::client_dirs(&o.home))
}
fn projects(o: &ScanOptions) -> Read {
    files::projects(&o.home, &o.project_dirs, &clients(o))
}
/// The project folders that are there; all of them when none is.
fn projects_paths(o: &ScanOptions) -> Vec<PathBuf> {
    let there: Vec<PathBuf> = o.project_dirs.iter().filter(|p| p.is_dir()).cloned().collect();
    if there.is_empty() { o.project_dirs.clone() } else { there }
}
fn environment(o: &ScanOptions) -> Read {
    files::environment(&vars(o))
}
fn containers(o: &ScanOptions) -> Read {
    local::containers(&o.home, &clients(o))
}
fn ssh(o: &ScanOptions) -> Read {
    local::ssh(&o.home)
}
fn ssh_paths(o: &ScanOptions) -> Vec<PathBuf> {
    vec![local::ssh_config_path(&o.home)]
}

/// The rows of "Where Jnana looks", in board order (ConnFindSources): 17 on
/// Linux; the native clients' row only where one of them is installed.
pub(crate) const PLACES: &[Reader] = &[
    Reader { id: "dbeaver", label: "DBeaver", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: dbeaver_paths, kind: Kind::Blocking(dbeaver) },
    Reader { id: "jetbrains", label: "DataGrip and JetBrains IDEs", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: jetbrains_paths, kind: Kind::Blocking(jetbrains) },
    Reader { id: "pgadmin", label: "pgAdmin 4", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: pgadmin_paths, kind: Kind::Blocking(pgadmin) },
    Reader { id: "workbench", label: "MySQL Workbench", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: workbench_paths, kind: Kind::Blocking(workbench) },
    Reader { id: "sqldeveloper", label: "Oracle SQL Developer", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: sqldeveloper_paths, kind: Kind::Blocking(sqldeveloper) },
    Reader { id: "gui_others", label: "Beekeeper Studio, DbVisualizer, SQuirreL", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: gui_others_paths, kind: Kind::Blocking(gui_others) },
    Reader { id: "vscode", label: "VS Code (SQLTools), Azure Data Studio", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: vscode_paths, kind: Kind::Blocking(vscode) },
    Reader { id: "native_clients", label: "TablePlus, Navicat, HeidiSQL, Postico, Sequel Ace", group: PlaceGroup::SqlClients, switchable: false, exists: native_clients_exist, paths: native_clients_paths, kind: Kind::Blocking(native_clients) },
    Reader { id: "pg", label: "psql and pgcli", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: pg_paths, kind: Kind::Blocking(pg) },
    Reader { id: "mysql", label: "mysql, mariadb and mycli", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: mysql_paths, kind: Kind::Blocking(mysql) },
    Reader { id: "oracle", label: "sqlplus and SQLcl", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: oracle_paths, kind: Kind::Blocking(oracle) },
    Reader { id: "usql", label: "usql", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: usql_paths, kind: Kind::Blocking(usql) },
    Reader { id: "shell_history", label: "Shell history", group: PlaceGroup::YourFiles, switchable: true, exists: always, paths: shell_history_paths, kind: Kind::Blocking(shell_history) },
    Reader { id: "projects", label: "Project folders", group: PlaceGroup::YourFiles, switchable: true, exists: always, paths: projects_paths, kind: Kind::Blocking(projects) },
    Reader { id: "env", label: "Environment", group: PlaceGroup::YourFiles, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(environment) },
    Reader { id: "docker", label: "Docker and Podman", group: PlaceGroup::RunningHere, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(containers) },
    Reader { id: "ports", label: "Ports", group: PlaceGroup::RunningHere, switchable: false, exists: always, paths: no_paths, kind: Kind::Ports },
    Reader { id: "ssh", label: "SSH", group: PlaceGroup::RunningHere, switchable: false, exists: always, paths: ssh_paths, kind: Kind::Blocking(ssh) },
];

/// The order the scan starts them in: what is quick and most likely to
/// find something first (the start view fills from the top), the port
/// probes last (they only add what nothing else found; see `scan`).
pub(crate) const RUN_ORDER: &[&str] =
    &["docker", "dbeaver", "pg", "projects", "jetbrains", "pgadmin", "workbench", "sqldeveloper", "oracle", "mysql", "shell_history", "ssh", "vscode", "gui_others", "usql", "env", "native_clients", "ports"];

/// Localhost ports probed (ConnFindSources: 5432–5439, 3306–3307, 1521).
pub(crate) const PORTS: &[u16] = &[5432, 5433, 5434, 5435, 5436, 5437, 5438, 5439, 3306, 3307, 1521];
