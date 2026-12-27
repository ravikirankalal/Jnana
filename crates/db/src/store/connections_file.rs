//! `connections.json` itself: read entry by entry and written so that nothing
//! this version can't read is ever lost.
//!
//! An entry that can't be read is written back as it is, at its place, by
//! every save. A file that can't be read as a list at all is copied beside
//! itself before the first save that replaces it; the copy is told about
//! until the user hides it, which an empty marker file beside it remembers.
//! Nothing here logs, or puts into an error, anything the file holds but an
//! entry's name: it may hold passwords.
//!
//! Not here: the passwords and the keychain (`profiles.rs`,
//! [`super::vault`]), and whether a save failed (the caller has its error;
//! [`FileWhy::of`] reads it).

use std::collections::BTreeSet;

use serde_json::Value;
use uuid::Uuid;

use super::*;

/// Why the file couldn't be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileWhy {
    NotAllowed,
    DiskFull,
    /// The system's words; never anything the file holds.
    Other(String),
}

impl FileWhy {
    /// Why a load or save of this store failed.
    pub fn of(error: &anyhow::Error) -> Self {
        match error.chain().find_map(|cause| cause.downcast_ref::<std::io::Error>()) {
            Some(e) => match e.kind() {
                std::io::ErrorKind::PermissionDenied => FileWhy::NotAllowed,
                std::io::ErrorKind::StorageFull => FileWhy::DiskFull,
                _ => FileWhy::Other(e.to_string()),
            },
            None => FileWhy::Other(error.root_cause().to_string()),
        }
    }
}

/// What is wrong with the saved connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsTrouble {
    /// Entries this version can't read, kept in the file: one per entry, its
    /// name when it has one.
    SomeUnread { names: Vec<Option<String>> },
    /// The file is not a list of connections; nothing has replaced it yet.
    Damaged { line: usize },
    /// The file is there and can't be opened or read.
    Unreadable(FileWhy),
    /// A file that couldn't be read was replaced; this is the copy's name.
    KeptBeside { copy: String },
    /// The last save failed: what the window has isn't in the file.
    NotSaved(FileWhy),
}

/// What the last read or write found, shared by a store's clones.
#[derive(Default)]
pub(super) struct FileState {
    /// The names of the entries in the file this version can't read.
    unread: Vec<Option<String>>,
    /// The file as a whole couldn't be read, and no copy was made yet.
    broken: Option<ConnectionsTrouble>,
    /// The newest copy of such a file that the user hasn't hidden.
    kept: Option<String>,
    /// Connections a save left as the file has them, because the file's entry
    /// has since become one this version can't read.
    held_back: Vec<String>,
}

const COPY: &str = "connections-unreadable";

/// The file that says the user has hidden the news of `copy`.
fn marker(copy: &str) -> String {
    format!("{copy}.hidden")
}

/// `n` of `connections-unreadable.json` (1) or `connections-unreadable-n.json`.
fn copy_number(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(COPY)?.strip_suffix(".json")?;
    if rest.is_empty() { Some(1) } else { rest.strip_prefix('-')?.parse().ok() }
}

/// One entry of the file: its value, and the profile when it can be read.
struct Entry {
    value: Value,
    profile: Option<ConnectionProfile>,
}

impl Entry {
    /// The id written in the entry, which an unreadable one may still have.
    fn id(&self) -> Option<Uuid> {
        match &self.profile {
            Some(p) => Some(p.id),
            None => self.value.get("id").and_then(Value::as_str).and_then(|id| Uuid::parse_str(id).ok()),
        }
    }
}

/// What a save has to keep of the file, beside the list it was given.
#[derive(Default)]
pub(super) struct Keeping {
    /// Entries to write back as they are, each with its place in the file.
    entries: Vec<(usize, Value)>,
    /// Ids of the given list that must not be written: the file's entry for
    /// them stands.
    pub(super) held: BTreeSet<Uuid>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Written<'a> {
    Profile(&'a ConnectionProfile),
    Kept(&'a Value),
}

impl Store {
    /// The saved connections as the file has them, without the keychain: what
    /// can be shown before the saved passwords are read. Entries that can't be
    /// read are left out (see [`Store::connections_notice`]); a file that
    /// can't be read as a list is an error.
    pub fn listed_profiles(&self) -> Result<Vec<ConnectionProfile>> {
        Ok(self.read_entries()?.into_iter().filter_map(|e| e.profile).collect())
    }

    /// What the user should know about `connections.json`, in plain words, as
    /// of the last read or save; `None` when all of it could be read.
    pub fn connections_notice(&self) -> Option<String> {
        let state = self.file.lock();
        let mut said = Vec::new();
        match &state.kept {
            _ if state.broken.is_some() => said.push(format!("{CONNECTIONS_FILE} couldn't be read. It has not been changed.")),
            Some(copy) => said.push(format!("{CONNECTIONS_FILE} couldn't be read. The old file is kept beside it as {copy}.")),
            None => {}
        }
        match state.unread.len() {
            0 => {}
            1 => said.push(format!("1 saved connection couldn't be read. It is kept in {CONNECTIONS_FILE}.")),
            n => said.push(format!("{n} saved connections couldn't be read. They are kept in {CONNECTIONS_FILE}.")),
        }
        if !state.held_back.is_empty() {
            said.push(format!("Changes to {} weren't saved.", state.held_back.join(", ")));
        }
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// What the last read or save found wrong, the gravest first: changes
    /// left out of a save, the file as a whole, entries of it, and a copy
    /// kept of an earlier one. A save that failed is the caller's to add.
    pub fn connections_trouble(&self) -> Vec<ConnectionsTrouble> {
        let state = self.file.lock();
        let mut out = Vec::new();
        if !state.held_back.is_empty() {
            out.push(ConnectionsTrouble::NotSaved(FileWhy::Other(format!(
                "Changes to {} weren't saved: the file's own entry can't be read by this version of Jnana.",
                state.held_back.join(", ")
            ))));
        }
        out.extend(state.broken.clone());
        if !state.unread.is_empty() {
            out.push(ConnectionsTrouble::SomeUnread { names: state.unread.clone() });
        }
        out.extend(state.kept.clone().map(|copy| ConnectionsTrouble::KeptBeside { copy }));
        out
    }

    /// The user has read about the copies kept so far: they are not told of
    /// again, by this run or a later one. The copies stay.
    pub fn hide_copies(&self) -> Result<()> {
        for (_, copy) in self.copies() {
            let path = self.dir.join(marker(&copy));
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .with_context(|| format!("writing {}", path.display()))?;
        }
        self.file.lock().kept = None;
        Ok(())
    }

    fn copies(&self) -> Vec<(u32, String)> {
        let Ok(dir) = fs::read_dir(&self.dir) else { return Vec::new() };
        dir.filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            Some((copy_number(&name)?, name))
        })
        .collect()
    }

    fn newest_copy(&self) -> Option<String> {
        self.copies().into_iter().filter(|(_, c)| !self.dir.join(marker(c)).exists()).max().map(|(_, c)| c)
    }

    /// The file's entries in order; none when there is no file.
    fn read_entries(&self) -> Result<Vec<Entry>> {
        let entries = self.parse_entries();
        let kept = self.newest_copy();
        let mut state = self.file.lock();
        state.kept = kept;
        match entries {
            Ok(entries) => {
                state.broken = None;
                state.unread = entries
                    .iter()
                    .filter(|e| e.profile.is_none())
                    .map(|e| {
                        let name = e.value.get("name").and_then(Value::as_str).map(str::trim);
                        name.filter(|n| !n.is_empty()).map(str::to_string)
                    })
                    .collect();
                Ok(entries)
            }
            Err((broken, error)) => {
                state.broken = Some(broken);
                state.unread.clear();
                Err(error)
            }
        }
    }

    /// The entries, or what the trouble with the file is and why.
    fn parse_entries(&self) -> Result<Vec<Entry>, (ConnectionsTrouble, anyhow::Error)> {
        let path = self.connections_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                let error = anyhow::Error::new(e).context(format!("reading {}", path.display()));
                return Err((ConnectionsTrouble::Unreadable(FileWhy::of(&error)), error));
            }
        };
        // Not serde's message: it can quote what the file holds.
        let values: Vec<Value> = serde_json::from_slice(&bytes).map_err(|e| {
            let what = match e.classify() {
                serde_json::error::Category::Eof => "it ends too early",
                serde_json::error::Category::Data => "it is not a list",
                _ => "it is not valid JSON",
            };
            let error = anyhow!("{} is not a list of connections: {what} (line {}, column {})", path.display(), e.line(), e.column());
            (ConnectionsTrouble::Damaged { line: e.line() }, error)
        })?;
        Ok(values
            .into_iter()
            .map(|value| {
                let mut profile = ConnectionProfile::deserialize(&value).ok();
                // Profiles imported before the DBeaver import split a port
                // typed into the Host box ("10.0.0.5:1521") dial
                // "[10.0.0.5:1521]:1521"; repaired here, and written so by the
                // next save.
                if let Some(p) = &mut profile
                    && let Some((host, port)) = crate::connect::split_port_from_host(&p.host)
                {
                    p.host = host;
                    p.port = port;
                }
                Entry { value, profile }
            })
            .collect())
    }

    /// The ids of entries that can't be read and have no readable twin.
    pub(super) fn unread_ids(&self) -> BTreeSet<Uuid> {
        let Ok(entries) = self.read_entries() else { return BTreeSet::new() };
        let readable: BTreeSet<Uuid> = entries.iter().filter_map(|e| e.profile.as_ref().map(|p| p.id)).collect();
        entries.iter().filter(|e| e.profile.is_none()).filter_map(Entry::id).filter(|id| !readable.contains(id)).collect()
    }

    /// Called before a save of `profiles`, on the file as it is now (another
    /// process may have written it): what must be kept of it. A file that
    /// can't be read is copied first; an error means it couldn't be, and
    /// nothing may be written.
    ///
    /// With `removed`, the list may not be all of the file's connections
    /// (some couldn't be read when it was made): every one that is neither
    /// in the list nor removed is kept too. Without it the list is the whole.
    pub(super) fn keeping(&self, profiles: &[ConnectionProfile], removed: Option<&BTreeSet<Uuid>>) -> Result<Keeping> {
        let entries = match self.read_entries() {
            Ok(entries) => entries,
            Err(_) => {
                let copy = self.keep_copy()?;
                let mut state = self.file.lock();
                state.kept = Some(copy);
                state.broken = None;
                state.unread.clear();
                state.held_back.clear();
                return Ok(Keeping::default());
            }
        };
        let readable: BTreeSet<Uuid> = entries.iter().filter_map(|e| e.profile.as_ref().map(|p| p.id)).collect();
        let writing: BTreeSet<Uuid> = profiles.iter().map(|p| p.id).collect();
        let held: BTreeSet<Uuid> = entries
            .iter()
            .filter(|e| e.profile.is_none())
            .filter_map(Entry::id)
            .filter(|id| writing.contains(id) && !readable.contains(id))
            .collect();
        let entries = entries
            .into_iter()
            .enumerate()
            .filter(|(_, e)| match &e.profile {
                None => true,
                Some(p) => removed.is_some_and(|gone| !writing.contains(&p.id) && !gone.contains(&p.id)),
            })
            .map(|(at, e)| (at, e.value))
            .collect();
        let mut state = self.file.lock();
        state.held_back = profiles.iter().filter(|p| held.contains(&p.id)).map(ConnectionProfile::display_name).collect();
        Ok(Keeping { entries, held })
    }

    /// Writes `profiles` (without those [`Keeping::held`]) with the kept
    /// entries at their places.
    pub(super) fn write_keeping(&self, profiles: &[ConnectionProfile], keeping: &Keeping) -> Result<()> {
        let mut out: Vec<Written> = profiles.iter().map(Written::Profile).collect();
        for (at, value) in &keeping.entries {
            out.insert((*at).min(out.len()), Written::Kept(value));
        }
        write_json(&self.dir, CONNECTIONS_FILE, &out)
    }

    /// Copies the file, byte for byte and mode 0600, to a name no earlier copy
    /// has (an identical earlier copy serves); the copy's name.
    fn keep_copy(&self) -> Result<String> {
        let path = self.connections_path();
        let failed = || format!("the old {CONNECTIONS_FILE} couldn't be kept, so it was not replaced");
        let bytes = fs::read(&path).with_context(failed)?;
        for n in 1..=1000 {
            let name = match n {
                1 => format!("{COPY}.json"),
                n => format!("{COPY}-{n}.json"),
            };
            // A copy made now is news, whatever was hidden under its name.
            let shown = |name: String| {
                let _ = fs::remove_file(self.dir.join(marker(&name)));
                name
            };
            let copy = self.dir.join(&name);
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            match options.open(&copy) {
                Ok(mut file) => {
                    if let Err(e) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
                        drop(file);
                        let _ = fs::remove_file(&copy);
                        return Err(e).with_context(failed);
                    }
                    return Ok(shown(name));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if fs::read(&copy).is_ok_and(|kept| kept == bytes) {
                        return Ok(shown(name));
                    }
                }
                Err(e) => return Err(e).with_context(failed),
            }
        }
        Err(anyhow!(failed()))
    }
}
