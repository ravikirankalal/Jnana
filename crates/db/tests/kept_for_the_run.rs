//! A keychain that refuses, where passwords are then kept for the run only:
//! none reaches the file, an older file's are not lost, and they move into
//! the keychain once it is allowed.
//!
//! Not here: the file as the fallback (`store`'s own tests).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use jnana_db::store::{PasswordStorage, SecretStore, Store, vault};
use jnana_db::{ConnectionProfile, Engine};

#[derive(Default)]
struct Keychain {
    allowed: AtomicBool,
    items: Mutex<HashMap<String, String>>,
    writes: AtomicUsize,
}

impl SecretStore for Keychain {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        if !self.allowed.load(Ordering::SeqCst) {
            return Err("User interaction is not allowed.".into());
        }
        Ok(self.items.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        if !self.allowed.load(Ordering::SeqCst) {
            return Err("User interaction is not allowed.".into());
        }
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.items.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.items.lock().unwrap().remove(account);
        Ok(())
    }
}

fn folder() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("jnana-run-only-{}", uuid::Uuid::new_v4().simple()))
}

fn profile(password: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "made up".into();
    p.password = password.into();
    p
}

#[test]
fn a_refused_password_stays_in_memory_and_moves_when_allowed() {
    let dir = folder();
    let keychain = Arc::new(Keychain::default());
    let store = Store::at(&dir).with_secret_store(keychain.clone()).keeping_refused_for_the_run(true);
    assert_eq!(store.password_storage(), PasswordStorage::ThisRun);
    store.save_profiles(&[profile("made-up-secret")]).unwrap();
    let file = std::fs::read_to_string(store.connections_path()).unwrap();
    assert!(!file.contains("made-up-secret"));
    assert_eq!(store.load_profiles().unwrap()[0].password, "made-up-secret", "for this run");

    keychain.allowed.store(true, Ordering::SeqCst);
    assert!(store.retry_keychain());
    assert_eq!(store.load_profiles().unwrap()[0].password, "made-up-secret");
    let item = keychain.items.lock().unwrap().get(vault::VAULT_ACCOUNT).cloned().unwrap();
    assert!(item.contains("made-up-secret"));
    assert!(!std::fs::read_to_string(store.connections_path()).unwrap().contains("made-up-secret"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_password_already_in_the_file_is_not_lost() {
    let dir = folder();
    Store::at(&dir).with_password_storage(PasswordStorage::File).save_profiles(&[profile("older-secret")]).unwrap();
    let keychain = Arc::new(Keychain::default());
    let store = Store::at(&dir).with_secret_store(keychain.clone()).keeping_refused_for_the_run(true);
    let mut all = store.load_profiles().unwrap();
    assert_eq!(all[0].password, "older-secret");
    all[0].name = "renamed".into();
    store.save_profiles(&all).unwrap();
    assert!(std::fs::read_to_string(store.connections_path()).unwrap().contains("older-secret"));

    keychain.allowed.store(true, Ordering::SeqCst);
    assert!(store.retry_keychain());
    assert_eq!(store.load_profiles().unwrap()[0].password, "older-secret");
    assert!(!std::fs::read_to_string(store.connections_path()).unwrap().contains("older-secret"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn no_keychain_item_before_there_is_a_password() {
    let dir = folder();
    let keychain = Arc::new(Keychain::default());
    keychain.allowed.store(true, Ordering::SeqCst);
    let store = Store::at(&dir).with_secret_store(keychain.clone());
    store.save_profiles(&[profile("")]).unwrap();
    store.load_profiles().unwrap();
    assert_eq!(keychain.writes.load(Ordering::SeqCst), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}
