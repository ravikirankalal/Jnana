//! Running the readers and merging what they give by key.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::StreamExt;
use tokio::sync::mpsc;

use super::readers::{self, Hit, Kind, Read, Reader};
use super::{Candidate, Origin, ScanEvent, ScanOptions, key_in, older_keys_in, without_way};
use crate::{Engine, Environment};

/// Places read at the same time.
const AT_ONCE: usize = 4;
/// The longest one place may take; a slower one is left behind with what it
/// gave and a note.
const PLACE_LIMIT: Duration = Duration::from_secs(10);
/// The most connections one place may give (a generated file can't flood the
/// list); what is over is said.
const MAX_HITS: usize = 2000;

/// Runs every place, a few at a time, on tokio; events as they happen.
/// Dropping the receiver stops it.
pub fn scan(opts: ScanOptions) -> mpsc::Receiver<ScanEvent> {
    let (tx, rx) = mpsc::channel(256);
    crate::spawn(run(opts, tx));
    rx
}

async fn run(opts: ScanOptions, tx: mpsc::Sender<ScanEvent>) {
    let opts = Arc::new(opts);
    let mut order: Vec<&'static Reader> = readers::PLACES.iter().filter(|r| (r.exists)(&opts)).collect();
    order.sort_by_key(|r| readers::RUN_ORDER.iter().position(|id| *id == r.id).unwrap_or(usize::MAX));
    // Boxed up front: a lazily mapped iterator inside the spawned future
    // trips the compiler's Send check on its closure.
    type Job = std::pin::Pin<Box<dyn std::future::Future<Output = Option<(&'static Reader, Read, bool)>> + Send>>;
    let mut jobs: Vec<Job> = Vec::new();
    for r in order {
        let tx = tx.clone();
        let opts = opts.clone();
        jobs.push(Box::pin(async move {
            tx.send(ScanEvent::PlaceStarted(r.id)).await.ok()?;
            let mut timed_out = false;
            let read = read_place(r, opts, &mut timed_out).await;
            Some((r, read, timed_out))
        }));
    }
    let mut done = futures::stream::iter(jobs).buffer_unordered(AT_ONCE);
    let mut merge = Merge::new(opts.forgotten.clone(), Some(opts.home.clone()));
    // Ports only confirm what was found elsewhere, or add what nothing
    // else knew: merged after every other place.
    let mut weak: Vec<Hit> = Vec::new();
    while let Some(next) = done.next().await {
        // The receiver is gone: stop.
        let Some((r, mut read, timed_out)) = next else { return };
        if timed_out && tx.send(ScanEvent::PlaceTimedOut { place: r.id }).await.is_err() {
            return;
        }
        if read.hits.len() > MAX_HITS {
            let cut = format!("{MAX_HITS} of {}", read.hits.len());
            read.note = Some(read.note.map_or_else(|| cut.clone(), |note| format!("{note} · {cut}")));
            read.hits.truncate(MAX_HITS);
        }
        let mut keys = HashSet::new();
        if matches!(r.kind, Kind::Ports) {
            weak.append(&mut read.hits);
        } else {
            for h in read.hits {
                if let Some(c) = merge.add(h, false) {
                    keys.insert(c.key.clone());
                    if tx.send(ScanEvent::Found(c)).await.is_err() {
                        return;
                    }
                }
            }
        }
        let found = read.found.unwrap_or(keys.len());
        if tx.send(ScanEvent::PlaceDone { place: r.id, found, note: read.note }).await.is_err() {
            return;
        }
    }
    drop(done);
    for h in weak {
        if let Some(c) = merge.add(h, true)
            && tx.send(ScanEvent::Found(c)).await.is_err()
        {
            return;
        }
    }
    let _ = tx.send(ScanEvent::Finished).await;
}

/// One place, bounded in time; a panic or a timeout becomes its note.
async fn read_place(r: &'static Reader, opts: Arc<ScanOptions>, timed_out: &mut bool) -> Read {
    if r.id == "shell_history" && !opts.shell_history {
        return Read::note("Switched off");
    }
    if r.id == "projects" && opts.project_dirs.is_empty() {
        return Read::note("Switched off");
    }
    match r.kind {
        Kind::Blocking(f) => {
            let limit = opts.place_limit.unwrap_or(PLACE_LIMIT);
            let kept = readers::util::Kept::default();
            let into = kept.clone();
            let task = tokio::task::spawn_blocking(move || readers::util::keeping_in(into, || f(&opts)));
            match tokio::time::timeout(limit, task).await {
                Ok(Ok(read)) => read,
                Ok(Err(e)) => {
                    log::warn!(target: "jnana::db", "reading {} failed: {e}", r.id);
                    Read::note("Couldn't be read")
                }
                Err(_) => {
                    *timed_out = true;
                    let hits = std::mem::take(&mut *kept.lock());
                    Read { hits, found: None, note: Some(format!("stopped after {} s", limit.as_secs())) }
                }
            }
        }
        Kind::Ports => ports(opts.home.clone()).await,
    }
}

/// Probes the localhost ports (each probe has its own short limit) where
/// what listens is of this computer: a greeting read through a forward would
/// come from another.
async fn ports(home: std::path::PathBuf) -> Read {
    let listening = tokio::task::spawn_blocking(move || super::listening_now(&home, readers::PORTS)).await.unwrap_or_default();
    let here = readers::PORTS.iter().copied().filter(|&p| super::by_itself::local_listener(listening.of(p)));
    let probes = futures::future::join_all(here.map(|p| async move {
        let _turn = super::reach::CONTACTS.acquire().await;
        crate::discover::probe_port("127.0.0.1", p).await
    }));
    let open: Vec<crate::discover::Found> = probes.await.into_iter().flatten().collect();
    let n = open.len();
    let hits = open
        .iter()
        .map(|f| {
            let detail = f.version.as_ref().map(|v| format!("{} {v}", f.product)).unwrap_or_else(|| f.product.clone());
            readers::util::hit("ports", format!("Port {}", f.port), Some(detail), f.to_profile())
        })
        .collect();
    Read { hits, found: Some(n), note: Some(if n == 0 { "None open".into() } else { format!("{n} open") }) }
}

/// The candidates of one run, by key.
pub(crate) struct Merge {
    by_key: HashMap<String, Candidate>,
    forgotten: HashSet<String>,
    /// Where the scan reads: its SSH config says what a tunnel's host is.
    home: Option<std::path::PathBuf>,
}

impl Merge {
    pub(crate) fn new(forgotten: HashSet<String>, home: Option<std::path::PathBuf>) -> Self {
        let forgotten = forgotten.iter().map(|k| without_way(k).to_string()).collect();
        Self { by_key: HashMap::new(), forgotten, home }
    }

    /// Adds `h`; the candidate as it now stands, or `None` when its key was
    /// forgotten. A `weak` hit (an open port) joins any candidate on the same
    /// engine, local host and port rather than standing for a database of
    /// its own.
    pub(crate) fn add(&mut self, h: Hit, weak: bool) -> Option<Candidate> {
        let mut p = h.profile;
        if p.environment.is_none() {
            p.environment = Environment::guess(&p.host);
        }
        if p.name.trim().is_empty() {
            p.name = p.suggested_name();
        }
        let mut k = key_in(&p, self.home.as_deref());
        // Deletions go without the way, and may be from before the tunnel's
        // port was part of it.
        let before = older_keys_in(&p, self.home.as_deref());
        if weak && let Some(existing) = self.by_key.values().find(|c| same_server(c, p.engine, p.port)) {
            k = existing.key.clone();
        }
        if self.forgotten.contains(without_way(&k)) || before.iter().any(|k| self.forgotten.contains(k)) {
            return None;
        }
        let c = self.by_key.entry(k.clone()).or_insert_with(|| Candidate {
            key: k.clone(),
            profile: p.clone(),
            sources: Vec::new(),
            needs_you: Vec::new(),
            scripts: 0,
            history: 0,
        });
        // A later place fills what the first one lacked; it never overwrites.
        if c.profile.password.is_empty() && !p.password.is_empty() {
            c.profile.password = p.password.clone();
        }
        if c.profile.ssh.is_none() && p.ssh.is_some() {
            c.profile.ssh = p.ssh.clone();
        }
        // Any place that calls it production marks it so.
        if c.profile.environment.is_none() || p.environment == Some(Environment::Production) {
            c.profile.environment = p.environment;
        }
        // An open port's greeting knows the server a settings file doesn't.
        if c.profile.server_flavor.is_none() {
            c.profile.server_flavor = p.server_flavor;
        }
        if !c.sources.contains(&h.source) {
            c.sources.push(h.source);
        }
        for n in h.needs_you {
            if !c.needs_you.contains(&n) {
                c.needs_you.push(n);
            }
        }
        // A socket's path is never dialled: the row says so.
        if c.profile.ssh.is_none() && crate::connect::is_socket_path(&c.profile.host) {
            let words = crate::connect::socket_words(c.profile.port);
            if !c.needs_you.contains(&words) {
                c.needs_you.push(words);
            }
        }
        // A password from anywhere answers "Enter the password"-style needs.
        if !c.profile.password.is_empty() {
            c.needs_you.retain(|n| !n.to_ascii_lowercase().contains("password"));
        }
        c.scripts += h.scripts;
        c.history += h.history;
        // No password from any place: Jnana asks on connect (QA #3).
        c.profile.password_source =
            if c.profile.password.is_empty() { crate::PasswordSource::AskEachTime } else { crate::PasswordSource::Keychain };
        c.profile.origin = Some(Origin {
            key: c.key.clone(),
            sources: c.sources.clone(),
            imported_at: SystemTime::now(),
            last_sign_in: None,
            scripts: c.scripts,
            history: c.history,
        });
        Some(c.clone())
    }
}

/// Whether `c` is a database on this computer's `engine` server at `port`.
fn same_server(c: &Candidate, engine: Engine, port: u16) -> bool {
    c.profile.engine == engine
        && c.profile.port == port
        && c.profile.ssh.is_none()
        && !matches!(c.profile.engine_settings.oracle.connect_by, crate::OracleConnectBy::Tns(_))
        && c.key.contains("@localhost:")
}
