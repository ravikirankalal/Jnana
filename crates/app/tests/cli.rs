//! The command line (QA recheck 3): `jnana --version` and `-V` print the
//! version and exit, before any window or store is opened.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn version_of(flag: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_jnana"))
        .arg(flag)
        // Never the user's store, should it start after all.
        .env("JNANA_CONFIG_DIR", std::env::temp_dir().join("jnana-cli-test"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the binary starts");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("waits") {
            break status;
        }
        if begun.elapsed() > Duration::from_secs(10) {
            _ = child.kill();
            panic!("`jnana {flag}` didn't exit: it started the app");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take().expect("stdout"), &mut out).expect("reads");
    out
}

#[test]
fn version_prints_and_exits() {
    for flag in ["--version", "-V"] {
        let out = version_of(flag);
        assert_eq!(out.trim(), format!("Jnana {}", env!("CARGO_PKG_VERSION")), "{flag}");
    }
}
