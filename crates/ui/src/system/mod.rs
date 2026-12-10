//! Jnana's design system in code (canvas "Jnana: shared components",
//! approved 11 Dec 2026): one Rust component per canvas component, with the
//! same name and props.
//!
//! The rules every component here keeps:
//! - its look comes only from `cx.theme()` and [`Tone`]; it owns all of it;
//! - its public API takes meaning and content (tone, label, value, icon,
//!   actions, handlers), never a colour, size, padding or style;
//! - it does not implement `Styled`, so a call site cannot restyle it
//!   (checked by `tests/no_style_overrides.rs`);
//! - it has a headless test.
//!
//! Change a component here and every screen that uses it changes with it.

mod tone;

pub use tone::Tone;
