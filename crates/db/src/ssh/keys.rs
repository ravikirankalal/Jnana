//! Private key files (OpenSSH, PEM, PuTTY) and the certificate beside one,
//! read with what is wrong said in words.
//! Not here: offering them to a server ([`super::auth`], [`super::agent`]).

use std::path::Path;

use russh::keys::{Certificate, PrivateKey};

/// The private key in `path`.
pub(super) fn load(path: &Path, passphrase: Option<&str>) -> Result<PrivateKey, String> {
    let shown = path.display();
    let text = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("Can’t use the key {shown}: there is no such file."),
        _ => format!("Can’t use the key {shown}: {e}"),
    })?;
    let start = text.trim_start();
    if ["ssh-", "ecdsa-", "sk-", "---- BEGIN SSH2 PUBLIC KEY", "-----BEGIN PUBLIC KEY", "-----BEGIN RSA PUBLIC KEY"]
        .iter()
        .any(|p| start.starts_with(p))
    {
        return Err(format!("{shown} is a public key. Choose the private key, usually the same name without .pub."));
    }
    // A .ppk says itself that it is encrypted; the library's error doesn't.
    let locked_ppk = start.starts_with("PuTTY-User-Key-File-")
        && text.lines().any(|l| l.strip_prefix("Encryption:").is_some_and(|v| v.trim() != "none"));
    if locked_ppk && passphrase.is_none() {
        return Err(format!("The key {shown} needs its passphrase."));
    }
    russh::keys::decode_secret_key(&text, passphrase).map_err(|e| match e {
        russh::keys::Error::KeyIsEncrypted => format!("The key {shown} needs its passphrase."),
        e if passphrase.is_some() => format!("Can’t use the key {shown} with that passphrase: {e}"),
        e => format!("Can’t use the key {shown}: {e}"),
    })
}

/// `key-cert.pub` beside `key`, when there is one that can be read.
pub(super) fn certificate_beside(path: &Path) -> Option<Certificate> {
    let mut name = path.as_os_str().to_os_string();
    name.push("-cert.pub");
    russh::keys::load_openssh_certificate(Path::new(&name)).ok()
}
