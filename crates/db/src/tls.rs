//! TLS: the probe behind the connect checklist's TLS step, and the server
//! certificate preview.
//!
//! The probe speaks just enough of each protocol to start TLS the way the
//! driver will (PostgreSQL `SSLRequest`, the MySQL greeting and its
//! `SSL_REQUEST`, Oracle TCPS straight away), handshakes with the profile's
//! verification settings, keeps the server certificate and hangs up. The
//! driver then connects for real with the same settings.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{ConnectionProfile, Engine, TlsMode};

/// The server certificate, for the TLS preview: "Issued to db.internal ·
/// Issued by NFS Internal CA · Valid until 14 Mar 2027 · SHA-256 4F:9A:…".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    /// Subject common name (or the whole subject when it has none).
    pub subject: String,
    pub issuer: String,
    /// DNS names and IP addresses the certificate is valid for.
    pub names: Vec<String>,
    pub not_before: Option<chrono::NaiveDateTime>,
    pub not_after: Option<chrono::NaiveDateTime>,
    /// Colon-separated upper-case hex of the DER's SHA-256.
    pub sha256: String,
    /// Whether it was issued for the host Jnana connected to.
    pub matches_host: bool,
    /// Whether the chain was checked against the trusted CAs (and passed).
    pub verified: bool,
}

impl CertInfo {
    /// `14 Mar 2027`.
    pub fn valid_until(&self) -> String {
        self.not_after.map(|t| t.format("%-d %b %Y").to_string()).unwrap_or_default()
    }

    /// `4F:9A:21:7C:…:D0:3E:C2`.
    pub fn short_fingerprint(&self) -> String {
        let parts: Vec<&str> = self.sha256.split(':').collect();
        if parts.len() <= 8 {
            return self.sha256.clone();
        }
        format!("{}:…:{}", parts[..4].join(":"), parts[parts.len() - 3..].join(":"))
    }

    pub fn expired(&self) -> bool {
        self.not_after.is_some_and(|t| t < chrono::Utc::now().naive_utc())
    }

    fn from_der(der: &[u8], host: &str, verified: bool) -> CertInfo {
        let parsed = der::parse_certificate(der).unwrap_or_default();
        let fp = ring::digest::digest(&ring::digest::SHA256, der);
        let sha256 = fp.as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
        let matches_host = host_matches(host, &parsed.names, &parsed.subject_cn);
        CertInfo {
            subject: if parsed.subject_cn.is_empty() { parsed.subject } else { parsed.subject_cn },
            issuer: if parsed.issuer_cn.is_empty() { parsed.issuer } else { parsed.issuer_cn },
            names: parsed.names,
            not_before: parsed.not_before,
            not_after: parsed.not_after,
            sha256,
            matches_host,
            verified,
        }
    }
}

fn host_matches(host: &str, names: &[String], cn: &str) -> bool {
    let host = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    let check = |pattern: &str| {
        let p = pattern.to_ascii_lowercase();
        match p.strip_prefix("*.") {
            Some(suffix) => host.split_once('.').is_some_and(|(_, rest)| rest == suffix),
            None => p == host,
        }
    };
    if names.is_empty() { check(cn) } else { names.iter().any(|n| check(n)) }
}

/// What the TLS step found.
#[derive(Debug, Clone)]
pub(crate) enum Probe {
    /// The server does not offer TLS (PostgreSQL `N`, MySQL without CLIENT_SSL).
    NotOffered,
    /// The handshake worked.
    Secured(CertInfo),
    /// The certificate failed the profile's checks: the reason, and the
    /// certificate when it was read.
    VerifyFailed(String, Option<CertInfo>),
}

/// Makes ring rustls's provider for the whole process. Two are compiled in,
/// and a driver that names none (sqlx, building its verifier) panics where
/// none is chosen. One installed already stays.
pub(crate) fn install_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Records the end-entity certificate, then verifies as `mode` says.
#[derive(Debug)]
struct Capture {
    seen: Arc<Mutex<Option<Vec<u8>>>>,
    /// `None`: accept anything (Prefer / Require).
    webpki: Option<Arc<rustls::client::WebPkiServerVerifier>>,
    /// VerifyCa: the chain must check out, the name need not.
    ignore_name: bool,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.seen.lock() = Some(end_entity.as_ref().to_vec());
        let Some(webpki) = &self.webpki else { return Ok(ServerCertVerified::assertion()) };
        match webpki.verify_server_cert(end_entity, intermediates, server_name, ocsp, now) {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) if self.ignore_name => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn read_pem_certs(path: &std::path::Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Can’t read {}: {e}", path.display()))?;
    let certs: Vec<_> = rustls_pemfile::certs(&mut bytes.as_slice()).filter_map(Result::ok).collect();
    if certs.is_empty() {
        return Err(format!("{} holds no PEM certificate.", path.display()));
    }
    Ok(certs)
}

fn capture(p: &ConnectionProfile) -> Result<Capture, String> {
    let provider = provider();
    let wallet = p.engine == Engine::Oracle && p.engine_settings.oracle.wallet.is_some();
    let webpki = if p.tls_mode.verifies() && !wallet {
        let mut roots = RootCertStore::empty();
        match &p.ca_cert {
            Some(path) => {
                for c in read_pem_certs(path)? {
                    roots.add(c).map_err(|e| format!("{}: {e}", path.display()))?;
                }
            }
            None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        }
        Some(
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    Ok(Capture { seen: Arc::new(Mutex::new(None)), webpki, ignore_name: p.tls_mode == TlsMode::VerifyCa, provider })
}

/// The certificate check for `p`'s TLS mode, for a driver that takes a
/// custom verifier (Oracle): none for Prefer / Require, the chain for
/// VerifyCa, chain and host name for VerifyFull.
pub(crate) fn verifier(p: &ConnectionProfile) -> Result<Arc<dyn ServerCertVerifier>, String> {
    Ok(Arc::new(capture(p)?))
}

/// The rustls client config for the probe, and where the certificate lands.
fn client_config(p: &ConnectionProfile) -> Result<(ClientConfig, Arc<Mutex<Option<Vec<u8>>>>), String> {
    let capture = capture(p)?;
    let seen = capture.seen.clone();
    let provider = capture.provider.clone();
    let verifier = Arc::new(capture);
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    let config = match (&p.client_cert, &p.client_key) {
        (Some(cert), Some(key)) => {
            let certs = read_pem_certs(cert)?;
            let bytes = std::fs::read(key).map_err(|e| format!("Can’t read {}: {e}", key.display()))?;
            let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut bytes.as_slice())
                .ok()
                .flatten()
                .ok_or_else(|| format!("{} holds no PEM private key.", key.display()))?;
            builder.with_client_auth_cert(certs, key).map_err(|e| e.to_string())?
        }
        _ => builder.with_no_client_auth(),
    };
    Ok((config, seen))
}

/// Handshakes on `stream` (already past the protocol's TLS request).
async fn handshake(stream: TcpStream, p: &ConnectionProfile, server_name: &str) -> Result<Probe, String> {
    let (config, seen) = client_config(p)?;
    let name = ServerName::try_from(server_name.trim_matches(|c| c == '[' || c == ']').to_string())
        .map_err(|_| format!("“{server_name}” is not a valid host name for TLS."))?;
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let result = tokio::time::timeout(Duration::from_secs(10), connector.connect(name, stream)).await;
    let cert = |verified: bool| seen.lock().clone().map(|der| CertInfo::from_der(&der, server_name, verified));
    match result {
        Err(_) => Err("The TLS handshake did not finish within 10 s.".into()),
        Ok(Ok(mut tls)) => {
            let _ = tls.shutdown().await;
            let verified = p.tls_mode.verifies();
            cert(verified).map(Probe::Secured).ok_or_else(|| "The server sent no certificate.".into())
        }
        Ok(Err(e)) => {
            let msg = e.to_string();
            let is_cert = e
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<rustls::Error>())
                .is_some_and(|r| matches!(r, rustls::Error::InvalidCertificate(_)));
            if is_cert || msg.contains("invalid peer certificate") {
                Ok(Probe::VerifyFailed(msg, cert(false)))
            } else {
                Err(format!("TLS handshake failed: {msg}"))
            }
        }
    }
}

const PG_SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f];

/// MySQL capability flags.
const CLIENT_LONG_PASSWORD: u32 = 0x1;
const CLIENT_PROTOCOL_41: u32 = 0x200;
const CLIENT_SSL: u32 = 0x800;
const CLIENT_SECURE_CONNECTION: u32 = 0x8000;

/// The MySQL server greeting: version and capability flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MySqlGreeting {
    pub version: String,
    pub capabilities: u32,
}

/// Reads the MySQL server greeting; an error packet's message is the error.
pub(crate) async fn read_mysql_greeting(stream: &mut TcpStream) -> Result<MySqlGreeting, String> {
    let mut head = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut head))
        .await
        .map_err(|_| "The server sent no greeting.".to_string())?
        .map_err(|e| e.to_string())?;
    let len = u32::from_le_bytes([head[0], head[1], head[2], 0]) as usize;
    if len == 0 || len > 64 * 1024 {
        return Err("This is not a MySQL server greeting.".into());
    }
    let mut body = vec![0u8; len];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut body))
        .await
        .map_err(|_| "The server greeting was cut short.".to_string())?
        .map_err(|e| e.to_string())?;
    parse_mysql_greeting(&body)
}

pub(crate) fn parse_mysql_greeting(body: &[u8]) -> Result<MySqlGreeting, String> {
    match body.first() {
        Some(0xff) => {
            // Error packet: 0xff, code (2), message (pre-handshake: no SQL state).
            let code = body.get(1..3).map(|c| u16::from_le_bytes([c[0], c[1]])).unwrap_or(0);
            let msg = String::from_utf8_lossy(body.get(3..).unwrap_or_default());
            Err(format!("ERROR {code}: {msg}"))
        }
        Some(10) => {
            let nul = body[1..].iter().position(|&b| b == 0).ok_or("Malformed greeting.")? + 1;
            let version = String::from_utf8_lossy(&body[1..nul]).to_string();
            // version, NUL, connection id (4), auth data (8), filler (1), caps low (2), charset (1), status (2), caps high (2)
            let at = nul + 1 + 4 + 8 + 1;
            let lo = body.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0);
            let hi = body.get(at + 5..at + 7).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0);
            Ok(MySqlGreeting { version, capabilities: lo | (hi << 16) })
        }
        _ => Err("This is not a MySQL server greeting.".into()),
    }
}

/// The TLS step on an open connection to the database (or the tunnel's
/// local end): `server_name` is the database's own host name.
pub(crate) async fn probe(mut stream: TcpStream, p: &ConnectionProfile, server_name: &str) -> Result<Probe, String> {
    match p.engine {
        Engine::Postgres => {
            stream.write_all(&PG_SSL_REQUEST).await.map_err(|e| e.to_string())?;
            let mut answer = [0u8; 1];
            tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut answer))
                .await
                .map_err(|_| "The server did not answer the TLS request.".to_string())?
                .map_err(|e| e.to_string())?;
            match answer[0] {
                b'S' => handshake(stream, p, server_name).await,
                b'N' => Ok(Probe::NotOffered),
                other => Err(format!("Unexpected answer {other:#04x} to the TLS request: is this PostgreSQL?")),
            }
        }
        Engine::MySql => {
            let greeting = read_mysql_greeting(&mut stream).await?;
            if greeting.capabilities & CLIENT_SSL == 0 {
                return Ok(Probe::NotOffered);
            }
            let caps = CLIENT_LONG_PASSWORD | CLIENT_PROTOCOL_41 | CLIENT_SSL | CLIENT_SECURE_CONNECTION;
            let mut packet = vec![32, 0, 0, 1];
            packet.extend_from_slice(&caps.to_le_bytes());
            packet.extend_from_slice(&(16u32 * 1024 * 1024).to_le_bytes());
            packet.push(45); // utf8mb4_general_ci
            packet.extend_from_slice(&[0u8; 23]);
            stream.write_all(&packet).await.map_err(|e| e.to_string())?;
            handshake(stream, p, server_name).await
        }
        Engine::Oracle => handshake(stream, p, server_name).await,
    }
}

/// Connects to the profile's host (no SSH tunnel) and reads the server
/// certificate with the profile's TLS settings, for the preview in Advanced ›
/// TLS. A certificate that fails verification is still returned, with
/// `verified: false`; the error says why.
pub async fn server_certificate(p: &ConnectionProfile) -> Result<CertInfo, String> {
    let mut probe_profile = p.clone();
    if !probe_profile.tls_mode.requires_tls() {
        probe_profile.tls_mode = TlsMode::Require;
    }
    let addr = format!("{}:{}", p.host.trim_matches(|c| c == '[' || c == ']'), p.port);
    let stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr))
        .await
        .map_err(|_| format!("{}:{} did not answer.", p.host, p.port))?
        .map_err(|e| e.to_string())?;
    match probe(stream, &probe_profile, &p.host).await? {
        Probe::Secured(cert) => Ok(cert),
        Probe::NotOffered => Err("The server doesn’t offer TLS.".into()),
        Probe::VerifyFailed(_, Some(cert)) => Ok(cert),
        Probe::VerifyFailed(e, None) => Err(e),
    }
}

/// A minimal DER reader for the certificate fields the preview shows.
mod der {
    #[derive(Debug, Default)]
    pub struct Parsed {
        pub subject: String,
        pub subject_cn: String,
        pub issuer: String,
        pub issuer_cn: String,
        pub names: Vec<String>,
        pub not_before: Option<chrono::NaiveDateTime>,
        pub not_after: Option<chrono::NaiveDateTime>,
    }

    /// One TLV: tag, contents, and the rest after it.
    fn tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
        let tag = *b.first()?;
        let first = *b.get(1)?;
        let (len, hdr) = if first < 0x80 {
            (first as usize, 2)
        } else {
            let n = (first & 0x7f) as usize;
            if n == 0 || n > 4 {
                return None;
            }
            let mut len = 0usize;
            for i in 0..n {
                len = (len << 8) | *b.get(2 + i)? as usize;
            }
            (len, 2 + n)
        };
        let body = b.get(hdr..hdr + len)?;
        Some((tag, body, &b[hdr + len..]))
    }

    fn children(mut b: &[u8]) -> Vec<(u8, &[u8])> {
        let mut out = Vec::new();
        while let Some((t, body, rest)) = tlv(b) {
            out.push((t, body));
            b = rest;
        }
        out
    }

    const OID_CN: &[u8] = &[0x55, 0x04, 0x03];
    const OID_O: &[u8] = &[0x55, 0x04, 0x0a];
    const OID_OU: &[u8] = &[0x55, 0x04, 0x0b];
    const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];

    fn string(tag: u8, body: &[u8]) -> String {
        match tag {
            // BMPString: UTF-16BE.
            0x1e => {
                let units: Vec<u16> = body.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            }
            _ => String::from_utf8_lossy(body).to_string(),
        }
    }

    /// The whole name (`CN=x, O=y`) and its common name.
    fn name(b: &[u8]) -> (String, String) {
        let mut parts = Vec::new();
        let mut cn = String::new();
        for (_, set) in children(b) {
            for (_, atv) in children(set) {
                let kids = children(atv);
                let (Some((_, oid)), Some((vt, v))) = (kids.first(), kids.get(1)) else { continue };
                let value = string(*vt, v);
                let label = match *oid {
                    OID_CN => {
                        cn = value.clone();
                        "CN"
                    }
                    OID_O => "O",
                    OID_OU => "OU",
                    _ => continue,
                };
                parts.push(format!("{label}={value}"));
            }
        }
        (parts.join(", "), cn)
    }

    fn time(tag: u8, b: &[u8]) -> Option<chrono::NaiveDateTime> {
        let s = std::str::from_utf8(b).ok()?.trim_end_matches('Z');
        let full = match tag {
            0x17 => {
                let yy: i32 = s.get(..2)?.parse().ok()?;
                format!("{}{}", if yy >= 50 { 19 } else { 20 }, s)
            }
            0x18 => s.to_string(),
            _ => return None,
        };
        chrono::NaiveDateTime::parse_from_str(full.get(..14)?, "%Y%m%d%H%M%S").ok()
    }

    pub fn parse_certificate(der: &[u8]) -> Option<Parsed> {
        let (_, cert, _) = tlv(der)?;
        let (_, tbs, _) = tlv(cert)?;
        let mut fields = children(tbs).into_iter().peekable();
        if fields.peek().is_some_and(|(t, _)| *t == 0xa0) {
            fields.next(); // version
        }
        fields.next(); // serial
        fields.next(); // signature algorithm
        let (_, issuer) = fields.next()?;
        let (_, validity) = fields.next()?;
        let (_, subject) = fields.next()?;
        let mut out = Parsed::default();
        (out.issuer, out.issuer_cn) = name(issuer);
        (out.subject, out.subject_cn) = name(subject);
        let v = children(validity);
        out.not_before = v.first().and_then(|(t, b)| time(*t, b));
        out.not_after = v.get(1).and_then(|(t, b)| time(*t, b));
        for (tag, body) in fields {
            if tag != 0xa3 {
                continue;
            }
            let Some((_, exts, _)) = tlv(body) else { continue };
            for (_, ext) in children(exts) {
                let kids = children(ext);
                if kids.first().map(|(_, oid)| *oid) != Some(OID_SAN) {
                    continue;
                }
                let Some((_, value)) = kids.last() else { continue };
                let Some((_, general_names, _)) = tlv(value) else { continue };
                for (t, n) in children(general_names) {
                    match t {
                        0x82 => out.names.push(String::from_utf8_lossy(n).to_string()),
                        0x87 if n.len() == 4 => out.names.push(std::net::Ipv4Addr::new(n[0], n[1], n[2], n[3]).to_string()),
                        0x87 if n.len() == 16 => {
                            let mut a = [0u8; 16];
                            a.copy_from_slice(n);
                            out.names.push(std::net::Ipv6Addr::from(a).to_string());
                        }
                        _ => {}
                    }
                }
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A self-signed certificate: CN=db.internal, O=NFS Internal CA as
    /// issuer, SAN db.internal and 10.0.0.5, valid 2025-03-14 to 2027-03-14.
    /// Built by hand below so the test needs no files.
    fn sample_der() -> Vec<u8> {
        fn enc(tag: u8, body: &[u8]) -> Vec<u8> {
            let mut out = vec![tag];
            if body.len() < 0x80 {
                out.push(body.len() as u8);
            } else {
                out.push(0x82);
                out.extend_from_slice(&(body.len() as u16).to_be_bytes());
            }
            out.extend_from_slice(body);
            out
        }
        fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
            enc(0x30, &parts.concat())
        }
        let atv = |oid: &[u8], v: &str| enc(0x31, &seq(&[enc(0x06, oid), enc(0x0c, v.as_bytes())]));
        let issuer = seq(&[atv(&[0x55, 4, 10], "NFS"), atv(&[0x55, 4, 3], "NFS Internal CA")]);
        let subject = seq(&[atv(&[0x55, 4, 3], "db.internal")]);
        let validity = seq(&[enc(0x17, b"250314000000Z"), enc(0x18, b"20270314120000Z")]);
        let san = seq(&[enc(0x82, b"db.internal"), enc(0x87, &[10, 0, 0, 5])]);
        let ext = seq(&[seq(&[enc(0x06, &[0x55, 0x1d, 0x11]), enc(0x04, &san)])]);
        let tbs = seq(&[
            enc(0xa0, &enc(0x02, &[2])),
            enc(0x02, &[1]),
            seq(&[enc(0x06, &[0x2a, 0x86, 0x48])]),
            issuer,
            validity,
            subject,
            seq(&[]),
            enc(0xa3, &ext),
        ]);
        seq(&[tbs, seq(&[enc(0x06, &[0x2a])]), enc(0x03, &[0])])
    }

    #[test]
    fn reads_certificate_fields() {
        let info = CertInfo::from_der(&sample_der(), "db.internal", true);
        assert_eq!(info.subject, "db.internal");
        assert_eq!(info.issuer, "NFS Internal CA");
        assert_eq!(info.names, ["db.internal", "10.0.0.5"]);
        assert_eq!(info.valid_until(), "14 Mar 2027");
        assert_eq!(info.not_before.unwrap().format("%Y-%m-%d").to_string(), "2025-03-14");
        assert!(info.matches_host);
        assert_eq!(info.sha256.split(':').count(), 32);
        assert!(info.short_fingerprint().contains(":…:"));
        assert!(!CertInfo::from_der(&sample_der(), "db.prod.internal", true).matches_host);
        assert!(CertInfo::from_der(&sample_der(), "10.0.0.5", true).matches_host);
        // Garbage gives empty fields, not a panic.
        let junk = CertInfo::from_der(&[0x30, 0x03, 1, 2, 3], "h", false);
        assert!(junk.subject.is_empty());
    }

    #[test]
    fn wildcards() {
        assert!(host_matches("a.example.com", &["*.example.com".into()], ""));
        assert!(!host_matches("a.b.example.com", &["*.example.com".into()], ""));
        assert!(host_matches("DB", &[], "db"));
    }

    #[test]
    fn mysql_greeting() {
        let mut body = vec![10];
        body.extend_from_slice(b"11.4.2-MariaDB\0");
        body.extend_from_slice(&[1, 0, 0, 0]); // connection id
        body.extend_from_slice(&[0; 8]); // auth data
        body.push(0);
        body.extend_from_slice(&(0xf7ffu16 | 0x0800).to_le_bytes());
        body.push(45);
        body.extend_from_slice(&[2, 0]);
        body.extend_from_slice(&[0xff, 0x81]);
        let g = parse_mysql_greeting(&body).unwrap();
        assert_eq!(g.version, "11.4.2-MariaDB");
        assert!(g.capabilities & CLIENT_SSL != 0 && g.capabilities > 0xffff);
        let err = parse_mysql_greeting(&[0xff, 0x6a, 0x04, b'H', b'o', b's', b't']).unwrap_err();
        assert_eq!(err, "ERROR 1130: Host");
    }
}
