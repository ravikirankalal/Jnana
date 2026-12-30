//! Small, bounded helpers the readers share: capped file reads, `~` paths,
//! INI, JSON with comments, a tolerant XML scan, the project-folder walk.

use std::collections::VecDeque;
use std::io::{Read as _, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Hit;
use crate::found::SourceRef;
use crate::ConnectionProfile;

/// What a place has given so far, for a scan that stops waiting for it.
pub(crate) type Kept = Arc<parking_lot::Mutex<Vec<Hit>>>;

thread_local! {
    static KEPT: std::cell::RefCell<Option<Kept>> = const { std::cell::RefCell::new(None) };
}

/// Runs `read` with `into` taking what it hands over ([`keep`]).
pub(crate) fn keeping_in<T>(into: Kept, read: impl FnOnce() -> T) -> T {
    KEPT.with(|k| *k.borrow_mut() = Some(into));
    let out = read();
    KEPT.with(|k| *k.borrow_mut() = None);
    out
}

/// A reader hands over everything it has so far, as it goes through its
/// files or clients.
pub(crate) fn keep(hits: &[Hit]) {
    KEPT.with(|k| {
        if let Some(kept) = k.borrow().as_ref() {
            *kept.lock() = hits.to_vec();
        }
    });
}

/// Larger files are not a tool's settings; they are skipped with a note.
pub(crate) const MAX_FILE: u64 = 4 * 1024 * 1024;

/// The file's text: `Ok(None)` when there is none, `Err` when it can't be
/// read or is too large.
pub(crate) fn read_text(path: &Path) -> Result<Option<String>, String> {
    Ok(read_bytes(path)?.map(|b| decode(&b)))
}

/// [`read_text`]'s bytes: only a file (never a FIFO or a device, which are
/// not opened), and no larger than [`MAX_FILE`].
pub(crate) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("couldn't read {} ({e})", path.display())),
    };
    if meta.len() > MAX_FILE {
        return Err(format!("{} is too large to read", path.display()));
    }
    std::fs::read(path).map(Some).map_err(|e| format!("couldn't read {} ({e})", path.display()))
}

/// The largest SQLite settings file read (pgAdmin's and Beekeeper's hold
/// histories too).
const MAX_DATABASE: u64 = 256 * 1024 * 1024;

/// Another program's SQLite file, opened on a private copy: SQLite writes
/// beside a database even to read one in WAL mode, and Jnana creates and
/// changes nothing there.
pub(crate) struct SqliteCopy {
    pub conn: rusqlite::Connection,
    /// Whether SQLite finds it whole.
    pub sound: bool,
    dir: PathBuf,
}

impl Drop for SqliteCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Copies `path` and what belongs to it (`-wal`, `-journal`) and opens the
/// copy; tried twice when the program writes meanwhile. `what` is the file as
/// an error names it.
pub(crate) fn sqlite_copy(path: &Path, what: &str) -> Result<SqliteCopy, String> {
    let dir = std::env::temp_dir().join(format!("jnana-found-{}", uuid::Uuid::new_v4().simple()));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(|e| format!("couldn't read {what} ({e})"))?;
    let copied = copy_still(path, &dir).or_else(|_| copy_still(path, &dir));
    let opened = copied.and_then(|copy| rusqlite::Connection::open(copy).map_err(|e| e.to_string()));
    match opened {
        Ok(conn) => {
            let sound = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)).is_ok_and(|r| r == "ok");
            Ok(SqliteCopy { conn, sound, dir })
        }
        Err(why) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(format!("couldn't read {what} ({why})"))
        }
    }
}

/// One copy into `dir`; an error when the files changed while they were read.
fn copy_still(path: &Path, dir: &Path) -> Result<PathBuf, String> {
    let beside = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let files = [(path.to_path_buf(), "db"), (beside("-wal"), "db-wal"), (beside("-journal"), "db-journal")];
    let state = || files.iter().map(|(f, _)| std::fs::metadata(f).ok().map(|m| (m.len(), m.modified().ok()))).collect::<Vec<_>>();
    let before = state();
    for (from, name) in &files {
        let to = dir.join(name);
        let _ = std::fs::remove_file(&to);
        match std::fs::metadata(from) {
            Ok(m) if !m.is_file() => return Err("it is not a file".into()),
            Ok(m) if m.len() > MAX_DATABASE => return Err("it is too large".into()),
            Ok(_) => {
                std::fs::copy(from, &to).map_err(|e| e.to_string())?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && *name != "db" => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    if state() != before {
        return Err("it is in use; scan again".into());
    }
    Ok(dir.join("db"))
}

/// The bytes as text: a byte-order mark says UTF-8 or UTF-16 (Windows
/// editors), and is not part of it.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], of: fn([u8; 2]) -> u16| String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| of([c[0], c[1]])).collect::<Vec<_>>());
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The note for a file that is there but not what its name says: `found`,
/// whether anything could still be read from it.
pub(crate) fn damaged(home: &Path, path: &Path, found: bool) -> String {
    let file = tilde(home, path);
    if found { format!("{file} is damaged; read what could be") } else { format!("couldn't read {file}") }
}

/// Whether `text` is not well-formed XML: a tag left open or closed out of
/// turn, or a quote, comment or section never closed. Not a validator.
pub(crate) fn xml_broken(text: &str) -> bool {
    let mut open: Vec<&str> = Vec::new();
    let mut rest = text;
    let mut any = false;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let section = [("!--", "-->"), ("![CDATA[", "]]>"), ("?", "?>")].into_iter().find(|(start, _)| rest.starts_with(start));
        if let Some((_, end)) = section {
            let Some(e) = rest.find(end) else { return true };
            rest = &rest[e + end.len()..];
            continue;
        }
        let Some(gt) = tag_end(rest) else { return true };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('!') {
            continue;
        }
        let closing = tag.strip_prefix('/');
        let name = closing.unwrap_or(tag).split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or_default();
        if closing.is_some() {
            if open.pop() != Some(name) {
                return true;
            }
        } else if !tag.ends_with('/') {
            open.push(name);
        }
        any = true;
    }
    !any || !open.is_empty()
}

/// Whether `text` is YAML that no parser would take, in the ways a hand edit
/// breaks it: a flow list or map, or a quoted value, never closed, or a tab
/// indenting a line. Not a parser.
pub(crate) fn yaml_broken(text: &str) -> bool {
    // Open brackets and the open quote of the value being read.
    let (mut depth, mut quote) = (0usize, None::<char>);
    // The indent of a block scalar's key: its deeper lines are text.
    let mut block: Option<usize> = None;
    for line in text.lines() {
        let t = line.trim();
        let indent = line.len() - line.trim_start().len();
        let mut value = t;
        if depth == 0 && quote.is_none() {
            if t.is_empty() || t.starts_with('#') || t.starts_with("<%") || block.is_some_and(|b| indent > b) {
                continue;
            }
            block = None;
            if line[..indent].contains('\t') {
                return true;
            }
            while let Some(item) = value.strip_prefix("- ") {
                value = item.trim_start();
            }
            if let Some((_, v)) = value.split_once(": ") {
                value = v.trim_start();
            }
            if value.starts_with(['|', '>']) {
                block = Some(indent);
                continue;
            }
            // Only a value that begins with one opens a list, map or quote.
            if !value.starts_with(['[', '{', '"', '\'']) {
                continue;
            }
        }
        let mut before = ' ';
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            match quote {
                Some('"') if c == '\\' => {
                    chars.next();
                }
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None => match c {
                    '"' | '\'' => quote = Some(c),
                    '[' | '{' => depth += 1,
                    ']' | '}' => depth = depth.saturating_sub(1),
                    '#' if before.is_whitespace() => break,
                    _ => {}
                },
            }
            before = c;
        }
    }
    depth > 0 || quote.is_some()
}

/// The last `max` bytes of the file (shell histories grow without end; the
/// recent commands are the ones that matter).
pub(crate) fn read_tail(path: &Path, max: u64) -> Option<String> {
    // Before opening: a FIFO would hold the scan until someone wrote to it.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > max {
        f.seek(SeekFrom::Start(len - max)).ok()?;
    }
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    // Cut the partial first line.
    Some(if len > max { text.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or_default() } else { text })
}

/// `path` with the home folder shown as `~`.
pub(crate) fn tilde(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// `~/x` and `$HOME/x` against `home`.
pub(crate) fn expand(home: &Path, s: &str) -> PathBuf {
    let s = s.trim().trim_matches('"');
    if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("$HOME/")).or_else(|| s.strip_prefix("${HOME}/")) {
        home.join(rest)
    } else if s == "~" {
        home.to_path_buf()
    } else {
        PathBuf::from(s)
    }
}

/// The platform's settings folder under `home` (`~/.config`,
/// `~/Library/Application Support`, `AppData/Roaming`).
pub(crate) fn config_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        home.join("AppData/Roaming")
    } else {
        home.join(".config")
    }
}

/// The platform's data folder under `home` (`~/.local/share` on Linux).
pub(crate) fn data_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        home.join("AppData/Roaming")
    } else {
        home.join(".local/share")
    }
}

/// The subfolders of `dir` (none when it can't be read), sorted.
pub(crate) fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).take(500).collect();
    out.sort();
    out
}

/// A found connection from `place`, labelled; the profile gets a name when
/// it has none.
pub(crate) fn hit(place: &'static str, label: impl Into<String>, detail: Option<String>, mut profile: ConnectionProfile) -> Hit {
    if profile.name.trim().is_empty() {
        profile.name = profile.suggested_name();
    }
    let has_password = !profile.password.is_empty();
    Hit { profile, source: SourceRef { place, label: label.into(), detail, has_password }, needs_you: Vec::new(), scripts: 0, history: 0 }
}

/// INI sections in file order: `(section, [(key, value)])`. Keys before
/// any section go under "". `#` and `;` start comments; values lose quotes.
pub(crate) fn ini(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = vec![(String::new(), Vec::new())];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push((name.trim().to_string(), Vec::new()));
            continue;
        }
        let (k, v) = match line.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (line, ""),
        };
        let v = unquote(v);
        if let Some(last) = out.last_mut() {
            last.1.push((k.to_ascii_lowercase().replace('_', "-"), v.to_string()));
        }
    }
    out.retain(|(name, kv)| !name.is_empty() || !kv.is_empty());
    out
}

pub(crate) fn unquote(v: &str) -> &str {
    let v = v.trim();
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            return &v[1..v.len() - 1];
        }
    }
    v
}

/// The value of `key` in an INI section.
pub(crate) fn get<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

/// JSON with `//` and `/* */` comments and trailing commas (VS Code's
/// settings) made plain JSON.
pub(crate) fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_str = false;
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            _ => out.push(c),
        }
    }
    // Trailing commas: a comma followed only by whitespace and } or ].
    let mut clean = String::with_capacity(out.len());
    let bytes: Vec<char> = out.chars().collect();
    let mut in_str = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            clean.push(c);
            if c == '\\' && i + 1 < bytes.len() {
                clean.push(bytes[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            clean.push(c);
        } else if c == ',' {
            let next = bytes[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                clean.push(c);
            }
        } else {
            clean.push(c);
        }
        i += 1;
    }
    clean
}

/// One XML element found by [`xml_elements`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct El<'a> {
    pub attrs: &'a str,
    pub inner: &'a str,
}

impl<'a> El<'a> {
    pub fn attr(&self, name: &str) -> Option<String> {
        xml_attr(self.attrs, name)
    }

    /// The text of the first child element `tag`.
    pub fn child(&self, tag: &str) -> Option<String> {
        xml_elements(self.inner, tag).first().map(|e| xml_unescape(e.inner.trim())).filter(|s| !s.is_empty())
    }

    pub fn text(&self) -> String {
        xml_unescape(self.inner.trim())
    }
}

/// Every `<tag …>…</tag>` (or `<tag …/>`) in `text`, outermost first and
/// nested ones of the same tag inside them skipped. Tolerant: enough for the
/// settings files of SQL clients, not a validating parser.
pub(crate) fn xml_elements<'a>(text: &'a str, tag: &str) -> Vec<El<'a>> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = text[pos..].find(&open) {
        let start = pos + i;
        let after = start + open.len();
        // `<tag` must end the name: `<value` is not `<values`.
        match text[after..].chars().next() {
            Some(c) if c.is_whitespace() || c == '>' || c == '/' => {}
            _ => {
                pos = after;
                continue;
            }
        }
        let Some(gt) = tag_end(&text[after..]) else { break };
        let head_end = after + gt;
        let self_closing = text[..head_end].ends_with('/');
        let attrs = text[after..if self_closing { head_end - 1 } else { head_end }].trim();
        if self_closing {
            out.push(El { attrs, inner: "" });
            pos = head_end + 1;
            continue;
        }
        // Find the matching close, counting nested opens of the same tag.
        let body_start = head_end + 1;
        let mut depth = 1usize;
        let mut scan = body_start;
        let mut end = None;
        while depth > 0 {
            let next_open = text[scan..].find(&open).map(|i| scan + i);
            let next_close = text[scan..].find(&close).map(|i| scan + i);
            match (next_open, next_close) {
                (Some(o), Some(c)) if o < c => {
                    let a = o + open.len();
                    let is_tag = text[a..].chars().next().is_some_and(|c| c.is_whitespace() || c == '>' || c == '/');
                    let self_close = is_tag && tag_end(&text[a..]).is_some_and(|g| text[..a + g].ends_with('/'));
                    if is_tag && !self_close {
                        depth += 1;
                    }
                    scan = a;
                }
                (_, Some(c)) => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(c);
                    }
                    scan = c + close.len();
                }
                _ => break,
            }
        }
        let Some(end) = end else { break };
        out.push(El { attrs, inner: &text[body_start..end] });
        pos = end + close.len();
    }
    out
}

/// The offset of the `>` ending a start tag, quotes respected.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// The value of attribute `name` in a start tag's attribute text.
pub(crate) fn xml_attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    loop {
        let i = rest.find(name)?;
        let before_ok = i == 0 || rest[..i].ends_with(|c: char| c.is_whitespace());
        let after = rest[i + name.len()..].trim_start();
        if before_ok && let Some(v) = after.strip_prefix('=') {
            let v = v.trim_start();
            let q = v.chars().next()?;
            if q == '"' || q == '\'' {
                let end = v[1..].find(q)?;
                return Some(xml_unescape(&v[1..1 + end]));
            }
        }
        rest = &rest[i + name.len()..];
    }
}

pub(crate) fn xml_unescape(s: &str) -> String {
    let s = s.strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")).unwrap_or(s);
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#10;", "\n").replace("&amp;", "&")
}

/// Folders the project walk skips: dependencies, build output, VCS.
const SKIP: &[&str] = &["node_modules", ".git", "target", "vendor", "dist", "build", ".venv", "venv", "__pycache__", ".cache", ".gradle", ".m2", "Pods"];
/// How deep under each project folder: `~/code/org/repo/sub`.
pub(crate) const PROJECT_DEPTH: usize = 3;
const MAX_DIRS: usize = 5_000;
/// A walk stops here and keeps what it has (a cold or network disk).
const WALK_LIMIT: Duration = Duration::from_secs(4);

/// What macOS asks the user's permission to read, under the home folder
/// (iCloud Drive and cloud folders are under `Library`).
const ASKS: &[&str] = &["Documents", "Desktop", "Downloads", "Library", "Pictures", "Movies", "Music", ".Trash"];

/// Whether reading `path` would have macOS ask for a permission: it, or
/// where a link on the way leads, is in a folder of [`ASKS`] or on another
/// volume. Links are read one at a time, so nothing inside such a folder is
/// touched. Always false elsewhere.
pub(crate) fn behind_a_prompt(home: &Path, path: &Path) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    // The disk ignores case; the home folder may itself be reached by a link.
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let homes = [Some(home.to_path_buf()), std::fs::canonicalize(home).ok()];
    let asked: Vec<PathBuf> = homes.iter().flatten().flat_map(|h| ASKS.iter().map(|d| low(&h.join(d)))).collect();
    let protected = |p: &Path| {
        let p = low(p);
        p.starts_with("/volumes") || asked.iter().any(|a| p.starts_with(a))
    };
    let mut path = path.to_path_buf();
    for _ in 0..16 {
        let mut prefix = PathBuf::new();
        let mut next = None;
        for part in path.components() {
            prefix.push(part);
            if protected(&prefix) {
                return true;
            }
            if let Ok(to) = std::fs::read_link(&prefix) {
                let rest = path.strip_prefix(&prefix).unwrap_or(Path::new(""));
                let from = prefix.parent().unwrap_or(Path::new("/"));
                next = Some(plain(&from.join(to).join(rest)));
                break;
            }
        }
        match next {
            Some(n) => path = n,
            None => return false,
        }
    }
    true
}

/// `path` without `.` and `..`, by its text.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// What tells two paths are one folder (`Projects` and `projects` on a disk
/// that ignores case, or two links).
#[cfg(unix)]
fn identity(dir: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).ok().map(|m| (m.dev(), m.ino()))
}
#[cfg(not(unix))]
fn identity(dir: &Path) -> Option<String> {
    std::fs::canonicalize(dir).ok().map(|p| p.to_string_lossy().to_lowercase())
}

/// The folders under `roots`, `roots` included, at most [`PROJECT_DEPTH`]
/// deep, [`MAX_DIRS`] in all and [`WALK_LIMIT`] long, each once, the shallow
/// ones of every root first. Hidden folders and dependency folders are
/// skipped; symlinks are not followed below a root, and a root that leads
/// behind a permission prompt is not read.
pub(crate) fn project_dirs(home: &Path, roots: &[PathBuf]) -> Vec<PathBuf> {
    let until = Instant::now() + WALK_LIMIT;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut queue: VecDeque<(PathBuf, usize)> = roots.iter().filter(|r| !behind_a_prompt(home, r) && r.is_dir()).map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = queue.pop_front() {
        if out.len() >= MAX_DIRS || Instant::now() > until {
            break;
        }
        if identity(&dir).is_none_or(|id| !seen.insert(id)) {
            continue;
        }
        out.push(dir.clone());
        if depth >= PROJECT_DEPTH {
            continue;
        }
        let mut children: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| {
                let n = e.file_name();
                let n = n.to_string_lossy();
                !n.starts_with('.') && !SKIP.contains(&n.as_ref())
            })
            .map(|e| e.path())
            .collect();
        children.sort();
        queue.extend(children.into_iter().map(|c| (c, depth + 1)));
    }
    out
}

/// "~/code/shop-api" for a file in that folder.
pub(crate) fn folder_of(home: &Path, file: &Path) -> String {
    tilde(home, file.parent().unwrap_or(file))
}
