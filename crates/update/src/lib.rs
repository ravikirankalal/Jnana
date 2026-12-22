//! In-place updates of Jnana.app on macOS (docs/PHASE26.md).
//!
//! - `release`: which published release is newer and has all its files.
//! - `stage`: download it, prove it is genuine, unpack it.
//! - `install`: whether this copy can be replaced, the swap and the relaunch.
//! - `system`: the macOS tools all of this goes through (`curl`, `ditto`,
//!   `codesign`, `open`), behind a trait.
//!
//! Not here: when to check, what is shown and what the user is asked
//! (`crates/app`); building and signing a release
//! (`.github/workflows/release-macos.yml`).

mod install;
mod release;
mod stage;
mod system;

pub use install::{Blocked, InstallError, install, locate};
pub use release::{CheckError, Release, check};
pub use stage::{Staged, StageError, stage};
pub use system::{MacSystem, System};

pub use semver::Version;

/// The bundle identifier a downloaded app must carry.
pub const BUNDLE_ID: &str = "dev.jnana.app";

/// The public half of the release signing key. `None` until the owner has
/// made the key pair: updating is off without it.
pub const PUBLIC_KEY: Option<[u8; 32]> = None;
