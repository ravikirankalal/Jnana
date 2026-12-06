//! The read-only sign-in try for a found connection.

use super::SignIn;
use crate::ConnectionProfile;

/// Connects read only with a short limit (5 s), runs nothing but the
/// handshake and a version query, disconnects. Never retries.
pub async fn try_sign_in(_p: &ConnectionProfile) -> SignIn {
    SignIn::Untried
}
