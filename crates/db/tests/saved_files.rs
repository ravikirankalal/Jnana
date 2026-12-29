//! A saved file that can't be read is never emptied by the next save: what
//! reads is kept, and a copy stands beside it first. Throwaway folders and
//! made-up entries.
//!
//! Not here: `connections.json` (`connections_file.rs`).

use std::path::PathBuf;

use jnana_db::files::{self, FileWhy};
use jnana_db::store::PasswordStorage;
use jnana_db::{Preferences, Store};
use serde_json::{Value, json};
use uuid::Uuid;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jnana-saved-files-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    dir
}

fn store(dir: &PathBuf) -> Store {
    Store::at(dir).with_password_storage(PasswordStorage::File)
}

fn read(path: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).expect("the file")).expect("json")
}

#[test]
fn one_bad_favorite_costs_neither_the_others_nor_itself() {
    let dir = folder();
    let store = store(&dir);
    let path = store.favorites_path();
    let favorite = |name: &str, kind: &str| json!({ "connection": Uuid::nil(), "schema": "s", "name": name, "kind": kind });
    let old = json!({ "favorites": [favorite("first", "table"), favorite("odd", "made-up-kind"), favorite("last", "view")] });
    std::fs::write(&path, old.to_string()).expect("written");

    let favorites = store.load_favorites().expect("what reads");
    assert!(files::news_of(&path).is_some_and(|n| n.unread && n.kept.is_none()));
    store.save_favorites(&favorites).expect("saved");

    let written = read(&path);
    let names: Vec<&str> = written["favorites"].as_array().expect("a list").iter().filter_map(|f| f["name"].as_str()).collect();
    assert_eq!(names, ["first", "last"]);
    assert_eq!(read(&dir.join("favorites-unreadable.json")), old);
    let news = files::news_of(&path).expect("still told");
    assert_eq!((news.unread, news.kept.as_deref()), (false, Some("favorites-unreadable.json")));
}

#[test]
fn one_bad_preference_leaves_the_others() {
    let dir = folder();
    let store = store(&dir);
    let path = store.preferences_path();
    std::fs::write(&path, r#"{"row_limit": 250, "theme": "made-up-theme"}"#).expect("written");
    let prefs = store.load_preferences().expect("what reads");
    assert_eq!(prefs.row_limit, 250);
    assert_eq!(prefs.theme, Preferences::default().theme);
    store.save_preferences(&prefs).expect("saved");
    assert!(dir.join("preferences-unreadable.json").exists());
}

#[test]
fn a_file_that_is_not_json_is_copied_before_it_is_replaced() {
    let dir = folder();
    let store = store(&dir);
    type Save = fn(&Store) -> anyhow::Result<()>;
    let all: [(PathBuf, Save); 4] = [
        (store.links_path(), |s| s.save_links(&Default::default())),
        (store.column_pins_path(), |s| s.save_column_pins(&Default::default())),
        (store.favorites_path(), |s| s.save_favorites(&Default::default())),
        (store.preferences_path(), |s| s.save_preferences(&Default::default())),
    ];
    for (path, save) in all {
        std::fs::write(&path, "{ cut off").expect("written");
        save(&store).expect("saved");
        let name = path.file_stem().expect("a name").to_string_lossy().into_owned();
        let copy = dir.join(format!("{name}-unreadable.json"));
        assert_eq!(std::fs::read_to_string(&copy).expect("the copy"), "{ cut off", "{name}");
        read(&path);
    }
}

/// A newer Jnana's fields parse here, and writing back would drop them: the
/// file is copied first, once a run. A file of today's fields is not.
#[test]
fn fields_a_save_would_drop_are_copied_first() {
    let dir = folder();
    let store = store(&dir);
    let path = store.preferences_path();
    // A name of its own: it is not a damaged file's.
    let copy = dir.join("preferences-newer.json");
    store.save_preferences(&Preferences::default()).expect("saved");
    store.save_preferences(&Preferences::default()).expect("saved again");
    assert!(!copy.exists(), "nothing would be lost");

    let mut newer = read(&path);
    newer["made_up_setting"] = json!(7);
    std::fs::write(&path, newer.to_string()).expect("written");
    let prefs = store.load_preferences().expect("it reads");
    store.save_preferences(&prefs).expect("saved");
    assert_eq!(read(&copy), newer);
    assert_eq!(files::news_of(&path), None, "it was read: nothing to tell");

    std::fs::write(&path, newer.to_string()).expect("written again");
    store.save_preferences(&prefs).expect("saved");
    assert!(!dir.join("preferences-newer-2.json").exists(), "once a run");
}

/// Ten copies stay, the first always among them, and there is no number at
/// which saving stops.
#[test]
fn only_the_newest_ten_copies_are_kept() {
    let dir = folder();
    let path = dir.join("notes.json");
    for n in 0..25 {
        std::fs::write(&path, format!("broken {n}")).expect("written");
        files::save(&path, |_| false, || files::replace(&path, b"{}")).expect("saved");
    }
    let mut kept: Vec<String> = std::fs::read_dir(&dir)
        .expect("the folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("notes-unreadable"))
        .collect();
    kept.sort();
    assert_eq!(kept.len(), 10, "{kept:?}");
    assert_eq!(std::fs::read_to_string(dir.join("notes-unreadable-25.json")).expect("the newest"), "broken 24");
    assert_eq!(std::fs::read_to_string(dir.join("notes-unreadable.json")).expect("the first"), "broken 0");
}

#[test]
fn a_save_that_fails_is_a_fact_until_one_works() {
    let dir = folder();
    let path = dir.join("notes.txt");
    // A folder where the file belongs: it can be neither copied nor written.
    std::fs::create_dir(&path).expect("a folder");
    let save = |text: &str| files::save(&path, |_| true, || files::replace(&path, text.as_bytes()));
    save("one").expect_err("not saved");
    assert!(files::news_of(&path).is_some_and(|n| matches!(n.not_saved, Some(FileWhy::Other(_)))));
    assert!(files::news().iter().any(|n| n.path == path));

    std::fs::remove_dir(&path).expect("removed");
    save("two").expect("saved");
    assert_eq!(files::news_of(&path), None);
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), "two");
}
