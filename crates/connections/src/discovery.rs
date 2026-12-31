//! `Discovery` (phase 11b): finds the databases this computer already knows
//! about, imports each into [`ProfileStore`] as it arrives and, when it is on
//! this computer, tries to sign in to it, read only. Where the saved
//! connections couldn't be read, it doesn't scan by itself.
//!
//! The scanner is [`jnana_db::found`]; this entity owns one run of it, the
//! progress per place, the sign-in results of this run and the keys the
//! user asked to forget. The first launch scans by itself; later runs start
//! only from Scan again.
//!
//! The user's rules: by itself Jnana contacts only databases on this
//! computer; any other waits, its row silent, until the user asks (Connect,
//! Check again, opening it). A sign-in by itself happens once per server and
//! user, kept over restarts, until the connection is changed or the user
//! asks ([`Discovery::claim_sign_in`], then `found::may_sign_in`).
//!
//! Not here: the page that shows what was found (`crate::start_view`).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use futures::{FutureExt as _, Stream, StreamExt as _};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use jnana_db::ConnectionProfile;
use jnana_db::found::{self, Candidate, PlaceGroup, ScanEvent, ScanOptions};
use jnana_db::store::ConnectionsTrouble;
use uuid::Uuid;

use crate::copy_log::CopyLog;
use crate::profiles::{ProfileEvent, ProfileStore, SaveOrder};

pub use jnana_db::found::SignIn;
pub use jnana_db::found::reach::Reach;

pub use jnana_db::found::{ends_here, is_local};

/// The saved connections `candidate`, of no saved target, could be but for the
/// way there, and whether it may join each (`found::same_but_for_the_way`).
fn alike_saved(store: &ProfileStore, candidate: &Candidate) -> Vec<(Uuid, bool)> {
    let saved = store.profiles().iter();
    saved.filter_map(|p| found::same_but_for_the_way(p, &candidate.profile, &candidate.sources).map(|joins| (p.id, joins))).collect()
}

/// `p`, a found connection, as a scan would find it again.
fn candidate_of(p: &ConnectionProfile) -> Option<Candidate> {
    let origin = p.origin.as_ref()?;
    Some(Candidate {
        key: origin.key.clone(),
        profile: p.clone(),
        sources: origin.sources.clone(),
        needs_you: Vec::new(),
        scripts: origin.scripts,
        history: origin.history,
    })
}

/// What of `p` the person could have changed (no secrets, nor what a sign-in
/// noted on it), as a number that stays the same over restarts.
fn fingerprint(p: &ConnectionProfile) -> u64 {
    let mut same = p.clone();
    same.origin = None;
    same.password.clear();
    if let Some(ssh) = same.ssh.as_mut() {
        ssh.secret.clear();
        ssh.jumps.iter_mut().for_each(|j| j.secret.clear());
    }
    format!("{same:?}").bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The keys an older version may have noted `p`'s scripts under.
fn older_notes(p: &ConnectionProfile) -> Vec<String> {
    let mut notes = vec![found::remembered(&found::key(p))];
    for note in found::older_keys(p) {
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    notes
}

fn is_from_dbeaver(p: &ConnectionProfile) -> bool {
    p.origin.as_ref().is_some_and(|o| o.sources.iter().any(|s| s.place == "dbeaver"))
}

/// The server and user `p` signs in as, one spelling for this computer.
fn account_of(p: &ConnectionProfile) -> String {
    let (host, port) = p.reach_target().unwrap_or_else(|| (p.host.clone(), p.port));
    let host = if is_local(&host) { "localhost".to_string() } else { host.to_ascii_lowercase() };
    one_field(&format!("{:?}|{host}|{port}|{}", p.engine, p.user))
}

/// What of `p` makes it another connection to try once more. Never the
/// password itself, only whether there is one.
fn mark_of(p: &ConnectionProfile) -> String {
    one_field(&format!("{}|{}|{:?}|{}", p.host, p.database, p.tls_mode, !p.password.is_empty()))
}

/// Fit for one field of a line of the state file.
fn one_field(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// How many sign-in tries run at once.
const SIGN_IN_AT_ONCE: usize = 4;

/// One turn of a scan on the main thread: the events that wait, at most
/// `TURN_EVENTS`, and past `TURN_FEWEST` no longer than `TURN_TIME`. Then the
/// thread is given back for `TURN_PAUSE`, so keys and frames come first. Each
/// turn saves and announces once, whatever it applied.
const TURN_EVENTS: usize = 32;
const TURN_FEWEST: usize = 8;
const TURN_TIME: Duration = Duration::from_millis(4);
const TURN_PAUSE: Duration = Duration::from_millis(2);
/// The longest a scan's finds wait to be saved and announced; a place's end
/// writes them sooner. Writing and drawing each one alone took most of the
/// time with hundreds.
const BATCH: Duration = Duration::from_secs(1);

/// What [`Discovery`] announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryEvent {
    /// Progress, a sign-in result, freshness or the found list changed.
    Changed,
    /// A found profile a scan added or joined into, said once the scan has
    /// ended and what it added is final (the shell brings a DBeaver one's
    /// scripts and statements along, once).
    Imported(Uuid),
    /// A reachability check started or ended ([`Discovery::reach`]).
    Reach,
    /// A scan ended, read whole or not.
    ScanEnded,
}

/// Where one place stands in the current (or last) run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceState {
    /// Not looked at yet in this run.
    Waiting,
    /// Being read now.
    Looking,
    /// Read; `found` and `note` say what came of it.
    Done,
    /// The run was stopped before this place was read.
    Stopped,
}

/// One row of the places column.
#[derive(Debug, Clone)]
pub struct PlaceStatus {
    pub id: &'static str,
    pub label: &'static str,
    pub group: PlaceGroup,
    pub state: PlaceState,
    /// Connections found here in this run.
    pub found: usize,
    /// "not installed", "2 open", an error; `None` when there's nothing to say.
    pub note: Option<String>,
    /// Where it reads (the first is the usual one), for Where Jnana looks.
    pub paths: Vec<PathBuf>,
    /// It was not read to its end in its time.
    pub timed_out: bool,
}

/// The scan's progress, for the start view, the palette and the status bar.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// A scan is running.
    pub running: bool,
    pub places: Vec<PlaceStatus>,
    /// Places read so far.
    pub done: usize,
    /// Places in this run.
    pub total: usize,
    /// What is being read now ("DBeaver").
    pub now: Option<String>,
    /// Connections found in this run (each key once).
    pub found: usize,
    /// Of those, the ones the user had already saved (phase 15e: "3 found ·
    /// 1 already saved"); they add their place to the saved one, no row.
    pub already_saved: usize,
    /// When the last run finished or was stopped.
    pub finished_at: Option<SystemTime>,
}

impl Progress {
    /// 0.0 ..= 1.0, for the progress bars.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { self.done as f32 / self.total as f32 }
    }
}

/// Scanning, auto-import and sign-in state. One entity, stored as a global.
pub struct Discovery {
    progress: Progress,
    /// Sign-in results: this run's, else from each profile's `last_sign_in`.
    sign_ins: HashMap<Uuid, SignIn>,
    /// Arrived in the running scan; cleared when its sign-in try ends.
    fresh: HashSet<Uuid>,
    /// Sign-in tried since Jnana started (the others are "last time").
    this_run: HashSet<Uuid>,
    /// Keys seen in this run (counts each connection once).
    seen: HashSet<String>,
    /// Found in this run and waiting for its end ([`Self::join_held`]).
    held: Vec<Candidate>,
    /// What scans added whose way names no jump and that no whole scan has
    /// decided about yet, each with its [`fingerprint`] as added. Kept: a
    /// scan stopped, or cut short by quitting, is decided by the next one.
    undecided: HashMap<Uuid, u64>,
    /// Connections the person has had in hand ([`Self::taken_up`]; kept).
    hands: HashSet<Uuid>,
    /// The connections this run's places went into ([`Self::announce`]).
    touched: HashSet<Uuid>,
    /// Saved for the first time by this run (or the last one since launch).
    arrived: HashSet<Uuid>,
    /// Nothing had ever been scanned when Jnana started.
    first_run: bool,
    /// Scans started since Jnana started.
    scans: u32,
    /// Keys the user forgot: the next scans skip them.
    forgotten: HashSet<String>,
    scanned_once: bool,
    /// Connections (by id) whose DBeaver scripts and statements came along
    /// already, and the keys an older version noted so.
    brought: HashSet<String>,
    /// Connections whose scripts are being brought now (not yet noted).
    bringing: HashSet<Uuid>,
    /// Where the copiers note the scripts they copy, with those in for a
    /// connection whose bringing is not noted yet (kept).
    copy_log: CopyLog,
    /// Scripts that did not come in, by connection, each with its file in
    /// DBeaver's folder, until they are there ([`Self::scripts_in`]; kept).
    missed: BTreeMap<(Uuid, String), PathBuf>,
    /// Import from DBeaver windows open: nothing is brought by itself.
    importing: usize,
    /// What found connections were before the user changed their target
    /// ([`Self::corrected`]).
    found_by: HashMap<Uuid, String>,
    /// The two switches of Where Jnana looks.
    shell_history: bool,
    project_folders: bool,
    /// The last scan could not read DBeaver (no workspace, or unreadable).
    dbeaver_unread: bool,
    /// The DBeaver workspace Import from DBeaver read (picked by hand when
    /// it isn't in the usual places) and its connection count: the DBeaver
    /// place shows it as found, not "Not installed".
    dbeaver_workspace: Option<(PathBuf, usize)>,
    /// Where `discovery.txt` lives; none in tests (nothing is saved and no
    /// scan starts by itself).
    dir: Option<PathBuf>,
    scan: Option<Task<()>>,
    /// The timer of the finds not yet saved and announced ([`BATCH`]).
    batch: Option<Task<()>>,
    /// The state file is behind what is in memory, until it is written on
    /// this thread (with a scan's batch, or at quit).
    brought_unsaved: bool,
    /// The timer of the notes of scripts not yet written ([`BATCH`]).
    notes: Option<Task<()>>,
    /// The state file's writes, on this thread and off it, in their order.
    writes: Arc<SaveOrder>,
    queue: VecDeque<Uuid>,
    trying: HashMap<Uuid, Task<()>>,
    /// Tests: sign-in tries wait in the queue.
    hold: bool,
    /// The tries by itself already made, kept over restarts: the account,
    /// the connection tried and its [`mark_of`] then.
    tried: HashMap<String, (Uuid, String)>,
    /// The accounts tried since the running (or last) scan began.
    claimed: HashSet<String>,
    /// Queued tries the user asked for: no further gate.
    asked: HashSet<Uuid>,
    /// Found with no password while a scan runs: tried when it ends, so a
    /// password another place has comes first.
    later: Vec<Uuid>,
    /// Whether each saved connection's server answers (phase 11f), from
    /// the check at launch, Scan again or Check again; never on a timer.
    reach: HashMap<Uuid, Reach>,
    /// When the last check ran, and whether it was the launch's.
    checked_at: Option<(SystemTime, bool)>,
    /// When each connection was last knocked on.
    knocked: HashMap<Uuid, SystemTime>,
    /// Checks running (one per launch, Check again, or batch of new rows).
    checking: usize,
    _profiles: gpui_kit::Subscription,
}

struct GlobalDiscovery(Entity<Discovery>);
impl Global for GlobalDiscovery {}

impl EventEmitter<DiscoveryEvent> for Discovery {}

/// Creates the global [`Discovery`]. With a store directory it reads what
/// earlier runs left (`scanned_once`, forgotten keys) and, on the first
/// launch, starts scanning.
pub(crate) fn install(cx: &mut App, dir: Option<PathBuf>) -> Entity<Discovery> {
    let profiles = ProfileStore::global(cx);
    let mut state = dir.as_ref().map(|d| load_state(d)).unwrap_or_default();
    let copied = std::mem::take(&mut state.copied);
    let copy_log = CopyLog::new(dir.as_deref(), copied, |id| state.brought.contains(&id.to_string()));
    let entity = cx.new(|cx: &mut Context<Discovery>| {
        let mut this = Discovery {
            progress: Progress::default(),
            sign_ins: HashMap::new(),
            fresh: HashSet::new(),
            this_run: HashSet::new(),
            seen: HashSet::new(),
            held: Vec::new(),
            undecided: state.undecided.clone(),
            hands: state.hands.clone(),
            touched: HashSet::new(),
            arrived: HashSet::new(),
            first_run: !state.scanned_once,
            scans: 0,
            forgotten: state.forgotten.clone(),
            scanned_once: state.scanned_once,
            brought: state.brought.clone(),
            found_by: state.found_by.clone(),
            bringing: HashSet::new(),
            copy_log: copy_log.clone(),
            missed: state.missed.clone(),
            importing: 0,
            shell_history: !state.no_shell_history,
            project_folders: !state.no_project_folders,
            dbeaver_unread: state.dbeaver_unread,
            dbeaver_workspace: state.dbeaver_workspace.clone(),
            dir,
            scan: None,
            queue: VecDeque::new(),
            trying: HashMap::new(),
            batch: None,
            brought_unsaved: false,
            notes: None,
            writes: Default::default(),
            hold: false,
            tried: state.tried.clone(),
            claimed: HashSet::new(),
            asked: HashSet::new(),
            later: Vec::new(),
            reach: HashMap::new(),
            checked_at: None,
            knocked: HashMap::new(),
            checking: 0,
            _profiles: cx.subscribe(&profiles, |this: &mut Discovery, _, e: &ProfileEvent, cx| {
                if *e == ProfileEvent::Changed {
                    this.sync_last_sign_ins(cx);
                    // Rows added since (an import, a new connection) get
                    // their check; a scan's rows get theirs when it ends.
                    if !this.progress.running {
                        this.check_unchecked(cx);
                    }
                }
            }),
        };
        this.sync_last_sign_ins(cx);
        this.progress.places = places_now(&this.options()).into_iter().map(waiting).collect();
        this.progress.total = this.progress.places.len();
        // What the last run found, until the next one.
        if state.finished_at.is_some() {
            for (id, found, note) in &state.places {
                if let Some(p) = this.progress.places.iter_mut().find(|p| p.id == id.as_str()) {
                    p.state = PlaceState::Done;
                    p.found = *found;
                    p.note = note.clone().filter(|n| !n.is_empty());
                    p.timed_out = state.timed_out.contains(id);
                }
            }
            this.progress.done = this.progress.places.iter().filter(|p| p.state == PlaceState::Done).count();
            this.progress.found = this.progress.places.iter().map(|p| p.found).sum();
            this.progress.finished_at = state.finished_at;
        }
        this.show_dbeaver_workspace();
        this.show_missed();
        // Quitting mid-scan loses nothing already found.
        cx.on_app_quit(|this, cx| {
            // No further script, and the one being copied is noted.
            this.copy_log.stop();
            ProfileStore::global(cx).update(cx, |s, _| s.save_waiting_now());
            if this.brought_unsaved {
                this.save_state();
            }
            async {}
        })
        .detach();
        this
    });
    cx.set_global(GlobalDiscovery(entity.clone()));
    // Saved connections that couldn't be read at all: this is no first launch,
    // and a scan by itself would save what it finds where they were.
    let unread = matches!(profiles.read(cx).trouble(), Some(ConnectionsTrouble::Damaged { .. } | ConnectionsTrouble::Unreadable(_)));
    entity.update(cx, |this, cx| {
        let live = this.dir.is_some() && std::env::var_os("JNANA_NO_DISCOVERY").is_none();
        if live && !this.scanned_once && !unread {
            this.scan_again(cx);
        } else if live {
            // Every launch knocks once on each saved server of this computer.
            this.check(true, false, cx);
        }
    });
    entity
}

impl Discovery {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalDiscovery>().0.clone()
    }

    /// The global, when installed (tests and windows that run without it).
    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalDiscovery>().map(|g| g.0.clone())
    }

    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// The sign-in state of profile `id`: this run's result, else the
    /// profile's `last_sign_in`, else [`SignIn::Untried`].
    pub fn sign_in(&self, id: Uuid) -> SignIn {
        self.sign_ins.get(&id).cloned().unwrap_or(SignIn::Untried)
    }

    /// Its sign-in was tried since Jnana started; otherwise [`Self::sign_in`]
    /// is the one kept from last time ("Signed in last time").
    pub fn tried_this_run(&self, id: Uuid) -> bool {
        self.this_run.contains(&id)
    }

    /// Arrived in the running scan and its sign-in try hasn't ended.
    pub fn is_fresh(&self, id: Uuid) -> bool {
        self.fresh.contains(&id)
    }

    /// Saved for the first time by the latest run since Jnana started.
    pub fn is_new(&self, id: Uuid) -> bool {
        self.arrived.contains(&id)
    }

    /// Nothing had ever been scanned when Jnana started: the first start.
    pub fn is_first_run(&self) -> bool {
        self.first_run
    }

    /// The last scan could not read DBeaver: no workspace in the usual
    /// places, or one it could not read. Only then do the doors to Import
    /// from DBeaver… show.
    pub fn dbeaver_unread(&self) -> bool {
        self.dbeaver_unread
    }

    /// Import from DBeaver brought it in (or Undo took it back): the doors
    /// to the import follow.
    pub fn set_dbeaver_unread(&mut self, unread: bool, cx: &mut Context<Self>) {
        self.dbeaver_unread = unread;
        if unread {
            // Undone: the workspace is no longer one Jnana brought in.
            self.dbeaver_workspace = None;
        }
        self.save_state();
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Read psql, mysql, sqlplus and usql commands from shell history.
    pub fn is_shell_history(&self) -> bool {
        self.shell_history
    }

    /// Look in project folders for `.env`, compose files and `database.yml`.
    pub fn is_project_folders(&self) -> bool {
        self.project_folders
    }

    /// Switches shell history on or off for the next scans (kept).
    pub fn set_shell_history(&mut self, on: bool, cx: &mut Context<Self>) {
        self.shell_history = on;
        self.save_state();
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Switches project folders on or off for the next scans (kept).
    pub fn set_project_folders(&mut self, on: bool, cx: &mut Context<Self>) {
        self.project_folders = on;
        self.save_state();
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Whether the DBeaver scripts and statements of connection `id` are to
    /// be brought now: once for a connection (its id, or one merged into it),
    /// and not while they are under way. [`Self::brought_done`] ends it.
    pub fn claim_bringing(&mut self, id: Uuid, cx: &App) -> bool {
        let store = ProfileStore::global(cx).read(cx);
        if self.importing > 0 || store.profile(id).is_none() {
            return false;
        }
        let brought = |id: &Uuid| self.brought.contains(&id.to_string());
        if brought(&id) || store.links().merged_into().keys().any(|from| store.resolve(*from) == id && brought(from)) {
            return false;
        }
        self.bringing.insert(id)
    }

    /// Import from DBeaver is bringing for `id`: a scan ending meanwhile
    /// leaves it to the import.
    pub fn under_way(&mut self, id: Uuid) {
        self.bringing.insert(id);
    }

    /// An Import from DBeaver window opened: the person chooses there what
    /// comes, so nothing is brought by itself until
    /// [`Self::release_bringing`]. A later scan brings what waited.
    pub fn hold_bringing(&mut self) {
        self.importing += 1;
    }

    /// The window closed.
    pub fn release_bringing(&mut self) {
        self.importing = self.importing.saturating_sub(1);
    }

    /// The bringing for `id` ended. `tried`: it ran, and is noted whatever
    /// of it failed (trying again at every scan would bring back what the
    /// person deleted). Not tried (DBeaver couldn't be read), the next scan
    /// that finds the connection does it; so after a quit, which notes
    /// nothing.
    pub fn brought_done(&mut self, id: Uuid, tried: bool, cx: &mut Context<Self>) {
        self.bringing.remove(&id);
        if tried {
            self.copy_log.forget(id);
            self.brought.insert(id.to_string());
            self.brought_unsaved = true;
            if self.bringing.is_empty() {
                // The last under way, so the whole run's end.
                self.write_notes(cx);
            } else {
                self.write_notes_soon(cx);
            }
        }
    }

    /// The scripts (by their path in DBeaver's folder) copied for `id` by a
    /// bringing not noted as done: not to be copied again, edited or deleted
    /// since.
    pub fn copied(&self, id: Uuid) -> HashSet<String> {
        self.copy_log.copied(id)
    }

    /// Where a copier notes each script as it lands.
    pub fn copy_log(&self) -> CopyLog {
        self.copy_log.clone()
    }

    /// [`Self::write_notes`] in a [`BATCH`], unless a write is coming.
    /// Connections end by the hundred: their notes are written together.
    fn write_notes_soon(&mut self, cx: &mut Context<Self>) {
        if self.notes.is_none() {
            self.notes = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BATCH).await;
                _ = this.update(cx, |this, cx| this.write_notes(cx));
            }));
        }
    }

    /// Writes the state file with the notes so far, off this thread.
    /// `brought_unsaved` stays: quitting before it lands writes it again.
    fn write_notes(&mut self, cx: &mut Context<Self>) {
        self.notes = None;
        let Some((path, text)) = self.state_file() else { return };
        let (writes, ticket) = (self.writes.clone(), self.writes.ticket());
        // With nothing under way, the state file holds all that the copiers'
        // record does.
        let record = self.bringing.is_empty().then(|| (self.copy_log.clone(), self.copy_log.lines()));
        cx.background_spawn(async move {
            writes.write(ticket, || {
                if write_state(&path, &text)
                    && let Some((record, lines)) = record
                {
                    record.clear(lines);
                }
            });
        })
        .detach();
    }

    /// How many of [`Self::missing_scripts`] there are.
    pub fn scripts_missing(&self) -> usize {
        self.missed.len()
    }

    /// DBeaver's scripts that did not come in and are not there yet: the
    /// connection, the script's path under `Scripts` and its file (both
    /// empty: the statements of its scripts, for History).
    pub fn missing_scripts(&self) -> Vec<(Uuid, String, PathBuf)> {
        self.missed.iter().map(|((id, name), file)| (*id, name.clone(), file.clone())).collect()
    }

    /// Says on DBeaver's place that these scripts of connection `id` (name
    /// and file) did not come in, and what brings them.
    pub fn bringing_missed(&mut self, id: Uuid, scripts: Vec<(String, PathBuf)>, cx: &mut Context<Self>) {
        self.missed.extend(scripts.into_iter().map(|(name, file)| ((id, name), file)));
        self.note_missed(cx);
    }

    /// The scripts `names` of connection `id` need no saying any more: they
    /// were brought, are there by hand, or DBeaver no longer has them.
    pub fn scripts_in(&mut self, id: Uuid, names: &[String], cx: &mut Context<Self>) {
        let before = self.missed.len();
        for name in names {
            self.missed.remove(&(id, name.clone()));
        }
        if self.missed.len() == before {
            return;
        }
        if self.missed.is_empty()
            && let Some(place) = self.place_mut("dbeaver")
        {
            place.note = None;
        }
        self.note_missed(cx);
    }

    fn note_missed(&mut self, cx: &mut Context<Self>) {
        self.show_missed();
        self.brought_unsaved = true;
        self.write_notes_soon(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Puts the missing scripts on the DBeaver place, over what a scan says
    /// there: they are not tried again by themselves.
    fn show_missed(&mut self) {
        let missed = self.missed.len();
        if missed == 0 {
            return;
        }
        let (scripts, them) = if missed == 1 { ("script", "it") } else { ("scripts", "them") };
        if let Some(place) = self.place_mut("dbeaver") {
            place.note = Some(format!("{missed} {scripts} missing: Import from DBeaver… brings {them}"));
        }
    }

    /// The connections an older version's note of "brought" could be about,
    /// each with its scripts folder. None when no such note is left.
    fn older_note_holders(&self, cx: &App) -> Vec<(Uuid, Option<PathBuf>)> {
        if self.brought.iter().all(|note| Uuid::parse_str(note).is_ok()) {
            return Vec::new();
        }
        let store = ProfileStore::global(cx).read(cx);
        let noted = |p: &&ConnectionProfile| is_from_dbeaver(p) && older_notes(p).iter().any(|note| self.brought.contains(note));
        store.profiles().iter().filter(noted).map(|p| (p.id, crate::doors::scripts_folder(p.id, cx))).collect()
    }

    /// Makes each older note one connection's. An older version noted a key,
    /// which several can share now, and could note it before the scripts were
    /// there: it is the note of the connection that has scripts today (the one
    /// found first, of several), and of no other. All others get theirs
    /// brought, what is there unchanged left.
    fn convert_older_notes(&mut self, with_scripts: &HashSet<Uuid>, cx: &App) {
        let mut owners: HashMap<String, Option<(Option<SystemTime>, Uuid)>> = HashMap::new();
        for p in ProfileStore::global(cx).read(cx).profiles().iter().filter(|p| is_from_dbeaver(p)) {
            let this = (p.origin.as_ref().map(|o| o.imported_at), p.id);
            for note in older_notes(p) {
                if self.brought.contains(&note) {
                    let owner = owners.entry(note).or_default();
                    if with_scripts.contains(&p.id) && owner.is_none_or(|o| this < o) {
                        *owner = Some(this);
                    }
                }
            }
        }
        for (note, owner) in owners {
            self.brought.remove(&note);
            if let Some((_, id)) = owner {
                self.brought.insert(id.to_string());
            }
        }
        self.note_brought();
    }

    /// The person has had connection `id` in hand (`ProfileStore::take_up`):
    /// kept, it stays theirs after a restart too.
    pub(crate) fn taken_up(&mut self, id: Uuid) {
        if self.hands.insert(id) {
            self.save_state();
        }
    }

    /// Notes that the DBeaver scripts and statements of connection `id` came
    /// along (the import dialog brought them; kept across launches).
    pub fn mark_brought(&mut self, id: Uuid) {
        if self.brought.insert(id.to_string()) {
            self.note_brought();
        }
    }

    fn note_brought(&mut self) {
        // A scan marks hundreds: written with its batch.
        if self.progress.running && self.scan.is_some() {
            self.brought_unsaved = true;
        } else {
            self.save_state();
        }
    }

    /// The folders searched for project files (when switched on).
    pub fn project_dirs(&self) -> Vec<PathBuf> {
        self.options().project_dirs
    }

    /// How many scans have started since Jnana started.
    pub fn scans(&self) -> u32 {
        self.scans
    }

    /// A scan has run on this computer before (first launch: false).
    pub fn has_scanned(&self) -> bool {
        self.scanned_once
    }

    /// Starts a new run over every place. Nothing while one runs.
    pub fn scan_again(&mut self, cx: &mut Context<Self>) {
        // QA 2: JNANA_NO_DISCOVERY means never read this computer, Scan
        // again included (the Start view says it is off).
        if self.progress.running || scanning_off() || !may_contact(cx) {
            return;
        }
        let launch = self.checked_at.is_none();
        self.check(launch, false, cx);
        self.claimed.clear();
        let opts = self.options();
        self.progress = Progress {
            running: true,
            places: places_now(&opts).into_iter().map(waiting).collect(),
            ..Progress::default()
        };
        self.progress.total = self.progress.places.len();
        self.seen.clear();
        self.held.clear();
        self.touched.clear();
        self.arrived.clear();
        self.scans += 1;
        let mut rx = {
            // The scanner spawns its readers on the database runtime.
            let _rt = jnana_db::runtime().enter();
            found::scan(opts)
        };
        self.scan = Some(Self::follow(futures::stream::poll_fn(move |task| rx.poll_recv(task)), cx));
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Takes a scan's events as they come, a turn at a time.
    fn follow(mut events: impl Stream<Item = ScanEvent> + Unpin + 'static, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(first) = events.next().await {
                let applied = this.update(cx, |this, cx| this.turn(first, || events.next().now_or_never().flatten(), cx));
                if applied.is_err() {
                    return;
                }
                cx.background_executor().timer(TURN_PAUSE).await;
            }
            // The scanner went away without Finished: settle anyway, cut
            // short.
            let _ = this.update(cx, |this, cx| {
                if this.progress.running {
                    this.scan = None;
                    this.settle(false, cx);
                }
            });
        })
    }

    /// One turn: `first` and what else waits, within the turn's budget. What
    /// it applied is saved and announced once, before the thread is given
    /// back, so a Stop or a quit between turns loses nothing that was said.
    fn turn(&mut self, first: ScanEvent, mut next: impl FnMut() -> Option<ScanEvent>, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        store.update(cx, |s, _| s.hold_saves());
        let started = Instant::now();
        let (mut event, mut applied, mut finished) = (Some(first), 0, false);
        let mut place_ended = false;
        while let Some(now) = event.take() {
            if matches!(now, ScanEvent::Finished) {
                finished = true;
                break;
            }
            place_ended |= matches!(now, ScanEvent::PlaceDone { .. });
            self.take_in(now, cx);
            applied += 1;
            if applied < TURN_EVENTS && (applied < TURN_FEWEST || started.elapsed() < TURN_TIME) {
                event = next();
            }
        }
        let waiting = store.update(cx, |s, _| s.keep_saves());
        if finished {
            self.apply(ScanEvent::Finished, cx);
        } else if !waiting || place_ended {
            self.flush(cx);
        } else if self.batch.is_none() {
            // Nothing is announced or drawn until then.
            self.batch = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BATCH).await;
                _ = this.update(cx, |this, cx| this.flush(cx));
            }));
        }
    }

    /// Saves and announces what a scan has found since the last time.
    fn flush(&mut self, cx: &mut Context<Self>) {
        self.write_batch(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    fn write_batch(&mut self, cx: &mut Context<Self>) {
        self.batch = None;
        ProfileStore::global(cx).update(cx, |s, cx| s.release_saves(cx));
        // After the profiles they speak of.
        if std::mem::take(&mut self.brought_unsaved) {
            self.save_state();
        }
    }

    /// Whether connection `id`'s server answered the last check:
    /// [`Reach::Checking`] while one runs for it, [`Reach::Answering`] (say
    /// nothing) when none has (made since, or checks are off).
    pub fn reach(&self, id: Uuid) -> Reach {
        self.reach.get(&id).cloned().unwrap_or(Reach::Answering)
    }

    /// When the last reachability check started, and whether it was the
    /// one at launch.
    pub fn checked_at(&self) -> Option<(SystemTime, bool)> {
        self.checked_at
    }

    /// Whether a reachability check is running.
    pub fn is_checking(&self) -> bool {
        self.checking > 0
    }

    /// Check again: knocks on every saved connection's server once (a
    /// plain network connection, 2 s at most, never a sign-in), those of
    /// other computers too.
    pub fn check_again(&mut self, cx: &mut Context<Self>) {
        self.check(false, true, cx);
    }

    /// Knocks on one connection's server alone. The time of the last check of
    /// them all ([`Self::checked_at`]) stays.
    pub fn check_one(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let profile = ProfileStore::global(cx).read(cx).profile(id).cloned();
        self.knock(profile.into_iter().collect(), true, cx);
    }

    /// When connection `id`'s server was last knocked on since Jnana started.
    pub fn knocked_at(&self, id: Uuid) -> Option<SystemTime> {
        self.knocked.get(&id).copied()
    }

    /// Notes what a connect found out: its server answers, or not.
    pub fn note_reach(&mut self, id: Uuid, reach: Reach, cx: &mut Context<Self>) {
        if self.reach.get(&id) == Some(&reach) {
            return;
        }
        self.reach.insert(id, reach);
        cx.emit(DiscoveryEvent::Reach);
        cx.notify();
    }

    fn check(&mut self, launch: bool, asked: bool, cx: &mut Context<Self>) {
        let profiles: Vec<jnana_db::ConnectionProfile> = ProfileStore::global(cx).read(cx).profiles().to_vec();
        self.check_these(profiles, launch, asked, cx);
    }

    /// Checks the rows no check has covered yet: found by a scan that just
    /// ended, brought by an import, made since launch. Only in a live run
    /// (tests drive checks by hand).
    fn check_unchecked(&mut self, cx: &mut Context<Self>) {
        if !self.is_live() {
            return;
        }
        let profiles: Vec<jnana_db::ConnectionProfile> = ProfileStore::global(cx)
            .read(cx)
            .profiles()
            .iter()
            .filter(|p| !self.reach.contains_key(&p.id) && p.reach_target().is_some())
            .cloned()
            .collect();
        // The first check of this run counts as the launch's.
        let launch = self.checked_at.is_none();
        self.check_these(profiles, launch, false, cx);
    }

    fn is_live(&self) -> bool {
        self.dir.is_some() && std::env::var_os("JNANA_NO_DISCOVERY").is_none()
    }

    /// `asked`: the user clicked. Otherwise only servers of this computer are
    /// contacted, and the rows of the others stay silent.
    fn check_these(&mut self, mut profiles: Vec<jnana_db::ConnectionProfile>, launch: bool, asked: bool, cx: &mut Context<Self>) {
        if profiles.is_empty() {
            return;
        }
        // "Checked at": the launch's, then what the user asked for. A later
        // check of a few rows says nothing about the others.
        if asked || self.checked_at.is_none() {
            self.checked_at = Some((SystemTime::now(), launch));
        }
        if !asked {
            // A socket is never dialled; its row says so.
            profiles.retain(|p| ends_here(p) || (p.ssh.is_none() && p.host.trim().starts_with('/')));
        }
        self.knock(profiles, asked, cx);
    }

    fn knock(&mut self, profiles: Vec<jnana_db::ConnectionProfile>, asked: bool, cx: &mut Context<Self>) {
        if profiles.is_empty() {
            return;
        }
        for p in &profiles {
            self.reach.insert(p.id, Reach::Checking);
            self.knocked.insert(p.id, SystemTime::now());
        }
        if !may_contact(cx) {
            cx.emit(DiscoveryEvent::Reach);
            cx.notify();
            return;
        }
        self.checking += 1;
        let task = jnana_ui::on_tokio(&(), async move {
            if asked {
                found::reach::check_all(&profiles).await
            } else {
                found::reach::check_by_itself(&profiles).await
            }
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            _ = this.update(cx, |this, cx| {
                this.checking = this.checking.saturating_sub(1);
                let results: Vec<(Uuid, Option<Reach>)> = results;
                for (id, reach) in results {
                    match reach {
                        Some(reach) => this.reach.insert(id, reach),
                        None => this.reach.remove(&id),
                    };
                }
                this.ports_from_reach(cx);
                cx.emit(DiscoveryEvent::Reach);
                cx.notify();
            });
        })
        .detach();
        cx.emit(DiscoveryEvent::Reach);
        cx.notify();
    }

    /// The Ports place says what this launch found: the local ports that
    /// answered, so it never says "3 open" for servers that have stopped.
    fn ports_from_reach(&mut self, cx: &mut Context<Self>) {
        if self.progress.running {
            return; // the scan's own Ports result comes
        }
        let store = ProfileStore::global(cx);
        let mut open: Vec<u16> = store
            .read(cx)
            .profiles()
            .iter()
            .filter(|p| self.reach.get(&p.id) == Some(&Reach::Answering))
            .filter_map(|p| p.reach_target())
            .filter(|(host, _)| is_local(host))
            .map(|(_, port)| port)
            .collect();
        open.sort_unstable();
        open.dedup();
        if let Some(place) = self.progress.places.iter_mut().find(|p| p.id == "ports") {
            place.state = PlaceState::Done;
            place.found = open.len();
            place.note = Some(if open.is_empty() { "None open".into() } else { format!("{} open", open.len()) });
        }
    }

    /// Stops the running scan (sign-in tries already started finish).
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.progress.running {
            return;
        }
        self.scan = None; // dropping the receiver stops the scanner
        for id in std::mem::take(&mut self.later) {
            self.fresh.remove(&id);
        }
        for place in &mut self.progress.places {
            if matches!(place.state, PlaceState::Waiting | PlaceState::Looking) {
                place.state = PlaceState::Stopped;
            }
        }
        self.settle(false, cx);
    }

    /// Deletes the found profile `id` and remembers its key, so the next
    /// scans skip it.
    pub fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        let Some(profile) = store.read(cx).profile(id).cloned() else { return };
        self.remember_deleted(id, found::deletion_note(&profile));
        self.queue.retain(|q| *q != id);
        self.later.retain(|q| *q != id);
        self.asked.remove(&id);
        self.trying.remove(&id);
        self.sign_ins.remove(&id);
        self.fresh.remove(&id);
        store.update(cx, |s, cx| s.delete(id, cx));
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Remembers connection `id`, deleted by the user, so the next scans skip
    /// it ([`ProfileStore::delete`] calls this): as it is now (`note`,
    /// [`found::deletion_note`]) and, where they corrected its target, as it
    /// was found, or the original would come back.
    pub fn remember_deleted(&mut self, id: Uuid, note: String) {
        let first = self.found_by.remove(&id);
        let mut more = first.is_some();
        for note in first.into_iter().chain([note]) {
            more |= self.forgotten.insert(note);
        }
        if more {
            self.save_state();
        }
    }

    /// Notes what found connection `id` was before the user changed its
    /// target; the first change says it.
    pub(crate) fn corrected(&mut self, id: Uuid, was: String) {
        if !self.found_by.contains_key(&id) {
            self.found_by.insert(id, was);
            self.save_state();
        }
    }

    /// Tries signing in to profile `id` again (Try again on a refused or
    /// unreachable one). Nothing while a try for it runs.
    pub fn try_again(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(p) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
        jnana_db::send_again(&p);
        self.asked.insert(id);
        self.later.retain(|q| *q != id);
        self.tried.insert(account_of(&p), (id, mark_of(&p)));
        self.save_state();
        self.try_sign_in(id, cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Tests: starts a run without the scanner, so [`Self::apply`] can play
    /// its events.
    #[doc(hidden)]
    pub fn begin_simulated(&mut self, cx: &mut Context<Self>) {
        let opts = self.options();
        self.progress = Progress { running: true, places: places_now(&opts).into_iter().map(waiting).collect(), ..Progress::default() };
        self.progress.total = self.progress.places.len();
        self.seen.clear();
        self.held.clear();
        self.touched.clear();
        self.arrived.clear();
        self.claimed.clear();
        self.scans += 1;
        self.scan = None;
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Tests: queue sign-in tries without running them (rows stay "Trying
    /// sign-in…" until [`Self::signed_in`] is called by hand).
    #[doc(hidden)]
    pub fn hold_sign_ins(&mut self, hold: bool) {
        self.hold = hold;
    }

    /// Applies one scanner event and announces it: what ends a scan, and what
    /// tests call to drive one without a computer to scan.
    pub fn apply(&mut self, event: ScanEvent, cx: &mut Context<Self>) {
        if matches!(event, ScanEvent::Finished) {
            self.scan = None;
            self.settle(true, cx);
            return;
        }
        self.take_in(event, cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// What one event changes, without announcing it.
    fn take_in(&mut self, event: ScanEvent, cx: &mut Context<Self>) {
        match event {
            ScanEvent::PlaceStarted(id) => {
                if let Some(place) = self.place_mut(id) {
                    place.state = PlaceState::Looking;
                    self.progress.now = Some(place.label.to_string());
                }
            }
            ScanEvent::Found(candidate) => self.import(candidate, cx),
            ScanEvent::PlaceTimedOut { place } => {
                if let Some(p) = self.place_mut(place) {
                    p.timed_out = true;
                }
            }
            ScanEvent::PlaceDone { place, found, note } => {
                let dbeaver = place == "dbeaver";
                if dbeaver {
                    let imported = self.dbeaver_workspace.as_ref().is_some_and(|(w, _)| w.is_dir());
                    // Not installed is not unread: Find DBeaver… is only for a
                    // DBeaver that is there but could not be read.
                    let missing = note.as_deref() == Some("Not installed");
                    self.dbeaver_unread = found == 0 && note.is_some() && !missing && !imported;
                    self.save_state();
                }
                if let Some(p) = self.place_mut(place) {
                    if p.state != PlaceState::Done {
                        p.state = PlaceState::Done;
                        p.found = found;
                        p.note = note;
                    }
                }
                if dbeaver {
                    self.show_dbeaver_workspace();
                    self.show_missed();
                }
                self.progress.done = self.progress.places.iter().filter(|p| p.state == PlaceState::Done).count();
                if self.progress.now.as_deref() == self.progress.places.iter().find(|p| p.id == place).map(|p| p.label) {
                    self.progress.now = self.progress.places.iter().find(|p| p.state == PlaceState::Looking).map(|p| p.label.to_string());
                }
            }
            // `apply` and `turn` settle the scan.
            ScanEvent::Finished => {}
        }
    }

    /// Ends the run: not running, the time noted, `scanned_once` saved.
    /// `whole`: every place was read (not stopped, nor cut short).
    fn settle(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.progress.running = false;
        self.progress.now = None;
        self.progress.finished_at = Some(SystemTime::now());
        self.scanned_once = true;
        self.join_held(cx);
        if whole {
            self.undecided.clear();
        }
        self.announce(cx);
        self.write_batch(cx);
        self.save_state();
        for id in std::mem::take(&mut self.later) {
            self.fresh.remove(&id);
            self.try_by_itself(id, cx);
        }
        // The rows this scan found get their reach check (QA: a fresh
        // config with its servers stopped said nothing about them).
        self.check_unchecked(cx);
        // Phase 15e: the found copies of one connection merge.
        cx.defer(Self::merge_pass);
        cx.emit(DiscoveryEvent::ScanEnded);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Says what the run found as it is now that it has ended: the count, and
    /// each found connection. Not before: an entry may still be taken into
    /// another, and what is brought along for one ([`DiscoveryEvent::Imported`])
    /// would stay behind it.
    fn announce(&mut self, cx: &mut Context<Self>) {
        let touched = std::mem::take(&mut self.touched);
        self.progress.found = touched.len();
        let store = ProfileStore::global(cx).read(cx);
        // One still undecided (the run was cut short) may yet be taken into
        // another: nothing is brought for it until then.
        let decided = |id: &Uuid| !self.undecided.contains_key(id) && store.profile(*id).is_some_and(|p| p.origin.is_some());
        let found: Vec<Uuid> = touched.into_iter().filter(decided).collect();
        // Who the older notes of "brought" are about is settled once, before
        // anything is brought, each folder read once and not on this thread.
        let holders = self.older_note_holders(cx);
        if holders.is_empty() {
            found.into_iter().for_each(|id| cx.emit(DiscoveryEvent::Imported(id)));
            return;
        }
        cx.spawn(async move |this, cx| {
            let with_scripts = cx
                .background_executor()
                .spawn(async move {
                    // Really something of theirs, not a hidden file the
                    // system leaves.
                    let holds = |folder: &PathBuf| {
                        std::fs::read_dir(folder).is_ok_and(|found| found.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.')))
                    };
                    holders.into_iter().filter(|(_, folder)| folder.as_ref().is_some_and(holds)).map(|(id, _)| id).collect::<HashSet<Uuid>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.convert_older_notes(&with_scripts, cx);
                found.into_iter().for_each(|id| cx.emit(DiscoveryEvent::Imported(id)));
            });
        })
        .detach();
    }

    /// Puts `candidate` in the profile store (written with its batch,
    /// [`BATCH`]): a new found profile,
    /// or its places merged into the saved profile with the same target
    /// (phase 15, decision 15: `same_target`, so an edited host still
    /// matches). A profile the user made keeps its settings; the place, its
    /// scripts and history counts go to its `also_in`.
    fn import(&mut self, candidate: Candidate, cx: &mut Context<Self>) {
        if found::is_deleted(&self.forgotten, &candidate.profile, &candidate.key) {
            return;
        }
        let first = self.seen.insert(candidate.key.clone());
        if first {
            self.progress.found += 1;
        }
        let store = ProfileStore::global(cx);
        let existing = store.read(cx).first_with_target(&candidate.profile).cloned();
        self.held.retain(|held| held.key != candidate.key);
        // With none of this target, one that could be a saved connection but
        // for the way waits until every way found is known.
        if existing.is_none() && !alike_saved(store.read(cx), &candidate).is_empty() {
            self.held.push(candidate);
            return;
        }
        self.take(candidate, existing, first, cx);
    }

    /// Decides about those held back, now that the scan has said every way:
    /// one joins the saved connection it could be when its way is the only one
    /// for that connection, found now or saved already; with two or more, none
    /// does and all are added. Places naming the same way are one candidate. A
    /// place with no SSH (a .pgpass line) says nothing of a way: it is not
    /// counted, goes with the one that joins, stays where it was joined
    /// before, and joins none where there are two ways to guess between.
    ///
    /// The strongest way is decided first (jumps, a tunnel without, no SSH),
    /// and a weaker entry a scan added and no whole scan has decided about,
    /// untouched since, is decided with them: it moves into the one it could
    /// be. So the order in which the places are read decides nothing.
    fn join_held(&mut self, cx: &mut Context<Self>) {
        let held = std::mem::take(&mut self.held);
        let store = ProfileStore::global(cx);
        let jumped: Vec<Candidate> = held.iter().filter(|c| found::way_rank(&c.profile) == 2).cloned().collect();
        let registry = crate::ConnectionRegistry::try_global(cx);
        let provisional: Vec<(Uuid, u8)> = self
            .undecided
            .iter()
            .filter_map(|(id, as_added)| {
                let now = store.read(cx).profile(*id)?;
                // One with its scripts brought stays: they would be left
                // behind.
                let left = !self.hands.contains(id)
                    && !self.brought.contains(&id.to_string())
                    && !self.bringing.contains(id)
                    && fingerprint(now) == *as_added
                    && registry.as_ref().is_none_or(|r| r.read(cx).status(*id) == crate::ConnStatus::Idle);
                left.then(|| (*id, found::way_rank(now)))
            })
            .collect();
        for rank in [2, 1, 0] {
            for candidate in held.iter().filter(|c| found::way_rank(&c.profile) == rank) {
                let joined = self.joins(candidate, rank, &provisional, &jumped, cx);
                self.take(candidate.clone(), joined, true, cx);
            }
            for (id, _) in provisional.iter().filter(|(_, r)| *r == rank) {
                let Some(entry) = store.read(cx).profile(*id).and_then(candidate_of) else { continue };
                if let Some(into) = self.joins(&entry, rank, &provisional, &jumped, cx) {
                    self.absorb(*id, entry, into, cx);
                }
            }
        }
    }

    /// The saved connection `candidate`, of `rank`, joins, if it is one:
    /// `provisional` entries weaker than it are no target, and `jumped` are the
    /// ways this scan held that count against a target.
    fn joins(&self, candidate: &Candidate, rank: u8, provisional: &[(Uuid, u8)], jumped: &[Candidate], cx: &App) -> Option<ConnectionProfile> {
        let store = ProfileStore::global(cx).read(cx);
        let weaker = |id: Uuid| provisional.iter().any(|(p, r)| *p == id && *r < rank);
        let itself = |id: Uuid| candidate.profile.id == id;
        let alike: Vec<(Uuid, bool)> = alike_saved(store, candidate).into_iter().filter(|(id, _)| !weaker(*id) && !itself(*id)).collect();
        if candidate.profile.ssh.is_none() {
            let listed = alike.iter().filter_map(|(id, _)| store.profile(*id)).find(|p| found::lists(p, &candidate.sources));
            if let Some(before) = listed {
                return Some(before.clone());
            }
        }
        let [(id, true)] = alike.as_slice() else { return None };
        let target = store.profile(*id)?;
        let others = store.profiles().iter().filter(|p| p.id != target.id && !itself(p.id));
        let ways: HashSet<String> = others.chain(jumped.iter().map(|c| &c.profile)).filter_map(|p| found::jumped_way_for(p, target)).collect();
        (ways.len() <= 1).then(|| target.clone())
    }

    /// Moves `entry`, the found connection this scan added as `id`, into
    /// `into`: its places go along, no password does.
    fn absorb(&mut self, id: Uuid, mut entry: Candidate, into: ConnectionProfile, cx: &mut Context<Self>) {
        entry.profile.password.clear();
        ProfileStore::global(cx).update(cx, |s, cx| s.moved_into(id, into.id, cx));
        self.undecided.remove(&id);
        self.arrived.remove(&id);
        self.touched.remove(&id);
        self.fresh.remove(&id);
        self.sign_ins.remove(&id);
        self.queue.retain(|q| *q != id);
        self.later.retain(|q| *q != id);
        self.take(entry, Some(into), false, cx);
    }

    /// [`Self::import`], once it is known which saved connection, if any,
    /// `candidate` is.
    fn take(&mut self, candidate: Candidate, existing: Option<ConnectionProfile>, first: bool, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        let id = match existing {
            // The user's own: "Already saved · also in SQL Developer".
            Some(mut p) if p.origin.is_none() => {
                if first {
                    self.progress.already_saved += 1;
                }
                self.touched.insert(p.id);
                if add_also_in(&mut p, &candidate) {
                    store.update(cx, |s, cx| s.save(p, cx));
                }
                return;
            }
            Some(mut p) => {
                self.touched.insert(p.id);
                let origin = p.origin.as_mut().expect("a found profile");
                let before = origin.sources.len();
                for s in candidate.sources {
                    if !origin.sources.iter().any(|o| o.place == s.place && o.label == s.label) {
                        origin.sources.push(s);
                    }
                }
                let more = origin.sources.len() != before
                    || origin.scripts != candidate.scripts
                    || origin.history != candidate.history;
                origin.scripts = origin.scripts.max(candidate.scripts);
                origin.history = origin.history.max(candidate.history);
                // A password where the profile had none, only for one never
                // used or had in hand (what the person chose there is
                // theirs), and only where the way is exactly the same: joined
                // otherwise, it could go to another server.
                let password = p.password.is_empty()
                    && !candidate.profile.password.is_empty()
                    && !self.hands.contains(&p.id)
                    && p.last_used.is_none()
                    && found::same_target(&p, &candidate.profile);
                if password {
                    p.password = candidate.profile.password.clone();
                    // Saved, where "no place had one" had it asked each time.
                    p.password_source = jnana_db::PasswordSource::Keychain;
                }
                let id = p.id;
                if more || password {
                    // The scan's own change, not the person's: one still as
                    // added stays so.
                    let ours = store.read(cx).profile(id).is_some_and(|was| self.undecided.get(&id) == Some(&fingerprint(was)));
                    store.update(cx, |s, cx| s.save(p, cx));
                    if ours && let Some(now) = store.read(cx).profile(id) {
                        self.undecided.insert(id, fingerprint(now));
                    }
                }
                if !password && self.sign_ins.contains_key(&id) && !self.fresh.contains(&id) {
                    return;
                }
                id
            }
            None => {
                let mut p = candidate.profile;
                p.origin = Some(jnana_db::found::Origin {
                    key: candidate.key,
                    sources: candidate.sources,
                    imported_at: SystemTime::now(),
                    last_sign_in: None,
                    scripts: candidate.scripts,
                    history: candidate.history,
                });
                let id = p.id;
                self.arrived.insert(id);
                self.touched.insert(id);
                store.update(cx, |s, cx| s.save(p, cx));
                // Kept as added: a way through jumps may still take it in.
                // Written with the batch, after the profile itself.
                if let Some(now) = store.read(cx).profile(id).filter(|p| found::way_rank(p) < 2) {
                    self.undecided.insert(id, fingerprint(now));
                    self.brought_unsaved = true;
                }
                id
            }
        };
        self.try_by_itself(id, cx);
    }

    /// A sign-in Jnana starts on its own (a found connection, one a scan
    /// found a password for, one with none at launch). Every such try goes
    /// through here.
    fn try_by_itself(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(p) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
        if self.progress.running && p.password.is_empty() && ends_here(&p) {
            if !self.later.contains(&id) {
                self.later.push(id);
            }
            self.fresh.insert(id);
            return;
        }
        if !self.claim_sign_in(&p) {
            return;
        }
        self.later.retain(|q| *q != id);
        self.fresh.insert(id);
        self.try_sign_in(id, cx);
    }

    /// Takes the one try by itself for `p`'s account, or says there is none
    /// to take: another computer, Production, Oracle with no password, or
    /// tried before and not changed since. Who takes it still asks
    /// `found::may_sign_in_now` and gives it back
    /// ([`Self::release_sign_in`]) when that says no.
    pub fn claim_sign_in(&mut self, p: &ConnectionProfile) -> bool {
        let production = p.environment == Some(jnana_db::Environment::Production);
        let oracle_blank = p.engine == jnana_db::Engine::Oracle && p.password.is_empty();
        if !ends_here(p) || production || oracle_blank {
            return false;
        }
        let account = account_of(p);
        if self.claimed.contains(&account) {
            return false;
        }
        match self.tried.get(&account) {
            Some((who, mark)) => {
                if *who != p.id || *mark == mark_of(p) {
                    return false;
                }
            }
            // Tried by a version that kept no record: once is enough, unless
            // a password has come since.
            None => {
                let before = p.origin.as_ref().and_then(|o| o.last_sign_in.as_ref()).map(|(kind, _)| *kind);
                if before.is_some_and(|kind| kind != found::SignInKind::NoPassword || p.password.is_empty()) {
                    self.tried.insert(account, (p.id, mark_of(p)));
                    self.save_state();
                    return false;
                }
            }
        }
        self.claimed.insert(account.clone());
        self.tried.insert(account, (p.id, mark_of(p)));
        self.save_state();
        true
    }

    /// Nothing was contacted for a claimed try: it can be taken again.
    pub fn release_sign_in(&mut self, p: &ConnectionProfile) {
        let account = account_of(p);
        self.claimed.remove(&account);
        self.tried.remove(&account);
        self.save_state();
    }

    /// Phase 15e: a scan or import ends with the automatic merge pass (15b).
    fn merge_pass(cx: &mut App) {
        if let Some(store) = ProfileStore::try_global(cx) {
            store.update(cx, |s, cx| s.run_pass(cx));
        }
    }

    /// Queues a sign-in try for `id` (at most [`SIGN_IN_AT_ONCE`] run).
    fn try_sign_in(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.trying.contains_key(&id) || self.queue.contains(&id) {
            return;
        }
        self.sign_ins.insert(id, SignIn::Trying);
        self.queue.push_back(id);
        self.pump(cx);
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while !self.hold && may_contact(cx) && self.trying.len() < SIGN_IN_AT_ONCE {
            let Some(id) = self.queue.pop_front() else { return };
            let Some(profile) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { continue };
            // Tried with no password at all, on a connection that asks each
            // time (found with none, QA #3).
            let tried_without = profile.password.is_empty() && profile.password_source == jnana_db::PasswordSource::AskEachTime;
            let asked = self.asked.remove(&id);
            let tried = profile.clone();
            let task = cx.spawn(async move |this, cx| {
                let result = jnana_ui::on_tokio(&(), async move {
                    // By itself: only where the port's owner is known.
                    if !asked && !found::may_sign_in_now(&profile).await {
                        return None;
                    }
                    Some(found::try_sign_in(&profile).await)
                })
                .await;
                let _ = this.update(cx, |this, cx| match result {
                    Some(result) => {
                        if tried_without && matches!(result, SignIn::Ok { .. }) {
                            no_password_needed(id, cx);
                        }
                        this.signed_in(id, result, cx)
                    }
                    None => this.left_untried(&tried, cx),
                });
            });
            self.trying.insert(id, task);
        }
    }

    /// A queued try by itself contacted nothing: the row is untried.
    fn left_untried(&mut self, p: &ConnectionProfile, cx: &mut Context<Self>) {
        self.trying.remove(&p.id);
        self.fresh.remove(&p.id);
        self.sign_ins.remove(&p.id);
        self.release_sign_in(p);
        self.pump(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// A sign-in try ended: keep it, store it on the profile, settle `id`.
    /// (A try that signed in with no password first stops the prompt:
    /// see [`no_password_needed`].)
    pub fn signed_in(&mut self, id: Uuid, result: SignIn, cx: &mut Context<Self>) {
        self.trying.remove(&id);
        self.fresh.remove(&id);
        self.this_run.insert(id);
        let store = ProfileStore::global(cx);
        if let Some(mut p) = store.read(cx).profile(id).cloned()
            && let Some(origin) = p.origin.as_mut()
        {
            origin.last_sign_in = Some((jnana_db::found::SignInKind::of(&result), SystemTime::now()));
            store.update(cx, |s, cx| s.save(p, cx));
        }
        self.sign_ins.insert(id, result);
        self.pump(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Sign-in states for profiles not tried in this run, from their
    /// `last_sign_in`; drops profiles that are gone.
    fn sync_last_sign_ins(&mut self, cx: &mut Context<Self>) {
        let profiles = ProfileStore::global(cx);
        let profiles = profiles.read(cx).profiles();
        let known: HashSet<Uuid> = profiles.iter().map(|p| p.id).collect();
        self.sign_ins.retain(|id, _| known.contains(id));
        self.fresh.retain(|id| known.contains(id));
        for p in profiles {
            if let Some((kind, _)) = p.origin.as_ref().and_then(|o| o.last_sign_in.as_ref())
                && !self.sign_ins.contains_key(&p.id)
            {
                self.sign_ins.insert(p.id, kind.to_sign_in(p));
            }
            // A password is there now (typed in the prompt or Edit, or loaded
            // from the keychain): "Needs a password" no longer holds, and
            // the rows offer Connect. The next sign-in says how it went.
            if !p.password.is_empty() && matches!(self.sign_ins.get(&p.id), Some(SignIn::NoPassword)) {
                self.sign_ins.insert(p.id, SignIn::Untried);
            }
        }
        // Live QA (12 Dec): a found connection that still asks each time,
        // with no password: a try without one, so a server that needs none
        // (local trust) stops the prompt. Through the gate: this computer's
        // only, and once.
        let retry: Vec<Uuid> = profiles
            .iter()
            .filter(|p| p.origin.is_some() && p.password.is_empty() && p.password_source == jnana_db::PasswordSource::AskEachTime)
            .filter(|p| !self.this_run.contains(&p.id))
            .map(|p| p.id)
            .collect();
        for id in retry {
            self.try_by_itself(id, cx);
        }
    }

    /// A connect signed in to `id` (the user opened it): a found profile's
    /// sign-in state, and the kept `last_sign_in`, say so.
    pub fn note_connected(&mut self, id: Uuid, server: String, cx: &mut Context<Self>) {
        let Some(user) = ProfileStore::global(cx).read(cx).profile(id).filter(|p| p.origin.is_some()).map(|p| p.user.clone()) else { return };
        if matches!(self.sign_ins.get(&id), Some(SignIn::Ok { .. })) && self.this_run.contains(&id) {
            return;
        }
        self.signed_in(id, SignIn::Ok { user, server }, cx);
    }

    fn place_mut(&mut self, id: &str) -> Option<&mut PlaceStatus> {
        self.progress.places.iter_mut().find(|p| p.id == id)
    }

    fn options(&self) -> ScanOptions {
        let mut opts = ScanOptions::for_this_user();
        opts.forgotten = self.forgotten.clone();
        opts.shell_history = self.shell_history;
        if !self.project_folders {
            opts.project_dirs.clear();
        }
        // QA 2: a DBeaver fixture for QA replaces the usual DBeaver place.
        opts.dbeaver_data = dbeaver_fixture();
        opts
    }

    /// Import from DBeaver read `workspace` (`connections` in it): Where
    /// Jnana looks shows the DBeaver place as found there, now and after
    /// later scans that don't look in that folder.
    pub fn note_dbeaver_workspace(&mut self, workspace: PathBuf, connections: usize, cx: &mut Context<Self>) {
        self.dbeaver_workspace = Some((workspace, connections));
        self.dbeaver_unread = false;
        self.show_dbeaver_workspace();
        self.show_missed();
        self.save_state();
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Puts the imported workspace on the DBeaver place when the scanner
    /// found none there (it reads only the usual places).
    fn show_dbeaver_workspace(&mut self) {
        let Some((workspace, count)) = self.dbeaver_workspace.clone() else { return };
        if !workspace.is_dir() {
            return;
        }
        let Some(place) = self.place_mut("dbeaver") else { return };
        if !place.paths.contains(&workspace) {
            place.paths.insert(0, workspace);
        }
        if place.found == 0 {
            place.state = PlaceState::Done;
            place.found = count;
            place.note = None;
        }
        self.progress.done = self.progress.places.iter().filter(|p| p.state == PlaceState::Done).count();
    }

    /// Writes the state file now, on this thread, after any write before it.
    fn save_state(&self) {
        let Some((path, text)) = self.state_file() else { return };
        self.writes.write(self.writes.ticket(), || {
            write_state(&path, &text);
        });
    }

    /// Where the state is kept and what it holds now; `None` with no store.
    fn state_file(&self) -> Option<(PathBuf, String)> {
        let dir = self.dir.as_ref()?;
        let mut text = String::new();
        if self.scanned_once {
            text.push_str("scanned_once\n");
        }
        if !self.shell_history {
            text.push_str("no_shell_history\n");
        }
        if !self.project_folders {
            text.push_str("no_project_folders\n");
        }
        if self.dbeaver_unread {
            text.push_str("dbeaver_unread\n");
        }
        if let Some((workspace, count)) = &self.dbeaver_workspace {
            text.push_str(&format!("dbeaver_workspace {count} {}\n", workspace.display()));
        }
        if let Some(at) = self.progress.finished_at.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()) {
            text.push_str(&format!("finished_at {}\n", at.as_secs()));
            for p in self.progress.places.iter().filter(|p| p.state == PlaceState::Done) {
                let note = p.note.as_deref().map(|n| n.replace('\n', " ")).unwrap_or_default();
                text.push_str(&format!("place {} {} {note}\n", p.id, p.found).trim_end());
                text.push('\n');
                if p.timed_out {
                    text.push_str(&format!("timed_out {}\n", p.id));
                }
            }
        }
        for ((id, script), file) in &self.missed {
            let file = file.to_string_lossy();
            text.push_str(&format!("missed\t{id}\t{}\t{}\n", script.replace(['\t', '\n', '\r'], " "), file.replace(['\n', '\r'], " ")));
        }
        let mut tried: Vec<(&String, &(Uuid, String))> = self.tried.iter().collect();
        tried.sort();
        for (account, (id, mark)) in tried {
            text.push_str(&format!("tried\t{id}\t{account}\t{mark}\n"));
        }
        let mut found_by: Vec<(&Uuid, &String)> = self.found_by.iter().collect();
        found_by.sort();
        for (id, note) in found_by {
            text.push_str(&format!("found_by\t{id}\t{note}\n"));
        }
        let mut undecided: Vec<(&Uuid, &u64)> = self.undecided.iter().collect();
        undecided.sort();
        for (id, as_added) in undecided {
            text.push_str(&format!("undecided\t{id}\t{as_added:016x}\n"));
        }
        let mut hands: Vec<&Uuid> = self.hands.iter().collect();
        hands.sort();
        for id in hands {
            text.push_str(&format!("hand\t{id}\n"));
        }
        for (id, script) in self.copy_log.all() {
            text.push_str(&format!("copied\t{id}\t{script}\n"));
        }
        for (word, set) in [("forget", &self.forgotten), ("brought", &self.brought)] {
            let mut keys: Vec<&String> = set.iter().collect();
            keys.sort();
            for key in keys {
                text.push_str(word);
                text.push(' ');
                text.push_str(key);
                text.push('\n');
            }
        }
        Some((dir.join(STATE_FILE), text))
    }
}

/// Replaces the state file whole; `false` when it couldn't be.
fn write_state(path: &std::path::Path, text: &str) -> bool {
    let saved = jnana_db::files::save(path, state_whole, || jnana_db::files::replace(path, text.as_bytes()));
    if let Err(e) = &saved {
        log::warn!("discovery: couldn't save its state: {e:#}");
    }
    saved.is_ok()
}

/// What earlier runs left, one item per line next to the connections
/// file: `scanned_once`, the switches, `dbeaver_unread`, `forget <key>`,
/// `brought <key>`.
const STATE_FILE: &str = "discovery.txt";

#[derive(Default)]
struct State {
    scanned_once: bool,
    no_shell_history: bool,
    no_project_folders: bool,
    dbeaver_unread: bool,
    dbeaver_workspace: Option<(PathBuf, usize)>,
    forgotten: HashSet<String>,
    brought: HashSet<String>,
    found_by: HashMap<Uuid, String>,
    undecided: HashMap<Uuid, u64>,
    hands: HashSet<Uuid>,
    copied: HashMap<Uuid, HashSet<String>>,
    /// Scripts still missing ([`Discovery::missing_scripts`]).
    missed: BTreeMap<(Uuid, String), PathBuf>,
    tried: HashMap<String, (Uuid, String)>,
    /// The places of the last run that were not read to their end.
    timed_out: HashSet<String>,
    /// The last run's result per place: (id, found, note).
    places: Vec<(String, usize, Option<String>)>,
    finished_at: Option<SystemTime>,
}

/// Whether every line of the state file is one this version reads.
fn state_whole(bytes: &[u8]) -> bool {
    const WORDS: [&str; 4] = ["scanned_once", "no_shell_history", "no_project_folders", "dbeaver_unread"];
    const STARTS: [&str; 12] = ["missed\t", "copied\t", "forget ", "brought ","found_by\t", "undecided\t", "hand\t", "dbeaver_workspace ", "place ", "finished_at ", "tried\t", "timed_out "];
    std::str::from_utf8(bytes).is_ok_and(|text| {
        text.lines().all(|l| l.trim().is_empty() || WORDS.contains(&l) || STARTS.iter().any(|s| l.starts_with(s)))
    })
}

fn load_state(dir: &std::path::Path) -> State {
    let path = dir.join(STATE_FILE);
    let bytes = std::fs::read(&path);
    let whole = match &bytes {
        Ok(bytes) => state_whole(bytes),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    jnana_db::files::note_read(&path, whole);
    let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
    let mut state = State::default();
    for line in text.lines() {
        match line {
            "scanned_once" => state.scanned_once = true,
            "no_shell_history" => state.no_shell_history = true,
            "no_project_folders" => state.no_project_folders = true,
            "dbeaver_unread" => state.dbeaver_unread = true,
            _ => {
                if let Some(rest) = line.strip_prefix("tried\t") {
                    let mut parts = rest.splitn(3, '\t');
                    if let (Some(id), Some(account), Some(mark)) = (parts.next(), parts.next(), parts.next())
                        && let Ok(id) = Uuid::parse_str(id)
                    {
                        state.tried.insert(account.to_string(), (id, mark.to_string()));
                    }
                } else if let Some(rest) = line.strip_prefix("missed\t") {
                    let mut parts = rest.splitn(3, '\t');
                    if let (Some(id), Some(script), Some(file)) = (parts.next(), parts.next(), parts.next())
                        && let Ok(id) = Uuid::parse_str(id)
                    {
                        state.missed.insert((id, script.to_string()), PathBuf::from(file));
                    }
                } else if let Some(id) = line.strip_prefix("timed_out ") {
                    state.timed_out.insert(id.to_string());
                } else if let Some(key) = line.strip_prefix("forget ") {
                    state.forgotten.insert(key.to_string());
                } else if let Some(rest) = line.strip_prefix("dbeaver_workspace ") {
                    // dbeaver_workspace <count> <path>
                    if let Some((count, path)) = rest.split_once(' ')
                        && let Ok(count) = count.parse()
                    {
                        state.dbeaver_workspace = Some((PathBuf::from(path), count));
                    }
                } else if let Some(key) = line.strip_prefix("brought ") {
                    state.brought.insert(key.to_string());
                } else if let Some(rest) = line.strip_prefix("undecided\t") {
                    if let Some((id, as_added)) = rest.split_once('\t')
                        && let (Ok(id), Ok(as_added)) = (Uuid::parse_str(id), u64::from_str_radix(as_added, 16))
                    {
                        state.undecided.insert(id, as_added);
                    }
                } else if let Some(rest) = line.strip_prefix("copied\t") {
                    if let Some((id, script)) = rest.split_once('\t')
                        && let Ok(id) = Uuid::parse_str(id)
                    {
                        state.copied.entry(id).or_default().insert(script.to_string());
                    }
                } else if let Some(id) = line.strip_prefix("hand\t") {
                    state.hands.extend(Uuid::parse_str(id));
                } else if let Some(rest) = line.strip_prefix("found_by\t") {
                    if let Some((id, note)) = rest.split_once('\t')
                        && let Ok(id) = Uuid::parse_str(id)
                    {
                        state.found_by.insert(id, note.to_string());
                    }
                } else if let Some(rest) = line.strip_prefix("place ") {
                    // place <id> <found> [note]
                    let mut parts = rest.splitn(3, ' ');
                    if let (Some(id), Some(found)) = (parts.next(), parts.next().and_then(|n| n.parse().ok())) {
                        state.places.push((id.to_string(), found, parts.next().map(str::to_string)));
                    }
                } else if let Some(secs) = line.strip_prefix("finished_at ").and_then(|s| s.parse::<u64>().ok()) {
                    state.finished_at = Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs));
                }
            }
        }
    }
    state
}

/// Whether discovery may touch this computer or a server: never under a
/// headless test, whatever its store or environment. The scan, the check and
/// the sign-in each ask here before they start; a test plays their results by
/// hand ([`Discovery::apply`], [`Discovery::note_reach`],
/// [`Discovery::signed_in`]).
fn may_contact(cx: &App) -> bool {
    !cx.is_test()
}

/// Whether discovery is switched off for this run (`JNANA_NO_DISCOVERY`,
/// set by tests and QA): no scan at launch, and Scan again does nothing.
pub fn scanning_off() -> bool {
    std::env::var_os("JNANA_NO_DISCOVERY").is_some()
}

/// QA hook (debug builds driven by automation only): with
/// `JNANA_AUTOMATION=1`, `JNANA_DBEAVER_DATA` names a `DBeaverData` folder
/// (a test fixture) that the scan and Import from DBeaver read instead of
/// the usual places. Release builds never read it.
pub fn dbeaver_fixture() -> Option<PathBuf> {
    if !cfg!(debug_assertions) || std::env::var_os("JNANA_AUTOMATION").is_none_or(|v| v != "1") {
        return None;
    }
    std::env::var_os("JNANA_DBEAVER_DATA").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

fn places_now(opts: &ScanOptions) -> Vec<found::Place> {
    found::places(opts)
}

fn waiting(p: found::Place) -> PlaceStatus {
    PlaceStatus { id: p.id, label: p.label, group: p.group, state: PlaceState::Waiting, found: 0, note: None, paths: p.paths, timed_out: false }
}

/// Phase 15e: `candidate`'s places, scripts and history counted on the
/// user's own profile `p` (its `also_in`). Whether anything changed.
fn add_also_in(p: &mut ConnectionProfile, candidate: &Candidate) -> bool {
    let also = p.also_in.get_or_insert_with(Default::default);
    let before = (also.sources.len(), also.scripts, also.history);
    for s in &candidate.sources {
        if !also.sources.iter().any(|o| o.place == s.place && o.label == s.label) {
            also.sources.push(s.clone());
        }
    }
    also.scripts = also.scripts.max(candidate.scripts);
    also.history = also.history.max(candidate.history);
    before != (also.sources.len(), also.scripts, also.history)
}

/// Live QA (12 Dec): a found connection with no password was saved as Ask
/// each time, and Jnana asked for a password on every open although the
/// server (local trust) needs none. Once a sign-in try with no password has
/// worked, it keeps "no password" as its saved one and stops asking; Edit
/// changes it back. Only a connection still asking each time, with none.
fn no_password_needed(id: Uuid, cx: &mut App) {
    let store = ProfileStore::global(cx);
    let Some(mut p) = store.read(cx).profile(id).cloned() else { return };
    if !p.password.is_empty() || p.password_source != jnana_db::PasswordSource::AskEachTime {
        return;
    }
    p.password_source = jnana_db::PasswordSource::Keychain;
    store.update(cx, |s, cx| s.save(p, cx));
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::Engine;
    use jnana_db::found::SourceRef;

    use super::*;

    fn candidate(host: &str) -> Candidate {
        let mut profile = ConnectionProfile::new(Engine::Postgres);
        profile.host = host.into();
        profile.database = "shop".into();
        profile.user = "jnana".into();
        Candidate {
            key: found::key(&profile),
            profile,
            sources: vec![SourceRef { place: "pgpass", label: "~/.pgpass".into(), detail: None, has_password: false }],
            needs_you: Vec::new(),
            scripts: 0,
            history: 0,
        }
    }

    /// The user's rule: Jnana signs in by itself only where the connection
    /// ends on this computer. A tunnel, a remote host or an alias that
    /// resolves elsewhere gets no attempt, and stays untried.
    #[gpui_kit::test]
    fn only_connections_ending_on_this_computer_are_tried(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-gate-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let entry = |alias: &str, host: &str| format!("{alias} = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={host})(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=X)))\n");
        std::fs::write(dir.join("tnsnames.ora"), entry("GATE_FAR", "db.example.com") + &entry("GATE_HERE", "localhost")).expect("tnsnames");
        // Safety: only this test's aliases are looked up through it.
        unsafe { std::env::set_var("TNS_ADMIN", &dir) };
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));

        let plain = |host: &str, database: &str| {
            let mut c = candidate(host);
            // An account each: one server and user is tried once.
            c.profile.user = database.into();
            c.profile.database = database.into();
            c.key = found::key(&c.profile);
            c
        };
        let tns = |alias: &str, user: &str| {
            let mut c = candidate("localhost");
            c.profile.engine = Engine::Oracle;
            c.profile.port = 1521;
            c.profile.user = user.into();
            c.profile.database = String::new();
            c.profile.engine_settings.oracle.connect_by = jnana_db::OracleConnectBy::Tns(alias.into());
            c.key = found::key(&c.profile);
            c
        };
        let mut tunnelled = plain("localhost", "tunnelled");
        tunnelled.profile.ssh = Some(jnana_db::SshTunnel::new("bastion", "ops"));
        tunnelled.key = found::key(&tunnelled.profile);
        let mut oracle_here = tns("GATE_HERE", "here");
        oracle_here.profile.password = "made-up".into();
        let here = [plain("localhost", "a"), plain("127.0.0.1", "b"), plain("::1", "c"), oracle_here];
        let mut production = plain("localhost", "live");
        production.profile.environment = Some(jnana_db::Environment::Production);
        let mut same_account = plain("127.0.0.1", "other");
        same_account.profile.user = "a".into();
        same_account.key = found::key(&same_account.profile);
        let away = [
            plain("db.example.com", "e"),
            plain("10.0.0.9", "f"),
            tunnelled,
            tns("GATE_FAR", "far"),
            tns("GATE_UNKNOWN", "lost"),
            // A socket is never dialled; Oracle never without a password;
            // Production never; one account once.
            plain("/var/run/postgresql", "d"),
            tns("GATE_HERE", "blank"),
            production,
            same_account,
        ];
        let ids = |list: &[Candidate]| list.iter().map(|c| c.profile.id).collect::<Vec<_>>();
        let (here_ids, away_ids) = (ids(&here), ids(&away));

        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                for c in here.iter().chain(away.iter()) {
                    d.apply(ScanEvent::Found(c.clone()), cx);
                }
                // Those with no password are tried when the scan ends.
                d.apply(ScanEvent::Finished, cx);
            })
        });
        // A later scan finds a password for a remote one: saved, not tried.
        let mut again = away[0].clone();
        again.profile.password = "pw".into();
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(again), cx)));
        cx.run_until_parked();

        cx.update(|cx| {
            let d = discovery.read(cx);
            for id in &here_ids {
                assert!(d.queue.contains(id), "tried: {:?}", store.read(cx).profile(*id).map(|p| (p.host.clone(), p.database.clone())));
            }
            for id in &away_ids {
                let p = store.read(cx).profile(*id).expect("saved all the same");
                assert!(!d.queue.contains(id) && !d.trying.contains_key(id), "not tried: {} {}", p.host, p.database);
                assert_eq!(d.sign_in(*id), SignIn::Untried);
                assert!(!d.is_fresh(*id) && d.is_new(*id));
            }
            assert_eq!(store.read(cx).profile(away_ids[0]).map(|p| p.password.as_str()), Some("pw"), "the password found is kept");
        });
    }

    /// Once per server and user, over restarts, until the connection is
    /// changed.
    #[gpui_kit::test]
    fn a_try_by_itself_is_taken_once_and_kept(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        cx.update(|cx| crate::profiles::install(cx, None));
        let p = candidate("localhost").profile;
        let first = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| first.update(cx, |d, _| assert!(d.claim_sign_in(&p))));
        let again = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| {
            again.update(cx, |d, _| {
                assert!(!d.claim_sign_in(&p), "kept over a restart");
                let mut changed = p.clone();
                changed.password = "made-up".into();
                assert!(d.claim_sign_in(&changed), "the connection is another now");
                d.release_sign_in(&changed);
                assert!(d.claim_sign_in(&changed), "nothing was contacted");
            })
        });
    }

    /// The once-a-run try with no password goes through the same gate: a
    /// tunnelled "localhost" is not this computer.
    #[gpui_kit::test]
    fn the_retry_with_no_password_is_only_for_this_computer(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let kept = |host: &str, tunnel: bool| {
            let mut p = candidate(host).profile;
            p.password_source = jnana_db::PasswordSource::AskEachTime;
            if tunnel {
                p.ssh = Some(jnana_db::SshTunnel::new("bastion", "ops"));
            }
            p.origin = Some(found::Origin { key: found::key(&p), sources: Vec::new(), imported_at: SystemTime::now(), last_sign_in: None, scripts: 0, history: 0 });
            p
        };
        for p in [kept("db.example.com", false), kept("localhost", true)] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        }
        let discovery = cx.update(|cx| install(cx, None));
        cx.run_until_parked();
        cx.update(|cx| {
            let d = discovery.read(cx);
            assert!(d.queue.is_empty() && d.trying.is_empty());
        });
    }

    /// The first scan after an update adds nothing to connections saved when
    /// the key held no way; another bastion's private address is added.
    #[gpui_kit::test]
    fn a_scan_after_the_way_counted_adds_nothing_twice(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let one = |database: &str, jumps: &[&str], tunnel: Option<&str>, user: &str| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            c.profile.ssh = tunnel.map(|host| {
                let mut ssh = jnana_db::SshTunnel::new(host, user);
                ssh.jumps = jumps
                    .iter()
                    .map(|j| jnana_db::SshHop {
                        host: (*j).into(),
                        port: 22,
                        port_given: None,
                        user: user.into(),
                        auth: jnana_db::SshAuth::Agent,
                        secret: String::new(),
                    })
                    .collect();
                ssh
            });
            c.key = found::key(&c.profile);
            c
        };
        let saved = [
            one("direct", &[], None, ""),
            one("one-hop", &[], Some("gate.example.net"), "ops"),
            one("two-hops", &["jump.example.net"], Some("gate.example.net"), "ops"),
            one("alias", &[], Some("gate.example.net"), "ops"),
            one("user", &[], Some("gate.example.net"), "ann"),
            one("no-way", &[], Some("gate.example.net"), "ops"),
        ];
        cx.update(|cx| {
            for c in &saved {
                store.update(cx, |s, cx| s.save(c.profile.clone(), cx));
            }
        });
        let count = |cx: &mut TestAppContext| cx.update(|cx| store.read(cx).profiles().len());
        let found = [
            one("direct", &[], None, ""),
            one("one-hop", &[], Some("gate.example.net"), "ops"),
            one("two-hops", &["jump.example.net"], Some("gate.example.net"), "ops"),
            // An alias brings the config's jump; a full name doesn't.
            one("alias", &["jump.example.net"], Some("gate.example.net"), "ops"),
            one("user", &[], Some("gate.example.net"), "ubuntu"),
            // A place that names no way at all.
            one("no-way", &[], None, ""),
        ];
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                for c in found {
                    d.apply(ScanEvent::Found(c), cx);
                }
                d.apply(ScanEvent::Finished, cx);
            })
        });
        assert_eq!(count(cx), saved.len());
        let elsewhere = one("one-hop", &[], Some("other-gate.example.net"), "ops");
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(elsewhere), cx)));
        assert_eq!(count(cx), saved.len() + 1, "two bastions stay two, without waiting");
        // Saved without SSH and found through a tunnel: another server, unless
        // that place had been joined to it before.
        let plain = one("plain", &[], None, "");
        let mut listed = one("listed", &[], None, "");
        listed.profile.also_in = Some(jnana_db::found::AlsoIn { sources: listed.sources.clone(), ..Default::default() });
        cx.update(|cx| {
            for c in [&plain, &listed] {
                store.update(cx, |s, cx| s.save(c.profile.clone(), cx));
            }
        });
        let before = count(cx);
        for (database, more) in [("plain", 1), ("listed", 1)] {
            let tunnelled = one(database, &[], Some("gate.example.net"), "ops");
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    d.apply(ScanEvent::Found(tunnelled), cx);
                    d.apply(ScanEvent::Finished, cx);
                })
            });
            assert_eq!(count(cx), before + more, "{database}");
        }
    }

    /// A connection saved with no jump takes in one found through a jump only
    /// while that is the one way a scan finds: with two, both are added, in one
    /// scan or a later one, in either order.
    #[gpui_kit::test]
    fn a_second_jump_makes_both_their_own(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let found = |database: &str, jump: Option<&str>| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            c.profile.password = jump.unwrap_or_default().into();
            let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
            ssh.jumps.extend(jump.map(|host| jnana_db::SshHop {
                host: host.into(),
                port: 22,
                port_given: None,
                user: "ops".into(),
                auth: jnana_db::SshAuth::Agent,
                secret: String::new(),
            }));
            c.profile.ssh = Some(ssh);
            c.key = found::key(&c.profile);
            c
        };
        let (a, b) = ("jump-a.example.net", "jump-b.example.net");
        let scan = |cx: &mut TestAppContext, database: &str, jumps: &[&str]| {
            let all: Vec<Candidate> = jumps.iter().map(|j| found(database, Some(j))).collect();
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    for c in all {
                        d.apply(ScanEvent::Found(c), cx);
                    }
                    d.apply(ScanEvent::Finished, cx);
                })
            });
        };
        let passwords = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| {
                let of = store.read(cx).profiles().iter().filter(|p| p.database == database);
                let mut all = of.map(|p| p.password.clone()).collect::<Vec<_>>();
                all.sort();
                all
            })
        };
        for (database, scans) in [
            ("one-ab", vec![vec![a, b]]),
            ("one-ba", vec![vec![b, a]]),
            ("two-ab", vec![vec![a], vec![a, b]]),
            ("two-ba", vec![vec![b], vec![a, b]]),
        ] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(found(database, None).profile, cx)));
            for (at, jumps) in scans.iter().enumerate() {
                scan(cx, database, jumps);
                if at + 1 < scans.len() {
                    assert_eq!(passwords(cx, database), [""], "{database}: joined, given no password");
                }
            }
            assert_eq!(passwords(cx, database), ["", a, b], "{database}: both added, the saved one as it was");
        }
    }

    /// A saved connection's own jump is a way too: with the full name and one
    /// jump saved, another jump found is a second way, and is added.
    #[gpui_kit::test]
    fn a_saved_jump_counts_as_a_way(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        for jump in ["", "jump-a.example.net"] {
            let p = through(Some(jump), "", "pgpass").profile;
            cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        }
        scan(cx, &discovery, vec![through(Some("jump-b.example.net"), "of b", "pgpass")]);
        cx.update(|cx| assert_eq!(store.read(cx).profiles().len(), 3));
    }

    /// A first scan with nothing saved: a line without SSH and the same
    /// database through a tunnel are one entry, the tunnelled one, in either
    /// order and without the line's password; one the person opened stays.
    #[gpui_kit::test]
    fn a_line_and_a_tunnel_are_one_in_either_order(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let kept = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let all = store.read(cx).profiles().to_vec();
                let of = |p: &ConnectionProfile| {
                    let places = &p.origin.as_ref().expect("found").sources;
                    let mut places: Vec<&str> = places.iter().map(|s| s.place).collect();
                    places.sort();
                    (p.ssh.is_some(), p.password.clone(), places.join(","))
                };
                let mut all: Vec<_> = all.iter().map(of).collect();
                all.sort();
                all
            })
        };
        let line = || through(None, "of the line", "pgpass");
        let tunnel = || through(Some("jump-a.example.net"), "", "dbeaver");
        // What is brought along for a found connection goes by `Imported`: it
        // says only what is there when the scan has ended.
        let announced: std::rc::Rc<std::cell::RefCell<Vec<Uuid>>> = Default::default();
        let heard = announced.clone();
        cx.update(|cx| {
            cx.subscribe(&discovery, move |_, event: &DiscoveryEvent, _| {
                if let DiscoveryEvent::Imported(id) = event {
                    heard.borrow_mut().push(*id);
                }
            })
            .detach();
        });
        for order in [vec![line(), tunnel()], vec![tunnel(), line()]] {
            for c in &order {
                cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(c.clone()), cx)));
            }
            assert!(announced.borrow().is_empty(), "nothing before the end");
            let shown: Vec<Uuid> = cx.update(|cx| store.read(cx).profiles().iter().map(|p| p.id).collect());
            cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
            assert_eq!(kept(cx), [(true, String::new(), "dbeaver,pgpass".to_string())]);
            let there: Vec<Uuid> = cx.update(|cx| store.read(cx).profiles().iter().map(|p| p.id).collect());
            // An id read before the end still leads to what stays.
            cx.update(|cx| assert!(shown.iter().all(|id| store.read(cx).resolve(*id) == there[0])));
            assert_eq!(announced.take(), there, "the one taken away is never announced");
            cx.update(|cx| assert_eq!(discovery.read(cx).progress().found, 1));
            cx.update(|cx| {
                let ids: Vec<Uuid> = store.read(cx).profiles().iter().map(|p| p.id).collect();
                ids.into_iter().for_each(|id| store.update(cx, |s, cx| s.take_back(id, cx)));
            });
        }
        // Opened while the scan ran: it is the person's, and stays.
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(line()), cx)));
        cx.update(|cx| {
            let id = store.read(cx).profiles()[0].id;
            store.update(cx, |s, cx| s.touch(id, cx));
        });
        scan(cx, &discovery, vec![tunnel()]);
        assert_eq!(
            kept(cx),
            [(false, "of the line".to_string(), "pgpass".to_string()), (true, String::new(), "dbeaver".to_string())]
        );
    }

    /// The ordinary set, a saved full name, the alias with its jump from
    /// ~/.ssh/config and a .pgpass line, is one connection. Two jumps are
    /// added, and the line without SSH stays where it was, or is added once.
    #[gpui_kit::test]
    fn a_pgpass_line_says_nothing_of_the_way(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        // `None`: the .pgpass line, with no SSH. `Some("")`: the full name.
        let found = |database: &str, jump: Option<&str>| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            if let Some(jump) = jump {
                let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
                ssh.jumps.extend((!jump.is_empty()).then(|| jnana_db::SshHop {
                    host: jump.into(),
                    port: 22,
                    port_given: None,
                    user: "ops".into(),
                    auth: jnana_db::SshAuth::Agent,
                    secret: String::new(),
                }));
                c.profile.ssh = Some(ssh);
                c.sources = vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false }];
            }
            c.key = found::key(&c.profile);
            c
        };
        let (a, b, line) = (Some("jump-a.example.net"), Some("jump-b.example.net"), None);
        let save = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| store.update(cx, |s, cx| s.save(found(database, Some("")).profile, cx)));
        };
        let scan = |cx: &mut TestAppContext, database: &str, all: &[Option<&str>]| {
            let all: Vec<Candidate> = all.iter().map(|jump| found(database, *jump)).collect();
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    for c in all {
                        d.apply(ScanEvent::Found(c), cx);
                    }
                    d.apply(ScanEvent::Finished, cx);
                })
            });
        };
        let count = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| store.read(cx).profiles().iter().filter(|p| p.database == database).count())
        };
        for (database, order) in [("first", [a, line]), ("second", [line, a])] {
            save(cx, database);
            scan(cx, database, &order);
            assert_eq!(count(cx, database), 1, "{database}: one entry");
        }
        // The line was joined: two jumps later, it stays there.
        scan(cx, "first", &[line, a, b]);
        assert_eq!(count(cx, "first"), 3);
        // Never joined, with two ways at once: added once, and once only.
        save(cx, "both");
        scan(cx, "both", &[a, line, b]);
        assert_eq!(count(cx, "both"), 4);
        scan(cx, "both", &[a, line, b]);
        assert_eq!(count(cx, "both"), 4);
    }

    /// Two servers behind two jumps, found in one first scan, stay two, each
    /// with its own password; a password found by another way is not given.
    #[gpui_kit::test]
    fn two_jumps_are_two_servers_and_keep_their_passwords(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let found = |database: &str, jump: Option<&str>, password: &str| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            c.profile.password = password.into();
            let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
            ssh.jumps.extend(jump.map(|host| jnana_db::SshHop {
                host: host.into(),
                port: 22,
                port_given: None,
                user: "ops".into(),
                auth: jnana_db::SshAuth::Agent,
                secret: String::new(),
            }));
            c.profile.ssh = Some(ssh);
            c.key = found::key(&c.profile);
            c
        };
        let apply = |cx: &mut TestAppContext, c: Candidate| {
            cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(c), cx)));
        };
        apply(cx, found("shop", Some("jump-a.example.net"), "of a"));
        apply(cx, found("shop", Some("jump-b.example.net"), "of b"));
        let passwords = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| {
                let of = store.read(cx).profiles().iter().filter(|p| p.database == database);
                of.map(|p| p.password.clone()).collect::<Vec<_>>()
            })
        };
        assert_eq!(passwords(cx, "shop"), ["of a", "of b"]);
        apply(cx, found("join", None, ""));
        // Its scan ends: what a later one finds joins it as a saved one.
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
        apply(cx, found("join", Some("jump-a.example.net"), "of the jumped one"));
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
        assert_eq!(passwords(cx, "join"), [""], "joined, and given no password");
    }

    /// A private address through `gate`: `None`, no SSH; `Some("")`, no jump.
    fn through(jump: Option<&str>, password: &str, place: &'static str) -> Candidate {
        let mut c = candidate("10.0.0.5");
        c.profile.password = password.into();
        c.profile.ssh = jump.map(|jump| {
            let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
            ssh.jumps.extend((!jump.is_empty()).then(|| jnana_db::SshHop {
                host: jump.into(),
                port: 22,
                port_given: None,
                user: "ops".into(),
                auth: jnana_db::SshAuth::Agent,
                secret: String::new(),
            }));
            ssh
        });
        c.sources = vec![SourceRef { place, label: place.into(), detail: None, has_password: false }];
        c.key = found::key(&c.profile);
        c
    }

    /// One scan that found `all`, in that order, and ended.
    fn scan(cx: &mut TestAppContext, discovery: &Entity<Discovery>, all: Vec<Candidate>) {
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                for c in all {
                    d.apply(ScanEvent::Found(c), cx);
                }
                d.apply(ScanEvent::Finished, cx);
            })
        });
    }

    struct Blank;

    impl gpui_kit::Render for Blank {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
            gpui_kit::div()
        }
    }

    /// `count` found connections, each its own, all on another computer.
    fn burst(count: usize) -> impl Stream<Item = ScanEvent> + Unpin + 'static {
        let found: Vec<ScanEvent> = (0..count)
            .map(|n| {
                let mut c = candidate("db.example.com");
                c.profile.database = format!("d{n}");
                c.key = found::key(&c.profile);
                ScanEvent::Found(c)
            })
            .chain([ScanEvent::Finished])
            .collect();
        futures::stream::iter(found)
    }

    /// The user's report: the first key waited half a second behind a scan.
    /// A burst is applied a turn at a time, and a key pressed meanwhile is
    /// handled with most of the burst still to come.
    #[gpui_kit::test]
    fn a_burst_is_applied_in_turns_and_a_key_gets_in_between(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        let at_key = std::rc::Rc::new(std::cell::Cell::new(None));
        let (counted, seen, watched) = (changes.clone(), at_key.clone(), discovery.clone());
        cx.update(|cx| {
            cx.subscribe(&store, move |_, e: &ProfileEvent, _| counted.set(counted.get() + usize::from(*e == ProfileEvent::Changed))).detach();
            cx.observe_keystrokes(move |_, _, cx| seen.set(Some(watched.read(cx).progress.found))).detach();
        });
        let window = cx.add_window(|_, _| Blank);
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                d.scan = Some(Discovery::follow(burst(200), cx));
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a");
        let found = at_key.get().expect("the key was handled");
        assert!(found > 0 && found <= TURN_EVENTS, "after the first turn, not the last: {found}");

        for _ in 0..200 {
            cx.executor().advance_clock(TURN_PAUSE);
            cx.run_until_parked();
        }
        cx.update(|cx| {
            assert!(!discovery.read(cx).progress().running);
            assert_eq!(discovery.read(cx).progress().found, 200);
            assert_eq!(store.read(cx).profiles().len(), 200, "nothing lost");
        });
        let changes = changes.get();
        assert!((1..=2).contains(&changes), "a burst is announced in one batch, not a turn each: {changes}");
    }

    /// A scan's finds are announced at the end of a place, and at least
    /// every second.
    #[gpui_kit::test]
    fn finds_are_saved_in_batches(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = changes.clone();
        cx.update(|cx| {
            cx.subscribe(&store, move |_, e: &ProfileEvent, _| counted.set(counted.get() + usize::from(*e == ProfileEvent::Changed))).detach();
        });
        let (send, events) = futures::channel::mpsc::unbounded();
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                d.scan = Some(Discovery::follow(events, cx));
            })
        });
        let found = |host: &str| send.unbounded_send(ScanEvent::Found(candidate(host))).expect("followed");
        let pass = |cx: &mut TestAppContext, time: Duration| {
            cx.executor().advance_clock(time);
            cx.run_until_parked();
        };
        found("a.example.com");
        pass(cx, TURN_PAUSE);
        found("b.example.com");
        pass(cx, TURN_PAUSE);
        assert_eq!(changes.get(), 0, "still waiting");
        cx.update(|cx| assert_eq!(store.read(cx).profiles().len(), 2, "but kept"));
        pass(cx, BATCH);
        assert_eq!(changes.get(), 1, "a second at the longest");
        found("c.example.com");
        send.unbounded_send(ScanEvent::PlaceDone { place: "dbeaver", found: 1, note: None }).expect("followed");
        pass(cx, TURN_PAUSE);
        assert_eq!(changes.get(), 2, "or at its place's end");
    }

    /// Stop between turns keeps everything that was announced.
    #[gpui_kit::test]
    fn stop_between_turns_keeps_what_was_said(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.begin_simulated(cx);
                d.scan = Some(Discovery::follow(burst(200), cx));
            })
        });
        cx.run_until_parked();
        cx.update(|cx| discovery.update(cx, |d, cx| d.stop(cx)));
        cx.executor().advance_clock(TURN_PAUSE * 4);
        cx.run_until_parked();
        cx.update(|cx| {
            let said = discovery.read(cx).progress().found;
            assert!(said > 0 && said < 200, "stopped part way: {said}");
            assert_eq!(store.read(cx).profiles().len(), said);
        });
    }

    /// QA 2: with JNANA_NO_DISCOVERY, Scan again reads nothing.
    #[gpui_kit::test]
    fn scan_again_does_nothing_when_discovery_is_off(cx: &mut TestAppContext) {
        // Safety: tests here never read it concurrently except to skip scans.
        unsafe { std::env::set_var("JNANA_NO_DISCOVERY", "1") };
        cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        assert!(scanning_off());
        discovery.update(cx, |d, cx| d.scan_again(cx));
        assert!(!discovery.read_with(cx, |d, _| d.progress.running), "no scan started");
    }

    /// "Check again" on one connection knocks on that server alone.
    #[gpui_kit::test]
    fn check_one_knocks_on_that_server_alone(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let (mut a, mut b) = (candidate("127.0.0.1").profile, candidate("127.0.0.1").profile);
        a.id = Uuid::new_v4();
        b.id = Uuid::new_v4();
        let (first, second) = (a.id, b.id);
        cx.update(|cx| store.update(cx, |s, cx| [a, b].into_iter().for_each(|p| s.save(p, cx))));
        discovery.update(cx, |d, cx| d.check_one(first, cx));
        discovery.read_with(cx, |d, _| {
            assert_eq!(d.reach(first), Reach::Checking);
            assert!(d.knocked_at(first).is_some() && d.knocked_at(second).is_none());
            assert!(d.checked_at().is_none(), "not a check of them all");
        });
    }

    /// Phase 15e: a found copy of the user's own connection adds its place
    /// to `also_in`, counts as already saved, and adds no row; an edited
    /// host (a found key from before) still matches by `same_target`.
    #[gpui_kit::test]
    fn a_found_copy_of_the_users_own_lands_in_also_in(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let mut own = candidate("127.0.0.1").profile;
        own.name = "mine".into();
        let own_id = own.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(own, cx)));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                let mut c = candidate("localhost");
                c.scripts = 3;
                d.apply(ScanEvent::Found(c), cx);
            })
        });
        cx.update(|cx| {
            let s = store.read(cx);
            assert_eq!(s.profiles().len(), 1, "no row for the copy");
            let also = s.profile(own_id).and_then(|p| p.also_in.clone()).expect("also_in");
            assert_eq!(also.sources.len(), 1);
            assert_eq!(also.scripts, 3);
            let p = discovery.read(cx).progress();
            assert_eq!((p.found, p.already_saved), (1, 1));
        });
    }

    #[gpui_kit::test]
    fn found_connections_are_saved_merged_and_never_over_the_users_own(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        // The user's own connection to the same database.
        let mut own = candidate("db.internal").profile;
        own.name = "mine".into();
        let own_id = own.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(own, cx)));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                d.apply(ScanEvent::Found(candidate("db.internal")), cx);
                d.apply(ScanEvent::Found(candidate("localhost")), cx);
                let mut again = candidate("127.0.0.1");
                again.sources[0] = SourceRef { place: "docker", label: "Docker".into(), detail: None, has_password: false };
                d.apply(ScanEvent::Found(again), cx);
            })
        });
        cx.update(|cx| {
            let s = store.read(cx);
            assert_eq!(s.profiles().len(), 2, "the user's own plus one found; the same key merges");
            assert_eq!(s.profile(own_id).map(|p| p.name.as_str()), Some("mine"));
            assert!(s.profile(own_id).is_some_and(|p| p.origin.is_none()), "never turned into a found one");
            let found = s.profiles().iter().find(|p| p.origin.is_some()).expect("the found one");
            assert_eq!(found.origin.as_ref().map(|o| o.sources.len()), Some(2), "both places kept");
            let d = discovery.read(cx);
            assert!(d.is_fresh(found.id));
            assert_eq!(d.progress().found, 2);
        });
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
        cx.update(|cx| assert!(!discovery.read(cx).progress().running));
    }

    #[gpui_kit::test]
    fn an_imported_dbeaver_workspace_shows_as_found_after_later_scans(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        let workspace = dir.join("my dbeaver");
        std::fs::create_dir_all(&workspace).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.note_dbeaver_workspace(workspace.clone(), 4, cx);
                assert!(!d.dbeaver_unread());
                d.begin_simulated(cx);
                d.apply(ScanEvent::PlaceDone { place: "dbeaver", found: 0, note: Some("Not installed".into()) }, cx);
                assert!(!d.dbeaver_unread(), "the imported workspace is DBeaver's");
                let place = d.progress().places.iter().find(|p| p.id == "dbeaver").expect("the DBeaver place");
                assert_eq!((place.found, place.note.clone()), (4, None));
                assert_eq!(place.paths.first(), Some(&workspace));
            })
        });
        assert_eq!(load_state(&dir).dbeaver_workspace, Some((workspace, 4)));
    }

    #[gpui_kit::test]
    fn the_switches_brought_keys_and_an_unread_dbeaver_are_kept(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        // Something in the file, so no scan starts by itself.
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                assert!(d.is_shell_history() && d.is_project_folders(), "both on by default");
                assert!(!d.dbeaver_unread());
                d.set_shell_history(false, cx);
                d.mark_brought(Uuid::from_u128(7));
                d.begin_simulated(cx);
                d.apply(ScanEvent::PlaceDone { place: "dbeaver", found: 0, note: Some("Couldn't read data-sources.json".into()) }, cx);
                assert!(d.dbeaver_unread(), "no workspace: the import is the way in");
                assert!(d.options().shell_history == false);
            })
        });
        let state = load_state(&dir);
        assert!(state.no_shell_history && !state.no_project_folders && state.dbeaver_unread);
        assert!(state.brought.contains(&Uuid::from_u128(7).to_string()));
        // Read the next time: the doors go away.
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.apply(ScanEvent::PlaceDone { place: "dbeaver", found: 3, note: None }, cx);
                assert!(!d.dbeaver_unread());
            })
        });
    }

    /// An older version noted "brought" by a key two connections behind
    /// different jumps share now: it is the one with scripts that had them,
    /// and the other's still come.
    #[gpui_kit::test]
    fn an_older_note_of_brought_is_one_connections(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let twin = |jump: &str| {
            let mut p = through(Some(jump), "", "dbeaver").profile;
            p.origin = Some(found::Origin { key: found::key(&p), sources: vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false }], imported_at: SystemTime::now(), last_sign_in: None, scripts: 1, history: 0 });
            p
        };
        let (a, b) = (twin("jump-a.example.net"), twin("jump-b.example.net"));
        std::fs::write(dir.join(STATE_FILE), format!("scanned_once\nbrought {}\n", found::older_keys(&a)[1])).expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        for p in [&a, &b] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        }
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        // A's folder holds a script; B has none.
        std::fs::create_dir_all(dir.join(a.id.to_string())).expect("A's folder");
        std::fs::write(dir.join(a.id.to_string()).join("a.sql"), "select 1").expect("A's script");
        cx.update(|cx| {
            cx.set_global(Asked(dir.clone(), Default::default()));
            crate::doors::set_scripts_folder(folder_of, cx);
        });
        scan(cx, &discovery, Vec::new());
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(cx.global::<Asked>().1.get(), 2, "each folder asked for once");
            discovery.update(cx, |d, cx| {
                // B is asked first: the note is still A's.
                assert!(d.claim_bringing(b.id, cx), "B's come");
                assert!(!d.claim_bringing(a.id, cx), "A's are not copied twice");
                assert!(!d.claim_bringing(b.id, cx), "nor B's");
                // Cut short (a quit, a failed copy): not noted, brought again.
                d.brought_done(b.id, false, cx);
                assert!(d.claim_bringing(b.id, cx), "B's come after all");
                d.brought_done(b.id, true, cx);
                assert!(!d.claim_bringing(b.id, cx), "once they are there, no more");
            })
        });
    }

    /// An older version noted "brought" before anything was there: with no
    /// scripts in any folder, the note says nothing and both are brought.
    #[gpui_kit::test]
    fn an_older_note_without_scripts_brings_them(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let mut p = through(Some("jump-a.example.net"), "", "dbeaver").profile;
        p.origin = Some(found::Origin { key: found::key(&p), sources: vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false }], imported_at: SystemTime::now(), last_sign_in: None, scripts: 1, history: 0 });
        std::fs::write(dir.join(STATE_FILE), format!("scanned_once\nbrought {}\n", found::older_keys(&p)[1])).expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| {
            cx.set_global(Asked(dir.clone(), Default::default()));
            crate::doors::set_scripts_folder(folder_of, cx);
        });
        scan(cx, &discovery, Vec::new());
        cx.run_until_parked();
        cx.update(|cx| discovery.update(cx, |d, cx| assert!(d.claim_bringing(p.id, cx))));
    }

    /// What a stopped scan, or one cut short by quitting, added and never
    /// decided about is decided at the end of the next whole one.
    #[gpui_kit::test]
    fn a_cut_short_scan_leaves_no_double(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let line = || through(None, "", "pgpass");
        let tunnel = || through(Some("jump-a.example.net"), "", "dbeaver");
        for quit in [false, true] {
            let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    d.begin_simulated(cx);
                    d.apply(ScanEvent::Found(line()), cx);
                    if quit {
                        d.flush(cx);
                    } else {
                        d.stop(cx);
                    }
                })
            });
            // Read again, as at the next launch.
            let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
            scan(cx, &discovery, vec![line(), tunnel()]);
            cx.update(|cx| {
                let all = store.read(cx).profiles();
                assert_eq!(all.len(), 1, "quit: {quit}");
                assert!(all[0].ssh.is_some(), "the tunnelled one");
            });
            cx.update(|cx| {
                let id = store.read(cx).profiles()[0].id;
                store.update(cx, |s, cx| s.take_back(id, cx));
            });
        }
    }

    /// At exactly the same way a missing password is filled from any place,
    /// in one scan or a later one, never over what the person did.
    #[gpui_kit::test]
    fn a_missing_password_is_filled_from_a_later_place(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let from = |database: &str, place: &'static str, password: &str| {
            let mut c = candidate("db.example.com");
            c.profile.database = database.into();
            c.profile.password = password.into();
            c.profile.password_source = if password.is_empty() { jnana_db::PasswordSource::AskEachTime } else { jnana_db::PasswordSource::Keychain };
            c.sources = vec![SourceRef { place, label: place.into(), detail: None, has_password: !password.is_empty() }];
            c.key = found::key(&c.profile);
            c
        };
        let of = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| {
                let p = store.read(cx).profiles().iter().find(|p| p.database == database).cloned().expect("found");
                (p.password, p.password_source == jnana_db::PasswordSource::Keychain)
            })
        };
        scan(cx, &discovery, vec![from("same-scan", "pg", ""), from("same-scan", "dbeaver", "secret")]);
        assert_eq!(of(cx, "same-scan"), ("secret".to_string(), true));
        scan(cx, &discovery, vec![from("later", "pg", "")]);
        scan(cx, &discovery, vec![from("later", "dbeaver", "secret")]);
        assert_eq!(of(cx, "later"), ("secret".to_string(), true));
        // Had in hand (a password box, the form): what is there is theirs.
        scan(cx, &discovery, vec![from("theirs", "pg", "")]);
        cx.update(|cx| {
            let id = store.read(cx).profiles().iter().find(|p| p.database == "theirs").map(|p| p.id).expect("found");
            store.update(cx, |s, cx| s.take_up(id, cx));
        });
        scan(cx, &discovery, vec![from("theirs", "dbeaver", "secret")]);
        assert_eq!(of(cx, "theirs"), (String::new(), false));
        // Used since it was found: it stays as the person uses it.
        scan(cx, &discovery, vec![from("used", "pg", "")]);
        cx.update(|cx| {
            let id = store.read(cx).profiles().iter().find(|p| p.database == "used").map(|p| p.id).expect("found");
            store.update(cx, |s, cx| s.touch(id, cx));
        });
        scan(cx, &discovery, vec![from("used", "dbeaver", "secret")]);
        assert_eq!(of(cx, "used"), (String::new(), false));
    }

    /// While Import from DBeaver brings for a connection a scan does not; a
    /// bringing that ran is noted, failed or not; one cut short keeps what it
    /// had copied, over a restart.
    #[gpui_kit::test]
    fn a_bringing_is_noted_once_it_ran(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let p = candidate("db.example.com").profile;
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let log = cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.under_way(id);
                assert!(!d.claim_bringing(id, cx), "the import has it");
                d.copy_log()
            })
        });
        // The copier notes each as it lands, nothing else running; once
        // Jnana is quitting none is started.
        for name in ["reports/a.sql", "reports/b.sql"] {
            assert_eq!(log.copy(id, name, || Ok::<_, ()>(())), Some(Ok(())));
        }
        log.stop();
        assert_eq!(log.copy(id, "reports/c.sql", || Ok::<_, ()>(())), None);
        // The next launch has them.
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let other = Uuid::new_v4();
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                assert_eq!(d.copied(id).len(), 2, "not to be copied again");
                d.under_way(id);
                d.under_way(other);
                d.brought_done(id, true, cx);
                assert!(!d.claim_bringing(id, cx), "noted, not brought at every scan");
                assert!(d.copied(id).is_empty());
            })
        });
        // With another still under way it waits to be written with what
        // comes; the last one's end writes at once.
        cx.run_until_parked();
        assert!(!load_state(&dir).brought.contains(&id.to_string()));
        cx.update(|cx| discovery.update(cx, |d, cx| d.brought_done(other, true, cx)));
        cx.run_until_parked();
        let state = load_state(&dir);
        assert!(state.copied.is_empty());
        assert!([id, other].iter().all(|id| state.brought.contains(&id.to_string())));
        // The copiers' record is gone with it: nothing comes back from it.
        let again = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| assert!(again.read(cx).copied(id).is_empty()));
    }

    /// Scripts that didn't come in are said until an import brings them,
    /// over restarts and later scans; an Import from DBeaver window holds
    /// what is brought by itself.
    #[gpui_kit::test]
    fn missing_scripts_are_said_until_an_import(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let p = candidate("db.example.com").profile;
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let names = ["a.sql".to_string(), "b.sql".to_string()];
        let missing = names.iter().map(|n| (n.clone(), dir.join(n))).collect();
        cx.update(|cx| discovery.update(cx, |d, cx| d.bringing_missed(id, missing, cx)));
        cx.executor().advance_clock(BATCH);
        cx.run_until_parked();
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let note = |d: &Discovery| d.progress().places.iter().find(|p| p.id == "dbeaver").and_then(|p| p.note.clone());
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.begin_simulated(cx);
                d.apply(ScanEvent::PlaceDone { place: "dbeaver", found: 4, note: None }, cx);
                assert_eq!(d.scripts_missing(), 2);
                // An import clears what it really brought, nothing else.
                d.note_dbeaver_workspace(dir.clone(), 4, cx);
                d.scripts_in(id, &names[..1], cx);
                assert_eq!(d.missing_scripts(), vec![(id, names[1].clone(), dir.join(&names[1]))]);
                assert_eq!(note(d).as_deref(), Some("1 script missing: Import from DBeaver… brings it"));
                d.hold_bringing();
                assert!(!d.claim_bringing(id, cx), "the window has the say");
                d.release_bringing();
                assert!(d.claim_bringing(id, cx));
                d.scripts_in(id, &names[1..], cx);
                assert_eq!((d.scripts_missing(), note(d)), (0, None));
            })
        });
    }

    /// The test's scripts folders, and how often one was asked for.
    struct Asked(std::path::PathBuf, std::cell::Cell<usize>);

    impl Global for Asked {}

    fn folder_of(id: Uuid, cx: &App) -> Option<std::path::PathBuf> {
        let asked = cx.global::<Asked>();
        asked.1.set(asked.1.get() + 1);
        Some(asked.0.join(id.to_string()))
    }

    /// A found connection whose host the user corrected, then deleted: the
    /// original stays deleted too.
    #[gpui_kit::test]
    fn a_corrected_connection_deleted_stays_deleted_as_found(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        scan(cx, &discovery, vec![through(None, "", "pgpass")]);
        cx.update(|cx| {
            let mut p = store.read(cx).profiles()[0].clone();
            p.host = "10.0.0.9".into();
            store.update(cx, |s, cx| s.save(p, cx));
        });
        cx.update(|cx| {
            let id = store.read(cx).profiles()[0].id;
            store.update(cx, |s, cx| s.delete(id, cx));
        });
        scan(cx, &discovery, vec![through(None, "", "pgpass")]);
        cx.update(|cx| assert!(store.read(cx).profiles().is_empty(), "the original stays deleted"));
    }

    /// Deleting one of two connections behind different jumps leaves the other
    /// to be found: its form names another jump.
    #[gpui_kit::test]
    fn the_other_jumps_server_is_still_offered(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let a = || through(Some("jump-a.example.net"), "", "dbeaver");
        scan(cx, &discovery, vec![a()]);
        let id = cx.update(|cx| store.read(cx).profiles()[0].id);
        cx.update(|cx| discovery.update(cx, |d, cx| d.forget(id, cx)));
        scan(cx, &discovery, vec![a(), through(Some("jump-b.example.net"), "", "dbeaver")]);
        cx.update(|cx| {
            let jumps: Vec<String> = store.read(cx).profiles().iter().filter_map(|p| Some(p.ssh.as_ref()?.jumps.first()?.host.clone())).collect();
            assert_eq!(jumps, ["jump-b.example.net"]);
        });
    }

    /// The user's report (10 Dec, POD2_ORACLE1): a found connection whose
    /// last sign-in said "no password" kept saying "Needs a password"
    /// after the user typed one (prompt or Edit), and after it connected.
    /// A password there now offers Connect; a connect that signed in is
    /// kept as signed in.
    #[gpui_kit::test]
    fn a_saved_password_clears_needs_a_password_and_a_connect_says_signed_in(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let mut p = candidate("10.0.0.9").profile;
        p.origin = Some(found::Origin {
            key: found::key(&p),
            sources: Vec::new(),
            imported_at: SystemTime::now(),
            last_sign_in: Some((found::SignInKind::NoPassword, SystemTime::now())),
            scripts: 0,
            history: 0,
        });
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        let discovery = cx.update(|cx| install(cx, None));
        cx.update(|cx| assert_eq!(discovery.read(cx).sign_in(id), SignIn::NoPassword, "as it was kept"));

        // The prompt (or Edit) saves a password.
        let mut typed = p.clone();
        typed.password = "pw".into();
        cx.update(|cx| store.update(cx, |s, cx| s.save(typed, cx)));
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(discovery.read(cx).sign_in(id), SignIn::Untried, "a password is there: Connect, not Enter password"));

        // A connect signs in: kept as signed in, on the profile too.
        cx.update(|cx| discovery.update(cx, |d, cx| d.note_connected(id, "Oracle 19c".into(), cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(matches!(discovery.read(cx).sign_in(id), SignIn::Ok { .. }));
            let kept = store.read(cx).profile(id).and_then(|p| p.origin.as_ref()).and_then(|o| o.last_sign_in).map(|(k, _)| k);
            assert_eq!(kept, Some(found::SignInKind::Ok));
        });
    }
}
