//! Posting a report to Sentry: the DSN, the envelope, and the system's
//! `curl` behind a trait so tests post nowhere.
//!
//! Not here: what a report holds (`event.rs`) or when it is sent
//! (`reporter.rs`).

use std::io::{self, Write as _};
use std::process::{Command, Stdio};

use chrono::{SecondsFormat, Utc};
use uuid::Uuid;

/// The project's DSN (docs/PHASE27.md). It only allows sending.
pub const DSN: &str = "https://c10aa369b7550cf0118f78ce95f6effd@o4512646532759552.ingest.de.sentry.io/4512646545604688";

/// A DSN's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dsn {
    dsn: String,
    key: String,
    url: String,
}

impl Dsn {
    pub fn parse(dsn: &str) -> Option<Self> {
        let (key, rest) = dsn.strip_prefix("https://")?.split_once('@')?;
        let (host, project) = rest.split_once('/')?;
        if key.is_empty() || host.is_empty() || project.is_empty() {
            return None;
        }
        Some(Self { dsn: dsn.into(), key: key.into(), url: format!("https://{host}/api/{project}/envelope/") })
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn auth(&self, version: &str) -> String {
        format!("Sentry sentry_version=7, sentry_key={}, sentry_client=jnana/{version}", self.key)
    }

    /// One event, byte for byte as `text`.
    pub(crate) fn envelope(&self, id: Uuid, text: &str) -> Vec<u8> {
        let header = serde_json::json!({
            "event_id": id.simple().to_string(),
            "sent_at": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            "dsn": self.dsn,
        });
        let item = serde_json::json!({ "type": "event", "length": text.len() });
        format!("{header}\n{item}\n{text}\n").into_bytes()
    }
}

/// How an envelope leaves the machine.
pub trait Transport: Send + Sync {
    /// Posts `body` to `url` with the Sentry auth header; an error means it
    /// was not accepted.
    fn post(&self, url: &str, auth: &str, body: &[u8]) -> io::Result<()>;
}

/// The system's `curl`.
pub struct Curl;

impl Transport for Curl {
    fn post(&self, url: &str, auth: &str, body: &[u8]) -> io::Result<()> {
        let mut child = Command::new("curl")
            // -q first: the user's ~/.curlrc adds nothing to the request.
            .args(["-q", "--silent", "--show-error", "--fail", "--max-time", "20", "--user-agent", "jnana"])
            .args(["--header", "Content-Type: application/x-sentry-envelope", "--header"])
            .arg(format!("X-Sentry-Auth: {auth}"))
            .args(["--data-binary", "@-", url])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(body)?;
        }
        let out = child.wait_with_output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}
