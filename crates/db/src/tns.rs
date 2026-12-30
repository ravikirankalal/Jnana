//! Oracle `tnsnames.ora`: the aliases it defines, and connect descriptors
//! (`(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=X)))`).

use std::path::{Path, PathBuf};

/// One alias from a `tnsnames.ora` file, resolved to its first address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TnsAlias {
    /// As written in the file (aliases are case-insensitive).
    pub name: String,
    pub host: String,
    pub port: u16,
    /// `SERVICE_NAME`, the usual way to name the database.
    pub service: Option<String>,
    /// `SID`, the older way.
    pub sid: Option<String>,
    /// `PROTOCOL=TCPS`.
    pub tls: bool,
    /// The whole descriptor, whitespace collapsed.
    pub descriptor: String,
    /// The file it came from.
    pub file: PathBuf,
}

impl TnsAlias {
    /// `host:port/service` (or `host:port:SID`), for display.
    pub fn summary(&self) -> String {
        match (&self.service, &self.sid) {
            (Some(s), _) => format!("{}:{}/{s}", self.host, self.port),
            (None, Some(sid)) => format!("{}:{}:{sid}", self.host, self.port),
            (None, None) => format!("{}:{}", self.host, self.port),
        }
    }
}

/// Where a `tnsnames.ora` can be: `$TNS_ADMIN`, `~/oracle/network/admin`,
/// `$ORACLE_HOME/network/admin`, `~/.oracle`, in that order. The one list,
/// for connecting and for the scan.
pub(crate) fn candidate_paths(tns_admin: Option<&Path>, home: Option<&Path>, oracle_home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    out.extend(tns_admin.map(|d| d.join("tnsnames.ora")));
    out.extend(home.map(|h| h.join("oracle/network/admin/tnsnames.ora")));
    out.extend(oracle_home.map(|d| d.join("network/admin/tnsnames.ora")));
    out.extend(home.map(|h| h.join(".oracle/tnsnames.ora")));
    out
}

/// [`candidate_paths`] of this process, those that are files.
fn files_here() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let (admin, home, oracle) = (var("TNS_ADMIN"), dirs::home_dir(), var("ORACLE_HOME"));
    candidate_paths(admin.as_deref(), home.as_deref(), oracle.as_deref()).into_iter().filter(|p| p.is_file()).collect()
}

/// The first `tnsnames.ora` there is; `None` when there is none.
pub fn default_path() -> Option<PathBuf> {
    files_here().into_iter().next()
}

/// The aliases of `path` (a file, or a directory holding `tnsnames.ora`), or
/// of every file [`candidate_paths`] names, the first of one name winning.
/// Aliases without a host give nothing; `IFILE` includes are followed once.
pub fn aliases(path: Option<&Path>) -> Vec<TnsAlias> {
    read(path).0
}

/// [`aliases`], and why a file among them couldn't be read.
pub(crate) fn read(path: Option<&Path>) -> (Vec<TnsAlias>, Vec<String>) {
    let files = match path {
        Some(p) if p.is_dir() => vec![p.join("tnsnames.ora")],
        Some(p) => vec![p.to_path_buf()],
        None => files_here(),
    };
    let (mut out, mut why): (Vec<TnsAlias>, Vec<String>) = (Vec::new(), Vec::new());
    for file in files {
        let mut found = Vec::new();
        read_file(&file, &mut found, &mut why, 0);
        found.retain(|a| !out.iter().any(|had| had.name.eq_ignore_ascii_case(&a.name)));
        out.append(&mut found);
    }
    (out, why)
}

/// The alias `name` (case-insensitive) from [`aliases`].
pub fn find(name: &str, path: Option<&Path>) -> Option<TnsAlias> {
    aliases(path).into_iter().find(|a| a.name.eq_ignore_ascii_case(name.trim()))
}

fn read_file(file: &Path, out: &mut Vec<TnsAlias>, why: &mut Vec<String>, depth: usize) {
    // Capped, a file only, and in whatever encoding its editor left it.
    let text = match crate::found::read_text(file) {
        Ok(Some(text)) => text,
        Ok(None) => return,
        Err(e) => return why.push(e),
    };
    for (name, descriptor) in parse_entries(&text) {
        if name.eq_ignore_ascii_case("IFILE") {
            if depth < 3 {
                let inc = PathBuf::from(descriptor.trim_matches(|c| c == '"' || c == '\''));
                let inc = if inc.is_relative() { file.parent().unwrap_or(Path::new(".")).join(inc) } else { inc };
                read_file(&inc, out, why, depth + 1);
            }
            continue;
        }
        if let Some(addr) = parse_descriptor(&descriptor) {
            for n in name.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                out.push(TnsAlias {
                    name: n.to_string(),
                    host: addr.host.clone(),
                    port: addr.port,
                    service: addr.service.clone(),
                    sid: addr.sid.clone(),
                    tls: addr.tls,
                    descriptor: descriptor.clone(),
                    file: file.to_path_buf(),
                });
            }
        }
    }
}

/// `NAME = value` entries at the top level of a `tnsnames.ora` text, comments
/// (`#` to the end of the line) removed and whitespace collapsed.
pub(crate) fn parse_entries(text: &str) -> Vec<(String, String)> {
    let clean: String = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    let mut rest = clean.as_str();
    loop {
        let Some(eq) = rest.find('=') else { break };
        let name = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        if after.starts_with('(') {
            let mut depth = 0usize;
            let mut end = after.len();
            for (i, c) in after.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push((name, collapse(&after[..end])));
            rest = &after[end..];
        } else {
            // A plain value (IFILE = path) runs to the next whitespace.
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            out.push((name, after[..end].to_string()));
            rest = &after[end..];
        }
        if name_is_empty(&out) {
            out.pop();
        }
    }
    out
}

fn name_is_empty(out: &[(String, String)]) -> bool {
    out.last().is_some_and(|(n, _)| n.is_empty())
}

fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_whitespace() {
            continue;
        }
        out.push(c);
    }
    out
}

/// The first address of a connect descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DescriptorAddress {
    pub host: String,
    pub port: u16,
    pub service: Option<String>,
    pub sid: Option<String>,
    pub tls: bool,
}

/// The value of the first `(KEY = value)` in `desc`, case-insensitive.
fn param(desc: &str, key: &str) -> Option<String> {
    let upper = desc.to_ascii_uppercase();
    let needle = format!("({}", key.to_ascii_uppercase());
    let mut from = 0;
    while let Some(i) = upper[from..].find(&needle) {
        let start = from + i + needle.len();
        let tail = upper[start..].trim_start();
        if tail.starts_with('=') {
            let vstart = desc.len() - tail.len() + 1;
            let vend = desc[vstart..].find(')').map(|e| vstart + e)?;
            let v = desc[vstart..vend].trim();
            return (!v.is_empty() && !v.contains('(')).then(|| v.to_string());
        }
        from = start;
    }
    None
}

/// Host, port, service and protocol of a connect descriptor; `None` without a host.
pub(crate) fn parse_descriptor(desc: &str) -> Option<DescriptorAddress> {
    let host = param(desc, "HOST")?;
    let port = param(desc, "PORT").and_then(|p| p.parse().ok()).unwrap_or(1521);
    Some(DescriptorAddress {
        host,
        port,
        service: param(desc, "SERVICE_NAME"),
        sid: param(desc, "SID"),
        tls: param(desc, "PROTOCOL").is_some_and(|p| p.eq_ignore_ascii_case("TCPS")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
# Production
NFSPROD =
  (DESCRIPTION =
    (ADDRESS = (PROTOCOL = TCP)(HOST = db.prod.internal)(PORT = 1521))
    (CONNECT_DATA =
      (SERVER = DEDICATED)
      (SERVICE_NAME = nfsprod.example.com)
    )
  )

legacy, LEGACY.WORLD = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=10.0.0.5)(PORT=2484))(CONNECT_DATA=(SID=ORCL)))
broken = (DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME=x)))
"#;

    #[test]
    fn parses_aliases() {
        let dir = std::env::temp_dir().join(format!("jnana-tns-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tnsnames.ora"), FILE).unwrap();
        std::fs::write(dir.join("more.ora"), "EXTRA=(DESCRIPTION=(ADDRESS=(HOST=x)(PORT=1)))").unwrap();
        std::fs::write(dir.join("tnsnames.ora"), format!("{FILE}\nIFILE = more.ora\n")).unwrap();
        let all = aliases(Some(&dir));
        let names: Vec<&str> = all.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["NFSPROD", "legacy", "LEGACY.WORLD", "EXTRA"]);
        let p = &all[0];
        assert_eq!((p.host.as_str(), p.port, p.service.as_deref(), p.tls), ("db.prod.internal", 1521, Some("nfsprod.example.com"), false));
        assert_eq!(p.summary(), "db.prod.internal:1521/nfsprod.example.com");
        let l = &all[1];
        assert_eq!((l.host.as_str(), l.port, l.sid.as_deref(), l.tls), ("10.0.0.5", 2484, Some("ORCL"), true));
        assert_eq!(find("nfsprod", Some(&dir.join("tnsnames.ora"))).unwrap().host, "db.prod.internal");
        assert!(find("nope", Some(&dir)).is_none());
        assert!(aliases(Some(&dir.join("missing.ora"))).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn descriptor() {
        let d = parse_descriptor("(description=(address=(protocol=tcp)(host=h)(port=1600))(connect_data=(service_name=S)))").unwrap();
        assert_eq!((d.host.as_str(), d.port, d.service.as_deref()), ("h", 1600, Some("S")));
        assert!(parse_descriptor("(DESCRIPTION=)").is_none());
    }
}
