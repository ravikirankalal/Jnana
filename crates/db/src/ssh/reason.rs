//! A tunnel failure in a few words, read from what this module's parts (or,
//! for the first host, the system) said about it.
//! Not here: the sentences themselves, which are with what fails.

/// What a hop says when the next one is out of its reach.
pub(super) const COULD_NOT_REACH: &str = "couldn’t reach";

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
        "Password refused" | "Password or code refused" | "Key refused" | "Too many keys tried" | "Sign-in not offered" | "Wrong passphrase" => {
            (format!("{host} refused the sign-in."), "Check the user and the key or password for this host.")
        }
        "Waits for you" => (format!("{host} waits for your answer."), "Only you can give it, in Jnana."),
        "Stopped waiting" => (format!("{host} stopped waiting for your answer."), "Try again, and answer before the server gives up."),
        "Cancelled" => (format!("Signing in to {host} was cancelled."), "Try again asks again."),
        "Program failed" => (format!("The program for {host} didn’t open the way."), "Its own words say why."),
        "Name not allowed" => ("That host or user name can’t be used.".to_string(), "Check the name on the SSH page."),
        "Needs another step" => (format!("{host} asks for more than Jnana can give yet."), "The details say what."),
        "Not supported yet" => (format!("{host} can’t be reached by Jnana yet."), "The details say why."),
        _ => (format!("Signing in to {host} failed."), "The details say why."),
    }
}

/// Whether the server itself answered that a password, key or code is wrong.
/// Too many tries, no answer, a passphrase that doesn't open a key and a step
/// Jnana can't take say nothing of the secret.
pub(super) fn wrong_secret(message: &str) -> bool {
    ["refused the password", "refused the key", "refused every key", "refused the answers"].iter().any(|words| message.contains(words))
}

/// A hop's failure in a few words.
pub fn ssh_reason(message: &str) -> &'static str {
    let has = |words: &str| message.contains(words);
    if has("Connect again once they have answered") {
        "Waits for you"
    } else if has("stopped waiting for your answer") {
        "Stopped waiting"
    } else if has("was cancelled") || has("was not trusted") || has("was not allowed") {
        "Cancelled"
    } else if has("Jnana won’t pass on") || has("can’t be passed to the program") {
        "Name not allowed"
    } else if has("The program ") {
        "Program failed"
    } else if has("host key of") && has("is revoked") {
        "Host key revoked"
    } else if has("host key of") && has("changed") {
        "Host key changed"
    } else if has("host certificate of") {
        "Host not trusted"
    } else if has("doesn’t record") {
        "Host key not recorded"
    } else if has("that known_hosts file") || has("RevokedHostKeys file") {
        "Known hosts unreadable"
    } else if has("MaxAuthTries") {
        "Too many keys tried"
    } else if has("password has expired") {
        "Password expired"
    } else if has("ProxyUseFdpass") || has("can’t expand") && has("ProxyCommand") || has("KnownHostsCommand") || has("on this system yet") {
        "Not supported yet"
    } else if has("forbids forwarding") {
        "Forwarding forbidden"
    } else if has("further step") {
        "Needs another step"
    } else if has("share no") {
        "No shared algorithm"
    } else if has("doesn’t take") {
        "Sign-in not offered"
    } else if has("didn’t accept the password or the code") {
        "Password or code refused"
    } else if has("refused the password") || has("refused that password") || has("didn’t answer the password") {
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
