//! The trouble with the saved file as [`ProfileStore`] tells it, and Try
//! again and Hide, over throwaway folders and made-up entries.
//!
//! Not here: the file itself (`jnana_db`'s `connections_file` tests).

use std::path::{Path, PathBuf};

use gpui_kit::{Entity, TestAppContext};
use jnana_db::store::{ConnectionsTrouble, FileWhy, PasswordStorage};
use jnana_db::{ConnectionProfile, Engine, Store};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::profiles::{ProfileStore, install};

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jnana-trouble-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    dir
}

/// A run of Jnana over `dir`, its first load done; no keychain.
fn start(dir: &Path, cx: &mut TestAppContext) -> Entity<ProfileStore> {
    let store = Store::at(dir).with_password_storage(PasswordStorage::File);
    let profiles = cx.update(|cx| install(cx, Some(store)));
    cx.run_until_parked();
    profiles
}

fn named(name: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = name.into();
    p.host = "db.invalid".into();
    p.database = name.into();
    p
}

fn value(p: &ConnectionProfile) -> Value {
    serde_json::to_value(p).expect("json")
}

fn unreadable(p: &ConnectionProfile) -> Value {
    json!({ "id": p.id, "name": p.name, "engine": "made-up-engine" })
}

fn write(dir: &Path, entries: &[Value]) {
    std::fs::write(dir.join("connections.json"), serde_json::to_vec(entries).expect("json")).expect("written");
}

fn in_file(dir: &Path) -> Vec<String> {
    let all: Vec<Value> = serde_json::from_slice(&std::fs::read(dir.join("connections.json")).expect("the file")).expect("a list");
    all.iter().map(|e| e["name"].as_str().unwrap_or_default().to_string()).collect()
}

fn listed(profiles: &Entity<ProfileStore>, cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| profiles.read(cx).profiles().iter().map(|p| p.name.clone()).collect())
}

fn trouble(profiles: &Entity<ProfileStore>, cx: &mut TestAppContext) -> Option<ConnectionsTrouble> {
    cx.update(|cx| profiles.read(cx).trouble().cloned())
}

fn save(profiles: &Entity<ProfileStore>, p: ConnectionProfile, cx: &mut TestAppContext) {
    cx.update(|cx| profiles.update(cx, |s, cx| s.save(p, cx)));
    cx.run_until_parked();
}

fn try_again(profiles: &Entity<ProfileStore>, cx: &mut TestAppContext) {
    cx.update(|cx| profiles.update(cx, |s, cx| s.try_again(cx)));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn try_again_after_mending_joins_the_list_and_keeps_what_was_added(cx: &mut TestAppContext) {
    let dir = folder();
    let (good, billing) = (named("Good"), named("Billing"));
    write(&dir, &[value(&good), unreadable(&billing)]);
    let profiles = start(&dir, cx);
    assert_eq!(trouble(&profiles, cx), Some(ConnectionsTrouble::SomeUnread { names: vec![Some("Billing".into())] }));
    save(&profiles, named("Added"), cx);

    let mut entries: Vec<Value> = serde_json::from_slice(&std::fs::read(dir.join("connections.json")).expect("read")).expect("a list");
    entries[1] = value(&billing);
    write(&dir, &entries);
    try_again(&profiles, cx);

    assert_eq!(listed(&profiles, cx), ["Good", "Added", "Billing"]);
    assert_eq!(trouble(&profiles, cx), None);
}

#[gpui_kit::test]
fn a_deleted_connection_doesnt_come_back(cx: &mut TestAppContext) {
    let dir = folder();
    let (gone, billing) = (named("Gone"), named("Billing"));
    write(&dir, &[value(&gone), unreadable(&billing)]);
    let profiles = start(&dir, cx);
    cx.update(|cx| profiles.update(cx, |s, cx| s.take_back(gone.id, cx)));
    cx.run_until_parked();

    // Another process wrote it back.
    write(&dir, &[value(&gone), value(&billing)]);
    try_again(&profiles, cx);
    assert_eq!(listed(&profiles, cx), ["Billing"]);
}

#[gpui_kit::test]
fn a_save_after_a_mended_file_keeps_all_of_it(cx: &mut TestAppContext) {
    let dir = folder();
    std::fs::write(dir.join("connections.json"), "[\n  oops\n]").expect("written");
    let profiles = start(&dir, cx);
    assert_eq!(trouble(&profiles, cx), Some(ConnectionsTrouble::Damaged { line: 2 }));

    // Mended by hand, and saved over without Try again.
    write(&dir, &[value(&named("Mended"))]);
    save(&profiles, named("Added"), cx);
    let mut names = in_file(&dir);
    names.sort();
    assert_eq!(names, ["Added", "Mended"]);
    assert_eq!(listed(&profiles, cx), ["Added", "Mended"]);
    assert_eq!(trouble(&profiles, cx), None);
}

#[gpui_kit::test]
fn a_save_that_failed_is_tried_again(cx: &mut TestAppContext) {
    let dir = folder();
    // A folder where the file belongs: neither read nor written, root or not.
    std::fs::create_dir(dir.join("connections.json")).expect("a folder");
    let profiles = start(&dir, cx);
    assert!(matches!(trouble(&profiles, cx), Some(ConnectionsTrouble::Unreadable(FileWhy::Other(_)))));
    save(&profiles, named("Added"), cx);
    assert!(matches!(trouble(&profiles, cx), Some(ConnectionsTrouble::NotSaved(FileWhy::Other(_)))));
    cx.update(|cx| {
        profiles.update(cx, |s, cx| s.hide_trouble(cx));
        let s = profiles.read(cx);
        assert!(s.trouble().is_some(), "not to be hidden");
        assert!(s.store_error().is_some_and(|e| e.contains("Couldn’t save connections")));
    });

    std::fs::remove_dir(dir.join("connections.json")).expect("removed");
    try_again(&profiles, cx);
    assert_eq!(trouble(&profiles, cx), None);
    assert_eq!(in_file(&dir), ["Added"]);
    cx.update(|cx| assert_eq!(profiles.read(cx).store_error(), None));
}

#[gpui_kit::test]
fn a_hidden_copy_stays_hidden_in_the_next_run(cx: &mut TestAppContext) {
    let dir = folder();
    std::fs::write(dir.join("connections.json"), "not json").expect("written");
    let profiles = start(&dir, cx);
    save(&profiles, named("Added"), cx);
    let copy = "connections-unreadable.json";
    let kept = Some(ConnectionsTrouble::KeptBeside { copy: copy.into() });
    assert_eq!(trouble(&profiles, cx), kept);
    cx.update(|cx| assert_eq!(profiles.read(cx).connections_file(), Some(dir.join(copy))));
    try_again(&profiles, cx);
    assert_eq!(trouble(&profiles, cx), kept, "nothing to read again");

    let next = start(&dir, cx);
    assert_eq!(trouble(&next, cx), kept, "told until hidden");
    cx.update(|cx| next.update(cx, |s, cx| s.hide_trouble(cx)));
    assert_eq!(trouble(&next, cx), None, "at once");
    cx.run_until_parked();
    let after = start(&dir, cx);
    assert_eq!(trouble(&after, cx), None);
    cx.update(|cx| assert_eq!(after.read(cx).connections_file(), Some(dir.join("connections.json"))));
}

#[gpui_kit::test]
fn a_groups_file_with_an_unknown_line_is_copied_before_it_is_replaced(cx: &mut TestAppContext) {
    let dir = folder();
    let old = "group kept\ncolour kept red\n";
    std::fs::write(dir.join("groups.txt"), old).expect("written");
    let profiles = start(&dir, cx);
    cx.update(|cx| profiles.update(cx, |s, cx| s.add_group("new", cx)));
    assert_eq!(std::fs::read_to_string(dir.join("groups-unreadable.txt")).expect("the copy"), old);
    assert_eq!(std::fs::read_to_string(dir.join("groups.txt")).expect("the file"), "group kept\ngroup new\n");
}

#[gpui_kit::test]
fn hidden_unread_entries_come_back_next_run(cx: &mut TestAppContext) {
    let dir = folder();
    write(&dir, &[unreadable(&named("Billing"))]);
    let profiles = start(&dir, cx);
    cx.update(|cx| profiles.update(cx, |s, cx| s.hide_trouble(cx)));
    assert_eq!(trouble(&profiles, cx), None);
    save(&profiles, named("Added"), cx);
    assert_eq!(trouble(&profiles, cx), None, "hidden for this run");
    let next = start(&dir, cx);
    assert!(matches!(trouble(&next, cx), Some(ConnectionsTrouble::SomeUnread { .. })));
}
