//! What an import from DBeaver would do (phase 11d): each connection with
//! its key, whether Jnana already has it, its scripts and their statements,
//! and the environment it lands in. Nothing is saved here.

use std::path::Path;

use super::{Found, Imported, Script};
use crate::sql::LexRules;
use crate::{ConnectionProfile, Engine, Environment};

/// One row of the import's step 2.
#[derive(Debug, Clone)]
pub struct PlanRow {
    pub imported: Imported,
    /// [`crate::found::key`] of its profile.
    pub key: String,
    /// A connection already in Jnana with the same target
    /// ([`crate::found::same_target`]): the import adds only its scripts and
    /// statements.
    pub existing: Option<uuid::Uuid>,
    /// Its scripts in DBeaver.
    pub scripts: usize,
    /// The statements in those scripts (what goes to History).
    pub statements: usize,
    /// DBeaver's connection type mapped (dev → Development, test → Staging,
    /// prod → Production), else a guess from the host, else Development.
    pub environment: Environment,
}

/// The plan for `found` against the connections Jnana has.
pub fn plan(found: &Found, existing: &[ConnectionProfile]) -> Vec<PlanRow> {
    found
        .connections
        .iter()
        .map(|c| {
            let key = crate::found::key(&c.profile);
            let mine: Vec<&Script> = found.scripts.iter().filter(|s| s.connection.as_deref() == Some(c.dbeaver_id.as_str())).collect();
            let statements = mine.iter().map(|s| statements_as(s, c.profile.engine).len()).sum();
            PlanRow {
                key: key.clone(),
                existing: existing.iter().find(|p| crate::found::same_target(p, &c.profile)).map(|p| p.id),
                scripts: mine.len(),
                statements,
                environment: c.profile.environment.or_else(|| Environment::guess(&c.profile.host)).unwrap_or(Environment::Development),
                imported: c.clone(),
            }
        })
        .collect()
}

/// The statements of a script with the line each starts on (1-based), for
/// [`crate::History::import_statements`]. The engine is guessed from the
/// text; [`statements_as`] when the connection is known.
pub fn statements(script: &Script) -> Vec<(String, u32)> {
    let Some(src) = read(&script.path) else { return Vec::new() };
    split(&src, |s| crate::sql::split_ranges(s, LexRules::hint(s)))
}

/// [`statements`] split by `engine`'s rules (the editor's splitter).
pub fn statements_as(script: &Script, engine: Engine) -> Vec<(String, u32)> {
    let Some(src) = read(&script.path) else { return Vec::new() };
    split(&src, |s| crate::sql::split_with_ranges(s, engine))
}

/// Scripts are read only up to the size the import copies.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_BYTES {
        return None;
    }
    std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub(super) fn split(src: &str, ranges: impl Fn(&str) -> Vec<std::ops::Range<usize>>) -> Vec<(String, u32)> {
    ranges(src)
        .into_iter()
        .filter_map(|r| {
            let piece = src.get(r.clone())?;
            let lead = piece.len() - piece.trim_start().len();
            let text = piece.trim();
            if text.is_empty() {
                return None;
            }
            let line = src[..r.start + lead].matches('\n').count() as u32 + 1;
            Some((text.to_string(), line))
        })
        .collect()
}
