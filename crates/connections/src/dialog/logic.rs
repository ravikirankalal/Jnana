//! The dialog's words and decisions, without UI: suggested names, the
//! environment guess, Advanced summaries, error copy, the Changes list.
//! Copy follows the approved canvas "Jnana v2 phase 3: connections".

use jnana_db::{
    ConnectionProfile, Engine, Environment, OracleConnectBy, PasswordSource, ReconnectMode, SshAuth, TabColor, TlsMode,
};

use crate::core_api::{ConnectError, ConnectErrorKind, Fix, Stage};

/// How the masked password reads in the Address line.
pub const MASK: &str = "••••";

/// Whether `text`, a connection string as far as it is written, could hold a
/// password, so its field must be masked. It errs on the side of yes, and
/// says yes before the password's first character: at the ":" after a user
/// ("postgres://app:"), at a "=" (`password=`), at the first space of a
/// command (`mysql -p…`), at the "/" of `user/password@db`. A port's ":" is
/// therefore masked too: nothing tells it from a password's until later.
pub fn may_hold_secret(text: &str) -> bool {
    let t = text.trim_start();
    if t.contains(char::is_whitespace) || t.contains('=') {
        return true;
    }
    let bare = t.strip_prefix("jdbc:").unwrap_or(t);
    match bare.split_once("://") {
        // A path follows "/" in a PostgreSQL or MySQL URL; elsewhere it may
        // be `user/password`.
        Some((scheme, rest)) => rest.contains(':') || rest.contains('/') && !matches!(scheme, "postgres" | "postgresql" | "mysql" | "mariadb"),
        // "postgres:" or "postgres:/" still being typed holds nothing yet.
        None => match bare.split_once(':') {
            Some((_, after)) => !"//".starts_with(after),
            None => bare.contains('/') || bare.contains('@'),
        },
    }
}

/// Whether a find field that also takes connection strings could hold a
/// password. A search is words and "host:port"; anything past that is masked,
/// readable string or not: an "@" or "=", a command line, and in a first word
/// a "/" after it began, or a ":" followed by more than digits. A needless
/// mask ("host/db") costs less than a password in sight.
pub fn find_may_hold_secret(text: &str) -> bool {
    let t = text.trim_start();
    let mut words = t.split_whitespace();
    let first = words.next().unwrap_or("");
    let command = matches!(first, "mysql" | "mariadb" | "mysqldump" | "mycli" | "psql" | "pgcli" | "pg_dump" | "sqlplus" | "sqlcl")
        && words.next().is_some();
    if t.contains('@') || t.contains('=') || t.contains(" -h ") || command {
        return true;
    }
    match first.find(['/', ':']) {
        Some(at) if at > 0 => first[at..].starts_with('/') || !first[at + 1..].chars().all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// Why a string couldn't be read, without quoting back what may be a
/// password (a parse error quotes the part it didn't understand).
pub fn safe_reason(text: &str, why: String) -> String {
    let quotes_the_text = why.split('“').skip(1).any(|part| !part.split('”').next().unwrap_or_default().ends_with("://"));
    if may_hold_secret(text) && quotes_the_text {
        "That string can’t be read. Check it, then press Enter.".into()
    } else {
        why
    }
}

/// Whether `text` is what was just pasted: it is the clipboard's text, and it
/// arrived more than one character at once (`before`: its length before).
pub fn is_paste(clipboard: Option<&str>, text: &str, before: usize) -> bool {
    let squeezed = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    text.chars().count() > before + 1 && clipboard.is_some_and(|clip| squeezed(clip) == squeezed(text))
}

/// The part of `new` that differs from `old`, as (before, changed, after),
/// cut between characters: what Edit lights in the Address line.
pub fn changed_span(old: &str, new: &str) -> (String, String, String) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count().min(a.len().min(b.len()) - head);
    let part = |from: usize, to: usize| b[from..to].iter().collect::<String>();
    (part(0, head), part(head, b.len() - tail), part(b.len() - tail, b.len()))
}

/// Reads the Port field (empty is the engine's default).
pub fn parse_port(text: &str) -> Result<Option<u16>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<u16>().ok().filter(|p| *p > 0).map(Some).ok_or_else(|| format!("“{t}” isn’t a port. Use a number from 1 to 65535."))
}

/// Whether `page` holds more than its defaults, so the page list draws it in
/// ink and not muted.
pub fn page_holds(page: Page, p: &ConnectionProfile) -> bool {
    match page {
        Page::Connection => true,
        Page::Safety => section_summary(SectionKey::Safety, p, 0) != "Defaults",
        Page::Ssh => p.ssh.is_some(),
        Page::Tls => p.tls_mode != TlsMode::default_for(p.engine),
        Page::Session => {
            let s = &p.engine_settings;
            p.opens_in().is_some()
                || !p.session_sql.trim().is_empty()
                || match p.engine {
                    Engine::Postgres => !s.postgres.search_path.trim().is_empty() || !s.postgres.application_name.trim().is_empty(),
                    Engine::MySql => [&s.mysql.charset, &s.mysql.collation, &s.mysql.time_zone, &s.mysql.sql_mode].iter().any(|v| !v.trim().is_empty()),
                    Engine::Oracle => s.oracle.wallet.is_some() || s.oracle.nls.iter().any(|(_, v)| !v.trim().is_empty()),
                }
        }
        Page::Connections => jnana_db::clamp_sessions(p.max_sessions) != jnana_db::DEFAULT_MAX_SESSIONS,
    }
}

fn tns_alias(p: &ConnectionProfile) -> Option<&str> {
    match &p.engine_settings.oracle.connect_by {
        OracleConnectBy::Tns(alias) if p.engine == Engine::Oracle => Some(alias.as_str()),
        _ => None,
    }
}

/// The live connection string: the password as `••••`.
pub fn preview(p: &ConnectionProfile) -> String {
    if let Some(alias) = tns_alias(p) {
        let user = if p.password.is_empty() { p.user.clone() } else { format!("{}:••••", p.user) };
        return format!("oracle://{user}@{alias}");
    }
    p.masked_url()
}

/// The connection string for the clipboard: the password left out.
pub fn copy_string(p: &ConnectionProfile) -> String {
    if let Some(alias) = tns_alias(p) {
        return format!("oracle://{}@{alias}", p.user);
    }
    p.to_url(false)
}

/// `shop on db.prod.internal`; the host alone without a database; the TNS
/// alias in lower case.
pub fn suggested_name(p: &ConnectionProfile) -> String {
    if let Some(alias) = tns_alias(p) {
        return alias.to_ascii_lowercase();
    }
    let host = if p.host.trim().is_empty() { "localhost" } else { p.host.trim() };
    if p.database.trim().is_empty() { host.to_string() } else { format!("{} on {host}", p.database.trim()) }
}

/// The environment a New connection starts on, from its host (a loopback
/// host reads as Local).
pub fn guess_environment(host: &str) -> Option<Environment> {
    Environment::guess(host)
}

/// The environments the dialog offers, in order.
pub const ENVIRONMENTS: [Option<Environment>; 5] =
    [None, Some(Environment::Local), Some(Environment::Development), Some(Environment::Staging), Some(Environment::Production)];

pub fn environment_label(env: Option<Environment>) -> &'static str {
    env.map_or("None", |e| e.label())
}

/// Tab colours in swatch order, `None` first ("No colour").
pub const COLORS: [Option<TabColor>; 5] =
    [None, Some(TabColor::Blue), Some(TabColor::Green), Some(TabColor::Amber), Some(TabColor::Red)];

pub fn color_label(color: Option<TabColor>) -> &'static str {
    color.map_or("No colour", |c| c.label())
}

/// "Read-only" in the Safety summary: who enforces it (approved mockup 2.3).
pub fn read_only_summary(engine: Engine) -> &'static str {
    if engine.capabilities().server_read_only { "Read-only, enforced by the server" } else { "Read-only, checked by Jnana" }
}

/// Under the Read-only switch, when the server enforces it (PostgreSQL,
/// MySQL); `None` otherwise.
pub fn read_only_enforced_note(p: &ConnectionProfile) -> Option<String> {
    if !p.engine.capabilities().server_read_only {
        return None;
    }
    let engine = p.engine.label();
    p.read_only
        .then(|| format!("{engine} enforces this: the session is read-only on the server, checked after every connect."))
}

/// The Oracle read-only advice: use a database user with only SELECT
/// privileges (decisions D5, D6: static, always shown on Oracle read-only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    pub title: &'static str,
    pub why: &'static str,
    /// "A user with only SELECT privileges is the reliable guard. This
    /// connection signs in as " + `user` + "."
    pub guard: &'static str,
    /// The signed-in user (`profile.user`).
    pub user: String,
    /// A copyable example for a DBA.
    pub grant: Vec<String>,
    pub foot: String,
}

/// The advice for `p`: `None` unless it is an Oracle profile with Read-only on.
pub fn oracle_read_only_advice(p: &ConnectionProfile) -> Option<Advice> {
    if p.engine.capabilities().server_read_only || !p.read_only {
        return None;
    }
    let user = if p.user.trim().is_empty() { "this user".to_string() } else { p.user.trim().to_string() };
    let owner = if p.user.trim().is_empty() { "owner".to_string() } else { p.user.trim().to_ascii_lowercase() };
    let ro = format!("{owner}_ro");
    Some(Advice {
        title: "Use a read-only database user",
        why: "Oracle has no read-only mode for a whole session. Jnana reads each statement and blocks writes, but it can’t see inside procedures and functions, so a statement that calls one can still change data.",
        guard: "A user with only SELECT privileges is the reliable guard. This connection signs in as ",
        user,
        grant: vec![
            format!("CREATE USER {ro} IDENTIFIED BY \"choose-a-password\";"),
            format!("GRANT CREATE SESSION TO {ro};"),
            format!("GRANT SELECT ON {owner}.table_name TO {ro};"),
        ],
        foot: format!("A DBA can create one like this. Grant SELECT on each table you need, then sign in here as {ro}."),
    })
}

/// Board AC: the Safety page's one-line hints (the rest is in each ⓘ).
pub const READ_ONLY_HINT: &str = "Reads only, for you and agents";
pub const RECONNECT_SHORT: &str = "Production starts on Manual";

/// Reconnect's ⓘ (approved mockup 3.0d's hint).
pub const RECONNECT_HINT: &str = "Manual: after a lost session nothing runs until you choose Reconnect, and you see what was lost first. Automatic: the next statement reconnects. Production connections start on Manual.";

/// A settings section, shown on a page (see [`Page::sections`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionKey {
    Ssh,
    Tls,
    Safety,
    /// The query connection pool (phase 5a).
    Connections,
    PgSettings,
    SessionSql,
    PasswordSource,
    /// The schema tabs start in (PostgreSQL, Oracle).
    OpensIn,
    /// Oracle's `host:port/service`, as it connects.
    EzConnect,
    MyCharset,
    MyTimeZone,
    MySqlMode,
    OraWallet,
    OraTns,
    OraNls,
}

impl SectionKey {
    pub fn title(self) -> &'static str {
        use SectionKey::*;
        match self {
            Ssh => "SSH tunnel",
            Tls => "TLS",
            Safety => "Safety",
            Connections => "Connections",
            PgSettings => "PostgreSQL settings",
            SessionSql => "Session setup SQL",
            PasswordSource => "Password source",
            OpensIn => "Opens in",
            EzConnect => "EZConnect",
            MyCharset => "Character set and collation",
            MyTimeZone => "Time zone",
            MySqlMode => "sql_mode: how strict MySQL is",
            OraWallet => "Wallet: stored credentials and certificates",
            OraTns => "Import tnsnames.ora",
            OraNls => "NLS: date and number formats",
        }
    }
}

/// The pages of the connection dialog (phase 11, boards ConnNew2 and
/// ConnEdit*): one list at the left for New and Edit alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Connection,
    Safety,
    Ssh,
    Tls,
    /// The engine's own session settings.
    Session,
    Connections,
}

impl Page {
    pub const ALL: [Page; 6] = [Page::Connection, Page::Safety, Page::Ssh, Page::Tls, Page::Session, Page::Connections];

    pub fn title(self, engine: Engine) -> String {
        match self {
            Page::Connection => "Connection".into(),
            // Board AC: no agent settings here (they are Jnana's).
            Page::Safety => "Safety".into(),
            Page::Ssh => "SSH tunnel".into(),
            Page::Tls => "TLS".into(),
            Page::Session => format!("{} session", engine.label()),
            Page::Connections => "Connections".into(),
        }
    }

    /// The line under the page's title.
    pub fn intro(self) -> &'static str {
        match self {
            Page::Connection => "Where Jnana connects and who it signs in as.",
            Page::Safety => "Read-only, sessions and results on this connection.",
            Page::Ssh => "Reach a database that is only open to a gateway host.",
            Page::Tls => "Encrypt the connection and check who the server is.",
            Page::Session => "Settings Jnana applies each time it opens a session.",
            Page::Connections => "How many sessions Jnana may open for queries.",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Page::Connection => "connection",
            Page::Safety => "safety",
            Page::Ssh => "ssh",
            Page::Tls => "tls",
            Page::Session => "session",
            Page::Connections => "connections",
        }
    }

    /// The settings sections the page shows, in order.
    pub fn sections(self, engine: Engine) -> &'static [SectionKey] {
        use SectionKey::*;
        match (self, engine) {
            (Page::Connection, _) => &[],
            (Page::Safety, _) => &[Safety],
            (Page::Ssh, _) => &[Ssh],
            (Page::Tls, _) => &[Tls],
            (Page::Session, Engine::Postgres) => &[OpensIn, PgSettings, SessionSql],
            (Page::Session, Engine::MySql) => &[MyCharset, MyTimeZone, MySqlMode, SessionSql],
            (Page::Session, Engine::Oracle) => &[OpensIn, EzConnect, OraWallet, OraTns, OraNls, SessionSql],
            (Page::Connections, _) => &[Connections],
        }
    }

    /// The page a settings section is on.
    pub fn of(key: SectionKey) -> Page {
        use SectionKey::*;
        match key {
            Ssh => Page::Ssh,
            Tls => Page::Tls,
            Safety => Page::Safety,
            Connections => Page::Connections,
            PasswordSource => Page::Connection,
            PgSettings | SessionSql | OpensIn | EzConnect | MyCharset | MyTimeZone | MySqlMode | OraWallet | OraTns | OraNls => Page::Session,
        }
    }
}

/// The line under a page's name in the list: what is set there.
/// `agents` is what agents may do here, in lower case ("ask before writes").
pub fn page_summary(page: Page, p: &ConnectionProfile, agents: &str) -> String {
    let or = |s: &str, d: &str| if s.trim().is_empty() { d.to_string() } else { s.trim().to_string() };
    match page {
        Page::Connection => {
            if let Some(alias) = tns_alias(p) {
                return format!("{}@{alias}", or(&p.user, p.engine.default_user()));
            }
            let host = or(&p.host, "localhost");
            let db = if p.database.trim().is_empty() { String::new() } else { format!("/{}", p.database.trim()) };
            format!("{}@{host}:{}{db}", or(&p.user, p.engine.default_user()), p.port)
        }
        Page::Safety => {
            let safety = section_summary(SectionKey::Safety, p, 0);
            if agents.is_empty() { safety } else { format!("{safety} · agents {agents}") }
        }
        Page::Ssh => section_summary(SectionKey::Ssh, p, 0),
        Page::Tls => match p.tls_mode {
            TlsMode::Off => "Off",
            TlsMode::Prefer => "Preferred",
            TlsMode::Require => "Required",
            TlsMode::VerifyCa => "Required, verify CA",
            TlsMode::VerifyFull => "Required, verify full",
        }
        .into(),
        Page::Session => {
            let mut parts: Vec<String> = Vec::new();
            if let Some(schema) = p.opens_in() {
                parts.push(format!("Opens in {schema}"));
            }
            match p.engine {
                Engine::Postgres => {
                    let pg = section_summary(SectionKey::PgSettings, p, 0);
                    if pg != "Default" {
                        parts.push(pg);
                    }
                }
                Engine::MySql => {
                    let my = &p.engine_settings.mysql;
                    parts.push(or(&my.charset, "utf8mb4"));
                    if !my.time_zone.trim().is_empty() {
                        parts.push(my.time_zone.trim().to_string());
                    }
                    if !my.sql_mode.trim().is_empty() {
                        parts.push("own sql_mode".into());
                    }
                }
                Engine::Oracle => {
                    parts.push(if p.engine_settings.oracle.wallet.is_some() { "Wallet".into() } else { "No wallet".into() });
                    if p.engine_settings.oracle.nls.iter().all(|(_, v)| v.trim().is_empty()) {
                        parts.push("NLS default".into());
                    } else {
                        parts.push("own NLS".into());
                    }
                }
            }
            let sql = section_summary(SectionKey::SessionSql, p, 0);
            if sql != "None" {
                parts.push(format!("setup SQL: {}", sql.to_lowercase()));
            }
            if parts.is_empty() { "Default".into() } else { parts.join(", ") }
        }
        Page::Connections => format!("Up to {} for queries", jnana_db::clamp_sessions(p.max_sessions)),
    }
}

/// A problem with the SSH key file: `None` unless SSH signs in with a key
/// file that isn't there. The path as typed (`~/.ssh/id_shop`).
pub fn key_file_problem(typed: &str) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() {
        return Some("Choose the key file.".into());
    }
    (!crate::core_api::expand(t).is_file()).then(|| format!("No file at {t}."))
}

/// The footer's status line on an Edit: what saving does to the
/// connection. `first` is the plain lead; `rest` follows in muted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditStatus {
    pub first: String,
    pub rest: String,
}

pub fn edit_status(name: &str, open: bool, changes: &[Change], reconnect: bool) -> EditStatus {
    if !open {
        return EditStatus { first: "Not open, so changes apply the next time you connect.".into(), rest: String::new() };
    }
    if changes.is_empty() {
        return EditStatus {
            first: format!("{name} is open."),
            rest: " Changes to where and how it connects reconnect it; the rest apply at once.".into(),
        };
    }
    if reconnect {
        let what = changes.iter().find(|c| !matches!(c.label, "Name" | "Tab colour" | "Query connections" | "Keep results")).map_or("A setting", |c| c.label);
        return EditStatus {
            first: format!("{what} changed, so {name} reconnects."),
            rest: " Its tabs stay open with their unsaved work; an open transaction is rolled back.".into(),
        };
    }
    EditStatus { first: "These apply at once.".into(), rest: format!(" {name} stays open.") }
}

/// "10,000".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "30 s", "2 min", "500 ms".
pub fn timeout_label(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms % 60_000 == 0 && ms >= 60_000 {
        format!("{} min", ms / 60_000)
    } else if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

/// Reads "30 s", "30", "1 min", "500 ms" (empty is none).
pub fn parse_timeout(text: &str) -> Result<Option<std::time::Duration>, String> {
    let t = text.trim().to_ascii_lowercase();
    if t.is_empty() {
        return Ok(None);
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let unit = t[digits.len()..].trim();
    let n: f64 = digits.parse().map_err(|_| format!("“{text}” isn’t a duration. Use 30 s, 2 min or 500 ms."))?;
    let secs = match unit {
        "" | "s" | "sec" | "secs" | "second" | "seconds" => n,
        "ms" => n / 1000.0,
        "m" | "min" | "mins" | "minute" | "minutes" => n * 60.0,
        "h" | "hour" | "hours" => n * 3600.0,
        _ => return Err(format!("“{text}” isn’t a duration. Use 30 s, 2 min or 500 ms.")),
    };
    if secs <= 0.0 {
        return Ok(None);
    }
    // A huge typed number would make `from_secs_f64` panic.
    std::time::Duration::try_from_secs_f64(secs)
        .map(Some)
        .map_err(|_| format!("“{text}” is too long a duration. Use 30 s, 2 min or 500 ms."))
}

/// Reads "10,000" or "10000" (empty is none).
pub fn parse_row_limit(text: &str) -> Result<Option<usize>, String> {
    let t: String = text.chars().filter(|c| !matches!(c, ',' | '_' | ' ')).collect();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<usize>().map(|n| (n > 0).then_some(n)).map_err(|_| format!("“{text}” isn’t a number of rows."))
}

/// The Connections section (approved `poolSettings`): the query
/// connection limit and its notes.
pub const POOL_LABEL: &str = "Query connections";
pub const POOL_RANGE_NOTE: &str = "at a time, 1 to 16";
pub const POOL_HINT: &str = "Tabs share these. Each run borrows a free one and gives it back when it ends. A tab keeps its connection while a transaction is open, a result is still loading, or it has changed session settings. When all are busy, a run waits for the next free one.";
pub const POOL_NOTE_UI: &str = "One more connection is always open for browsing the schema: tables, columns and completion. It isn’t counted.";
pub const POOL_NOTE_IDLE: &str = "Connections open when a run needs one. Idle ones close after 5 minutes; one always stays open.";
pub const POOL_SERVER_HINT: &str = "Each is one more connection on the server, so keep the total within its limit.";

/// Whether saving `new` over `old` on an open connection needs a
/// reconnect: any change but the query connection limit, the name and the
/// tab colour, which apply at once ("Save"). The unused Keep results flag
/// (phase 23: nothing reads it) never asks either.
pub fn needs_reconnect(old: &ConnectionProfile, new: &ConnectionProfile) -> bool {
    let mut same = old.clone();
    same.max_sessions = new.max_sessions;
    same.keep_results = new.keep_results;
    // Confirm commits applies from the next statement (13 Dec).
    same.confirm_commits = new.confirm_commits;
    // A new name or tab colour shows at once: tabs read the saved profile (phase 11).
    same.name = new.name.clone();
    same.color = new.color;
    // A group is only where it's listed (phase 11f).
    same.group = new.group.clone();
    same != *new
}


/// The Sessions input's text, clamped to 1–16 (on blur); unreadable text
/// keeps `current`.
pub fn parse_sessions(text: &str, current: u8) -> u8 {
    match text.trim().parse::<i64>() {
        Ok(n) => jnana_db::clamp_sessions(n.clamp(0, 255) as u8),
        Err(_) => jnana_db::clamp_sessions(current),
    }
}

/// The collapsed summary of an Advanced section.
pub fn section_summary(key: SectionKey, p: &ConnectionProfile, tns_count: usize) -> String {
    use SectionKey::*;
    let or = |s: &str, d: &str| if s.trim().is_empty() { d.to_string() } else { s.trim().to_string() };
    match key {
        Ssh => match &p.ssh {
            Some(ssh) => format!("Via {}", ssh.host),
            None => "Off".into(),
        },
        Tls => p.tls_mode.label().into(),
        Safety => {
            let mut parts: Vec<String> = Vec::new();
            if p.read_only {
                parts.push(read_only_summary(p.engine).into());
            }
            // Board AC: commits follow the Autocommit tick in the terminal
            // and editor, not a setting here.
            if p.reconnect == ReconnectMode::Manual {
                parts.push("Manual reconnect".into());
            }
            if let Some(n) = p.row_limit {
                parts.push(jnana_db::fmt::counted(n as u64, "row"));
            }
            if let Some(t) = p.statement_timeout {
                parts.push(format!("{} timeout", timeout_label(t)));
            }
            if parts.is_empty() { "Defaults".into() } else { parts.join(", ") }
        }
        Connections => format!("Up to {} for queries · 1 for the schema", jnana_db::clamp_sessions(p.max_sessions)),
        PgSettings => {
            let pg = &p.engine_settings.postgres;
            let mut parts = Vec::new();
            if !pg.search_path.trim().is_empty() {
                parts.push(format!("search_path {}", pg.search_path.trim()));
            }
            if !pg.application_name.trim().is_empty() {
                parts.push(pg.application_name.trim().to_string());
            }
            if parts.is_empty() { "Default".into() } else { parts.join(" · ") }
        }
        SessionSql => {
            let n = p.session_sql.split(';').filter(|s| !s.trim().is_empty()).count();
            match n {
                0 => "None".into(),
                1 => "1 statement".into(),
                n => format!("{n} statements"),
            }
        }
        PasswordSource => match p.password_source {
            jnana_db::PasswordSource::Keychain => "Keychain".into(),
            jnana_db::PasswordSource::AskEachTime => "Ask each time".into(),
        },
        OpensIn => p.opens_in().unwrap_or("Server default").to_string(),
        EzConnect => p.ezconnect(),
        MyCharset => {
            let my = &p.engine_settings.mysql;
            format!("{} · {}", or(&my.charset, "utf8mb4"), or(&my.collation, "utf8mb4_0900_ai_ci"))
        }
        MyTimeZone => or(&p.engine_settings.mysql.time_zone, "Server’s"),
        MySqlMode => or(&p.engine_settings.mysql.sql_mode, "Server default"),
        OraWallet => p.engine_settings.oracle.wallet.as_ref().map_or("None".into(), |w| crate::core_api::tilde(w)),
        OraTns => match tns_count {
            0 => "Not imported".into(),
            1 => "1 alias".into(),
            n => format!("{n} aliases"),
        },
        OraNls => match p.engine_settings.oracle.nls.iter().filter(|(_, v)| !v.trim().is_empty()).count() {
            0 => "Session defaults".into(),
            1 => "1 setting".into(),
            n => format!("{n} settings"),
        },
    }
}

/// The hint under "Keep the password".
pub fn keep_hint(source: PasswordSource) -> &'static str {
    match source {
        PasswordSource::Keychain => "Saved in your system keychain. Jnana reads it without asking for your login password.",
        PasswordSource::AskEachTime => "Nothing is saved. Jnana asks for it each time it connects.",
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// The field a failure is about, which is marked; `Checklist`: none, the
/// failed step alone says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorPlace {
    Host,
    Database,
    Password,
    Checklist,
}

/// The one thing offered beside a failed step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFix {
    /// What core suggests.
    Core(Fix),
    /// The same again (no answer: the VPN may be on now).
    Retry,
    /// The same without the database, to pick one after connecting.
    NoDatabase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorCopy {
    pub place: ErrorPlace,
    /// The page of the dialog the failed step belongs to.
    pub page: Page,
    pub title: String,
    /// What to do, said under the failed step.
    pub body: String,
    /// The message as it came, and who said it.
    pub said: Option<(&'static str, String)>,
    /// The button beside it, with its label.
    pub fix: Option<(LogFix, String)>,
    /// Unreachable, or nothing listens there (the server may just be
    /// switched off): offer "Save without connecting".
    pub offer_save: bool,
    /// The few words beside the failed step's name.
    pub detail: String,
}

/// The copy for a failed connect: what happened and what to do next. `e` has
/// no secret in its words ([`ConnectError::without_secrets`]).
pub fn error_copy(e: &ConnectError, p: &ConnectionProfile) -> ErrorCopy {
    let waited = matches!(e.kind, ConnectErrorKind::Unreachable | ConnectErrorKind::Timeout);
    let fix = match e.fix {
        Some(f) => {
            let label = match f {
                Fix::UsePort(port) => format!("Use port {port} and try again"),
                Fix::EnableTls => "Turn on TLS and try again".into(),
                Fix::EditSsh => "Edit SSH…".into(),
            };
            Some((LogFix::Core(f), label))
        }
        None if waited => Some((LogFix::Retry, "Try again".into())),
        None if e.kind == ConnectErrorKind::UnknownDatabase && p.engine != Engine::Oracle && !p.database.is_empty() => {
            Some((LogFix::NoDatabase, "Leave it empty and try again".into()))
        }
        None => None,
    };
    let unreachable = waited && matches!(e.stage, Stage::Reach { .. });
    let place = match &e.kind {
        ConnectErrorKind::Unreachable | ConnectErrorKind::PortClosed { .. } if p.ssh.is_none() => ErrorPlace::Host,
        ConnectErrorKind::Timeout if matches!(e.stage, Stage::Reach { .. }) && p.ssh.is_none() => ErrorPlace::Host,
        ConnectErrorKind::AuthFailed => ErrorPlace::Password,
        ConnectErrorKind::UnknownDatabase if p.engine != Engine::Oracle => ErrorPlace::Database,
        _ => ErrorPlace::Checklist,
    };
    let page = match &e.stage {
        // The forward fails on the database's host and port, not on SSH's.
        Stage::Tunnel { forward: true, .. } => Page::Connection,
        _ if e.is_tunnel() => Page::Ssh,
        Stage::Tls => Page::Tls,
        _ => Page::Connection,
    };
    let detail = e.short().to_string();
    let title = if e.title.is_empty() { e.message.lines().next().unwrap_or("Connecting failed.").to_string() } else { e.title.clone() };
    let user = &p.user;
    let body = match &e.kind {
        _ if unreachable && detail != "No such host" => "Are you on the VPN, and is the server running?".to_string(),
        ConnectErrorKind::TlsRequired if p.tls_mode == TlsMode::Off => "The server only accepts encrypted connections, and TLS is off.".to_string(),
        ConnectErrorKind::TlsRequired => "The server only accepts encrypted connections. Turn on TLS and Jnana connects again.".to_string(),
        ConnectErrorKind::AuthFailed if e.hint.starts_with("Check the password.") => {
            format!("Check the password and the user. If they’re right, the server may not let {user} sign in from this computer.")
        }
        ConnectErrorKind::TunnelFailed { .. } if detail == "Key refused" => "Check the user and the key for this host.".to_string(),
        ConnectErrorKind::TunnelFailed { .. } if detail == "Password refused" => "Check the user and the password for this host.".to_string(),
        ConnectErrorKind::TunnelFailed { .. } if detail == "Password or code refused" => "Check the password, and give a new code.".to_string(),
        // Jnana's own reasons at Reach (a TNS alias): the title holds them.
        ConnectErrorKind::Other if matches!(e.stage, Stage::Reach { .. }) => format!("{title} {}", e.hint),
        _ => e.hint.clone(),
    };
    // Nothing is quoted when the words are Jnana's own "no answer".
    let own = e.message.is_empty() || e.message.starts_with("No answer within");
    let who = match &e.stage {
        Stage::Reach { .. } => "This computer said",
        Stage::Tunnel { .. } => "SSH said",
        Stage::Program { .. } => "The program said",
        _ => "The server said",
    };
    let said = (!own).then(|| (who, e.message.clone()));
    let offer_save = unreachable || matches!(e.kind, ConnectErrorKind::PortClosed { .. });
    ErrorCopy { place, page, title, body, said, fix, offer_save, detail }
}

/// What "Copy details" puts on the clipboard: core's report, no password.
pub fn error_details(e: &ConnectError, p: &ConnectionProfile) -> String {
    e.details(p)
}

// ---------------------------------------------------------------------------
// Edit: the Changes list
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub label: &'static str,
    pub old: String,
    pub new: String,
}

impl Change {
    /// The page the changed setting is on.
    pub fn page(&self) -> Page {
        match self.label {
            "Read-only" | "Keep results" | "Reconnect" | "Row limit" | "Timeout" => Page::Safety,
            "Query connections" => Page::Connections,
            "TLS" | "CA certificate" | "Client cert" | "Client key" => Page::Tls,
            l if l.starts_with("SSH") || l == "Jump hosts" => Page::Ssh,
            "Opens in" | "Session SQL" | "search_path" | "App name" | "Charset" | "Collation" | "Time zone" | "sql_mode" | "Wallet" | "NLS" => {
                Page::Session
            }
            _ => Page::Connection,
        }
    }
}

/// "Was: localhost" under a changed field: the old value of `label`.
pub fn was(changes: &[Change], label: &str) -> Option<String> {
    changes.iter().find(|c| c.label == label).map(|c| format!("Was: {}", c.old))
}

fn opt(s: &Option<std::path::PathBuf>) -> String {
    s.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
}

fn auth_label(a: &SshAuth) -> String {
    match a {
        SshAuth::KeyFile(p) => format!("Key file {}", p.display()),
        SshAuth::Agent => "Agent".into(),
        SshAuth::Password => "Password".into(),
    }
}

/// What an edit changes, old → new, in form order. Passwords show as `••••`.
pub fn changes(old: &ConnectionProfile, new: &ConnectionProfile) -> Vec<Change> {
    let mut out = Vec::new();
    let mut push = |label: &'static str, a: String, b: String| {
        if a != b {
            out.push(Change { label, old: a, new: b });
        }
    };
    push("Name", old.name.clone(), new.name.clone());
    push("Environment", environment_label(old.environment).into(), environment_label(new.environment).into());
    push("Host", old.host.clone(), new.host.clone());
    push("Port", old.port.to_string(), new.port.to_string());
    push(if new.engine == Engine::Oracle { "Service" } else { "Database" }, old.database.clone(), new.database.clone());
    push("User", old.user.clone(), new.user.clone());
    let none = |g: &Option<String>, empty: &str| g.as_deref().map(crate::group_label).unwrap_or_else(|| empty.to_string());
    push("Group", none(&old.group, "No group"), none(&new.group, "No group"));
    push("Opens in", none(&old.opens_in, "Server default"), none(&new.opens_in, "Server default"));
    if old.password != new.password {
        out.push(Change { label: "Password", old: "••••".into(), new: if new.password.is_empty() { "None".into() } else { "New".into() } });
    }
    let mut push = |label: &'static str, a: String, b: String| {
        if a != b {
            out.push(Change { label, old: a, new: b });
        }
    };
    let ssh = |p: &ConnectionProfile| p.ssh.clone();
    match (ssh(old), ssh(new)) {
        (None, None) => {}
        (None, Some(s)) => push("SSH tunnel", "Off".into(), s.host),
        (Some(s), None) => push("SSH tunnel", s.host, "Off".into()),
        (Some(a), Some(b)) => {
            push("SSH host", a.host.clone(), b.host.clone());
            push("SSH port", a.port.to_string(), b.port.to_string());
            push("SSH user", a.user.clone(), b.user.clone());
            push("SSH sign-in", auth_label(&a.auth), auth_label(&b.auth));
            let hops = |s: &jnana_db::SshTunnel| s.jumps.iter().map(|h| h.label()).collect::<Vec<_>>().join(", ");
            push("Jump hosts", hops(&a), hops(&b));
        }
    }
    push("TLS", old.tls_mode.label().into(), new.tls_mode.label().into());
    push("CA certificate", opt(&old.ca_cert), opt(&new.ca_cert));
    push("Client cert", opt(&old.client_cert), opt(&new.client_cert));
    push("Client key", opt(&old.client_key), opt(&new.client_key));
    let on = |b: bool| if b { "On".to_string() } else { "Off".to_string() };
    push("Read-only", on(old.read_only), on(new.read_only));
    push("Reconnect", old.reconnect.label().into(), new.reconnect.label().into());
    push("Query connections", old.max_sessions.to_string(), new.max_sessions.to_string());
    let rows = |n: Option<usize>| n.map(thousands).unwrap_or_else(|| "Default".into());
    push("Row limit", rows(old.row_limit), rows(new.row_limit));
    let t = |d: Option<std::time::Duration>| d.map(timeout_label).unwrap_or_else(|| "None".into());
    push("Timeout", t(old.statement_timeout), t(new.statement_timeout));
    push("Session SQL", old.session_sql.trim().into(), new.session_sql.trim().into());
    push(
        "Password from",
        section_summary(SectionKey::PasswordSource, old, 0),
        section_summary(SectionKey::PasswordSource, new, 0),
    );
    let (a, b) = (&old.engine_settings, &new.engine_settings);
    push("search_path", a.postgres.search_path.clone(), b.postgres.search_path.clone());
    push("App name", a.postgres.application_name.clone(), b.postgres.application_name.clone());
    push("Charset", a.mysql.charset.clone(), b.mysql.charset.clone());
    push("Collation", a.mysql.collation.clone(), b.mysql.collation.clone());
    push("Time zone", a.mysql.time_zone.clone(), b.mysql.time_zone.clone());
    push("sql_mode", a.mysql.sql_mode.clone(), b.mysql.sql_mode.clone());
    let by = |c: &OracleConnectBy| match c {
        OracleConnectBy::Service => "Service name".to_string(),
        OracleConnectBy::Sid => "SID".into(),
        OracleConnectBy::Tns(a) => format!("TNS {a}"),
    };
    push("Connect by", by(&a.oracle.connect_by), by(&b.oracle.connect_by));
    push("Connect as", format!("{:?}", a.oracle.connect_as), format!("{:?}", b.oracle.connect_as));
    push("Wallet", opt(&a.oracle.wallet), opt(&b.oracle.wallet));
    let nls = |n: &Vec<(String, String)>| n.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
    push("NLS", nls(&a.oracle.nls), nls(&b.oracle.nls));
    push("Tab colour", color_label(old.color).into(), color_label(new.color).into());
    for c in &mut out {
        if c.old.is_empty() {
            c.old = "None".into();
        }
        if c.new.is_empty() {
            c.new = "None".into();
        }
    }
    out
}

/// Splits what was typed in Host: `db:5433`, `[::1]:5432`, `::1`, `db`.
pub fn split_host_port(text: &str) -> Result<(String, Option<u16>), String> {
    let t = text.trim();
    let bad_port = |p: &str| format!("“{p}” isn’t a port. Use a number from 1 to 65535.");
    if let Some(rest) = t.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| "Close the IPv6 address with ].".to_string())?;
        let port = match tail.strip_prefix(':') {
            Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| bad_port(p))?),
            None if tail.trim().is_empty() => None,
            // "[::1]5432": text after the address that isn't ":port".
            None => return Err(format!("Put a colon before the port: [{host}]:{}", tail.trim())),
        };
        return Ok((host.to_string(), port));
    }
    if t.matches(':').count() > 1 {
        // A bare IPv6 address.
        return Ok((t.to_string(), None));
    }
    match t.split_once(':') {
        Some((host, p)) => Ok((host.to_string(), Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| bad_port(p))?))),
        None => Ok((t.to_string(), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg() -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "db.prod.internal".into();
        p.database = "shop".into();
        p.user = "jnana".into();
        p
    }

    #[test]
    fn names_and_environment() {
        assert_eq!(suggested_name(&pg()), "shop on db.prod.internal");
        let mut p = pg();
        p.database.clear();
        assert_eq!(suggested_name(&p), "db.prod.internal");
        assert_eq!(guess_environment("db.prod.internal"), Some(Environment::Production));
        assert_eq!(guess_environment("localhost"), Some(Environment::Local));
        assert_eq!(guess_environment("db.internal"), None);
    }

    #[test]
    fn previews_mask_the_password() {
        let mut p = pg();
        p.password = "secretpw".into();
        p.tls_mode = TlsMode::Require;
        assert_eq!(preview(&p), "postgres://jnana:••••@db.prod.internal:5432/shop?sslmode=require");
        assert_eq!(copy_string(&p), "postgres://jnana@db.prod.internal:5432/shop?sslmode=require");
        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.user = "jnana".into();
        o.password = "x".into();
        o.engine_settings.oracle.connect_by = OracleConnectBy::Tns("NFSPROD".into());
        assert_eq!(preview(&o), "oracle://jnana:••••@NFSPROD");
    }

    #[test]
    fn summarises_each_page() {
        let mut p = pg();
        assert_eq!(page_summary(Page::Tls, &p, ""), "Preferred");
        assert_eq!(page_summary(Page::Ssh, &p, ""), "Off");
        assert_eq!(page_summary(Page::Session, &p, ""), "Default");
        p.tls_mode = TlsMode::VerifyFull;
        p.ssh = Some(jnana_db::SshTunnel::new("bastion.nfs.internal", "deploy"));
        assert_eq!(page_summary(Page::Tls, &p, ""), "Required, verify full");
        assert_eq!(page_summary(Page::Ssh, &p, ""), "Via bastion.nfs.internal");
        assert_eq!(page_summary(Page::Session, &ConnectionProfile::new(Engine::MySql), ""), "utf8mb4");
        assert_eq!(page_summary(Page::Session, &ConnectionProfile::new(Engine::Oracle), ""), "No wallet, NLS default");
        assert_eq!(Page::Session.title(Engine::Oracle), "Oracle session");
    }

    fn error(stage: Stage, kind: ConnectErrorKind, title: &str, hint: &str, fix: Option<Fix>) -> ConnectError {
        ConnectError { stage, kind, title: title.into(), hint: hint.into(), message: "verbatim".into(), fix, by: Default::default() }
    }

    #[test]
    fn explains_errors_where_they_belong() {
        let p = pg();
        let e = error(
            Stage::Reach { host: "db.prod.internal".into(), port: 5432 },
            ConnectErrorKind::Unreachable,
            "Can’t reach db.prod.internal:5432.",
            "No answer within 5 s.",
            None,
        );
        let c = error_copy(&e, &p);
        assert_eq!((c.place, c.title.as_str(), c.offer_save), (ErrorPlace::Host, "Can’t reach db.prod.internal:5432.", true));
        assert_eq!(c.body, "Are you on the VPN, and is the server running?");
        assert_eq!(c.fix.map(|f| f.0), Some(LogFix::Retry));
        let e = error(
            Stage::Reach { host: "localhost".into(), port: 5433 },
            ConnectErrorKind::PortClosed { suggest_port: Some(5432) },
            "Nothing answers on localhost:5433.",
            "Is the server running? PostgreSQL answers on port 5432.",
            Some(Fix::UsePort(5432)),
        );
        let c = error_copy(&e, &p);
        assert_eq!((c.place, c.offer_save), (ErrorPlace::Host, true), "it may just be switched off");
        assert_eq!(c.fix.map(|f| f.1).as_deref(), Some("Use port 5432 and try again"));
        let e = error(Stage::SignIn { user: "jnana".into() }, ConnectErrorKind::AuthFailed, "Rejected for user jnana.", "Check the password.", None);
        assert_eq!(error_copy(&e, &p).place, ErrorPlace::Password);
        let e = error(Stage::Tls, ConnectErrorKind::TlsRequired, "The server only accepts encrypted connections.", "Turn on TLS.", Some(Fix::EnableTls));
        let c = error_copy(&e, &p);
        assert_eq!((c.place, c.fix.map(|f| f.1)), (ErrorPlace::Checklist, Some("Turn on TLS and try again".to_string())));
    }

    #[test]
    fn lists_changes() {
        let mut old = pg();
        old.ssh = Some(jnana_db::SshTunnel::new("bastion.nfs.internal", "deploy"));
        let mut new = old.clone();
        new.ssh.as_mut().unwrap().host = "bastion-2.nfs.internal".into();
        assert_eq!(
            changes(&old, &new),
            vec![Change { label: "SSH host", old: "bastion.nfs.internal".into(), new: "bastion-2.nfs.internal".into() }]
        );
        assert!(changes(&old, &old).is_empty());
    }

    #[test]
    fn reads_hosts_rows_and_timeouts() {
        assert_eq!(split_host_port("db:5433").unwrap(), ("db".into(), Some(5433)));
        assert_eq!(split_host_port("[::1]:5432").unwrap(), ("::1".into(), Some(5432)));
        assert_eq!(split_host_port("::1").unwrap(), ("::1".into(), None));
        assert!(split_host_port("db:x").is_err());
        assert_eq!(parse_row_limit("10,000").unwrap(), Some(10_000));
        assert_eq!(parse_timeout("30 s").unwrap(), Some(std::time::Duration::from_secs(30)));
        assert_eq!(parse_timeout("2 min").unwrap(), Some(std::time::Duration::from_secs(120)));
        assert_eq!(timeout_label(std::time::Duration::from_secs(30)), "30 s");
        assert!(parse_timeout("soon").is_err());
    }

    #[test]
    fn odd_hosts_rows_and_timeouts_are_refused_not_crashed_on() {
        // Module sweep: edge cases typed into the dialog.
        assert_eq!(split_host_port("[::1]").unwrap(), ("::1".into(), None));
        assert!(split_host_port("[::1]5432").is_err(), "a port needs its colon");
        assert!(split_host_port("[::1").is_err());
        assert!(split_host_port("db:0").is_err());
        assert!(split_host_port("db:65536").is_err());
        assert_eq!(split_host_port("  db  ").unwrap(), ("db".into(), None));
        assert_eq!(parse_row_limit("").unwrap(), None);
        assert_eq!(parse_row_limit("0").unwrap(), None, "zero means the default");
        assert_eq!(parse_row_limit("1_000 000").unwrap(), Some(1_000_000));
        assert!(parse_row_limit("-5").is_err());
        assert_eq!(parse_timeout("").unwrap(), None);
        assert_eq!(parse_timeout("0").unwrap(), None);
        assert_eq!(parse_timeout("500 ms").unwrap(), Some(std::time::Duration::from_millis(500)));
        assert_eq!(parse_timeout("1 h").unwrap(), Some(std::time::Duration::from_secs(3600)));
        // A huge number used to panic in Duration::from_secs_f64.
        assert!(parse_timeout(&"9".repeat(400)).is_err());
        assert_eq!(timeout_label(std::time::Duration::from_secs(120)), "2 min");
        assert_eq!(timeout_label(std::time::Duration::from_millis(1500)), "1500 ms");
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(parse_sessions("99", 4), 16);
        assert_eq!(parse_sessions("x", 4), 4);
    }

    #[test]
    fn a_tns_alias_names_the_connection_and_labels_read_as_words() {
        let mut p = ConnectionProfile::new(Engine::Oracle);
        p.engine_settings.oracle.connect_by = OracleConnectBy::Tns("NFSPROD".into());
        assert_eq!(suggested_name(&p), "nfsprod");
        // The same setting on another engine is ignored.
        let mut q = pg();
        q.engine_settings.oracle.connect_by = OracleConnectBy::Tns("NFSPROD".into());
        assert_eq!(suggested_name(&q), "shop on db.prod.internal");
        assert_eq!(environment_label(None), "None");
        assert_eq!(color_label(None), "No colour");
        assert_eq!(guess_environment("127.0.0.1"), Some(Environment::Local));
    }

    /// The descriptors read the engine's capabilities; the copy is unchanged (C10).
    #[test]
    fn safety_descriptors_read_capabilities() {
        assert_eq!(read_only_summary(Engine::Postgres), "Read-only, enforced by the server");
        assert_eq!(read_only_summary(Engine::MySql), "Read-only, enforced by the server");
        assert_eq!(read_only_summary(Engine::Oracle), "Read-only, checked by Jnana");
        let mut my = ConnectionProfile::new(Engine::MySql);
        my.read_only = true;
        assert_eq!(
            read_only_enforced_note(&my).as_deref(),
            Some("MySQL enforces this: the session is read-only on the server, checked after every connect.")
        );
        assert_eq!(oracle_read_only_advice(&my), None);
    }

    #[test]
    fn oracle_read_only_advice_only_for_oracle_read_only() {
        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.user = "NFS_OPS".into();
        assert_eq!(oracle_read_only_advice(&o), None, "read-only off");
        o.read_only = true;
        let a = oracle_read_only_advice(&o).expect("advice");
        assert_eq!(a.title, "Use a read-only database user");
        assert_eq!(a.user, "NFS_OPS");
        assert_eq!(a.grant[0], "CREATE USER nfs_ops_ro IDENTIFIED BY \"choose-a-password\";");
        assert_eq!(a.grant[2], "GRANT SELECT ON nfs_ops.table_name TO nfs_ops_ro;");
        assert!(a.foot.ends_with("sign in here as nfs_ops_ro."));
        // TNS and EZConnect profiles alike.
        o.engine_settings.oracle.connect_by = OracleConnectBy::Tns("NFSPROD".into());
        assert!(oracle_read_only_advice(&o).is_some());
        let mut p = pg();
        p.read_only = true;
        assert_eq!(oracle_read_only_advice(&p), None, "PostgreSQL enforces it");
        assert_eq!(
            read_only_enforced_note(&p).as_deref(),
            Some("PostgreSQL enforces this: the session is read-only on the server, checked after every connect.")
        );
        assert_eq!(read_only_enforced_note(&o), None);
        assert_eq!(section_summary(SectionKey::Safety, &o, 0), "Read-only, checked by Jnana");
    }

    #[test]
    fn reconnect_mode_in_summaries_and_changes() {
        let mut p = pg();
        p.confirm_commits = true;
        let old = p.clone();
        p.reconnect = ReconnectMode::Manual;
        // Board AC: Confirm commits is the Autocommit tick, not a setting
        // of this page: neither its summary nor its changes name it.
        assert_eq!(section_summary(SectionKey::Safety, &p, 0), "Manual reconnect");
        assert_eq!(page_summary(Page::Safety, &p, ""), "Manual reconnect");
        let c = changes(&old, &p);
        assert!(c.iter().any(|c| c.label == "Reconnect" && c.old == "Automatic" && c.new == "Manual"), "{c:?}");
        assert_eq!(section_summary(SectionKey::Safety, &old, 0), "Defaults");
        let mut q = old.clone();
        q.confirm_commits = false;
        assert!(changes(&old, &q).is_empty(), "{:?}", changes(&old, &q));
        assert_eq!((Page::Safety.title(Engine::Postgres), Page::Safety.intro()), ("Safety".to_string(), "Read-only, sessions and results on this connection."));
    }

    #[test]
    fn connections_section_for_every_engine() {
        for e in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            assert_eq!(Page::Connections.sections(e), [SectionKey::Connections]);
        }
        let mut p = pg();
        assert_eq!(section_summary(SectionKey::Connections, &p, 0), "Up to 4 for queries · 1 for the schema");
        assert_eq!(SectionKey::Connections.title(), "Connections");
        // Not only with Confirm commits any more.
        p.max_sessions = 6;
        assert_eq!(section_summary(SectionKey::Connections, &p, 0), "Up to 6 for queries · 1 for the schema");
        assert_eq!(page_summary(Page::Connections, &p, ""), "Up to 6 for queries");
    }

    #[test]
    fn the_typed_limit_stays_within_range() {
        assert_eq!(parse_sessions("0", 4), 1);
        assert_eq!(parse_sessions("40", 4), 16);
        assert_eq!(parse_sessions(" 7 ", 4), 7);
        assert_eq!(parse_sessions("many", 5), 5);
    }

    #[test]
    fn the_limit_in_the_diff_and_without_a_reconnect() {
        let p = pg();
        let mut q = p.clone();
        q.max_sessions = 2;
        let c = changes(&p, &q);
        assert!(c.iter().any(|c| c.label == "Query connections" && c.old == "4" && c.new == "2"), "{c:?}");
        assert!(!needs_reconnect(&p, &q), "the limit applies at once");
        q.read_only = true;
        assert!(needs_reconnect(&p, &q));
    }

    #[test]
    fn confirm_commits_applies_without_a_reconnect() {
        let p = pg();
        let mut r = p.clone();
        r.confirm_commits = !p.confirm_commits;
        assert!(!needs_reconnect(&p, &r), "Confirm commits applies from the next statement (13 Dec)");
    }

    /// Phase 23 removed Keep results with Result history: the profile's flag
    /// still loads from a saved file and saves back unchanged (so a file
    /// opens in older builds and newer ones alike), and the dialog never
    /// mentions it: not in the Safety summary, not in the changes list, and
    /// it never asks for a reconnect.
    #[test]
    fn keep_results_still_loads_and_saves_but_the_dialog_never_mentions_it() {
        for keep in [true, false] {
            let mut p = pg();
            p.keep_results = keep;
            let json = serde_json::to_string(&p).unwrap();
            assert!(json.contains(&format!("\"keep_results\":{keep}")), "saved as it was: {json}");
            let back: ConnectionProfile = serde_json::from_str(&json).unwrap();
            assert_eq!(back.keep_results, keep, "loads back");
            assert_eq!(serde_json::to_string(&back).unwrap(), json, "saves back unchanged");

            let mut flipped = p.clone();
            flipped.keep_results = !keep;
            assert!(!needs_reconnect(&p, &flipped), "never asks for a reconnect");
            let c = changes(&p, &flipped);
            assert!(c.is_empty(), "nothing in the changes list: {c:?}");
            for profile in [&p, &flipped] {
                let summary = section_summary(SectionKey::Safety, profile, 0);
                assert!(!summary.to_lowercase().contains("result"), "the Safety summary: {summary}");
            }
        }
    }
}
