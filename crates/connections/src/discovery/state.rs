//! Discovery's state file, `discovery.txt`: what is written to it, whole, and
//! how it is read back.
//!
//! Not here: what each item means and when it changes (`super` and its other
//! children, which own those fields).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

use gpui_kit::{AppContext as _, Context};
use uuid::Uuid;

use super::{BATCH, Discovery, PlaceState};

impl Discovery {
    /// [`Self::write_notes`] in a [`BATCH`], unless a write is coming.
    /// Connections end by the hundred: their notes are written together.
    pub(super) fn write_notes_soon(&mut self, cx: &mut Context<Self>) {
        if self.notes.is_none() {
            self.notes = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BATCH).await;
                _ = this.update(cx, |this, cx| this.write_notes(cx));
            }));
        }
    }

    /// Writes the state file with the notes so far, off this thread.
    /// `brought_unsaved` stays: quitting before it lands writes it again.
    pub(super) fn write_notes(&mut self, cx: &mut Context<Self>) {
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

    /// Writes the state file now, on this thread, after any write before it.
    pub(super) fn save_state(&self) {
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
pub(super) const STATE_FILE: &str = "discovery.txt";

#[derive(Default)]
pub(super) struct State {
    pub(super) scanned_once: bool,
    pub(super) no_shell_history: bool,
    pub(super) no_project_folders: bool,
    pub(super) dbeaver_unread: bool,
    pub(super) dbeaver_workspace: Option<(PathBuf, usize)>,
    pub(super) forgotten: HashSet<String>,
    pub(super) brought: HashSet<String>,
    pub(super) found_by: HashMap<Uuid, String>,
    pub(super) undecided: HashMap<Uuid, u64>,
    pub(super) hands: HashSet<Uuid>,
    pub(super) copied: HashMap<Uuid, HashSet<String>>,
    /// Scripts still missing ([`Discovery::missing_scripts`]).
    pub(super) missed: BTreeMap<(Uuid, String), PathBuf>,
    pub(super) tried: HashMap<String, (Uuid, String)>,
    /// The places of the last run that were not read to their end.
    pub(super) timed_out: HashSet<String>,
    /// The last run's result per place: (id, found, note).
    pub(super) places: Vec<(String, usize, Option<String>)>,
    pub(super) finished_at: Option<SystemTime>,
}

/// Whether every line of the state file is one this version reads.
fn state_whole(bytes: &[u8]) -> bool {
    const WORDS: [&str; 4] = ["scanned_once", "no_shell_history", "no_project_folders", "dbeaver_unread"];
    const STARTS: [&str; 12] = ["missed\t", "copied\t", "forget ", "brought ","found_by\t", "undecided\t", "hand\t", "dbeaver_workspace ", "place ", "finished_at ", "tried\t", "timed_out "];
    std::str::from_utf8(bytes).is_ok_and(|text| {
        text.lines().all(|l| l.trim().is_empty() || WORDS.contains(&l) || STARTS.iter().any(|s| l.starts_with(s)))
    })
}

pub(super) fn load_state(dir: &std::path::Path) -> State {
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

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::found::ScanEvent;

    use super::super::install;
    use super::*;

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
                d.brought_done(Uuid::from_u128(7), true, cx);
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
}
