//! The whole path through the public API, with the macOS tools faked.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

use jnana_update::{Blocked, Release, StageError, System, Version, check, downloaded, install, locate, stage};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};

/// Serves `files` by URL. A "zip" is just the version inside it.
#[derive(Default)]
struct Fake {
    files: HashMap<String, Vec<u8>>,
}

fn bundle(app: &Path, version: &str) -> io::Result<()> {
    fs::create_dir_all(app.join("Contents/MacOS"))?;
    fs::write(app.join("Contents/MacOS/Jnana"), version)?;
    fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<key>CFBundleIdentifier</key><string>dev.jnana.app</string>\n\
             <key>CFBundleVersion</key><string>{version}</string>"
        ),
    )
}

impl System for Fake {
    fn fetch(&self, url: &str, dest: &Path) -> io::Result<()> {
        let key = if url.starts_with("https://api.github.com/") { "list" } else { url };
        let bytes = self.files.get(key).ok_or_else(|| io::Error::other("404"))?;
        fs::write(dest, bytes)
    }
    fn unzip(&self, zip: &Path, into: &Path) -> io::Result<()> {
        bundle(&into.join("Jnana.app"), &fs::read_to_string(zip)?)
    }
    fn verify_signature(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
    fn copy_bundle(&self, from: &Path, to: &Path) -> io::Result<()> {
        bundle(to, &fs::read_to_string(from.join("Contents/MacOS/Jnana"))?)
    }
    fn open_after_exit(&self, _: u32, _: &Path) -> io::Result<()> {
        Ok(())
    }
}

fn pair() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

fn public() -> [u8; 32] {
    pair().public_key().as_ref().try_into().unwrap()
}

/// A signed release of `version`, served by `fake`.
fn publish(fake: &mut Fake, version: &str) -> Release {
    let zip = version.as_bytes().to_vec();
    let sha: String = Sha256::digest(&zip).iter().map(|b| format!("{b:02x}")).collect();
    let manifest = format!("version={version}\narch=arm64\nsha256={sha}\n").into_bytes();
    let release = Release {
        version: Version::parse(version).unwrap(),
        page: String::new(),
        zip_url: format!("{version}/zip"),
        zip_size: None,
        manifest_url: format!("{version}/manifest"),
        signature_url: format!("{version}/sig"),
    };
    fake.files.insert(release.signature_url.clone(), pair().sign(&manifest).as_ref().to_vec());
    fake.files.insert(release.manifest_url.clone(), manifest);
    fake.files.insert(release.zip_url.clone(), zip);
    release
}

fn listed(version: &str, signed: bool) -> serde_json::Value {
    let zip = format!("Jnana-{version}-macos-arm64.zip");
    let mut names = vec![zip.clone()];
    if signed {
        let manifest = format!("Jnana-{version}-macos-arm64.update");
        names.extend([manifest.clone(), format!("{manifest}.sig")]);
    }
    let assets: Vec<_> =
        names.iter().map(|n| serde_json::json!({ "name": n, "browser_download_url": n })).collect();
    serde_json::json!({ "tag_name": format!("v{version}"), "html_url": "page", "assets": assets })
}

#[test]
fn only_a_newer_signed_release_is_offered_and_numbers_compare_as_numbers() {
    let work = tempfile::tempdir().unwrap();
    let mut fake = Fake::default();
    let list = serde_json::json!([
        listed("0.1.0-alpha.21", false),
        listed("0.1.0-alpha.9", true),
        listed("0.1.0-alpha.20", true),
    ]);
    fake.files.insert("list".into(), list.to_string().into_bytes());
    let newest = |current: &str| {
        check(&fake, &Version::parse(current).unwrap(), "arm64", work.path()).unwrap().map(|r| r.version.to_string())
    };
    assert_eq!(newest("0.1.0-alpha.17").as_deref(), Some("0.1.0-alpha.20"));
    assert_eq!(newest("0.1.0-alpha.20"), None);
}

#[test]
fn a_genuine_release_replaces_the_installed_app() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("Applications/Jnana.app");
    bundle(&app, "0.1.0-alpha.17").unwrap();
    let mut fake = Fake::default();
    let release = publish(&mut fake, "0.1.0-alpha.18");

    let updates = root.path().join("updates");
    // Told once the whole zip is here, so its checks are what comes next.
    let at_checking = std::cell::RefCell::new(Vec::new());
    let checking = || at_checking.borrow_mut().push(downloaded(&updates, &release.version));
    let staged = stage(&fake, &public(), &release, "arm64", &updates, &checking).unwrap();
    assert_eq!(*at_checking.borrow(), ["0.1.0-alpha.18".len() as u64]);
    assert_eq!(downloaded(&updates, &release.version), 0, "the zip is gone once unpacked");
    let found = locate(&app.join("Contents/MacOS/Jnana")).unwrap();
    install(&fake, &staged, &found).unwrap();

    assert_eq!(fs::read_to_string(app.join("Contents/MacOS/Jnana")).unwrap(), "0.1.0-alpha.18");
    let beside: Vec<_> = fs::read_dir(app.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(beside, ["Jnana.app"]);
}

#[test]
fn a_release_that_is_not_genuine_is_refused_and_its_download_deleted() {
    let root = tempfile::tempdir().unwrap();
    let updates = root.path().join("updates");
    let mut fake = Fake::default();
    let release = publish(&mut fake, "0.1.0-alpha.18");
    let refused = |fake: &Fake, release: &Release| {
        let error = stage(fake, &public(), release, "arm64", &updates, &|| {}).unwrap_err();
        assert!(!updates.join(release.version.to_string()).exists());
        error
    };

    fake.files.insert(release.zip_url.clone(), b"something else".to_vec());
    assert!(matches!(refused(&fake, &release), StageError::Checksum));

    fake.files.insert(release.signature_url.clone(), vec![0; 64]);
    assert!(matches!(refused(&fake, &release), StageError::Signature));

    // An older signed manifest offered as a newer release.
    let old = publish(&mut fake, "0.1.0-alpha.16");
    let replayed = Release { version: Version::parse("0.1.0-alpha.19").unwrap(), ..old };
    assert!(matches!(refused(&fake, &replayed), StageError::Manifest));
}

#[test]
fn the_zips_size_is_read_from_the_release_when_it_says() {
    let work = tempfile::tempdir().unwrap();
    let mut fake = Fake::default();
    let current = Version::parse("0.1.0-alpha.1").unwrap();
    let mut offered = |release: serde_json::Value| {
        fake.files.insert("list".into(), serde_json::json!([release]).to_string().into_bytes());
        check(&fake, &current, "arm64", work.path()).unwrap().expect("offered").zip_size
    };
    let mut release = listed("0.1.0-alpha.20", true);
    assert_eq!(offered(release.clone()), None);
    release["assets"][0]["size"] = 42_700_000.into();
    assert_eq!(offered(release), Some(42_700_000));
}

#[test]
fn a_copy_that_cannot_be_replaced_says_why() {
    let exe = |p: &str| locate(Path::new(p));
    assert_eq!(exe("/home/me/jnana/target/debug/jnana"), Err(Blocked::NotBundled));
    assert_eq!(
        exe("/private/var/folders/x/AppTranslocation/1/d/Jnana.app/Contents/MacOS/Jnana"),
        Err(Blocked::Translocated)
    );
    assert!(matches!(exe("/nowhere/Jnana.app/Contents/MacOS/Jnana"), Err(Blocked::NotWritable(_))));
}
