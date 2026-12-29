//! What the palette remembers between openings and restarts: how often and
//! how recently each item was picked, so the items you use rank first and
//! the empty box shows them (the Recent view).
//!
//! Kept in `palette.txt` beside the preferences, one item per line:
//!
//! ```text
//! <uses>\t<last used, unix seconds>\t<item key>
//! ```
//!
//! Lines it does not understand are skipped, so an old or hand-edited file
//! never stops the palette from opening. Written through a temporary file on
//! a background thread after each pick.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};
use jnana_ui::AppPrefs;

pub const MEMORY_FILE: &str = "palette.txt";

/// Items kept; the least valuable go first.
const KEPT: usize = 600;

/// One item's use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Use {
    pub count: u32,
    /// Unix seconds.
    pub last: i64,
}

/// Uses by item key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    uses: HashMap<String, Use>,
}

impl Memory {
    pub fn get(&self, key: &str) -> Option<Use> {
        self.uses.get(key).copied()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.uses.len()
    }

    /// Notes a pick of `key` at `now` (unix seconds).
    pub fn record(&mut self, key: &str, now: i64) {
        let entry = self.uses.entry(key.to_string()).or_insert(Use { count: 0, last: now });
        entry.count = entry.count.saturating_add(1);
        entry.last = now;
        if self.uses.len() > KEPT {
            self.prune(now);
        }
    }

    /// Drops the least valuable items past [`KEPT`].
    fn prune(&mut self, now: i64) {
        let mut ranked: Vec<(String, f32)> = self.uses.iter().map(|(k, u)| (k.clone(), frecency(*u, now))).collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (key, _) in ranked.into_iter().skip(KEPT) {
            self.uses.remove(&key);
        }
    }

    /// The ranking bonus for `key` at `now`: 0 for an item never picked.
    pub fn boost(&self, key: &str, now: i64) -> i32 {
        self.get(key).map(|u| (frecency(u, now) * 6.0).round() as i32).unwrap_or(0).min(60)
    }

    pub fn to_text(&self) -> String {
        let mut keys: Vec<&String> = self.uses.keys().collect();
        keys.sort();
        let mut out = String::new();
        for key in keys {
            let u = self.uses[key];
            out.push_str(&format!("{}\t{}\t{}\n", u.count, u.last, key));
        }
        out
    }

    /// Reads [`Self::to_text`]; lines it does not understand are skipped.
    pub fn parse(text: &str) -> Self {
        let mut uses = HashMap::new();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(count), Some(last), Some(key)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let (Ok(count), Ok(last)) = (count.trim().parse::<u32>(), last.trim().parse::<i64>()) else { continue };
            if key.is_empty() || count == 0 {
                continue;
            }
            uses.insert(key.to_string(), Use { count, last });
        }
        Memory { uses }
    }
}

/// How much a use counts now: uses weighted by how recent the last one was
/// (Firefox's frecency buckets, simplified).
pub fn frecency(u: Use, now: i64) -> f32 {
    let age = (now - u.last).max(0);
    let weight = match age {
        a if a < 3600 => 4.0,
        a if a < 86_400 => 2.0,
        a if a < 7 * 86_400 => 1.0,
        a if a < 30 * 86_400 => 0.5,
        _ => 0.25,
    };
    weight * (1.0 + (u.count as f32).ln_1p())
}

/// Seconds since the Unix epoch, now.
pub fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The app's palette memory, loaded on first use.
#[derive(Default)]
pub struct PaletteMemory {
    memory: Option<Memory>,
}

impl Global for PaletteMemory {}

/// Where the memory is kept; `None` (nothing kept) with `JNANA_NO_SESSION`
/// set, as in the headless tests, whose windows share one settings folder.
fn path(cx: &App) -> Option<PathBuf> {
    if std::env::var_os("JNANA_NO_SESSION").is_some() {
        return None;
    }
    AppPrefs::global(cx).store().map(|s| s.dir().join(MEMORY_FILE))
}

/// The palette memory, read from disk the first time.
pub fn memory(cx: &mut App) -> Memory {
    if cx.try_global::<PaletteMemory>().and_then(|m| m.memory.as_ref()).is_none() {
        let loaded = path(cx).map(|p| read(&p)).unwrap_or_default();
        cx.set_global(PaletteMemory { memory: Some(loaded) });
    }
    cx.global::<PaletteMemory>().memory.clone().unwrap_or_default()
}

/// Notes a pick of `key` and writes the memory in the background.
pub fn record(key: &str, cx: &mut App) {
    let mut memory = memory(cx);
    memory.record(key, now_secs());
    let text = memory.to_text();
    cx.set_global(PaletteMemory { memory: Some(memory) });
    let Some(path) = path(cx) else { return };
    cx.background_executor()
        .spawn(async move {
            if let Err(e) = write(&path, &text) {
                log::warn!("couldn't save the palette's recent items: {e:#}");
            }
        })
        .detach();
}

/// Whether every line of the file is one this version reads.
fn reads_whole(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| text.lines().all(|l| l.trim().is_empty() || Memory::parse(l).uses.len() == 1))
}

fn read(path: &Path) -> Memory {
    let bytes = std::fs::read(path);
    let whole = match &bytes {
        Ok(bytes) => reads_whole(bytes),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    jnana_db::files::note_read(path, whole);
    bytes.ok().map(|b| Memory::parse(&String::from_utf8_lossy(&b))).unwrap_or_default()
}

fn write(path: &Path, text: &str) -> anyhow::Result<()> {
    jnana_db::files::save(path, reads_whole, || jnana_db::files::replace(path, text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_back_as_written() {
        let mut m = Memory::default();
        m.record("table:1:public.orders", 1_000);
        m.record("table:1:public.orders", 2_000);
        m.record("action:format-sql", 1_500);
        let back = Memory::parse(&m.to_text());
        assert_eq!(back, m);
        assert_eq!(back.get("table:1:public.orders"), Some(Use { count: 2, last: 2_000 }));
    }

    #[test]
    fn bad_lines_are_skipped() {
        let text = "3\t100\taction:x\nnot a line\n\t\t\nx\t1\tkey\n2\t5\tfile:/a\tb.sql\n0\t9\tzero\n";
        let m = Memory::parse(text);
        assert_eq!(m.len(), 2);
        assert_eq!(m.get("action:x"), Some(Use { count: 3, last: 100 }));
        assert_eq!(m.get("file:/a\tb.sql"), Some(Use { count: 2, last: 5 }), "a tab in the key survives");
    }

    #[test]
    fn recent_and_frequent_items_rank_higher() {
        let now = 10_000_000;
        let mut m = Memory::default();
        m.record("old", now - 40 * 86_400);
        m.record("recent", now - 60);
        for _ in 0..5 {
            m.record("often", now - 3 * 86_400);
        }
        assert_eq!(m.boost("never", now), 0);
        assert!(m.boost("recent", now) > m.boost("old", now));
        assert!(m.boost("often", now) > m.boost("old", now));
        assert!(m.boost("recent", now) <= 60);
    }

    #[test]
    fn the_least_valuable_items_go_past_the_limit() {
        let now = 10_000_000;
        let mut m = Memory::default();
        m.record("keep", now);
        m.record("keep", now);
        for i in 0..KEPT + 10 {
            m.record(&format!("k{i}"), now - 90 * 86_400 + i as i64);
        }
        assert!(m.len() <= KEPT);
        assert!(m.get("keep").is_some());
    }
}
