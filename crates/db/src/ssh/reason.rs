//! A tunnel failure in a few words, read from what this module's parts (or,
//! for the first host, the system) said about it.
//! Not here: the sentences themselves, which are with what fails.

/// What a hop says when the next one is out of its reach.
pub(super) const COULD_NOT_REACH: &str = "couldn’t reach";

/// What a prompt that can't be answered yet ends with.
pub(super) const CANT_ANSWER: &str = "which Jnana can’t answer yet";

/// A hop's failure in a few words.
pub fn ssh_reason(message: &str) -> &'static str {
    let has = |words: &str| message.contains(words);
    if has("host key of") && has("is revoked") {
        "Host key revoked"
    } else if has("host key of") && has("changed") {
        "Host key changed"
    } else if has("host certificate of") {
        "Host not trusted"
    } else if has("that known_hosts file") {
        "Known hosts unreadable"
    } else if has(CANT_ANSWER) {
        "Asks a question"
    } else if has("MaxAuthTries") {
        "Too many keys tried"
    } else if has("ProxyCommand") || has("on this system yet") {
        "Not supported yet"
    } else if has("forbids forwarding") {
        "Forwarding forbidden"
    } else if has("further step") {
        "Needs another step"
    } else if has("share no") {
        "No shared algorithm"
    } else if has("refused the password") {
        "Password refused"
    } else if has("refused the key") || has("refused every key") {
        "Key refused"
    } else if has("is a public key") {
        "Public key chosen"
    } else if has("needs its passphrase") {
        "Key needs a passphrase"
    } else if has("use the key") {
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
