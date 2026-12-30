//! Which key that stops a statement is held down, and since when, so that a
//! held key is never taken for a second press, however slowly it repeats.
//!
//! Not here: what a press does ([`crate::run`]), and hearing the keys (the
//! app's window, which reports each going down and up).

use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// A key not heard of for this long was let go somewhere unheard (focus had
/// left the window): longer than the slowest key repeat.
const FORGOTTEN: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy)]
struct Held {
    key: &'static str,
    since: Instant,
    last: Instant,
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

/// A stop key went down, or repeated: `key` is its name as words say it
/// ("Esc", "⌃C").
pub fn stop_key_down(key: &'static str) {
    let now = Instant::now();
    let mut held = HELD.lock();
    match held.as_mut() {
        Some(h) if h.key == key && now.duration_since(h.last) < FORGOTTEN => h.last = now,
        _ => *held = Some(Held { key, since: now, last: now }),
    }
}

/// The stop key `key` went up.
pub fn stop_key_up(key: &'static str) {
    let mut held = HELD.lock();
    if held.is_some_and(|h| h.key == key) {
        *held = None;
    }
}

/// No key-up will be heard from here (the window stopped being the active
/// one): nothing is taken for held.
pub fn stop_keys_released() {
    *HELD.lock() = None;
}

/// The stop key held now, and since when.
pub(crate) fn held() -> Option<(&'static str, Instant)> {
    HELD.lock().filter(|h| h.last.elapsed() < FORGOTTEN).map(|h| (h.key, h.since))
}
