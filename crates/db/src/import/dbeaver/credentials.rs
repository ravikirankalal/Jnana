//! DBeaver's saved sign-ins: `credentials-config.json`, AES-128-CBC with the
//! key every DBeaver install shares (the first 16 bytes are the IV). It
//! decrypts to JSON keyed by connection id:
//! `{"<id>": {"#connection": {"user", "password"}, "network/ssh_tunnel": {"user", "password"}}}`.
//! With a master password set, the key differs and the file can't be read:
//! [`read`] says so and the import goes on without passwords.

use std::collections::HashMap;
use std::path::Path;

use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};

/// DBeaver's built-in key for `credentials-config.json`.
pub(super) const KEY: [u8; 16] = [0xba, 0xbb, 0x4a, 0x9f, 0x77, 0x4a, 0xb8, 0x53, 0xc9, 0x6c, 0x2d, 0x65, 0x3d, 0xfe, 0x54, 0x4a];

/// A user name and password.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SignIn {
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn").field("user", &self.user).field("password", &if self.password.is_empty() { "" } else { "…" }).finish()
    }
}

/// The saved sign-ins of one project, by DBeaver connection id.
#[derive(Debug, Clone, Default)]
pub struct Credentials {
    pub connection: HashMap<String, SignIn>,
    pub ssh: HashMap<String, SignIn>,
}

/// Reads `path`. `Ok(None)` when there is no file; an error in plain words
/// when it can't be read (a master password, or a damaged file).
pub fn read(path: &Path) -> Result<Option<Credentials>, String> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("couldn't read saved passwords ({e})")),
    };
    let text = decrypt(&bytes).ok_or("saved passwords are protected by a master password")?;
    parse(&text).map(Some)
}

/// Decrypts the file's bytes with DBeaver's key; `None` when they don't decrypt to text.
pub(super) fn decrypt(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 32 || bytes.len() % 16 != 0 {
        return None;
    }
    let (iv, body) = bytes.split_at(16);
    let mut buf = body.to_vec();
    let plain = cbc::Decryptor::<aes::Aes128>::new_from_slices(&KEY, iv).ok()?.decrypt_padded_mut::<Pkcs7>(&mut buf).ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

fn parse(text: &str) -> Result<Credentials, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| "saved passwords are protected by a master password".to_string())?;
    let mut out = Credentials::default();
    let Some(map) = value.as_object() else { return Ok(out) };
    for (id, entry) in map {
        let sign_in = |key: &str| {
            entry.get(key).map(|v| SignIn {
                user: v.get("user").and_then(|u| u.as_str()).unwrap_or_default().to_string(),
                password: v.get("password").and_then(|p| p.as_str()).unwrap_or_default().to_string(),
            })
        };
        if let Some(s) = sign_in("#connection") {
            out.connection.insert(id.clone(), s);
        }
        if let Some(s) = sign_in("network/ssh_tunnel") {
            out.ssh.insert(id.clone(), s);
        }
    }
    Ok(out)
}
