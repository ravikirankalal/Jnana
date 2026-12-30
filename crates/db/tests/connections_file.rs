//! What Jnana can't read in `connections.json` is never lost: an entry is
//! written back by every save, a whole file is kept beside itself. Throwaway
//! folders and made-up entries.
//!
//! Not here: the window's side of it (`jnana-connections`).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use jnana_db::store::{ConnectionsTrouble, FileWhy, PasswordStorage, SecretStore};
use jnana_db::{ConnectionProfile, Engine, Store};
use serde_json::{Value, json};
use uuid::Uuid;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jnana-connections-file-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    dir
}

/// A store that never asks a keychain.
fn store(dir: &PathBuf) -> Store {
    Store::at(dir).with_password_storage(PasswordStorage::File)
}

fn named(name: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = name.into();
    p.host = "db.invalid".into();
    p
}

/// An entry no version of Jnana knows how to read.
fn unreadable(id: Uuid) -> Value {
    json!({ "id": id, "name": "from a newer Jnana", "engine": "made-up-engine", "password": "made-up-secret", "new_setting": [1, 2] })
}

fn write(dir: &PathBuf, entries: &[Value]) {
    std::fs::write(dir.join("connections.json"), serde_json::to_vec_pretty(entries).expect("json")).expect("written");
}

fn entries(dir: &PathBuf) -> Vec<Value> {
    serde_json::from_slice(&std::fs::read(dir.join("connections.json")).expect("the file")).expect("a list")
}

fn value(p: &ConnectionProfile) -> Value {
    serde_json::to_value(p).expect("json")
}

fn names(profiles: &[ConnectionProfile]) -> Vec<&str> {
    profiles.iter().map(|p| p.name.as_str()).collect()
}

/// A keychain that takes what it is given.
#[derive(Default)]
struct Taking(Mutex<HashMap<String, String>>);

impl SecretStore for Taking {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().expect("the items").get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.0.lock().expect("the items").insert(account.into(), secret.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.0.lock().expect("the items").remove(account);
        Ok(())
    }
}

/// The copy made for a newer Jnana's fields holds no password the keychain
/// has.
#[test]
fn a_copy_for_unknown_fields_keeps_no_password() {
    let dir = folder();
    let mut entry = value(&named("newer"));
    entry["password"] = json!("made-up-secret");
    entry["a_newer_setting"] = json!(true);
    write(&dir, &[entry]);
    let store = Store::at(&dir).with_secret_store(Arc::new(Taking::default()));
    let all = store.load_profiles().expect("loads");
    store.save_profiles(&all).expect("saved");
    let copy = std::fs::read_to_string(dir.join("connections-newer.json")).expect("the copy");
    assert!(copy.contains("a_newer_setting") && !copy.contains("made-up-secret"), "no password in it");
    assert_eq!(store.connections_notice(), None, "it was read: nothing to tell");
}

#[test]
fn an_entry_that_cant_be_read_is_kept_by_every_save() {
    let dir = folder();
    let (first, last, bad) = (named("first"), named("last"), unreadable(Uuid::new_v4()));
    write(&dir, &[value(&first), bad.clone(), value(&last)]);
    let store = store(&dir);
    assert_eq!(names(&store.load_profiles().expect("loads")), ["first", "last"]);
    assert_eq!(
        store.connections_notice().as_deref(),
        Some("1 saved connection couldn’t be read. It is kept in connections.json.")
    );

    store.upsert_profile(named("new")).expect("saved");
    let written = entries(&dir);
    assert_eq!(written.len(), 4);
    assert_eq!(written[1], bad, "as it was, where it was");
    let again = self::store(&dir);
    assert_eq!(names(&again.load_profiles().expect("loads")), ["first", "last", "new"]);

    again.delete_profile(first.id).expect("deleted");
    assert!(entries(&dir).contains(&bad));
    assert!(again.connections_notice().is_some(), "still true after a save");
}

#[derive(Default)]
struct MemKeychain(Mutex<HashMap<String, String>>);

impl SecretStore for MemKeychain {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().expect("lock").get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.0.lock().expect("lock").insert(account.into(), secret.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.0.lock().expect("lock").remove(account);
        Ok(())
    }
}

#[test]
fn an_unread_entrys_saved_secret_stays_in_the_keychain() {
    let dir = folder();
    let id = Uuid::new_v4();
    let good = named("good");
    write(&dir, &[value(&good), unreadable(id)]);
    let keychain = Arc::new(MemKeychain::default());
    let item = json!({ "version": 1, "secrets": { id.to_string(): "made-up-saved" } });
    keychain.set("saved-passwords", &item.to_string()).expect("set");
    let store = Store::at(&dir).with_secret_store(keychain.clone());

    let mut new = named("new");
    new.password = "made-up-new".into();
    store.upsert_profile(new).expect("saved");
    store.delete_profile(good.id).expect("deleted");
    // Not a connection this version has: removing it removes nothing.
    store.delete_profile(id).expect("nothing to delete");

    let item: Value = serde_json::from_str(&keychain.get("saved-passwords").expect("get").expect("the item")).expect("json");
    assert_eq!(item["secrets"][id.to_string()], json!("made-up-saved"));
    assert!(entries(&dir).iter().any(|e| e["id"] == json!(id)));
}

#[test]
fn a_file_that_cant_be_read_is_kept_beside_it_before_it_is_replaced() {
    let dir = folder();
    let old = br#"[{"name": "cut off", "password": "made-up-secret"#;
    std::fs::write(dir.join("connections.json"), old).expect("written");
    let store = store(&dir);
    let why = format!("{:#}", store.load_profiles().expect_err("not a list"));
    assert!(!why.contains("made-up-secret"), "{why}");
    assert!(!dir.join("connections-unreadable.json").exists(), "reading changes nothing");

    store.save_profiles(&[named("new")]).expect("saved");
    let kept = dir.join("connections-unreadable.json");
    assert_eq!(std::fs::read(&kept).expect("the copy"), old);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&kept).expect("metadata").permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(entries(&dir).len(), 1);
    assert_eq!(
        store.connections_notice().as_deref(),
        Some("connections.json couldn’t be read. The old file is kept beside it as connections-unreadable.json.")
    );

    store.save_profiles(&[named("newer")]).expect("saved");
    assert!(!dir.join("connections-unreadable-2.json").exists());

    // Broken again: the first copy stays.
    std::fs::write(dir.join("connections.json"), br#""made-up-secret""#).expect("written");
    let why = format!("{:#}", store.load_profiles().expect_err("not a list"));
    assert!(!why.contains("made-up-secret"), "{why}");
    store.save_profiles(&[named("newest")]).expect("saved");
    assert_eq!(std::fs::read(&kept).expect("the first copy"), old);
    assert!(dir.join("connections-unreadable-2.json").exists());
}

#[test]
fn nothing_is_written_when_the_old_file_cant_be_kept() {
    let dir = folder();
    // A folder where the file belongs: it can be neither read nor copied.
    std::fs::create_dir(dir.join("connections.json")).expect("a folder");
    let why = format!("{:#}", store(&dir).save_profiles(&[named("new")]).expect_err("not saved"));
    assert!(why.contains("couldn’t be kept"), "{why}");
    assert!(dir.join("connections.json").is_dir());
}

#[test]
fn an_entry_mended_while_jnana_runs_is_not_dropped() {
    let dir = folder();
    let mended = named("mended");
    write(&dir, &[unreadable(mended.id)]);
    let store = store(&dir);
    assert!(store.load_profiles().expect("loads").is_empty());

    write(&dir, &[value(&mended)]);
    store.save_profiles_keeping(&[named("new")], &[], &BTreeSet::new()).expect("saved");
    let written = entries(&dir);
    assert_eq!(written.len(), 2);
    assert_eq!(written[0], value(&mended));
    assert_eq!(store.connections_notice(), None);

    // Removed by the user, it goes.
    store.save_profiles_keeping(&[], &[], &BTreeSet::from([mended.id])).expect("saved");
    assert!(!entries(&dir).contains(&value(&mended)));
}

#[test]
fn the_trouble_is_told_gravest_first_with_the_unread_ones_named() {
    let dir = folder();
    let id = Uuid::new_v4();
    let mut nameless = unreadable(Uuid::new_v4());
    nameless["name"] = json!("  ");
    let mut billing = unreadable(id);
    billing["name"] = json!(" Billing ");
    write(&dir, &[billing, nameless]);
    std::fs::write(dir.join("connections-unreadable.json"), "old").expect("a copy from before");
    let store = store(&dir);
    store.listed_profiles().expect("reads");
    assert_eq!(
        store.connections_trouble(),
        [
            ConnectionsTrouble::SomeUnread { names: vec![Some("Billing".into()), None] },
            ConnectionsTrouble::KeptBeside { copy: "connections-unreadable.json".into() },
        ]
    );
}

#[test]
fn a_damaged_file_is_told_with_its_line_and_the_copy_until_hidden() {
    let dir = folder();
    std::fs::write(dir.join("connections.json"), "[\n  oops\n]").expect("written");
    let store = store(&dir);
    store.listed_profiles().expect_err("damaged");
    assert_eq!(store.connections_trouble(), [ConnectionsTrouble::Damaged { line: 2 }]);

    store.save_profiles(&[named("new")]).expect("saved");
    let kept = [ConnectionsTrouble::KeptBeside { copy: "connections-unreadable.json".into() }];
    assert_eq!(store.connections_trouble(), kept);
    let restarted = self::store(&dir);
    restarted.listed_profiles().expect("reads");
    assert_eq!(restarted.connections_trouble(), kept, "until hidden, restarts and all");

    restarted.hide_copies().expect("hidden");
    assert_eq!(restarted.connections_trouble(), []);
    let again = self::store(&dir);
    again.listed_profiles().expect("reads");
    assert_eq!(again.connections_trouble(), []);
    assert!(dir.join("connections-unreadable.json").exists(), "the copy stays");

    // The same breakage once more is news.
    std::fs::write(dir.join("connections.json"), "[\n  oops\n]").expect("written");
    again.save_profiles(&[named("newer")]).expect("saved");
    assert_eq!(again.connections_trouble(), kept);
}

/// A file its permissions refuse; false where they refuse nothing (root).
#[cfg(unix)]
fn refuse(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    std::fs::read(path).is_err()
}

#[cfg(unix)]
#[test]
fn a_file_that_may_not_be_read_is_not_replaced() {
    let dir = folder();
    write(&dir, &[value(&named("mine"))]);
    if !refuse(&dir.join("connections.json")) {
        eprintln!("skipped: permissions don't bind this user");
        return;
    }
    let store = store(&dir);
    store.listed_profiles().expect_err("refused");
    assert_eq!(store.connections_trouble(), [ConnectionsTrouble::Unreadable(FileWhy::NotAllowed)]);
    let error = store.save_profiles(&[named("new")]).expect_err("can't be kept, so not saved");
    assert_eq!(FileWhy::of(&error), FileWhy::NotAllowed);
}

#[test]
fn why_a_save_failed_is_read_from_the_systems_error() {
    let of = |kind: std::io::ErrorKind| FileWhy::of(&anyhow::Error::new(std::io::Error::from(kind)).context("replacing"));
    assert_eq!(of(std::io::ErrorKind::StorageFull), FileWhy::DiskFull);
    assert_eq!(of(std::io::ErrorKind::PermissionDenied), FileWhy::NotAllowed);
    assert!(matches!(of(std::io::ErrorKind::Interrupted), FileWhy::Other(_)));
}

#[test]
fn an_entry_that_became_unreadable_stands_and_the_change_is_said_not_saved() {
    let dir = folder();
    let mut mine = named("mine");
    write(&dir, &[value(&mine)]);
    let store = store(&dir);
    store.load_profiles().expect("loads");

    // A newer Jnana rewrote it meanwhile.
    let theirs = unreadable(mine.id);
    write(&dir, &[theirs.clone()]);
    mine.name = "renamed".into();
    store.save_profiles(&[mine]).expect("saved");
    assert_eq!(entries(&dir), [theirs]);
    assert!(store.connections_notice().is_some_and(|n| n.ends_with("Changes to renamed weren’t saved.")));
}
