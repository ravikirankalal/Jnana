//! `connections.json` itself: read entry by entry and written so that nothing
//! this version can't read is ever lost.
//!
//! An entry that can't be read is written back as it is, at its place, by
//! every save. A file that can't be read as a list at all is copied beside
//! itself before the first save that replaces it. Nothing here logs, or puts
//! into an error, anything the file holds: it may hold passwords.
//!
//! Not here: the passwords and the keychain (`profiles.rs`,
//! [`super::vault`]).

use std::collections::BTreeSet;

use serde_json::Value;
use uuid::Uuid;

use super::*;

/// What the last read or write found, shared by a store's clones.
#[derive(Default)]
pub(super) struct FileState {
    /// Entries in the file this version can't read.
    unread: usize,
    /// The file as a whole couldn't be read, and no copy was made yet.
    unreadable: bool,
    /// The copy made of such a file before it was replaced.
    kept_as: Option<String>,
    /// Connections that were unread when the file was read: should one become
    /// readable later (mended by hand), no list this process holds has it,
    /// and a save must still keep it.
    never_read: BTreeSet<Uuid>,
    /// Connections a save left as the file has them, because the file's entry
    /// has since become one this version can't read.
    held_back: Vec<String>,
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
        match &state.kept_as {
            Some(copy) => said.push(format!("{CONNECTIONS_FILE} couldn't be read. The old file is kept beside it as {copy}.")),
            None if state.unreadable => said.push(format!("{CONNECTIONS_FILE} couldn't be read. It has not been changed.")),
            None => {}
        }
        match state.unread {
            0 => {}
            1 => said.push(format!("1 saved connection couldn't be read. It is kept in {CONNECTIONS_FILE}.")),
            n => said.push(format!("{n} saved connections couldn't be read. They are kept in {CONNECTIONS_FILE}.")),
        }
        if !state.held_back.is_empty() {
            said.push(format!("Changes to {} weren't saved.", state.held_back.join(", ")));
        }
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// The file's entries in order; none when there is no file.
    fn read_entries(&self) -> Result<Vec<Entry>> {
        let entries = self.parse_entries();
        let mut state = self.file.lock();
        state.unreadable = entries.is_err();
        let entries = entries?;
        let unread = entries.iter().filter(|e| e.profile.is_none());
        state.unread = unread.clone().count();
        let readable: BTreeSet<Uuid> = entries.iter().filter_map(|e| e.profile.as_ref().map(|p| p.id)).collect();
        state.never_read.extend(unread.filter_map(Entry::id).filter(|id| !readable.contains(id)));
        drop(state);
        Ok(entries)
    }

    fn parse_entries(&self) -> Result<Vec<Entry>> {
        let path = self.connections_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        // Not serde's message: it can quote what the file holds.
        let values: Vec<Value> = serde_json::from_slice(&bytes).map_err(|e| {
            let what = match e.classify() {
                serde_json::error::Category::Eof => "it ends too early",
                serde_json::error::Category::Data => "it is not a list",
                _ => "it is not valid JSON",
            };
            anyhow!("{} is not a list of connections: {what} (line {}, column {})", path.display(), e.line(), e.column())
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

    /// The user removed `id`: no save brings it back.
    pub(super) fn forget_unread(&self, id: Uuid) {
        self.file.lock().never_read.remove(&id);
    }

    /// Called before a save of `profiles`, on the file as it is now (another
    /// process may have written it): what must be kept of it. A file that
    /// can't be read is copied first; an error means it couldn't be, and
    /// nothing may be written.
    pub(super) fn keeping(&self, profiles: &[ConnectionProfile]) -> Result<Keeping> {
        let entries = match self.read_entries() {
            Ok(entries) => entries,
            Err(_) => {
                let copy = self.keep_copy()?;
                let mut state = self.file.lock();
                state.kept_as = Some(copy);
                state.unreadable = false;
                state.unread = 0;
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
        let mut state = self.file.lock();
        let entries = entries
            .into_iter()
            .enumerate()
            .filter(|(_, e)| match &e.profile {
                None => true,
                Some(p) => state.never_read.contains(&p.id) && !writing.contains(&p.id),
            })
            .map(|(at, e)| (at, e.value))
            .collect();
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
                1 => "connections-unreadable.json".to_string(),
                n => format!("connections-unreadable-{n}.json"),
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
                    return Ok(name);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if fs::read(&copy).is_ok_and(|kept| kept == bytes) {
                        return Ok(name);
                    }
                }
                Err(e) => return Err(e).with_context(failed),
            }
        }
        Err(anyhow!(failed()))
    }
}
