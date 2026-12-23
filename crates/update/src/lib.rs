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
pub use stage::{Staged, StageError, downloaded, stage};
pub use system::{MacSystem, System};

pub use semver::Version;

/// The bundle identifier a downloaded app must carry.
pub const BUNDLE_ID: &str = "dev.jnana.app";

/// The public half of the release signing key (the private half is the
/// `UPDATE_SIGNING_KEY` Actions secret). Updating is off where it is `None`.
pub const PUBLIC_KEY: Option<[u8; 32]> = Some([
    72, 93, 47, 158, 123, 116, 151, 199, 247, 105, 60, 109, 97, 189, 29, 177, 108, 232, 135, 7, 0, 211, 64, 187, 75,
    117, 195, 230, 30, 238, 86, 109,
]);
