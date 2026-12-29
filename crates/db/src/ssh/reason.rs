//! A tunnel failure in a few words, read from what this module's parts (or,
//! for the first host, the system) said about it.
//! Not here: the sentences themselves, which are with what fails.

/// What a hop says when the next one is out of its reach.
pub(super) const COULD_NOT_REACH: &str = "couldn’t reach";

/// What a prompt that can't be answered yet ends with.
pub(super) const CANT_ANSWER: &str = "which Jnana can’t answer yet";

/// The title and the hint of a failed tunnel. `host`: the SSH host that
/// failed, or did the forwarding; `database`: the forward's target, when it
/// is the forward that failed.
pub(crate) fn tunnel_trouble(message: &str, host: &str, database: Option<&str>) -> (String, &'static str) {
    let reason = ssh_reason(message);
    let reaching = matches!(reason, "No answer" | "Nothing listening" | "No such host" | "Not reachable");
    if let Some(database) = database {
        return if reason == "Forwarding forbidden" {
            (format!("{host} doesn’t allow forwarding."), "Its administrator sets what it forwards to (sshd_config).")
        } else {
            (
                format!("The tunnel can’t reach {database}."),
                "The SSH host is fine; check the database host and port as the SSH host sees them.",
            )
        };
    }
    match reason {
        _ if reaching => (format!("The tunnel couldn’t reach {host}."), "Check the SSH host and port, and whether you’re on the VPN."),
        "Host key changed" => (format!("The host key of {host} changed."), "Make sure this is the server you mean before going on."),
        "Host key revoked" => (format!("The host key of {host} is revoked."), "Ask whoever runs the server."),
        "Host not trusted" => (format!("The certificate of {host} isn’t trusted."), "Ask whoever runs the server."),
        "Known hosts unreadable" => (format!("The host key of {host} can’t be checked."), "Make the known_hosts file readable."),
        "Forwarding forbidden" => (format!("{host} doesn’t allow forwarding."), "Its administrator sets what it forwards to (sshd_config)."),
        "Host key not recorded" => (format!("The host key of {host} isn’t recorded."), "Connect once with ssh to record it."),
        "Password expired" => (format!("{host} refused the sign-in."), "The password has expired."),
        "Password refused" | "Key refused" | "Too many keys tried" | "Sign-in not offered" | "Wrong passphrase" => {
            (format!("{host} refused the sign-in."), "Check the user and the key or password for this host.")
        }
        "Asks a question" | "Needs another step" => (format!("{host} asks for more than Jnana can give yet."), "The details say what."),
        "Not supported yet" => (format!("{host} can’t be reached by Jnana yet."), "The details say why."),
        _ => (format!("Signing in to {host} failed."), "The details say why."),
    }
}

/// Whether a tunnel failed at signing in, so that trying again by itself
/// would send the same wrong secret.
pub(crate) fn refused_sign_in(message: &str) -> bool {
    matches!(
        ssh_reason(message),
        "Password refused"
            | "Password expired"
            | "Key refused"
            | "Wrong passphrase"
            | "Sign-in not offered"
            | "Too many keys tried"
            | "Asks a question"
            | "Needs another step"
    )
}

/// A hop's failure in a few words.
pub fn ssh_reason(message: &str) -> &'static str {
    let has = |words: &str| message.contains(words);
    if has("host key of") && has("is revoked") {
        "Host key revoked"
    } else if has("host key of") && has("changed") {
        "Host key changed"
    } else if has("host certificate of") {
        "Host not trusted"
    } else if has("doesn’t record") {
        "Host key not recorded"
    } else if has("that known_hosts file") || has("RevokedHostKeys file") {
        "Known hosts unreadable"
    } else if has(CANT_ANSWER) || has("also asks for a password") {
        "Asks a question"
    } else if has("MaxAuthTries") {
        "Too many keys tried"
    } else if has("password has expired") {
        "Password expired"
    } else if has("ProxyCommand") || has("KnownHostsCommand") || has("on this system yet") {
        "Not supported yet"
    } else if has("forbids forwarding") {
        "Forwarding forbidden"
    } else if has("further step") {
        "Needs another step"
    } else if has("share no") {
        "No shared algorithm"
    } else if has("doesn’t take") {
        "Sign-in not offered"
    } else if has("refused the password") || has("didn’t answer the password") {
        "Password refused"
    } else if has("refused the key") || has("refused every key") {
        "Key refused"
    } else if has("is a public key") {
        "Public key chosen"
    } else if has("needs its passphrase") {
        "Key needs a passphrase"
    } else if has("passphrase for the key") {
        "Wrong passphrase"
    } else if has("use the key") || has("read the encrypted key") {
        "Key can’t be read"
    } else if has("SSH agent") {
        "SSH agent can’t be used"
    } else if has("did not answer within") || has("No answer within") || (has(COULD_NOT_REACH) && has(" within ")) {
        "No answer"
    } else if has("Nothing answers") || has("Connection refused") {
        "Nothing listening"
    } else if has("There is no host") || has("lookup") {
        "No such host"
    } else if has(COULD_NOT_REACH) {
        "Not reachable"
    } else if has("handshake") {
        "Handshake failed"
    } else {
        "Failed"
    }
}
