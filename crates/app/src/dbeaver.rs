//! What DBeaver brings besides its connections (phase 11d): its scripts,
//! copied into each connection's Jnana folder keeping DBeaver's own
//! subfolders (phase 11f: no `DBeaver/` folder), and their statements,
//! added to History (kept as imported, shown as "Not run yet"). Used by the scan's
//! auto-import (once per connection) and by Import from DBeaver….
//!
//! What an import added is kept until Jnana quits, so Undo import can take
//! it back: the profiles it made, the files it copied, the statements.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Global, Task};
use jnana_connections::{CopyLog, Discovery, DiscoveryEvent, ProfileStore, StatementLog, TypedTextKept};
use jnana_db::import::dbeaver::{self, Found, Script, Workspace};
use jnana_db::{ConnectionProfile, Engine};
use uuid::Uuid;

/// The name History and the Scripts folder use for DBeaver.
pub const FROM: &str = "DBeaver";

/// What one connection's scripts brought.
#[derive(Debug, Clone, Default)]
pub struct Brought {
    /// Jnana is quitting and the copying ended early: not to be noted as
    /// brought.
    pub cut_short: bool,
    /// Files written into the connection's folder.
    pub files: Vec<PathBuf>,
    /// That folder: Undo removes the folders it emptied, up to here.
    pub root: Option<PathBuf>,
    /// Scripts it had (copied or already there).
    pub scripts: usize,
    /// Statements History gained.
    pub statements: usize,
    /// Scripts that didn't get there, by their path under `Scripts` and
    /// their file; an empty one stands for the statements History didn't
    /// take.
    pub missed: Vec<(String, PathBuf)>,
    /// The ones that are there now, the same way.
    pub there: Vec<String>,
}

/// A script's path in DBeaver's folder, as it is noted.
fn name_of(script: &Script) -> String {
    script.relative.to_string_lossy().replace(['\n', '\r'], " ")
}

/// Notes how the bringing for `id` went ([`Discovery::brought_done`]), and
/// which of its scripts are there and which are missing.
pub(crate) fn note_outcome(id: Uuid, brought: &Brought, cx: &mut App) {
    let Some(discovery) = Discovery::try_global(cx) else { return };
    discovery.update(cx, |d, cx| {
        d.brought_done(id, !brought.cut_short, cx);
        d.scripts_in(id, &brought.there, cx);
        if !brought.missed.is_empty() {
            d.bringing_missed(id, brought.missed.clone(), cx);
        }
    });
}

/// One import, as Undo import takes it back.
#[derive(Debug, Clone, Default)]
pub struct ImportRecord {
    /// Profiles the import made (deleted on Undo).
    pub profiles: Vec<Uuid>,
    /// Connections whose imported statements go (made or already there).
    pub connections: Vec<Uuid>,
    /// The files copied, each with the connection it was brought to.
    pub files: Vec<(Uuid, PathBuf)>,
    /// The connections' folders the files went into.
    pub roots: Vec<PathBuf>,
}

#[derive(Default)]
struct Undo {
    records: Vec<ImportRecord>,
}

impl Global for Undo {}

/// Keeps `record` for Undo import until Jnana quits; returns its index.
pub fn remember(record: ImportRecord, cx: &mut App) -> usize {
    let undo = cx.default_global::<Undo>();
    undo.records.push(record);
    undo.records.len() - 1
}

/// Undo import: removes the profiles, copied files and imported statements
/// of import `ix` (once).
///
/// Phase 15e: the import ends with the automatic merge pass, so an imported
/// profile may already be merged into another. Its merge is undone first
/// (the copy comes back as it was, then goes); when that merge can't be
/// undone (the kept connection changed since), the copy stays merged and
/// the returned lines say so, one per copy ("X stays merged into Y"). A
/// connection with typed text in no file stays too, and is said. One that
/// stays keeps its copied files and its statements: it is left whole.
pub fn undo(ix: usize, cx: &mut App) -> Vec<String> {
    let Some(record) = cx.try_global::<Undo>().and_then(|u| u.records.get(ix).cloned()) else { return Vec::new() };
    cx.default_global::<Undo>().records[ix] = ImportRecord::default();
    let store = ProfileStore::global(cx);
    let stayed = unmerge_imported(&store, &record.profiles, cx);
    let mut lines: Vec<String> = stayed.iter().map(|(_, line)| line.clone()).collect();
    let mut stays: HashSet<Uuid> = stayed.iter().map(|(id, _)| *id).collect();
    for id in &record.profiles {
        if stayed.iter().any(|(gone, _)| gone == id) {
            continue;
        }
        // Removing it would lose what was typed there: it stays, and is said.
        if cx.try_global::<TypedTextKept>().is_some_and(|kept| (kept.0)(*id, cx)) {
            let name = store.read(cx).profile(*id).map(ConnectionProfile::display_name).unwrap_or_else(|| "An imported connection".into());
            lines.push(format!("{name} stays: text typed there is not saved to a file, so Undo import left it."));
            stays.insert(*id);
            continue;
        }
        store.update(cx, |s, cx| s.take_back(*id, cx));
    }
    // A copy that stays merged has its statements in the kept one, so that
    // one's stay with it.
    let resolved = |id: &Uuid| store.read(cx).resolve(*id);
    let kept: HashSet<Uuid> = stays.iter().flat_map(|id| [*id, resolved(id)]).collect();
    let connections: Vec<Uuid> = record.connections.iter().map(resolved).filter(|id| !kept.contains(id)).collect();
    let files: Vec<PathBuf> = record.files.iter().filter(|(id, _)| !stays.contains(id)).map(|(_, file)| file.clone()).collect();
    let roots = record.roots.clone();
    let history = StatementLog::global(cx).read(cx).history();
    let refreshed = connections.clone();
    cx.background_spawn(async move {
        for file in &files {
            let _ = std::fs::remove_file(file);
            // Folders the copy made, once empty, never the connection's own.
            let mut dir = file.parent();
            while let Some(d) = dir {
                if roots.iter().any(|r| r == d) || !roots.iter().any(|r| d.starts_with(r)) || std::fs::remove_dir(d).is_err() {
                    break;
                }
                dir = d.parent();
            }
        }
        if let Some(history) = history {
            for id in connections {
                let _ = history.remove_imported(FROM, id);
            }
        }
    })
    .detach();
    if let Some(scripts) = jnana_scripts::Scripts::try_global(cx) {
        for id in &refreshed {
            scripts.update(cx, |s, cx| s.refresh(*id, cx));
        }
    }
    lines
}

/// Undoes the merges that swallowed imported profiles, newest first, until
/// every imported id is back or its merge can't be undone. Returns the ids
/// that stay merged, each with the line Undo import shows.
fn unmerge_imported(store: &gpui_kit::Entity<ProfileStore>, ids: &[Uuid], cx: &mut App) -> Vec<(Uuid, String)> {
    loop {
        let gone: Vec<(Uuid, Uuid)> = ids
            .iter()
            .map(|id| (*id, store.read(cx).resolve(*id)))
            .filter(|(id, kept)| id != kept && store.read(cx).profile(*id).is_none())
            .collect();
        if gone.is_empty() {
            return Vec::new();
        }
        // Undo only a merge whose newest record is this copy's.
        let next = gone.iter().find(|(id, kept)| store.read(cx).undo_for(*kept).is_some_and(|u| u.dropped_id() == *id));
        let undone = next.is_some_and(|(_, kept)| store.update(cx, |s, cx| s.undo_merge_of(*kept, cx)));
        if !undone {
            return gone
                .into_iter()
                .map(|(id, kept)| {
                    let s = store.read(cx);
                    let name = s.undo_for(kept).filter(|u| u.dropped_id() == id).map(|u| u.dropped.display_name()).unwrap_or_else(|| "An imported connection".into());
                    let into = s.profile(kept).map(|p| p.display_name()).unwrap_or_else(|| "a connection that is gone".into());
                    (id, format!("{name} stays merged into {into}: that merge can’t be undone any more, so Undo import left it."))
                })
                .collect();
        }
    }
}

/// DBeaver's usual data folders on this computer.
pub fn usual_places() -> Vec<dbeaver::Place> {
    if let Some(fixture) = fixture_place() {
        return vec![fixture];
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support")
        } else if cfg!(windows) {
            home.join("AppData/Roaming")
        } else {
            home.join(".local/share")
        }
    });
    dbeaver::locate::places(&home, Some(&data))
}

/// QA hook (debug builds driven by automation only): with
/// `JNANA_AUTOMATION=1`, `JNANA_DBEAVER_DATA` names a `DBeaverData` folder
/// (a test fixture) that the import reads instead of the usual places, so
/// QA needs no native folder picker. Release builds never read it.
fn fixture_place() -> Option<dbeaver::Place> {
    let path = jnana_connections::discovery::dbeaver_fixture()?;
    Some(dbeaver::Place { path, label: "Test fixture (JNANA_DBEAVER_DATA)" })
}

/// The scripts of DBeaver connection `dbeaver_id`.
pub fn scripts_of(found: &Found, dbeaver_id: &str) -> Vec<Script> {
    found.scripts.iter().filter(|s| s.connection.as_deref() == Some(dbeaver_id)).cloned().collect()
}

/// Copies `scripts` into connection `conn`'s folder and adds
/// their statements to History (From DBeaver), off the main thread. A script
/// already noted as copied for `conn`, by a bringing cut short, is not copied
/// again: the person may have edited or deleted it since.
pub fn bring(conn: Uuid, engine: Engine, scripts: Vec<Script>, cx: &mut App) -> Task<Brought> {
    let there = Discovery::try_global(cx).map(|d| d.read(cx).copied(conn)).unwrap_or_default();
    bring_into(conn, engine, scripts, true, true, there, cx)
}

/// Import from DBeaver's own [`bring`]: all of it, as the person asked,
/// copying the files only when `copy` and adding the statements only when
/// `statements` (its step 1 switches).
pub fn bring_with(conn: Uuid, engine: Engine, scripts: Vec<Script>, copy: bool, statements: bool, cx: &mut App) -> Task<Brought> {
    bring_into(conn, engine, scripts, copy, statements, HashSet::new(), cx)
}

fn bring_into(conn: Uuid, engine: Engine, scripts: Vec<Script>, copy: bool, statements: bool, there: HashSet<String>, cx: &mut App) -> Task<Brought> {
    let into = match jnana_scripts::Scripts::try_global(cx) {
        Some(s) => s.read(cx).jnana_folder(conn, cx),
        None => return Task::ready(Brought { missed: scripts.iter().map(|s| (name_of(s), s.path.clone())).collect(), ..Brought::default() }),
    };
    let history = StatementLog::global(cx).read(cx).history();
    let history = history.filter(|_| statements);
    // The copier notes each file as it lands, so that a quit loses none.
    let log = Discovery::try_global(cx).map(|d| d.read(cx).copy_log()).unwrap_or_default();
    let task = cx.background_spawn(async move {
        let mut brought = bring_now(conn, engine, &scripts, copy.then_some(into.as_path()), history, &there, &log);
        brought.root = copy.then_some(into);
        brought
    });
    cx.spawn(async move |cx| {
        let brought = task.await;
        if !brought.files.is_empty() {
            _ = cx.update(|cx| {
                if let Some(scripts) = jnana_scripts::Scripts::try_global(cx) {
                    scripts.update(cx, |s, cx| {
                        for file in &brought.files {
                            s.use_folder(file, cx);
                        }
                        s.refresh(conn, cx);
                    });
                }
            });
        }
        brought
    })
}

fn bring_now(
    conn: Uuid,
    engine: Engine,
    scripts: &[Script],
    into: Option<&Path>,
    history: Option<Arc<jnana_db::History>>,
    there: &HashSet<String>,
    log: &CopyLog,
) -> Brought {
    let mut brought = Brought { scripts: scripts.len(), ..Brought::default() };
    let mut statements = Vec::new();
    for script in scripts {
        let name = name_of(script);
        if into.is_some() && there.contains(&name) {
            brought.there.push(name.clone());
        }
        if let Some(into) = into
            && !there.contains(&name)
        {
            let copied = log.copy(conn, &name, || jnana_scripts::import::copy_script(&script.path, &script.relative, into));
            let Some(copied) = copied else {
                brought.cut_short = true;
                return brought;
            };
            match copied {
                Ok(path) => {
                    brought.files.extend(path);
                    brought.there.push(name);
                }
                Err(e) => {
                    brought.missed.push((name, script.path.clone()));
                    log::warn!("import: couldn’t copy {}: {e}", script.path.display());
                }
            }
        }
        if history.is_none() {
            continue;
        }
        let at = script.modified.map(chrono::DateTime::<chrono::Local>::from).unwrap_or_else(chrono::Local::now);
        for (sql, line) in dbeaver::statements_as(script, engine) {
            statements.push(jnana_db::history::ImportedStatement {
                connection: conn,
                engine: Some(engine),
                sql,
                path: Some(script.path.clone()),
                line: Some(line),
                at,
            });
        }
    }
    if let Some(history) = history
        && !statements.is_empty()
    {
        match history.import_statements(FROM, statements) {
            Ok(n) => {
                brought.statements = n;
                brought.there.push(String::new());
            }
            Err(e) => {
                brought.missed.push(Default::default());
                log::warn!("import: History didn’t take the statements: {e:#}");
            }
        }
    }
    brought
}

/// The workspace the scan reads, read once per launch for the auto-import;
/// connections that arrive while it is being read wait in `pending`.
#[derive(Default)]
struct ScannedWorkspace {
    found: Option<Arc<Found>>,
    reading: bool,
    pending: Vec<ConnectionProfile>,
    /// Where each connection of `found` is, by its target.
    by_key: std::collections::HashMap<String, usize>,
}

impl Global for ScannedWorkspace {}

fn read_usual() -> Option<Found> {
    let (ws, _) = dbeaver::locate::find(&usual_places());
    ws.map(|ws: Workspace| dbeaver::read(&ws))
}

/// The scan's auto-import brings a DBeaver connection's scripts and
/// statements too, once per connection. Registers the import door.
pub fn init(cx: &mut App) {
    jnana_connections::doors::set_import_dbeaver(crate::dialogs::import_dbeaver, cx);
    let folder = |id, cx: &App| jnana_scripts::Scripts::try_global(cx).map(|s| s.read(cx).jnana_folder(id, cx));
    jnana_connections::doors::set_scripts_folder(folder, cx);
    let Some(discovery) = Discovery::try_global(cx) else { return };
    cx.subscribe(&discovery, |_, event: &DiscoveryEvent, cx| match event {
        DiscoveryEvent::Imported(id) => auto_bring(*id, cx),
        DiscoveryEvent::ScanEnded => drop_answered(cx),
        _ => {}
    })
    .detach();
}

/// After a scan: a missing script whose file DBeaver no longer has, that lies
/// in its connection's folder by now (copied by hand), or whose connection is
/// gone, is no longer said; nor are refused statements once DBeaver has
/// nothing of that connection. What a merge took stands under the one kept.
fn drop_answered(cx: &mut App) {
    let Some(discovery) = Discovery::try_global(cx) else { return };
    let missing = discovery.read(cx).missing_scripts();
    if missing.is_empty() {
        return;
    }
    let store = ProfileStore::global(cx);
    let mut entries = Vec::new();
    for (id, name, file) in missing {
        let now = store.read(cx).resolve(id);
        let profile = store.read(cx).profile(now).cloned();
        if now != id && profile.is_some() {
            discovery.update(cx, |d, cx| {
                d.scripts_in(id, std::slice::from_ref(&name), cx);
                d.bringing_missed(now, vec![(name.clone(), file.clone())], cx);
            });
        }
        // Where its scripts are: the kept one's folders, and the merged one's
        // own, by the name it had (not listed yet when a scan's merge is
        // only just made).
        let folders: Vec<PathBuf> = jnana_scripts::Scripts::try_global(cx)
            .map(|s| {
                let s = s.read(cx);
                let listed = s.folders(now).into_iter().map(|f| f.path().to_path_buf());
                [s.jnana_folder(id, cx), s.jnana_folder(now, cx)].into_iter().chain(listed).collect()
            })
            .unwrap_or_default();
        let id = if profile.is_some() { now } else { id };
        entries.push((id, name, file, profile.map(|p| (p, folders))));
    }
    let answered = cx.background_spawn(async move {
        // Read only where statements are asked about.
        let found = entries.iter().any(|(_, name, ..)| name.is_empty()).then(read_usual).flatten();
        entries
            .into_iter()
            .filter(|(_, name, file, saved)| match saved {
                None => true,
                Some((profile, _)) if name.is_empty() => found.as_ref().is_some_and(|f| !f.incomplete && !has_something_of(f, profile)),
                Some((_, folders)) => {
                    folders.iter().any(|folder| folder.join(name).is_file())
                        || std::fs::symlink_metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                }
            })
            .map(|(id, name, ..)| (id, name))
            .collect::<Vec<_>>()
    });
    cx.spawn(async move |cx| {
        let answered = answered.await;
        _ = cx.update(|cx| {
            for (id, name) in answered {
                discovery.update(cx, |d, cx| d.scripts_in(id, &[name], cx));
            }
        });
    })
    .detach();
}

/// Whether DBeaver still has scripts for saved connection `p`: of a
/// connection that could be it, or, where there is one, linked to none.
fn has_something_of(found: &Found, p: &ConnectionProfile) -> bool {
    let places: Vec<_> = p.origin.iter().flat_map(|o| o.sources.iter().filter(|s| s.place == "dbeaver").cloned()).collect();
    let could_be = |c: &ConnectionProfile| {
        let key = jnana_db::found::key(c);
        key == jnana_db::found::key(p)
            || p.origin.as_ref().is_some_and(|o| o.key == key)
            || jnana_db::found::same_but_for_the_way(p, c, &places).is_some()
    };
    let mine: Vec<&str> = found.connections.iter().filter(|c| could_be(&c.profile)).map(|c| c.dbeaver_id.as_str()).collect();
    !mine.is_empty() && found.scripts.iter().any(|s| s.connection.as_deref().is_none_or(|c| mine.contains(&c)))
}

fn auto_bring(id: Uuid, cx: &mut App) {
    let Some(profile) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
    let Some(origin) = profile.origin.as_ref() else { return };
    if !origin.sources.iter().any(|s| s.place == "dbeaver") {
        return;
    }
    let Some(discovery) = Discovery::try_global(cx) else { return };
    if !discovery.update(cx, |d, cx| d.claim_bringing(id, cx)) {
        return;
    }
    let state = cx.default_global::<ScannedWorkspace>();
    state.pending.push(profile);
    if let Some(found) = state.found.clone() {
        bring_pending(&found, cx);
        return;
    }
    if std::mem::replace(&mut state.reading, true) {
        return;
    }
    let read = cx.background_spawn(async move { read_usual().map(Arc::new) });
    cx.spawn(async move |cx| {
        let found = read.await;
        _ = cx.update(|cx| {
            let state = cx.default_global::<ScannedWorkspace>();
            state.reading = false;
            match found {
                Some(found) => {
                    state.found = Some(found.clone());
                    bring_pending(&found, cx);
                }
                // Not noted: the next scan brings them.
                None => {
                    for p in std::mem::take(&mut state.pending) {
                        brought_done(p.id, false, cx);
                    }
                }
            }
        });
    })
    .detach();
}

fn bring_pending(found: &Found, cx: &mut App) {
    let state = cx.default_global::<ScannedWorkspace>();
    let pending = std::mem::take(&mut state.pending);
    // Worked out once: a scan asks for hundreds, one at a time.
    if state.by_key.is_empty() {
        for (at, c) in found.connections.iter().enumerate() {
            state.by_key.entry(jnana_db::found::key(&c.profile)).or_insert(at);
        }
    }
    for p in pending {
        let (id, engine) = (p.id, p.engine);
        let at = its_own(&cx.global::<ScannedWorkspace>().by_key, found, &p, cx);
        let Some(c) = at.and_then(|at| found.connections.get(at)) else {
            brought_done(id, false, cx);
            continue;
        };
        let scripts = scripts_of(found, &c.dbeaver_id);
        if scripts.is_empty() {
            brought_done(id, true, cx);
            continue;
        }
        let task = bring(id, engine, scripts, cx);
        // Noted once it has run: a quit before notes nothing, and the next
        // scan goes on. What failed is said on DBeaver's place, once.
        cx.spawn(async move |cx| {
            let brought = task.await;
            _ = cx.update(|cx| note_outcome(id, &brought, cx));
        })
        .detach();
    }
}

/// What was claimed for connection `id` is over ([`Discovery::brought_done`]).
fn brought_done(id: Uuid, tried: bool, cx: &mut App) {
    if let Some(discovery) = Discovery::try_global(cx) {
        discovery.update(cx, |d, cx| d.brought_done(id, tried, cx));
    }
}

/// DBeaver's connection for `p`, saved and found there: the one of its target
/// as it is now or as it was found, else the one that could be it but for the
/// way there (it was taken into an entry with more of the way, or an older
/// version, whose targets named none, joined it into an entry without SSH).
/// Never one that is another saved connection's target, and no guess between
/// two ways.
fn its_own(by_key: &std::collections::HashMap<String, usize>, found: &Found, p: &ConnectionProfile, cx: &App) -> Option<usize> {
    let origin = p.origin.as_ref()?;
    if let Some(at) = by_key.get(&jnana_db::found::key(p)) {
        return Some(*at);
    }
    let anothers = |key: &str| {
        let saved = ProfileStore::global(cx).read(cx).profiles();
        saved.iter().any(|other| other.id != p.id && jnana_db::found::key(other) == key)
    };
    if let Some(at) = by_key.get(&origin.key)
        && !anothers(&origin.key)
    {
        return Some(*at);
    }
    let places: Vec<_> = origin.sources.iter().filter(|s| s.place == "dbeaver").cloned().collect();
    let mut alike = found
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| jnana_db::found::same_but_for_the_way(p, &c.profile, &places) == Some(true));
    let (at, first) = alike.next()?;
    let way = jnana_db::found::key(&first.profile);
    (alike.all(|(_, c)| jnana_db::found::key(&c.profile) == way) && !anothers(&way)).then_some(at)
}

/// The profile Jnana saves for a DBeaver connection; its origin says it
/// came from DBeaver; its folder is its group (set by the plan).
pub fn profile_of(imported: &dbeaver::Imported, key: String, workspace: &Path) -> ConnectionProfile {
    let mut p = imported.profile.clone();
    p.origin = Some(jnana_db::found::Origin {
        key,
        sources: vec![jnana_db::found::SourceRef {
            place: "dbeaver",
            label: "DBeaver".into(),
            detail: imported.folder.clone().or_else(|| Some(jnana_scripts::display_path(workspace))),
            has_password: !imported.profile.password.is_empty(),
        }],
        imported_at: std::time::SystemTime::now(),
        last_sign_in: None,
        scripts: 0,
        history: 0,
    });
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_copied_under_dbeaver_once() {
        let root = std::env::temp_dir().join(format!("jnana-bring-{}", Uuid::new_v4()));
        let src = root.join("Scripts");
        std::fs::create_dir_all(src.join("reports")).unwrap();
        std::fs::write(src.join("reports/refunds.sql"), "select * from refunds;\nselect 1;\n").unwrap();
        let script = Script {
            path: src.join("reports/refunds.sql"),
            relative: PathBuf::from("reports/refunds.sql"),
            connection: Some("pg-1".into()),
            modified: None,
            bytes: 0,
        };
        let into = root.join("shop");
        let log = CopyLog::default();
        let first = bring_now(Uuid::new_v4(), Engine::Postgres, std::slice::from_ref(&script), Some(&into), None, &HashSet::new(), &log);
        assert_eq!(first.files, vec![into.join("reports/refunds.sql")]);
        assert_eq!(first.scripts, 1);
        // Again: the same file is there, nothing new to undo.
        let again = bring_now(Uuid::new_v4(), Engine::Postgres, std::slice::from_ref(&script), Some(&into), None, &HashSet::new(), &log);
        assert!(again.files.is_empty());
        // Scripts off: nothing copied.
        let none = bring_now(Uuid::new_v4(), Engine::Postgres, &[script], None, None, &HashSet::new(), &log);
        assert!(none.files.is_empty());
    }
}
