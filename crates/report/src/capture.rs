//! Catching what happens while Jnana runs: the panic hook (it only writes a
//! file) and the faults Jnana reports itself. Nothing is captured until a
//! reporter is installed.
//!
//! Not here: keeping or sending (`reporter.rs`).

use std::backtrace::Backtrace;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

use crate::event::{Fault, What};
use crate::reporter::Reporter;

const MAX_FRAMES: usize = 60;

static INSTALLED: OnceLock<Reporter> = OnceLock::new();
static ON_FAULT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

thread_local! {
    /// The code of the [`caught`] call this thread is inside.
    static CATCHING: Cell<Option<Fault>> = const { Cell::new(None) };
}

/// Makes `reporter` the process's own and hooks panics, keeping the hook
/// that was there. Only the first call counts.
pub fn install(reporter: Reporter) {
    if INSTALLED.set(reporter).is_err() {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let Some(reporter) = INSTALLED.get() else { return };
        // Inside `caught`: that records its own code.
        if CATCHING.get().is_some() {
            return;
        }
        let place = info.location();
        reporter.record(What::Panic {
            file: place.map(|p| source_path(p.file())),
            line: place.map(|p| p.line()),
            functions: functions(&Backtrace::force_capture().to_string()),
        });
    }));
}

/// The installed reporter.
pub fn installed() -> Option<Reporter> {
    INSTALLED.get().cloned()
}

/// Calls `then` after each fault is kept (so it can be sent).
pub fn on_fault(then: impl Fn() + Send + Sync + 'static) {
    _ = ON_FAULT.set(Box::new(then));
}

/// Jnana caught a fault of its own.
pub fn fault(fault: Fault) {
    let Some(reporter) = INSTALLED.get() else { return };
    reporter.record(What::Internal { code: fault.code().into() });
    if let Some(then) = ON_FAULT.get() {
        then();
    }
}

/// Runs `f`; a panic in it is caught and reported as `code`.
pub fn caught<T>(code: Fault, f: impl FnOnce() -> T) -> Option<T> {
    let outer = CATCHING.replace(Some(code));
    let result = catch_unwind(AssertUnwindSafe(f));
    CATCHING.set(outer);
    match result {
        Ok(value) => Some(value),
        Err(_) => {
            fault(code);
            None
        }
    }
}

/// A source file as it may be sent: never a path of the machine that built
/// Jnana beyond the crate and the file in it.
fn source_path(file: &str) -> String {
    let file = file.replace('\\', "/");
    if let Some((_, after)) = file.split_once("/registry/src/") {
        return after.split_once('/').map_or(after, |(_, path)| path).to_string();
    }
    if let Some((_, after)) = file.split_once("/rustc/") {
        return after.split_once('/').map_or(after, |(_, path)| path).to_string();
    }
    if !file.starts_with('/') && !file.contains(':') {
        return file;
    }
    match file.rsplit_once("/crates/") {
        Some((_, path)) => format!("crates/{path}"),
        None => file.rsplit('/').next().unwrap_or_default().to_string(),
    }
}

/// The function names of a backtrace, innermost first, without the panic
/// machinery above the code that panicked. File lines are dropped.
fn functions(backtrace: &str) -> Vec<String> {
    let names: Vec<&str> = backtrace
        .lines()
        .filter_map(|line| {
            let (number, name) = line.trim_start().split_once(": ")?;
            number.bytes().all(|b| b.is_ascii_digit()).then_some(name)
        })
        .collect();
    let machinery = |n: &&str| n.contains("core::panicking::") || n.contains("std::panicking::") || n.contains("rust_begin_unwind") || n.contains("begin_panic");
    let start = names.iter().take(24).rposition(machinery).map_or(0, |i| i + 1);
    names[start..].iter().filter(|n| !n.contains('/')).take(MAX_FRAMES).map(|n| without_hash(n).to_string()).collect()
}

/// `a::b::h0123456789abcdef` without the hash.
fn without_hash(name: &str) -> &str {
    match name.rsplit_once("::h") {
        Some((before, hash)) if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => before,
        _ => name,
    }
}
