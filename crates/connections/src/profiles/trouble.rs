//! What is wrong with the saved connections, and what the user can do about
//! it: Try again, Hide, and the file to reveal.
//!
//! Not here: how the file is read and written (`jnana_db::store`), the saves
//! themselves (the parent), what the window shows (the start view).

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui_kit::{AppContext as _, Context, SharedString};
use jnana_db::store::{ConnectionsTrouble, FileWhy, SecretClear};
use jnana_db::{ConnectionProfile, Store};
use uuid::Uuid;

use super::{ProfileEvent, ProfileStore, file_notice, keychain_failure};

/// What [`ProfileStore`] tells of its files.
#[derive(Default)]
pub(super) struct Told {
    /// Why the last read or save of the connections failed, for
    /// `store_error`; groups and links have their own, so that one save that
    /// works doesn't take back another's failure.
    pub(super) connections: Option<SharedString>,
    pub(super) groups: Option<SharedString>,
    pub(super) links: Option<SharedString>,
    /// Ids the user removed this run (deleted, merged away): the file's
    /// other connections are all kept by a save.
    pub(super) removed: BTreeSet<Uuid>,
    save_failed: Option<FileWhy>,
    trouble: Option<ConnectionsTrouble>,
    hidden_unread: Option<Vec<Option<String>>>,
    hidden_copy: Option<String>,
    rereading: bool,
    /// Test-only: a trouble no file has, and how often Try again was asked.
    #[cfg(any(test, feature = "test-support"))]
    set: Option<ConnectionsTrouble>,
    #[cfg(any(test, feature = "test-support"))]
    tries: usize,
}

impl ProfileStore {
    /// What is wrong with the saved connections, the gravest first; `None`
    /// when nothing is, or the user hid it.
    pub fn trouble(&self) -> Option<&ConnectionsTrouble> {
        self.told.trouble.as_ref()
    }

    /// After a save that failed, saves again; otherwise reads the file again,
    /// and the connections that can be read now join the list. Nothing for a
    /// copy kept beside the file: what it holds was replaced.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.told.tries += 1;
            if self.told.set.is_some() {
                return;
            }
        }
        match self.told.trouble {
            Some(ConnectionsTrouble::KeptBeside { .. }) => {}
            Some(ConnectionsTrouble::NotSaved(_)) => self.persist(cx),
            _ => self.reread(cx),
        }
    }

    /// Hide, for what loses nothing: unread entries until Jnana quits (or
    /// until others are unread), a kept copy for good.
    pub fn hide_trouble(&mut self, cx: &mut Context<Self>) {
        match self.told.trouble.clone() {
            Some(ConnectionsTrouble::SomeUnread { names }) => self.told.hidden_unread = Some(names),
            Some(ConnectionsTrouble::KeptBeside { copy }) => {
                self.told.hidden_copy = Some(copy);
                if let Some(store) = self.store.clone() {
                    let hide = cx.background_spawn(async move { store.hide_copies() });
                    cx.spawn(async move |this, cx| {
                        // Not remembered: hidden for this run all the same.
                        if hide.await.is_ok() {
                            let _ = this.update(cx, |this, cx| {
                                this.told.hidden_copy = None;
                                this.tell(cx);
                            });
                        }
                    })
                    .detach();
                }
            }
            _ => return,
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            self.told.set = None;
        }
        self.tell(cx);
    }

    /// Test-only: `trouble` as if the file had it (`None` takes it back),
    /// for what the window shows of it. No file is read or written.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_trouble_for_test(&mut self, trouble: Option<ConnectionsTrouble>, cx: &mut Context<Self>) {
        self.told.set = trouble;
        self.told.hidden_unread = None;
        self.told.hidden_copy = None;
        self.tell(cx);
    }

    /// Test-only: how often Try again was asked.
    #[cfg(any(test, feature = "test-support"))]
    pub fn tries_for_test(&self) -> usize {
        self.told.tries
    }

    /// The file Reveal shows: `connections.json`, or the copy kept beside it.
    pub fn connections_file(&self) -> Option<PathBuf> {
        let store = self.store.as_ref()?;
        Some(match &self.told.trouble {
            Some(ConnectionsTrouble::KeptBeside { copy }) => store.dir().join(copy),
            _ => store.connections_path(),
        })
    }

    fn current_trouble(&self) -> Option<ConnectionsTrouble> {
        #[cfg(any(test, feature = "test-support"))]
        if self.told.set.is_some() {
            return self.told.set.clone();
        }
        let failed = self.told.save_failed.clone().map(ConnectionsTrouble::NotSaved);
        let file = self.store.as_ref().map(Store::connections_trouble).unwrap_or_default();
        failed.into_iter().chain(file).find(|trouble| match trouble {
            ConnectionsTrouble::SomeUnread { names } => self.told.hidden_unread.as_ref() != Some(names),
            ConnectionsTrouble::KeptBeside { copy } => self.told.hidden_copy.as_ref() != Some(copy),
            _ => true,
        })
    }

    /// `store_error` from all there is to say.
    pub(super) fn compose(&mut self) {
        let file = self.store.as_ref().and_then(file_notice);
        let said: Vec<String> = [&self.told.connections, &file, &self.told.groups, &self.told.links]
            .into_iter()
            .flatten()
            .map(ToString::to_string)
            .collect();
        let said = (!said.is_empty()).then(|| SharedString::from(said.join(" ")));
        self.store_error = said;
    }

    /// Brings `store_error` and [`Self::trouble`] up to date; true when the
    /// trouble changed.
    pub(super) fn settle(&mut self) -> bool {
        self.compose();
        let trouble = self.current_trouble();
        let changed = trouble != self.told.trouble;
        self.told.trouble = trouble;
        changed
    }

    /// [`Self::settle`], and tells the listeners.
    pub(super) fn tell(&mut self, cx: &mut Context<Self>) {
        if self.settle() {
            cx.emit(ProfileEvent::Changed);
        }
        cx.notify();
    }

    /// A save ended. What it was to forget stays to be done when it failed.
    pub(super) fn saved(&mut self, result: anyhow::Result<()>, forget: Vec<Uuid>, cleared: Vec<SecretClear>, cx: &mut Context<Self>) {
        // The list was not all of the file's: it may hold more to show now.
        let partial = !matches!(self.told.trouble, None | Some(ConnectionsTrouble::KeptBeside { .. }));
        match result {
            Ok(()) => {
                self.told.save_failed = None;
                self.told.connections = None;
                self.tell(cx);
                if partial {
                    self.reread(cx);
                }
            }
            Err(e) => {
                self.told.save_failed = Some(FileWhy::of(&e));
                self.told.connections = Some(format!("Couldn’t save connections: {}", jnana_ui::error_words(&e)).into());
                self.forget_secrets.extend(forget);
                self.secret_clears.extend(cleared);
                self.tell(cx);
            }
        }
    }

    /// Reads the file and the saved secrets again, off the main thread and
    /// never beside a save.
    fn reread(&mut self, cx: &mut Context<Self>) {
        if self.loading.is_some() || self.told.rereading {
            return;
        }
        let Some(store) = self.store.clone() else { return };
        self.told.rereading = true;
        let saves = self.saves.clone();
        let read = cx.background_spawn(async move { saves.alone(|| store.load_profiles()) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| this.reread_ended(read, cx));
        })
        .detach();
    }

    /// Those the window doesn't have join it; its own stay as they are, and
    /// none it removed comes back.
    fn reread_ended(&mut self, read: anyhow::Result<Vec<ConnectionProfile>>, cx: &mut Context<Self>) {
        self.told.rereading = false;
        match read {
            Ok(all) => {
                self.load_error = self.store.as_ref().and_then(|s| s.keychain_error()).map(|e| keychain_failure(&e));
                if self.told.save_failed.is_none() {
                    self.told.connections = None;
                }
                let new: Vec<ConnectionProfile> =
                    all.into_iter().filter(|p| self.profile(p.id).is_none() && !self.told.removed.contains(&p.id)).collect();
                if !new.is_empty() {
                    for profile in new {
                        self.profiles.push(profile);
                    }
                    self.sync_groups();
                    cx.emit(ProfileEvent::Changed);
                }
            }
            Err(e) => {
                if self.told.save_failed.is_none() {
                    self.told.connections = Some(format!("Couldn’t read saved connections: {}", jnana_ui::error_words(&e)).into());
                }
            }
        }
        self.tell(cx);
    }
}
