//! The readers, one per place, and the table that lists them in board order.

use std::path::{Path, PathBuf};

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

/// Place ids saved in older origins that are not rows (none yet).
pub(crate) const EXTRA_IDS: &[&str] = &[];

fn always(_: &ScanOptions) -> bool {
    true
}

fn nothing(_: &ScanOptions) -> Read {
    Read::default()
}

fn no_paths(_: &ScanOptions) -> Vec<PathBuf> {
    Vec::new()
}

/// The rows of "Where Jnana looks", in board order (ConnFindSources).
pub(crate) const PLACES: &[Reader] = &[
    Reader { id: "dbeaver", label: "DBeaver", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "jetbrains", label: "DataGrip and JetBrains IDEs", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "pgadmin", label: "pgAdmin 4", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "workbench", label: "MySQL Workbench", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "sqldeveloper", label: "Oracle SQL Developer", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "gui_others", label: "Beekeeper Studio, DbVisualizer, SQuirreL", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "vscode", label: "VS Code (SQLTools), Azure Data Studio", group: PlaceGroup::SqlClients, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "pg", label: "psql and pgcli", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "mysql", label: "mysql, mariadb and mycli", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "oracle", label: "sqlplus and SQLcl", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "usql", label: "usql", group: PlaceGroup::CommandLine, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "shell_history", label: "Shell history", group: PlaceGroup::YourFiles, switchable: true, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "projects", label: "Project folders", group: PlaceGroup::YourFiles, switchable: true, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "env", label: "Environment", group: PlaceGroup::YourFiles, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "docker", label: "Docker and Podman", group: PlaceGroup::RunningHere, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
    Reader { id: "ports", label: "Ports", group: PlaceGroup::RunningHere, switchable: false, exists: always, paths: no_paths, kind: Kind::Ports },
    Reader { id: "ssh", label: "SSH", group: PlaceGroup::RunningHere, switchable: false, exists: always, paths: no_paths, kind: Kind::Blocking(nothing) },
];

#[allow(dead_code)]
fn _home(o: &ScanOptions) -> &Path {
    &o.home
}
