//! A key's name inside a sentence, as this system writes it (⌘Z on macOS,
//! Ctrl+Z elsewhere).
//!
//! Not here: a key drawn as a keycap (`system::Keycap`), or the chord a
//! binding resolves to.

/// `mac` on macOS, `other` elsewhere. Usable in a `const`.
pub const fn system_keys(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}
