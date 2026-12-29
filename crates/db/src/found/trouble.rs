//! Why a server turned a found connection away when it wasn't the password:
//! one short true sentence each, and the same sentence again from what is
//! kept of a sign-in.
//!
//! Not here: the sign-in try itself (`signin`).

use super::SignInKind;
use crate::connect::{ConnectError, ConnectErrorKind};
use crate::{ConnectionProfile, Engine, OracleConnectBy};

/// The kind of `e` when the server's words (or how the connect failed) name
/// something other than a password.
pub(super) fn of(e: &ConnectError, message: &str) -> Option<SignInKind> {
    match e.kind {
        ConnectErrorKind::TlsRequired => return Some(SignInKind::NeedsEncryption),
        ConnectErrorKind::TlsUnavailable => return Some(SignInKind::NoTls),
        ConnectErrorKind::TlsVerify => return Some(SignInKind::BadCertificate),
        _ => {}
    }
    let m = message.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| m.contains(w));
    Some(if any(&["access denied"]) && any(&["to database"]) || any(&["permission denied for database", "ora-01045"]) {
        SignInKind::NoPermission
    } else if any(&["too many clients", "too many connections", "remaining connection slots", "max_user_connections", "ora-12516", "ora-12519", "ora-12520", "ora-00018", "ora-00020", "ora-02391"]) {
        SignInKind::TooMany
    } else if any(&["ora-28000", "account is locked", "account has been locked"]) {
        SignInKind::Locked
    } else if any(&["ora-28001", "password has expired", "error 1820"]) {
        SignInKind::Expired
    } else if m.contains("role \"") && m.contains("does not exist") {
        SignInKind::NoUser
    } else if any(&["pg_hba.conf", "is not allowed to connect", "is not permitted to log in", "ora-12506", "ora-12529"]) {
        SignInKind::NotAllowed
    } else if e.kind == ConnectErrorKind::UnknownDatabase {
        SignInKind::NoDatabase
    } else {
        return None;
    })
}

/// The sentence for `kind`, with `p`'s names.
pub(super) fn sentence(kind: SignInKind, p: &ConnectionProfile) -> Option<String> {
    let (user, database) = (&p.user, &p.database);
    let oracle = p.engine == Engine::Oracle;
    Some(match kind {
        SignInKind::NoDatabase if oracle => {
            let what = if p.engine_settings.oracle.connect_by == OracleConnectBy::Sid { "SID" } else { "service" };
            format!("The listener doesn’t know the {what} “{database}”")
        }
        SignInKind::NoDatabase => format!("There’s no database “{database}” on this server"),
        SignInKind::NoUser => format!("There’s no user “{user}” on this server"),
        SignInKind::NoPermission if oracle => format!("{user} may not sign in (no CREATE SESSION)"),
        SignInKind::NoPermission => format!("{user} may not use “{database}”"),
        SignInKind::NotAllowed => format!("The server doesn’t let {user} sign in from this computer"),
        SignInKind::Locked => format!("The account {user} is locked"),
        SignInKind::Expired => format!("The password of {user} has expired"),
        SignInKind::TooMany => "The server has too many connections".into(),
        SignInKind::NeedsEncryption => "The server requires encryption".into(),
        SignInKind::NoTls => "The server doesn’t offer TLS".into(),
        SignInKind::BadCertificate => "The server’s certificate isn’t trusted".into(),
        SignInKind::Failed => FAILED.into(),
        _ => return None,
    })
}

const FAILED: &str = "Sign-in failed";
/// How much of an unknown server message a row shows.
const MESSAGE: usize = 120;

/// The sentence for a refusal of no known kind: the server's first line.
pub(super) fn failed(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default().trim();
    let line = line.strip_prefix("error returned from database: ").unwrap_or(line);
    if line.is_empty() {
        return FAILED.into();
    }
    let cut: String = line.chars().take(MESSAGE).collect();
    let more = if cut.len() < line.len() { "…" } else { "" };
    format!("{FAILED}: {cut}{more}")
}

/// The kind a sentence of this module says, to keep it.
pub(super) fn kind_of(what: &str) -> SignInKind {
    let has = |w: &str| what.contains(w);
    // First: its text is the server's and can say anything.
    if what.starts_with(FAILED) {
        SignInKind::Failed
    } else if has("There’s no database “") || has("The listener doesn’t know the ") {
        SignInKind::NoDatabase
    } else if has("There’s no user “") {
        SignInKind::NoUser
    } else if has(" may not use “") || has("no CREATE SESSION") {
        SignInKind::NoPermission
    } else if has("The server doesn’t let ") {
        SignInKind::NotAllowed
    } else if has("The account ") && has(" is locked") {
        SignInKind::Locked
    } else if has("The password of ") && has(" has expired") {
        SignInKind::Expired
    } else if has("too many connections") {
        SignInKind::TooMany
    } else if has("requires encryption") {
        SignInKind::NeedsEncryption
    } else if has("doesn’t offer TLS") {
        SignInKind::NoTls
    } else if has("certificate isn’t trusted") {
        SignInKind::BadCertificate
    } else {
        SignInKind::NeedsYou
    }
}
