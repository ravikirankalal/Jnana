//! Pictures of the app's own window, at 1x, under `target/e2e/<run>/`
//! (never tracked): one per failed scenario, at most five in a run, and the
//! named states asked for with `--shots` (for a design review). Never one
//! per step.
//!
//! On Linux the window is read from the X display (`xdotool`, ImageMagick's
//! `import`); on macOS the app's own `screenshot` tool takes it.
//!
//! Not here: when a scenario names a state (`scenarios.rs`).

use std::path::{Path, PathBuf};

use crate::app::App;

/// Failures pictured in one run; after that the words alone.
const FAILURES: usize = 5;

/// The states a scenario can picture on request.
pub const STATES: [&str; 6] = ["connected", "types", "error", "table", "table-filtered", "details"];

pub struct Shots {
    dir: PathBuf,
    wanted: Vec<String>,
    failures: usize,
}

impl Shots {
    pub fn new(wanted: Vec<String>) -> Self {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/e2e")).join(format!("{stamp}-{}", std::process::id()));
        Self { dir, wanted, failures: 0 }
    }

    /// The report's line for a failed scenario's picture, while the run has
    /// any left.
    pub fn failure(&mut self, app: &mut App, name: &str) -> Option<String> {
        if self.failures >= FAILURES {
            return None;
        }
        self.failures += 1;
        Some(match self.take(app, name) {
            Ok(path) => format!("picture: {}", path.display()),
            Err(e) => format!("no picture: {e}"),
        })
    }

    /// Pictures the state `state` when it was asked for.
    pub fn state(&mut self, app: &mut App, state: &str, database: &str) -> Option<String> {
        if !self.wanted.iter().any(|w| w == state) {
            return None;
        }
        Some(match self.take(app, &format!("state-{state}-{database}")) {
            Ok(path) => format!("{state} / {database}: {}", path.display()),
            Err(e) => format!("{state} / {database}: no picture: {e}"),
        })
    }

    fn take(&self, app: &mut App, name: &str) -> anyhow::Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{name}.png"));
        capture(app, &path)?;
        anyhow::ensure!(path.is_file(), "nothing was written");
        Ok(path)
    }
}

fn run(command: &mut std::process::Command) -> anyhow::Result<String> {
    let out = command.output()?;
    anyhow::ensure!(out.status.success(), "{:?}: {}", command.get_program(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(target_os = "macos")]
fn capture(app: &mut App, path: &Path) -> anyhow::Result<()> {
    let shot = app
        .call("screenshot", serde_json::json!({ "path": path.display().to_string() }), std::time::Duration::from_secs(20))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    // The window's backing scale is 2x on Retina: bring it to 1x.
    if let Some(width) = shot["width"].as_f64() {
        run(std::process::Command::new("sips").arg("--resampleWidth").arg((width.round() as u64).to_string()).arg(path))?;
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn capture(app: &mut App, path: &Path) -> anyhow::Result<()> {
    use std::process::Command;
    // The app's own window, never the whole display.
    let ids = run(Command::new("xdotool").args(["search", "--onlyvisible", "--pid", &app.pid().to_string()]))
        .or_else(|_| run(Command::new("xdotool").args(["search", "--onlyvisible", "--name", "Jnana"])))?;
    let id = ids.lines().last().ok_or_else(|| anyhow::anyhow!("no window on the display"))?;
    run(Command::new("import").args(["-window", id, "-depth", "8"]).arg(path))?;
    Ok(())
}
