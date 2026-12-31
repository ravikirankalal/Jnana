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
mod by_itself;
mod listening;
mod signin;
mod trouble;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::{ConnectionProfile, Engine, OracleConnectBy};

pub(crate) use readers::util::read_text;
pub use by_itself::{ends_here, is_local, listening_now, may_knock, may_sign_in, may_sign_in_now};
pub use listening::{Listener, Listening, Owner, of_image, of_process};
pub use reach::{Reach, check, check_all, check_by_itself};
pub use scan::scan;
pub use signin::try_sign_in;

std::thread_local! {
    static KEYS_BUILT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times [`key`] has run on this thread: tests pin by count that
/// drawing and typing compare no targets.
#[doc(hidden)]
pub fn keys_built() -> u64 {
    KEYS_BUILT.with(std::cell::Cell::get)
}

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
    /// A `DBeaverData` folder to read instead of DBeaver's usual places
    /// (the automation runs' `JNANA_DBEAVER_DATA`). `None` by default.
    pub dbeaver_data: Option<PathBuf>,
    /// Folders to look in for the `docker` and `podman` clients instead of
    /// `PATH` and where their installers put them (tests' stand-ins).
    /// `None` by default.
    pub container_clients: Option<Vec<PathBuf>>,
    /// The environment variables to read instead of this process's (tests).
    /// `None` by default.
    pub variables: Option<std::collections::BTreeMap<String, String>>,
    /// How long one place may take instead of ten seconds (tests). `None`
    /// by default.
    pub place_limit: Option<std::time::Duration>,
}

impl ScanOptions {
    /// Everything on, in `home`, with the usual project folders.
    pub fn new(home: PathBuf) -> Self {
        let project_dirs = default_project_dirs(&home);
        Self { home, shell_history: true, project_dirs, forgotten: HashSet::new(), dbeaver_data: None, container_clients: None, variables: None, place_limit: None }
    }

    /// [`ScanOptions::new`] for the user's home folder.
    pub fn for_this_user() -> Self {
        Self::new(dirs::home_dir().unwrap_or_default())
    }
}

/// Where people and their tools keep checkouts, under the home folder. None
/// of them is a folder macOS asks permission for (Documents, Desktop,
/// Downloads, iCloud Drive).
const PROJECT_ROOTS: &[&str] = &[
    // By habit; `Developer` is the folder macOS gives its own icon.
    "code", "src", "projects", "dev", "Developer", "Projects", "repos", "repo", "git", "github", "workspace", "work",
    // Web servers' folders (`Sites`; Laravel Valet) and Laravel Herd's.
    "sites", "Sites", "Herd",
    // Go's `GOPATH`, Visual Studio's clones.
    "go/src", "source/repos",
    // What the JetBrains IDEs, Eclipse and NetBeans offer for a new project.
    "IdeaProjects", "PycharmProjects", "WebstormProjects", "PhpstormProjects", "RubymineProjects", "GolandProjects", "RustroverProjects",
    "CLionProjects", "RiderProjects", "eclipse-workspace", "NetBeansProjects",
];

/// The folders searched for projects, whether or not they are there. One
/// that is a link into a folder macOS asks permission for is left out.
pub fn default_project_dirs(home: &Path) -> Vec<PathBuf> {
    PROJECT_ROOTS.iter().map(|d| home.join(d)).filter(|d| !readers::util::behind_a_prompt(home, d)).collect()
}

/// The databases Docker's containers publish on this computer, for "Find
/// local databases" (names and users only; no passwords).
pub(crate) fn docker_here() -> Vec<crate::discover::Found> {
    let home = dirs::home_dir().unwrap_or_default();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(6);
    match readers::docker::list("docker", &home, &readers::docker::client_dirs(&home), until) {
        readers::docker::State::Running(c) => c.into_iter().map(|c| c.found).collect(),
        _ => Vec::new(),
    }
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
#[serde(from = "OriginFile", into = "OriginFile")]
pub struct Origin {
    pub key: String,
    pub sources: Vec<SourceRef>,
    pub imported_at: SystemTime,
    pub last_sign_in: Option<(SignInKind, SystemTime)>,
    pub scripts: usize,
    pub history: usize,
}

/// The file form of [`Origin`]. Older builds read the same `connections.json`
/// and fail on the whole list at a word they don't know, so `last_sign_in`
/// holds only the seven kinds they have; what a `needs_you` was about is
/// beside it, which they skip.
#[derive(Serialize, Deserialize)]
struct OriginFile {
    key: String,
    #[serde(default)]
    sources: Vec<SourceRef>,
    imported_at: SystemTime,
    #[serde(default)]
    last_sign_in: Option<(String, SystemTime)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sign_in_about: Option<String>,
    #[serde(default)]
    scripts: usize,
    #[serde(default)]
    history: usize,
}

impl From<Origin> for OriginFile {
    fn from(o: Origin) -> Self {
        let mut about = None;
        let last_sign_in = o.last_sign_in.map(|(kind, at)| {
            let old = kind.in_old_files();
            about = (old != kind).then(|| kind.word());
            (old.word(), at)
        });
        Self { key: o.key, sources: o.sources, imported_at: o.imported_at, last_sign_in, last_sign_in_about: about, scripts: o.scripts, history: o.history }
    }
}

impl From<OriginFile> for Origin {
    /// A word from a newer build is never an error: an unknown kind reads as
    /// not tried, an unknown `about` as needing something.
    fn from(f: OriginFile) -> Self {
        let about = f.last_sign_in_about.as_deref().and_then(SignInKind::of_word);
        let last_sign_in = f.last_sign_in.map(|(word, at)| {
            let kind = SignInKind::of_word(&word).unwrap_or(SignInKind::Untried);
            let kind = match about {
                Some(about) if kind == SignInKind::NeedsYou && about.in_old_files() == kind => about,
                _ => kind,
            };
            (kind, at)
        });
        Self { key: f.key, sources: f.sources, imported_at: f.imported_at, last_sign_in, scripts: f.scripts, history: f.history }
    }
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
    /// The place was not read to its end in its time (said before its
    /// `PlaceDone`; what it gave is kept).
    PlaceTimedOut { place: &'static str },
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
    // [`SignIn::NeedsYou`] by what it says, so it says it again next time.
    NoDatabase,
    NoUser,
    NoPermission,
    NotAllowed,
    Locked,
    Expired,
    TooMany,
    NeedsEncryption,
    NoTls,
    BadCertificate,
    Failed,
}

impl SignInKind {
    /// The kind builds before the finer ones have for this one.
    fn in_old_files(self) -> Self {
        use SignInKind::*;
        match self {
            Untried | Trying | Ok | NoPassword | Refused | Unreachable | NeedsYou => self,
            NoDatabase | NoUser | NoPermission | NotAllowed | Locked | Expired | TooMany | NeedsEncryption | NoTls | BadCertificate | Failed => NeedsYou,
        }
    }

    /// Its word in a file.
    fn word(self) -> String {
        serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }

    fn of_word(word: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(word.to_string())).ok()
    }

    pub fn of(s: &SignIn) -> Self {
        match s {
            SignIn::Untried => SignInKind::Untried,
            SignIn::Trying => SignInKind::Trying,
            SignIn::Ok { .. } => SignInKind::Ok,
            SignIn::NoPassword => SignInKind::NoPassword,
            SignIn::Refused { .. } => SignInKind::Refused,
            SignIn::Unreachable { .. } => SignInKind::Unreachable,
            SignIn::NeedsYou { what } => trouble::kind_of(what),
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
            SignInKind::NeedsYou if p.user.trim().is_empty() => SignIn::NeedsYou { what: "Enter the user name".into() },
            SignInKind::NeedsYou => SignIn::NeedsYou { what: String::new() },
            kind => SignIn::NeedsYou { what: trouble::sentence(*kind, p).unwrap_or_default() },
        }
    }
}

/// Where else a connection the user made was found (phase 15a): the places
/// and what they hold, so it can say "also in SQL Developer" and bring its
/// scripts. A found profile keeps these in its [`Origin`] instead.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlsoIn {
    #[serde(default)]
    pub sources: Vec<SourceRef>,
    #[serde(default)]
    pub scripts: usize,
    #[serde(default)]
    pub history: usize,
}

/// Engine + host + port + database + user: the stored form of a
/// connection's target (`engine://user@host:port/database`), which
/// [`same_target`] compares.
/// - The host ignores case; "localhost", "127.x", "::1", "0.0.0.0",
///   "host.docker.internal" and an empty host are one host. Behind an SSH
///   tunnel, "localhost" is the tunnel host's own loopback, so the tunnel
///   host stands in for it (`localhost` on a bastion is not this computer).
/// - Oracle ignores case in an unquoted user and service (or SID); a part
///   in double quotes keeps its case. A proxy user `A[B]` stays `A[B]`.
/// - PostgreSQL and MySQL users and databases keep their case.
/// - A TNS alias counts as its host, port and service when the reader
///   filled them, else as the alias (aliases ignore case).
/// - The password, the name and TLS are not part of it ([`tls_differs`]).
///
/// The tunnel host is what `~/.ssh/config` makes of it, so that an alias and
/// the full name are one; its port is part of it when it isn't 22.
/// - Behind a tunnel, the whole way is part of it (every hop's host and port,
///   `?via=…`): a private address behind one jump host is another server
///   behind another. Who signs in to a hop is not.
pub fn key(p: &ConnectionProfile) -> String {
    key_in(p, dirs::home_dir().as_deref())
}

/// [`key`] with the SSH config of the home a scan reads.
pub(crate) fn key_in(p: &ConnectionProfile, home: Option<&std::path::Path>) -> String {
    key_with(p, home, true, true)
}

/// `key` as a deleted target is remembered by: of the way only its last host,
/// so a jump that `~/.ssh/config` gains or loses doesn't bring it back, and
/// another bastion's server is still another.
pub fn remembered(key: &str) -> String {
    match key.split_once("?via=") {
        Some((target, way)) => format!("{target}?last={}", way.rsplit(',').next().unwrap_or(way)),
        None => key.to_string(),
    }
}

/// What is remembered of `p`, deleted: [`remembered`], and the jumps its own
/// form names, which tell it from the same address behind other ones.
pub fn deletion_note(p: &ConnectionProfile) -> String {
    let note = remembered(&key(p));
    match own_jumps(p) {
        Some(jumps) => format!("{note}&jumps={jumps}"),
        None => note,
    }
}

/// Whether `p`, of the target `key`, is one of the `forgotten`
/// ([`deletion_note`]s). Where the deleted one and this one both name jumps in
/// their forms and the jumps differ, it is another server.
pub fn is_deleted(forgotten: &std::collections::HashSet<String>, p: &ConnectionProfile, key: &str) -> bool {
    let target = remembered(key);
    let own = own_jumps(p);
    forgotten.iter().any(|note| {
        let (of, jumps) = note.split_once("&jumps=").map_or((note.as_str(), None), |(of, jumps)| (of, Some(jumps)));
        of == target && jumps.zip(own.as_deref()).is_none_or(|(deleted, this)| deleted == this)
    })
}

/// The jump hosts `p`'s form names, as written there.
fn own_jumps(p: &ConnectionProfile) -> Option<String> {
    let jumps = &p.ssh.as_ref()?.jumps;
    let named: Vec<String> = jumps.iter().map(|j| format!("{}:{}", j.host.trim().to_ascii_lowercase(), j.port)).collect();
    (!named.is_empty()).then(|| named.join(","))
}

/// Whether `found`, a connection a scan has with no saved one of its own
/// target, could be `saved` all the same; `places`, where it was found. `None`:
/// no. `Some`: its way is one of those to count for `saved`, and whether it may
/// join it when it is the only one. An older version's key called them the
/// same, and then:
/// - both tunnelled: the same last host, and one way names no jump (an alias
///   brings the config's, the full name doesn't). Jumps that differ are two
///   servers. It may join.
/// - saved through a tunnel, found with no way at all: it may join.
/// - saved without one, found through a tunnel: it may join only where `saved`
///   already lists that place, having been joined before.
pub fn same_but_for_the_way(saved: &ConnectionProfile, found: &ConnectionProfile, places: &[SourceRef]) -> Option<bool> {
    let home = dirs::home_dir();
    let old = |p: &ConnectionProfile| key_with(p, home.as_deref(), true, false);
    if old(saved) != old(found) {
        return None;
    }
    match (&saved.ssh, &found.ssh) {
        (Some(x), Some(y)) => {
            let (x, y) = (crate::ssh::way(x, home.as_deref()), crate::ssh::way(y, home.as_deref()));
            (x.rsplit(',').next() == y.rsplit(',').next() && (!x.contains(',') || !y.contains(','))).then_some(true)
        }
        (Some(_), None) => Some(true),
        (None, Some(_)) => Some(lists(saved, places)),
        (None, None) => None,
    }
}

/// How much `p` says of the way there: 0 no SSH, 1 a tunnel that names no
/// jump, 2 through jump hosts.
pub fn way_rank(p: &ConnectionProfile) -> u8 {
    p.ssh.as_ref().map_or(0, |ssh| 1 + u8::from(crate::ssh::way(ssh, dirs::home_dir().as_deref()).contains(',')))
}

/// The way of `other` through jump hosts, when it is one to count against
/// `saved`: an older version's key called them the same and, where `saved`
/// tunnels too, both end at the same host.
pub fn jumped_way_for(other: &ConnectionProfile, saved: &ConnectionProfile) -> Option<String> {
    let home = dirs::home_dir();
    let way = crate::ssh::way(other.ssh.as_ref()?, home.as_deref());
    let old = |p: &ConnectionProfile| key_with(p, home.as_deref(), true, false);
    let ends_there = saved.ssh.as_ref().is_none_or(|ssh| crate::ssh::way(ssh, home.as_deref()).rsplit(',').next() == way.rsplit(',').next());
    (way.contains(',') && ends_there && old(other) == old(saved)).then_some(way)
}

/// Whether `saved` already lists one of `places` as where it is found.
pub fn lists(saved: &ConnectionProfile, places: &[SourceRef]) -> bool {
    let listed = saved.also_in.iter().flat_map(|a| &a.sources).chain(saved.origin.iter().flat_map(|o| &o.sources));
    listed.into_iter().any(|s| places.iter().any(|p| p.place == s.place && p.label == s.label))
}

/// The forms older versions gave [`key`]: what was remembered by one of them
/// (a deleted connection, scripts already brought) still counts.
pub fn older_keys(p: &ConnectionProfile) -> [String; 2] {
    older_keys_in(p, dirs::home_dir().as_deref())
}

pub(crate) fn older_keys_in(p: &ConnectionProfile, home: Option<&std::path::Path>) -> [String; 2] {
    [false, true].map(|tunnel_port| key_with(p, home, tunnel_port, false))
}

/// [`key_in`], or as older versions formed it: without the way (`way`) or also
/// without the tunnel's port (`tunnel_port`).
pub(crate) fn key_with(p: &ConnectionProfile, home: Option<&std::path::Path>, tunnel_port: bool, way: bool) -> String {
    KEYS_BUILT.with(|n| n.set(n.get() + 1));
    let loopback = |h: &str| matches!(h, "" | "localhost" | "127.0.0.1" | "::1" | "0.0.0.0" | "host.docker.internal") || h.starts_with("127.");
    let host = p.host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let host = match &p.ssh {
        Some(ssh) if loopback(&host) => {
            let (tunnel, port) = crate::ssh::identity(ssh, home);
            let tunnel = tunnel.to_ascii_lowercase();
            if tunnel_port && port != 22 {
                format!("{}~ssh", crate::connect::host_port(&tunnel, port))
            } else {
                format!("{tunnel}~ssh")
            }
        }
        _ if loopback(&host) => "localhost".to_string(),
        _ => host,
    };
    let engine = match p.engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    };
    let (user, database) = match p.engine {
        Engine::Oracle => {
            let database = match &p.engine_settings.oracle.connect_by {
                OracleConnectBy::Tns(alias) if p.database.trim().is_empty() => format!("tns:{}", alias.trim().to_ascii_lowercase()),
                _ => oracle_fold(p.database.trim()),
            };
            (oracle_fold(p.user.trim()), database)
        }
        Engine::Postgres | Engine::MySql => (p.user.trim().to_string(), p.database.trim().to_string()),
    };
    let via = match &p.ssh {
        Some(ssh) if way => format!("?via={}", crate::ssh::way(ssh, home).replace(['\t', '\n', '\r'], " ")),
        _ => String::new(),
    };
    format!("{engine}://{user}@{host}:{}/{database}{via}", p.port)
}

/// Oracle's case rule for a name: lower-cased outside double quotes, kept
/// inside them (`"App"[x]` → `"App"[x]`, `APP` → `app`).
fn oracle_fold(s: &str) -> String {
    let mut quoted = false;
    s.chars()
        .map(|c| {
            if c == '"' {
                quoted = !quoted;
                c
            } else if quoted {
                c
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

/// Whether `a` and `b` reach the same database as the same user (phase 15,
/// decision 1): the one comparison Discovery, the DBeaver plan, the dialog
/// and the merge planner use. See [`key`] for the rules.
pub fn same_target(a: &ConnectionProfile, b: &ConnectionProfile) -> bool {
    key(a) == key(b)
}

/// Whether `a` and `b` protect their traffic differently: the TLS mode
/// (Oracle's Prefer is plain TCP, as Off), the CA certificate, or the client
/// certificate and key. Not part of the identity; a safety difference
/// (decision 13).
pub fn tls_differs(a: &ConnectionProfile, b: &ConnectionProfile) -> bool {
    let mode = |p: &ConnectionProfile| match (p.engine, p.tls_mode) {
        (Engine::Oracle, crate::TlsMode::Prefer) => crate::TlsMode::Off,
        (_, m) => m,
    };
    mode(a) != mode(b) || a.ca_cert != b.ca_cert || a.client_cert != b.client_cert || a.client_key != b.client_key
}

/// Whether `a` and `b` are the same target only because Oracle ignores case
/// in their user or service as typed ("(Oracle users ignore case)").
pub fn case_only_match(a: &ConnectionProfile, b: &ConnectionProfile) -> bool {
    a.engine == Engine::Oracle
        && same_target(a, b)
        && (a.user.trim() != b.user.trim() || a.database.trim() != b.database.trim())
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
