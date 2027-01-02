//! The app as a process: started with a throwaway config folder and HOME,
//! asked over its automation socket with a time limit, and ended.
//!
//! Not here: what is asked and why (`ctx.rs`, `scenarios.rs`).

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const START_WAIT: Duration = Duration::from_secs(60);
const QUIT_WAIT: Duration = Duration::from_secs(20);
/// Between two looks at a condition; never a wait by itself.
pub const POLL: Duration = Duration::from_millis(50);

pub enum CallError {
    /// The tool answered with an error.
    Tool(String),
    /// No answer within the limit: the app is not usable any more.
    Hung(Duration),
    /// The socket closed or could not be used.
    Gone(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            CallError::Tool(e) => write!(f, "{e}"),
            CallError::Hung(limit) => write!(f, "no answer in {limit:?}: the app hangs"),
            CallError::Gone(e) => write!(f, "the app is gone: {e}"),
        }
    }
}

/// A start as a new user's: discovery on, nothing of this process's
/// environment but the display, and only the made-up HOME to read.
#[derive(Clone)]
pub struct FirstUse {
    /// The app's whole PATH.
    pub path: String,
    /// Points `docker` at another computer, so this one's containers are
    /// never listed (PATH alone doesn't keep the system's client out).
    pub docker_elsewhere: bool,
}

pub struct App {
    first_use: Option<FirstUse>,
    child: Child,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next: u64,
    log: PathBuf,
    bin: PathBuf,
    dir: PathBuf,
    /// Set once an answer is missing: the stream holds a late reply.
    pub broken: bool,
}

impl App {
    /// Starts `bin` with everything it keeps under `dir`; it never looks for
    /// databases.
    pub fn start(bin: &Path, dir: &Path) -> anyhow::Result<Self> {
        Self::start_as(bin, dir, None)
    }

    /// Starts `bin` as a new user would, looking for databases in the HOME
    /// made under `dir` (`dir`/h) and nowhere of this user's.
    pub fn start_first_use(bin: &Path, dir: &Path, first_use: FirstUse) -> anyhow::Result<Self> {
        Self::start_as(bin, dir, Some(first_use))
    }

    fn start_as(bin: &Path, dir: &Path, first_use: Option<FirstUse>) -> anyhow::Result<Self> {
        let (config, home, runtime) = (dir.join("c"), dir.join("h"), dir.join("r"));
        std::fs::create_dir_all(&config)?;
        std::fs::create_dir_all(&home)?;
        std::fs::create_dir_all(&runtime)?;
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))?;
        let log = dir.join("app.log");
        let out = std::fs::File::create(&log)?;
        let mut command = Command::new(bin);
        match &first_use {
            Some(first) => {
                made_up_home(&home)?;
                command.env_clear();
                for (name, value) in std::env::vars_os() {
                    if name.to_str().is_some_and(needed_to_draw) {
                        command.env(name, value);
                    }
                }
                command.env("PATH", &first.path).env("CONTAINER_HOST", "tcp://192.0.2.1:1");
                if first.docker_elsewhere {
                    command.env("DOCKER_HOST", "tcp://192.0.2.1:2375");
                }
            }
            None => {
                command.env("JNANA_NO_DISCOVERY", "1");
            }
        }
        // A Wayland display is named within the real runtime folder.
        if let (Some(display), Some(real)) = (std::env::var_os("WAYLAND_DISPLAY"), std::env::var_os("XDG_RUNTIME_DIR")) {
            command.env("WAYLAND_DISPLAY", Path::new(&real).join(display));
        }
        command
            .env("JNANA_CONFIG_DIR", &config)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_STATE_HOME", home.join(".local/state"))
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("JNANA_NO_KEYCHAIN", "1")
            .env("JNANA_AUTOMATION", "1")
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out);
        let mut child = command.spawn()?;
        let socket = config.join("automation.sock");
        let started = Instant::now();
        let stream = loop {
            if let Ok(stream) = UnixStream::connect(&socket) {
                break stream;
            }
            if let Some(status) = child.try_wait()? {
                anyhow::bail!("the app ended at start ({status}):\n{}", tail(&log, 20));
            }
            if started.elapsed() > START_WAIT {
                let _ = child.kill();
                anyhow::bail!("no automation socket in {START_WAIT:?} (a debug build? a display?):\n{}", tail(&log, 20));
            }
            std::thread::sleep(POLL);
        };
        let writer = stream.try_clone()?;
        let mut app = Self { first_use, child, reader: BufReader::new(stream), writer, next: 0, log, bin: bin.to_path_buf(), dir: dir.to_path_buf(), broken: false };
        // The window is up once it answers.
        loop {
            match app.call("app_state", json!({}), Duration::from_secs(10)) {
                Ok(_) => return Ok(app),
                Err(CallError::Tool(_)) if started.elapsed() < START_WAIT => std::thread::sleep(POLL),
                Err(e) => anyhow::bail!("the app did not become ready: {e}\n{}", tail(&app.log, 20)),
            }
        }
    }

    pub fn call(&mut self, tool: &str, args: Value, limit: Duration) -> Result<Value, CallError> {
        if self.broken {
            return Err(CallError::Gone("an earlier call got no answer".into()));
        }
        self.next += 1;
        let request = json!({ "id": self.next, "tool": tool, "args": args });
        let gone = |e: std::io::Error| CallError::Gone(e.to_string());
        writeln!(self.writer, "{request}").and_then(|_| self.writer.flush()).map_err(gone)?;
        self.reader.get_ref().set_read_timeout(Some(limit)).map_err(gone)?;
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err(CallError::Gone("the socket closed".into())),
            Ok(_) => {
                let reply: Value = serde_json::from_str(&line).map_err(|e| CallError::Gone(format!("not JSON: {e}")))?;
                if reply["ok"] == json!(true) {
                    Ok(reply["result"].clone())
                } else {
                    Err(CallError::Tool(reply["error"].as_str().unwrap_or("no error text").to_string()))
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                self.broken = true;
                Err(CallError::Hung(limit))
            }
            Err(e) => Err(gone(e)),
        }
    }

    /// For finding the app's window; macOS takes its shots another way.
    #[cfg(not(target_os = "macos"))]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn log_tail(&self, lines: usize) -> String {
        tail(&self.log, lines)
    }

    /// Quits as the user does; whether it ended by itself.
    pub fn quit(mut self) -> bool {
        self.ask_to_quit();
        self.ended_within(QUIT_WAIT)
    }

    pub fn ask_to_quit(&mut self) {
        // The reply may not come: the app is going.
        let _ = self.call("dispatch_action", json!({ "name": "jnana::Quit" }), Duration::from_secs(5));
    }

    pub fn ended_within(&mut self, limit: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return true;
            }
            std::thread::sleep(POLL);
        }
        false
    }

    /// Quits and starts again on the same folders; whether it had ended by
    /// itself.
    pub fn restart(&mut self) -> anyhow::Result<bool> {
        self.ask_to_quit();
        let ended = self.ended_within(QUIT_WAIT);
        if !ended {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        *self = Self::start_as(&self.bin.clone(), &self.dir.clone(), self.first_use.clone())?;
        Ok(ended)
    }

    /// The folder this app keeps everything under.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Memory in use (resident), in megabytes.
    pub fn memory_mb(&self) -> Option<u64> {
        let out = Command::new("ps").args(["-o", "rss=", "-p", &self.child.id().to_string()]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok().map(|kb| kb / 1024)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The variables a first use keeps from this process: what the window needs
/// to draw, and the language. Nothing that names a file or folder of the
/// user's databases.
fn needed_to_draw(name: &str) -> bool {
    const NAMES: [&str; 8] = ["DISPLAY", "XAUTHORITY", "TMPDIR", "LANG", "LC_ALL", "LD_LIBRARY_PATH", "RUST_BACKTRACE", "RUST_LOG"];
    NAMES.contains(&name) || ["VK_", "WGPU_", "LIBGL_", "MESA_", "GALLIUM_"].iter().any(|p| name.starts_with(p))
}

/// Refuses a HOME that isn't one made for the run: a first-use start reads
/// everything under it.
fn made_up_home(home: &Path) -> anyhow::Result<()> {
    let made = home.canonicalize()?;
    let temp = std::env::temp_dir().canonicalize()?;
    let real = std::env::var_os("HOME").and_then(|h| Path::new(&h).canonicalize().ok());
    anyhow::ensure!(made.starts_with(&temp) && real.is_none_or(|r| r != made), "{} is not a made-up home: not started", made.display());
    Ok(())
}

fn tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
