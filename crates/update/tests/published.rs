//! An update from the releases really published: `curl`, GitHub, the built-in
//! key and the macOS tools, over an app that says it is `UPDATE_FROM`. Run by
//! hand on a Mac (`UPDATE_FROM=0.1.0-alpha.17 cargo test -p jnana-update
//! --test published -- --ignored`).
//!
//! Not here: the same path without the network (mac.rs, update.rs).
#![cfg(target_os = "macos")]

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use jnana_update::{MacSystem, PUBLIC_KEY, System, Version, check, install, locate, stage};

#[test]
#[ignore = "needs the network and a published release"]
fn the_newest_release_replaces_an_older_app_and_runs() {
    let current = Version::parse(&std::env::var("UPDATE_FROM").expect("UPDATE_FROM")).unwrap();
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let app = root.join("Applications/Jnana.app");
    fs::create_dir_all(app.join("Contents/MacOS")).unwrap();

    let release = check(&MacSystem, &current, "arm64", &root.join("updates"))
        .unwrap()
        .expect("a newer signed release is offered");
    println!("offered {}", release.version);
    let key = PUBLIC_KEY.unwrap();
    let staged = stage(&MacSystem, &key, &release, "arm64", &root.join("updates"), &|| {}).unwrap();
    let found = locate(&app.join("Contents/MacOS/Jnana")).unwrap();
    install(&MacSystem, &staged, &found).unwrap();

    MacSystem.verify_signature(&app).unwrap();
    let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
    assert!(plist.contains(&format!("<string>{}</string>", release.version)));
    assert_eq!(version_of(&app), format!("Jnana {}", release.version));

    // The installed app starts and is still running a little later.
    let mut running = Command::new(app.join("Contents/MacOS/Jnana"))
        .env("JNANA_CONFIG_DIR", root.join("config"))
        .env("JNANA_NO_KEYCHAIN", "1")
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(10));
    let ended = running.try_wait().unwrap();
    let _ = running.kill();
    assert!(ended.is_none(), "the updated app ended: {ended:?}");
}

/// What the installed program says it is.
fn version_of(app: &Path) -> String {
    let out = Command::new(app.join("Contents/MacOS/Jnana")).arg("--version").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}
