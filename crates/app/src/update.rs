//! Updating Jnana in place (phase 26, docs/PHASE26.md): the one owner of the
//! update state: whether this copy can update, when it checks, the
//! background check, download and verification, the automatic-check switch
//! and the last successful check, and the verified update waiting for a
//! restart. It never restarts and never installs by itself.
//!
//! No agent or automation tool reaches any of it: no GPUI action exists for
//! checking or installing (so the automation driver's `dispatch_action`
//! can't name one), and while that driver is on, updating is off altogether.
//!
//! - `words.rs`: what each state says.
//!
//! Not here: checking, verifying and swapping bundles (`crates/update`), the
//! status bar item, popover and restart confirmation
//! (`workspace/update_ui.rs`) or the Preferences group
//! (`preferences/updates.rs`).

mod words;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use jnana_update::{Blocked, CheckError, PUBLIC_KEY, Release, StageError, Staged, System, Version, check, stage};

pub(crate) use words::when;
pub use words::{Control, INSTALL_COMMAND, INSTALL_SAYS, LATER, Row, UnderWay, release_page};

/// A check is due this long after the last attempt.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the schedule looks whether a check is due.
const TICK: Duration = Duration::from_secs(60 * 60);
/// How often a download's progress is read.
const PROGRESS_TICK: Duration = Duration::from_millis(250);

/// Everything the updater is given: the system tools, the key releases must
/// be signed with, where this copy runs from and where it may work.
pub struct Setup {
    pub system: Arc<dyn System>,
    pub key: Option<[u8; 32]>,
    pub exe: PathBuf,
    /// Jnana's settings folder.
    pub folder: Option<PathBuf>,
    pub current: Version,
    /// The release architecture for this machine; `None` when none is
    /// published for it.
    pub arch: Option<&'static str>,
    pub macos: bool,
    pub automation: bool,
}

impl Setup {
    /// This process, as it really is.
    fn this_process() -> Self {
        #[cfg(all(debug_assertions, unix))]
        let automation = std::env::var_os(crate::automation::ENV).is_some_and(|v| v == "1");
        #[cfg(not(all(debug_assertions, unix)))]
        let automation = false;
        Self {
            system: Arc::new(jnana_update::MacSystem),
            key: PUBLIC_KEY,
            exe: std::env::current_exe().unwrap_or_default(),
            folder: jnana_db::Store::default_dir().ok(),
            current: Version::parse(env!("CARGO_PKG_VERSION")).expect("the package version is semver"),
            arch: cfg!(target_arch = "aarch64").then_some("arm64"),
            macos: cfg!(target_os = "macos"),
            automation,
        }
    }
}

/// Why this copy doesn't update itself: it then makes no request at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NotMac,
    OtherArch,
    Automation,
    NoKey,
    NotBundled,
    Translocated,
    NotWritable(PathBuf),
    NoFolder,
}

/// What is going on right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    Downloading(Version),
    /// The download is here and is being checked.
    Verifying(Version),
    Installing,
}

/// The download under way: what has arrived of what the release lists.
#[derive(Clone, Debug)]
struct Download {
    page: String,
    size: Option<u64>,
    bytes: u64,
}

/// The last thing that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The release list could not be had; why, in words.
    Check(String),
    /// The download or its verification; the title and the reason.
    Stage { version: Version, why: String, verification: bool },
    Install(String),
}

/// A downloaded and verified update, waiting for a restart.
#[derive(Clone, Debug)]
pub struct Ready {
    pub staged: Staged,
    /// The release's page (What's new).
    pub page: String,
}

/// The user asked to restart and install (from Preferences): the workspace
/// takes it from there.
pub struct RestartRequested;

pub struct Updater {
    setup: Setup,
    unavailable: Option<Unavailable>,
    automatic: bool,
    last_checked: Option<DateTime<Utc>>,
    /// The newest release the last successful check found above this one.
    found: Option<Version>,
    /// A check succeeded in this run (so "up to date" is current).
    checked_now: bool,
    phase: Phase,
    /// When the latest install began.
    install_began: Option<Instant>,
    failure: Option<Failure>,
    ready: Option<Ready>,
    /// Put in place in this run, while this older copy is still running.
    installed: Option<Version>,
    save_error: Option<String>,
    attempted: Option<(Instant, DateTime<Utc>)>,
    schedule: Option<Task<()>>,
    work: Option<Task<()>>,
    download: Option<Download>,
    watcher: Option<Task<()>>,
}

impl EventEmitter<RestartRequested> for Updater {}

struct GlobalUpdater(Entity<Updater>);
impl Global for GlobalUpdater {}

/// Creates the updater. Nothing is requested until [`start`].
pub(crate) fn init(cx: &mut App) {
    let updater = cx.new(|_| Updater::new(Setup::this_process()));
    cx.set_global(GlobalUpdater(updater));
}

/// The one updater.
pub fn updater(cx: &App) -> Entity<Updater> {
    cx.global::<GlobalUpdater>().0.clone()
}

/// Begins checking at launch and daily (`main.rs`, once the window is open).
pub fn start(cx: &mut App) {
    updater(cx).update(cx, |u, cx| u.start(cx));
}

/// For the headless tests: the updater as `setup` describes it, not started.
/// Never in a built app, so a release can't be given another key or system.
#[cfg(feature = "test-support")]
pub fn configure_for_test(setup: Setup, cx: &mut App) {
    updater(cx).update(cx, |u, cx| {
        *u = Updater::new(setup);
        cx.notify();
    });
}

fn unavailable(setup: &Setup) -> Option<Unavailable> {
    if setup.automation {
        return Some(Unavailable::Automation);
    }
    if !setup.macos {
        return Some(Unavailable::NotMac);
    }
    let blocked = match jnana_update::locate(&setup.exe) {
        Err(Blocked::NotBundled) => Some(Unavailable::NotBundled),
        Err(Blocked::Translocated) => Some(Unavailable::Translocated),
        Err(Blocked::NotWritable(folder)) => Some(Unavailable::NotWritable(folder)),
        Ok(_) => None,
    };
    blocked
        .or_else(|| setup.arch.is_none().then_some(Unavailable::OtherArch))
        .or_else(|| setup.key.is_none().then_some(Unavailable::NoKey))
        .or_else(|| setup.folder.is_none().then_some(Unavailable::NoFolder))
}

impl Updater {
    fn new(setup: Setup) -> Self {
        let unavailable = unavailable(&setup);
        let mut this = Self {
            unavailable,
            setup,
            automatic: true,
            last_checked: None,
            found: None,
            checked_now: false,
            phase: Phase::Idle,
            install_began: None,
            failure: None,
            ready: None,
            installed: None,
            save_error: None,
            attempted: None,
            schedule: None,
            work: None,
            download: None,
            watcher: None,
        };
        if this.unavailable.is_none() {
            this.load();
        }
        this
    }

    pub fn unavailable(&self) -> Option<&Unavailable> {
        self.unavailable.as_ref()
    }

    pub fn automatic(&self) -> bool {
        self.automatic
    }

    /// Why the switch or the last check's time couldn't be saved.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn current(&self) -> &Version {
        &self.setup.current
    }

    /// The verified update, if one waits for a restart.
    pub fn ready(&self) -> Option<&Ready> {
        self.ready.as_ref()
    }

    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    fn state_file(&self) -> Option<PathBuf> {
        Some(self.updates()?.join("state.json"))
    }

    fn updates(&self) -> Option<PathBuf> {
        Some(self.setup.folder.as_ref()?.join("updates"))
    }

    fn load(&mut self) {
        let Some(file) = self.state_file() else { return };
        let Ok(text) = std::fs::read_to_string(file) else { return };
        let Ok(saved) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        self.automatic = saved["automatic"].as_bool().unwrap_or(true);
        self.last_checked = saved["last_checked"].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Utc));
        self.found = saved["found"].as_str().and_then(|s| Version::parse(s).ok()).filter(|v| *v > self.setup.current);
    }

    fn save(&mut self) {
        let Some(file) = self.state_file() else { return };
        let saved = serde_json::json!({
            "automatic": self.automatic,
            "last_checked": self.last_checked.map(|t| t.to_rfc3339()),
            "found": self.found.as_ref().map(Version::to_string),
        });
        let written = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, saved.to_string()));
        self.save_error = written.err().map(|e| format!("Couldn’t save this: {e}"));
        if let Some(why) = &self.save_error {
            log::warn!("update: {why}");
        }
    }

    /// The automatic-check switch.
    pub fn set_automatic(&mut self, on: bool, cx: &mut Context<Self>) {
        self.automatic = on;
        self.save();
        if on && self.schedule.is_some() {
            self.check_if_due(cx);
        }
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.unavailable.is_some() || self.schedule.is_some() {
            return;
        }
        // Downloads an earlier run left: each is verified as it is fetched,
        // so none is used again.
        if let Some(updates) = self.updates() {
            remove_old_downloads(&updates);
        }
        self.schedule = Some(cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.check_if_due(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(TICK).await;
            }
        }));
    }

    fn check_if_due(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        // The executor's clock and the wall clock: the first stops while the
        // Mac sleeps, the second can be set back.
        let due = self
            .attempted
            .is_none_or(|(at, wall)| now.saturating_duration_since(at) >= DAY || (Utc::now() - wall).to_std().is_ok_and(|d| d >= DAY));
        if self.automatic && due {
            self.check_now(cx);
        }
    }

    /// Checks, then downloads and verifies what is newer. Nothing happens
    /// while one is under way or where updating is unavailable.
    pub fn check_now(&mut self, cx: &mut Context<Self>) {
        if self.unavailable.is_some() || self.installed.is_some() || self.phase != Phase::Idle {
            return;
        }
        let (Some(updates), Some(arch), Some(key)) = (self.updates(), self.setup.arch, self.setup.key) else { return };
        self.attempted = Some((cx.background_executor().now(), Utc::now()));
        self.phase = Phase::Checking;
        self.failure = None;
        cx.notify();
        let (system, current) = (self.setup.system.clone(), self.setup.current.clone());
        self.work = Some(cx.spawn(async move |this, cx| {
            let (s, c, dir) = (system.clone(), current.clone(), updates.clone());
            let checked = cx.background_spawn(async move { check(s.as_ref(), &c, arch, &dir) }).await;
            let Ok(Some(release)) = this.update(cx, |this, cx| this.checked(checked, cx)) else { return };
            let (version, page) = (release.version.clone(), release.page.clone());
            let checking = Arc::new(AtomicBool::new(false));
            let flag = checking.clone();
            if this.update(cx, |this, cx| this.watch(checking, cx)).is_err() {
                return;
            }
            let staged = cx
                .background_spawn(async move { stage(system.as_ref(), &key, &release, arch, &updates, &|| flag.store(true, Ordering::SeqCst)) })
                .await;
            _ = this.update(cx, |this, cx| this.staged(version, page, staged, cx));
        }));
    }

    /// Takes a check's answer; the release to download, if there is one.
    fn checked(&mut self, result: Result<Option<Release>, CheckError>, cx: &mut Context<Self>) -> Option<Release> {
        cx.notify();
        // An install began while the check was out: it has the floor.
        if self.phase != Phase::Checking {
            return None;
        }
        let release = match result {
            Err(e) => {
                self.failure = Some(Failure::Check(words::check_failed(&e)));
                self.phase = Phase::Idle;
                return None;
            }
            Ok(release) => release,
        };
        self.last_checked = Some(Utc::now());
        self.checked_now = true;
        self.found = release.as_ref().map(|r| r.version.clone());
        self.save();
        // Already downloaded and verified: staging again would delete it.
        let release = release.filter(|r| self.ready.as_ref().is_none_or(|ready| ready.staged.version < r.version));
        self.phase = release.as_ref().map_or(Phase::Idle, |r| Phase::Downloading(r.version.clone()));
        self.download = release.as_ref().map(|r| Download { page: r.page.clone(), size: r.zip_size, bytes: 0 });
        release
    }

    /// Reads the download's progress until it ends. `checking` is set once
    /// the zip is here.
    fn watch(&mut self, checking: Arc<AtomicBool>, cx: &mut Context<Self>) {
        self.watcher = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_TICK).await;
                if this.update(cx, |this, cx| this.read_progress(&checking, cx)).is_err() {
                    return;
                }
            }
        }));
    }

    fn read_progress(&mut self, checking: &AtomicBool, cx: &mut Context<Self>) {
        let Phase::Downloading(version) = self.phase.clone() else { return };
        if checking.load(Ordering::SeqCst) {
            self.phase = Phase::Verifying(version);
            cx.notify();
            return;
        }
        let Some(updates) = self.updates() else { return };
        let bytes = jnana_update::downloaded(&updates, &version);
        if let Some(download) = &mut self.download
            && download.bytes != bytes
        {
            download.bytes = bytes;
            cx.notify();
        }
    }

    /// For the headless tests: a download of `version` held under way, its
    /// progress read as a real one's is. Setting the returned flag says the
    /// zip is here.
    #[cfg(feature = "test-support")]
    pub fn hold_download_for_test(&mut self, version: Version, size: Option<u64>, cx: &mut Context<Self>) -> Arc<AtomicBool> {
        let checking = Arc::new(AtomicBool::new(false));
        self.phase = Phase::Downloading(version.clone());
        self.download = Some(Download { page: release_page("", &version), size, bytes: 0 });
        self.watch(checking.clone(), cx);
        cx.notify();
        checking
    }

    fn staged(&mut self, version: Version, page: String, result: Result<Staged, StageError>, cx: &mut Context<Self>) {
        if self.phase != Phase::Downloading(version.clone()) && self.phase != Phase::Verifying(version.clone()) {
            return;
        }
        self.phase = Phase::Idle;
        self.download = None;
        self.watcher = None;
        match result {
            Ok(staged) => self.ready = Some(Ready { staged, page }),
            Err(e) => {
                let kept = self.updates().is_some_and(|u| u.join(version.to_string()).exists());
                let (why, verification) = words::stage_failed(&e, kept, &self.setup.current);
                self.failure = Some(Failure::Stage { version, why, verification });
            }
        }
        cx.notify();
    }

    /// The bundle this copy runs from, if it can be replaced now.
    pub fn app(&self) -> Result<PathBuf, Blocked> {
        jnana_update::locate(&self.setup.exe)
    }

    pub fn system(&self) -> Arc<dyn System> {
        self.setup.system.clone()
    }

    /// The install began (the workspace runs it).
    pub fn installing(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Installing;
        self.install_began = Some(cx.background_executor().now());
        self.failure = None;
        // A newer download still out is dropped when it lands.
        self.download = None;
        self.watcher = None;
        cx.notify();
    }

    /// When the install under way began; `None` with none.
    pub fn installing_since(&self) -> Option<Instant> {
        self.install_began.filter(|_| self.phase == Phase::Installing)
    }

    /// The new app is in place; this copy runs until it quits.
    pub fn installed_now(&mut self, version: Version, cx: &mut Context<Self>) {
        self.phase = Phase::Idle;
        self.failure = None;
        self.ready = None;
        self.installed = Some(version);
        cx.notify();
    }

    /// The version put in place in this run, if one was.
    pub fn installed(&self) -> Option<&Version> {
        self.installed.as_ref()
    }

    /// The install failed: Jnana stays, and the update stays ready.
    pub fn install_failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.phase = Phase::Idle;
        self.failure = Some(Failure::Install(why));
        cx.notify();
    }
}

/// Removes the per-version download folders (and nothing else).
fn remove_old_downloads(updates: &Path) {
    let Ok(entries) = std::fs::read_dir(updates) else { return };
    for entry in entries.flatten() {
        let versioned = entry.file_name().to_str().is_some_and(|n| Version::parse(n).is_ok());
        if versioned && entry.file_type().is_ok_and(|t| t.is_dir())
            && let Err(e) = std::fs::remove_dir_all(entry.path())
        {
            log::warn!("update: couldn't remove {}: {e}", entry.path().display());
        }
    }
}
