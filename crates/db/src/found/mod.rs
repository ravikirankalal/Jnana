//! Found connections (phase 11b): every place on this computer that knows
//! about a database (SQL clients, command-line tools' files, shell history,
//! project files, Docker, open ports, SSH forwards) read into connection
//! profiles, merged by [`key`] so one database shows up once.
//!
//! Reads only. Nothing here writes outside Jnana's own files, and nothing
//! leaves the computer except [`try_sign_in`], which talks to the database's
//! own host. Every reader is bounded in time and size and never fails the
//! scan: what went wrong becomes the place's note.

pub mod reach;
mod readers;
mod scan;
mod signin;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::{ConnectionProfile, Engine, OracleConnectBy};

pub use reach::{Reach, check, check_all};
pub use scan::scan;
pub use signin::try_sign_in;

/// One place Jnana reads. `id` is stable ("dbeaver", "pgpass", "docker", …).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub id: &'static str,
    pub label: &'static str,
    pub group: PlaceGroup,
    /// Where it reads, for "Where Jnana looks" (the first is the usual one).
    pub paths: Vec<PathBuf>,
    /// The user can switch it off (shell history, project folders).
    pub switchable: bool,
}

/// The headings of "Where Jnana looks", in board order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceGroup {
    SqlClients,
    CommandLine,
    YourFiles,
    RunningHere,
}

impl PlaceGroup {
    pub fn label(self) -> &'static str {
        match self {
            PlaceGroup::SqlClients => "SQL clients",
            PlaceGroup::CommandLine => "Command-line clients",
            PlaceGroup::YourFiles => "Your own files",
            PlaceGroup::RunningHere => "Running here",
        }
    }
}

/// What a scan reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOptions {
    /// The home folder every place is under (a temp folder in tests).
    pub home: PathBuf,
    /// Read psql, mysql, sqlplus and usql commands from shell history
    /// (hosts, users and databases; never passwords).
    pub shell_history: bool,
    /// Folders searched for `.env`, `docker-compose.yml`, `database.yml` and
    /// `.idea` folders, a few levels deep. Empty switches project folders off.
    pub project_dirs: Vec<PathBuf>,
    /// Keys the user forgot: never found again.
    pub forgotten: HashSet<String>,
}

impl ScanOptions {
    /// Everything on, in `home`, with the usual project folders.
    pub fn new(home: PathBuf) -> Self {
        let project_dirs = default_project_dirs(&home);
        Self { home, shell_history: true, project_dirs, forgotten: HashSet::new() }
    }

    /// [`ScanOptions::new`] for the user's home folder.
    pub fn for_this_user() -> Self {
        Self::new(dirs::home_dir().unwrap_or_default())
    }
}

/// `~/code`, `~/src`, `~/projects`, `~/dev`: where people keep their checkouts.
pub fn default_project_dirs(home: &Path) -> Vec<PathBuf> {
    ["code", "src", "projects", "dev"].iter().map(|d| home.join(d)).collect()
}

/// Where one connection was found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceRef {
    /// The [`Place::id`].
    pub place: &'static str,
    /// "DBeaver", ".env in ~/code/shop-api".
    pub label: String,
    /// "SSH through bastion", "line 4".
    #[serde(default)]
    pub detail: Option<String>,
    /// The place had a password for it (the password itself is in the profile).
    #[serde(default)]
    pub has_password: bool,
}

/// A connection found, ready to import (password filled when a place had one).
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub key: String,
    pub profile: ConnectionProfile,
    pub sources: Vec<SourceRef>,
    /// What the user must do first: "Needs AWS sign-in", "Keyring asks you first".
    pub needs_you: Vec<String>,
    /// SQL scripts that belong to it (DBeaver's Scripts folder).
    pub scripts: usize,
    /// Commands in shell history that opened it.
    pub history: usize,
}

/// Where a found connection came from, kept on its profile so it can say
/// "Found in DBeaver · also ~/.pgpass" after the import. (Not re-exported at
/// the crate root: `jnana_db::Origin` is the activity log's.)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub key: String,
    #[serde(default)]
    pub sources: Vec<SourceRef>,
    pub imported_at: SystemTime,
    #[serde(default)]
    pub last_sign_in: Option<(SignInKind, SystemTime)>,
    #[serde(default)]
    pub scripts: usize,
    #[serde(default)]
    pub history: usize,
}

/// What a scan reports, as it happens.
#[derive(Debug, Clone, PartialEq)]
pub enum ScanEvent {
    PlaceStarted(&'static str),
    /// A key seen again in the same run arrives again with every source so
    /// far (the candidate replaces the earlier one with that key).
    Found(Candidate),
    /// `found`: connections the place gave (open ports for Ports). `note`:
    /// "Not installed", "2 open", "Switched off", or what went wrong.
    PlaceDone { place: &'static str, found: usize, note: Option<String> },
    Finished,
}

/// Whether a found connection signs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignIn {
    Untried,
    Trying,
    /// `server`: what the server said it is ("PostgreSQL 16.4").
    Ok { user: String, server: String },
    /// The server wants a password and none was found.
    NoPassword,
    /// The server said no: its message, and its version when known.
    Refused { message: String, server: Option<String> },
    /// No answer: refused port, timeout, unknown host, tunnel down.
    Unreachable { message: String },
    /// Something only the user can do: "Sign in to AWS", "Enter the user name".
    NeedsYou { what: String },
}

impl SignIn {
    pub fn kind(&self) -> SignInKind {
        SignInKind::of(self)
    }
}

/// [`SignIn`] without its details, for [`Origin::last_sign_in`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInKind {
    Untried,
    Trying,
    Ok,
    NoPassword,
    Refused,
    Unreachable,
    NeedsYou,
}

impl SignInKind {
    pub fn of(s: &SignIn) -> Self {
        match s {
            SignIn::Untried => SignInKind::Untried,
            SignIn::Trying => SignInKind::Trying,
            SignIn::Ok { .. } => SignInKind::Ok,
            SignIn::NoPassword => SignInKind::NoPassword,
            SignIn::Refused { .. } => SignInKind::Refused,
            SignIn::Unreachable { .. } => SignInKind::Unreachable,
            SignIn::NeedsYou { .. } => SignInKind::NeedsYou,
        }
    }

    /// The remembered result as a [`SignIn`]; the messages are not kept, so
    /// they come back empty (the user from `p`).
    pub fn to_sign_in(&self, p: &ConnectionProfile) -> SignIn {
        match self {
            SignInKind::Untried => SignIn::Untried,
            SignInKind::Trying => SignIn::Trying,
            SignInKind::Ok => SignIn::Ok { user: p.user.clone(), server: String::new() },
            SignInKind::NoPassword => SignIn::NoPassword,
            SignInKind::Refused => SignIn::Refused { message: String::new(), server: None },
            SignInKind::Unreachable => SignIn::Unreachable { message: String::new() },
            SignInKind::NeedsYou => SignIn::NeedsYou { what: String::new() },
        }
    }
}

/// Engine + host + port + database + user, lowercased; "localhost",
/// "127.0.0.1" and "::1" are the same host. A TNS alias counts as its host,
/// port and service when the reader filled them, else as the alias. Behind
/// an SSH tunnel, "localhost" is the tunnel host's own loopback, so the
/// tunnel host stands in for it (`localhost` on a bastion is not this computer).
pub fn key(p: &ConnectionProfile) -> String {
    let loopback = |h: &str| matches!(h, "" | "localhost" | "127.0.0.1" | "::1" | "0.0.0.0" | "host.docker.internal") || h.starts_with("127.");
    let host = p.host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let host = match &p.ssh {
        Some(ssh) if loopback(&host) => format!("{}~ssh", ssh.host.trim().to_ascii_lowercase()),
        _ if loopback(&host) => "localhost".to_string(),
        _ => host,
    };
    let engine = match p.engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    };
    let database = match (&p.engine_settings.oracle.connect_by, p.engine) {
        (OracleConnectBy::Tns(alias), Engine::Oracle) if p.database.is_empty() => format!("tns:{alias}"),
        _ => p.database.clone(),
    };
    format!("{engine}://{}@{host}:{}/{}", p.user.trim(), p.port, database.trim()).to_ascii_lowercase()
}

/// Every place on this platform, in the order "Where Jnana looks" lists them.
pub fn places(opts: &ScanOptions) -> Vec<Place> {
    readers::PLACES
        .iter()
        .filter(|r| (r.exists)(opts))
        .map(|r| Place { id: r.id, label: r.label, group: r.group, paths: (r.paths)(opts), switchable: r.switchable })
        .collect()
}

/// The file form of [`SourceRef`]: the place id as an owned string.
#[derive(Deserialize)]
struct SourceRefFile {
    place: String,
    label: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    has_password: bool,
}

// By hand: a derived impl would borrow `place` from the input, which only
// `'static` input can lend.
impl<'de> Deserialize<'de> for SourceRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        SourceRefFile::deserialize(d).map(Into::into)
    }
}

impl From<SourceRefFile> for SourceRef {
    /// Ids of places that no longer exist read as "other".
    fn from(f: SourceRefFile) -> Self {
        let place = readers::PLACES.iter().map(|r| r.id).chain(readers::EXTRA_IDS.iter().copied()).find(|id| *id == f.place).unwrap_or("other");
        SourceRef { place, label: f.label, detail: f.detail, has_password: f.has_password }
    }
}
