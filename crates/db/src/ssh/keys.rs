//! Private key files (OpenSSH, PEM, PuTTY) and the certificate beside one,
//! read with what is wrong said in words.
//! Not here: offering them to a server ([`super::auth`], [`super::agent`]).

use std::path::Path;

use russh::keys::{Certificate, PrivateKey};

use super::ask;

/// [`load`] with a passphrase, whose work (Argon2, bcrypt) takes seconds:
/// on a thread of its own, and not on the server's clock.
pub(super) async fn open(path: &Path, passphrase: Option<String>) -> Result<PrivateKey, String> {
    if passphrase.is_none() {
        return load(path, None);
    }
    let owned = path.to_path_buf();
    let work = tokio::task::spawn_blocking(move || load(&owned, passphrase.as_deref()));
    ask::off_the_clock(work).await.unwrap_or_else(|e| Err(format!("Can’t use the key {}: {e}", path.display())))
}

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
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        // ssh's rule, and its reason.
        let meta = std::fs::metadata(path).map_err(|e| format!("Can’t use the key {shown}: {e}"))?;
        if meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 != 0 {
            let mode = meta.mode() & 0o777;
            return Err(format!("Can’t use the key {shown}: others can read it (permissions {mode:04o}). Run chmod 600 on it."));
        }
    }
    // Of the older PEM encryptions the library reads one, RSA's AES-128.
    let locked_pem = text.contains("Proc-Type: 4,ENCRYPTED");
    if locked_pem && !(start.starts_with("-----BEGIN RSA PRIVATE KEY-----") && text.contains("DEK-Info: AES-128-CBC,")) {
        return Err(format!(
            "Jnana can’t read the encrypted key {shown} in this PEM format. `ssh-keygen -p -f {shown}` rewrites it in one it can."
        ));
    }
    // These say themselves that they are encrypted; the library's errors
    // don't.
    let locked = locked_pem
        || start.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----")
        || (start.starts_with("PuTTY-User-Key-File-")
            && text.lines().any(|l| l.strip_prefix("Encryption:").is_some_and(|v| v.trim() != "none")));
    let needs = || format!("The key {shown} needs its passphrase.");
    if locked && passphrase.is_none() {
        return Err(needs());
    }
    russh::keys::decode_secret_key(&text, passphrase).map_err(|e| match e {
        russh::keys::Error::KeyIsEncrypted => needs(),
        _ if passphrase.is_some()
            && (locked || matches!(russh::keys::decode_secret_key(&text, None), Err(russh::keys::Error::KeyIsEncrypted))) =>
        {
            format!("The passphrase for the key {shown} is wrong.")
        }
        e => format!("Can’t use the key {shown}: {e}"),
    })
}

/// `key-cert.pub` beside `key`, when there is one that can be read.
pub(super) fn certificate_beside(path: &Path) -> Option<Certificate> {
    let mut name = path.as_os_str().to_os_string();
    name.push("-cert.pub");
    russh::keys::load_openssh_certificate(Path::new(&name)).ok()
}
