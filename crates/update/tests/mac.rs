//! The update path with the real macOS tools (`ditto`, `codesign`, `open`):
//! a signed bundle is zipped, staged, swapped over an older one and opened.
//! Only the download is replaced, by a copy of local files.
//!
//! Not here: the same path on any OS with faked tools (update.rs) or `curl`
//! against a published release.
#![cfg(target_os = "macos")]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use jnana_update::{MacSystem, Release, System, Version, install, locate, stage};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};

struct LocalFiles(PathBuf);

impl System for LocalFiles {
    fn fetch(&self, url: &str, dest: &Path) -> io::Result<()> {
        fs::copy(self.0.join(url), dest).map(drop)
    }
    fn unzip(&self, zip: &Path, into: &Path) -> io::Result<()> {
        MacSystem.unzip(zip, into)
    }
    fn verify_signature(&self, app: &Path) -> io::Result<()> {
        MacSystem.verify_signature(app)
    }
    fn copy_bundle(&self, from: &Path, to: &Path) -> io::Result<()> {
        MacSystem.copy_bundle(from, to)
    }
    fn open_after_exit(&self, pid: u32, app: &Path) -> io::Result<()> {
        MacSystem.open_after_exit(pid, app)
    }
}

fn run(command: &mut Command) {
    assert!(command.status().unwrap().success(), "{command:?}");
}

/// An ad-hoc signed Jnana.app whose program writes its version to `ran`.
fn bundle(app: &Path, version: &str, ran: &Path) {
    let macos = app.join("Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    let program = macos.join("Jnana");
    fs::write(&program, format!("#!/bin/sh\necho {version} > '{}'\n", ran.display())).unwrap();
    run(Command::new("/bin/chmod").arg("+x").arg(&program));
    fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n\
             <key>CFBundleIdentifier</key><string>dev.jnana.app</string>\n\
             <key>CFBundleExecutable</key><string>Jnana</string>\n\
             <key>CFBundlePackageType</key><string>APPL</string>\n\
             <key>CFBundleVersion</key><string>{version}</string>\n\
             </dict></plist>\n"
        ),
    )
    .unwrap();
    run(Command::new("/usr/bin/codesign").args(["--force", "--deep", "--sign", "-"]).arg(app));
}

#[test]
fn a_signed_bundle_replaces_the_installed_one_and_opens() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let ran = root.join("ran");
    let app = root.join("Applications/Jnana.app");
    bundle(&app, "0.1.0-alpha.1", &ran);

    let served = root.join("served");
    let new = root.join("build/Jnana.app");
    bundle(&new, "0.1.0-alpha.2", &ran);
    fs::create_dir_all(&served).unwrap();
    let zip = served.join("zip");
    run(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&new).arg(&zip));
    let sha: String = Sha256::digest(fs::read(&zip).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
    let manifest = format!("version=0.1.0-alpha.2\narch=arm64\nsha256={sha}\n");
    let pair = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
    fs::write(served.join("sig"), pair.sign(manifest.as_bytes()).as_ref()).unwrap();
    fs::write(served.join("manifest"), manifest).unwrap();
    let release = Release {
        version: Version::parse("0.1.0-alpha.2").unwrap(),
        page: String::new(),
        zip_url: "zip".into(),
        zip_size: None,
        manifest_url: "manifest".into(),
        signature_url: "sig".into(),
    };

    let system = LocalFiles(served);
    let key: [u8; 32] = pair.public_key().as_ref().try_into().unwrap();
    let staged = stage(&system, &key, &release, "arm64", &root.join("updates"), &|| {}).unwrap();
    let found = locate(&app.join("Contents/MacOS/Jnana")).unwrap();
    install(&system, &staged, &found).unwrap();
    MacSystem.verify_signature(&app).unwrap();

    // Wait for a process that ends, then open the new app.
    let mut old = Command::new("/bin/sleep").arg("1").spawn().unwrap();
    system.open_after_exit(old.id(), &app).unwrap();
    old.wait().unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    while fs::read_to_string(&ran).map(|v| v.trim() != "0.1.0-alpha.2").unwrap_or(true) {
        assert!(Instant::now() < until, "the new app did not open");
        std::thread::sleep(Duration::from_millis(200));
    }
}
