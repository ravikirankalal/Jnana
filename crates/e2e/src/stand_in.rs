//! A stand-in server: a PostgreSQL that turns every password away, run as a
//! process of its own under a chosen name (a copy of this program), since
//! the app decides what it may contact by who listens. It counts what reaches
//! it, so nothing real is tried.
//!
//! Not here: the cases that use it (`first/odd.rs`).

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The first argument of the copy that serves.
pub const ARGUMENT: &str = "--stand-in";

/// A running stand-in; ended when dropped.
pub struct Server {
    pub port: u16,
    child: Child,
    log: PathBuf,
}

impl Server {
    /// Starts one called `name` on `port` of 127.0.0.1 (0: any), its copy and
    /// its count kept in `dir`.
    pub fn start(dir: &Path, name: &str, port: u16) -> anyhow::Result<Self> {
        let folder = dir.join(format!("stand-in-{}", COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&folder)?;
        let program = folder.join(name);
        let this = std::env::current_exe()?;
        if std::fs::hard_link(&this, &program).is_err() {
            std::fs::copy(&this, &program)?;
        }
        let log = folder.join("reached");
        let mut child = Command::new(&program).arg(ARGUMENT).arg(port.to_string()).arg(&log).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
        let mut said = String::new();
        if let Some(out) = child.stdout.take() {
            BufReader::new(out).read_line(&mut said)?;
        }
        let Ok(port) = said.trim().parse::<u16>() else {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("the stand-in didn't start on port {port}");
        };
        Ok(Self { port, child, log })
    }

    fn reached(&self, what: char) -> usize {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().filter(|l| l.starts_with(what)).count()
    }

    pub fn connections(&self) -> usize {
        self.reached('c')
    }

    pub fn sign_ins(&self) -> usize {
        self.reached('s')
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The copy's whole life: listens, says its port, and serves until killed.
pub fn serve(port: u16, log: &Path) -> anyhow::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let mut out = std::io::stdout();
    writeln!(out, "{}", listener.local_addr()?.port())?;
    out.flush()?;
    let log = log.to_path_buf();
    for mut stream in listener.incoming().flatten() {
        note(&log, "c");
        let log = log.clone();
        std::thread::spawn(move || {
            loop {
                let mut length = [0u8; 4];
                if stream.read_exact(&mut length).is_err() {
                    return;
                }
                let mut body = vec![0u8; (u32::from_be_bytes(length) as usize).saturating_sub(4).min(4096)];
                if stream.read_exact(&mut body).is_err() {
                    return;
                }
                // An SSLRequest: no TLS here.
                if body == [0x04, 0xD2, 0x16, 0x2F] {
                    let _ = stream.write_all(b"N");
                    continue;
                }
                // A start-up message (protocol 3.0): a sign-in.
                if body.starts_with(&[0, 3, 0, 0]) {
                    note(&log, "s");
                }
                let fields = "SFATAL\0VFATAL\0C28P01\0Mpassword authentication failed\0\0";
                let mut reply = vec![b'E'];
                reply.extend((fields.len() as u32 + 4).to_be_bytes());
                reply.extend(fields.as_bytes());
                let _ = stream.write_all(&reply);
                return;
            }
        });
    }
    Ok(())
}

fn note(log: &Path, line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(file, "{line}");
    }
}
