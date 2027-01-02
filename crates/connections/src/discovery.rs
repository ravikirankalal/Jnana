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
//! This module holds the entity and a run of the scan (start, turns, stop,
//! end), the places and what the user deletes. Its children, each a part of
//! [`Discovery`]:
//! - `take_in`: joining what was found into the saved connections;
//! - `sign_in`: sign-in tries and their results;
//! - `reach`: whether each server answers;
//! - `scripts`: which of DBeaver's scripts came along;
//! - `state`: the state file, written whole.
//!
//! Not here: the page that shows what was found (`crate::start_view`).

mod reach;
mod scripts;
mod sign_in;
mod state;
mod take_in;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use futures::{FutureExt as _, Stream, StreamExt as _};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use jnana_db::found::{self, Candidate, PlaceGroup, ScanEvent, ScanOptions};
use jnana_db::store::ConnectionsTrouble;
use uuid::Uuid;

use crate::copy_log::CopyLog;
use crate::profiles::{ProfileEvent, ProfileStore, SaveOrder};
use crate::sign_in_queue::SignInQueue;
use state::load_state;

pub use jnana_db::found::SignIn;
pub use jnana_db::found::reach::Reach;

pub use jnana_db::found::{ends_here, is_local};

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
    /// decided about yet, each with its fingerprint as added. Kept: a scan
    /// stopped, or cut short by quitting, is decided by the next one.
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
    /// The sign-in tries, waiting and in flight.
    tries: SignInQueue,
    /// The tries by itself already made, kept over restarts: the account,
    /// the connection tried and its mark then.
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
            tries: SignInQueue::default(),
            batch: None,
            brought_unsaved: false,
            notes: None,
            writes: Default::default(),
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
            // A try that never started is not given up: the next run has it.
            for p in this.tries.take_waiting() {
                this.release_sign_in(&p);
            }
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

    /// The person has had connection `id` in hand (`ProfileStore::take_up`):
    /// kept, it stays theirs after a restart too.
    pub(crate) fn taken_up(&mut self, id: Uuid) {
        if self.hands.insert(id) {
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
        self.tries.unqueue(id);
        self.tries.stop(id);
        self.later.retain(|q| *q != id);
        self.asked.remove(&id);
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

    /// Tests: starts a run without the scanner, so [`Self::apply`] can play
    /// its events.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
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
}

/// Whether discovery may touch this computer or a server: never under a
/// headless test, whatever its store or environment. The scan, the check and
/// the sign-in each ask here before they start; a test plays their results by
/// hand ([`Discovery::apply`], [`Discovery::note_reach`],
/// [`Discovery::signed_in`]).
pub(crate) fn may_contact(cx: &App) -> bool {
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

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::found::SourceRef;
    use jnana_db::{ConnectionProfile, Engine};

    use super::*;

    /// A found `.pgpass` line's connection to `shop` on `host`.
    pub(super) fn candidate(host: &str) -> Candidate {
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

    /// A private address through `gate`: `None`, no SSH; `Some("")`, no jump.
    pub(super) fn through(jump: Option<&str>, password: &str, place: &'static str) -> Candidate {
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
    pub(super) fn scan(cx: &mut TestAppContext, discovery: &Entity<Discovery>, all: Vec<Candidate>) {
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
}
