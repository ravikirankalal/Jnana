//! The Connections scope (`+`, phase 11b; boards `ConnPlusMenu`,
//! `ConnPlusSwitch`, `ConnPlusScanning`; phase 11f `ConnGroups`,
//! `ConnNoSource`): what a connection row says, Open then the connections
//! by the user's groups, the strip above the list and the details panel, as
//! plain data. Where a connection came from is never shown here. `sources` fills it from the registry, the profile store
//! and `Discovery`; `view` draws it. Free of UI, so the rules are tested on
//! their own.

use gpui_kit::SharedString;
use jnana_db::{Engine, Environment};

use super::sources::ago;

/// What a connection is to the list: open (listed under Open), or not.
/// Saved and Found are never shown apart (phase 11f); they only decide how
/// a sign-in result reads ("Signs in" for one the scan tried, "Signed in
/// last time" for one connected before).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConnGroup {
    /// Has a tab open in this window.
    Open,
    /// Made by the user, not open.
    Saved,
    /// Found on this computer and imported, not open.
    Found,
}

/// Where a connection's sign-in stands: the palette's copy of
/// `jnana_db::found::SignIn` (so these rules are tested without a scan).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sign {
    Untried,
    Trying,
    Ok { user: String, server: String },
    NoPassword,
    Refused { message: String, server: Option<String> },
    Unreachable { message: String },
    NeedsYou { what: String },
}

impl Sign {
    /// The order found connections are listed in: those that sign in
    /// first, then those that need you, have no password, were refused,
    /// can't be reached; not tried last.
    pub fn rank(&self) -> u8 {
        match self {
            Sign::Ok { .. } => 0,
            Sign::NeedsYou { .. } => 1,
            Sign::NoPassword => 2,
            Sign::Refused { .. } => 3,
            Sign::Unreachable { .. } => 4,
            Sign::Trying => 5,
            Sign::Untried => 6,
        }
    }

    /// Without a password that works: Enter opens Edit at the password.
    pub fn needs_password(&self) -> bool {
        matches!(self, Sign::NoPassword | Sign::Refused { .. })
    }
}

/// Where a connection stands, as its row says it on the right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnState {
    /// Open: its session.
    Connected,
    Connecting,
    /// Open, and its SSH tunnel says nothing just now.
    NotAnswering,
    Failed(String),
    /// Not open: its sign-in.
    Sign(Sign),
}

/// How a status reads: its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Success,
    Warning,
    Danger,
    Muted,
}

/// The status on the right of a row: its mark, text and tone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub mark: &'static str,
    pub text: SharedString,
    pub tone: Tone,
}

fn status(mark: &'static str, text: impl Into<SharedString>, tone: Tone) -> Option<Status> {
    Some(Status { mark, text: text.into(), tone })
}

/// The row's status, as drawn: "✓ Connected", "✓ Signs in", "✓ Signed in
/// last time" (saved), "! Keyring asks first", "! Needs a password", "✕ Password
/// refused", "! Not answering", "○ Trying sign-in…". `None` for a saved
/// connection never tried.
#[cfg(test)]
pub fn row_status(group: ConnGroup, state: &ConnState) -> Option<Status> {
    row_status_of(group, state, None)
}

/// The row status of `info`: a saved connection connected before reads
/// "Signed in last time" (phase 11d).
pub fn status_of(info: &ConnInfo) -> Option<Status> {
    if info.not_answering && info.group != ConnGroup::Open {
        return status("!", "Not answering", Tone::Warning);
    }
    // A found one that signed in on an earlier scan, not tried in this one.
    if info.earlier && info.group == ConnGroup::Found && matches!(info.state, ConnState::Sign(Sign::Ok { .. })) {
        return status("✓", "Signed in last time", Tone::Success);
    }
    row_status_of(info.group, &info.state, info.last_used)
}

fn row_status_of(group: ConnGroup, state: &ConnState, last_used: Option<i64>) -> Option<Status> {
    match state {
        ConnState::Sign(Sign::Untried) if group == ConnGroup::Saved && last_used.is_some() => {
            status("✓", "Signed in last time", Tone::Success)
        }
        ConnState::Connected => status("✓", "Connected", Tone::Success),
        ConnState::Connecting => status("○", "Connecting…", Tone::Muted),
        ConnState::NotAnswering => status("!", "Not answering", Tone::Warning),
        ConnState::Failed(_) => status("✕", "Can’t connect", Tone::Danger),
        ConnState::Sign(sign) => match sign {
            Sign::Ok { .. } if group == ConnGroup::Saved => status("✓", "Signed in last time", Tone::Success),
            Sign::Ok { .. } => status("✓", "Signs in", Tone::Success),
            Sign::Trying => status("○", "Trying sign-in…", Tone::Muted),
            // As on the Connections page (QA 11e).
            Sign::NoPassword => status("!", "Needs a password", Tone::Warning),
            Sign::Refused { .. } => status("✕", "Password refused", Tone::Danger),
            Sign::Unreachable { .. } => status("!", "Not answering", Tone::Warning),
            Sign::NeedsYou { what } => status("!", what.clone(), Tone::Warning),
            Sign::Untried => None,
        },
    }
}

/// One connection, as the Connections scope lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnInfo {
    pub group: ConnGroup,
    pub engine: Engine,
    /// The database's mark (`ConnectionProfile::mark`): MariaDB once known.
    pub mark: jnana_db::EngineMark,
    /// `host:port/db`, or the TNS alias.
    pub address: SharedString,
    pub state: ConnState,
    /// Arrived in the running scan; its sign-in is being tried ("just found").
    pub fresh: bool,
    /// Open: how recently it was in front (0 the latest); `u32::MAX` never.
    pub visit: u32,
    /// Found: when the scan last tried its sign-in (unix seconds).
    pub tried_at: Option<i64>,
    /// The user's group it is listed in ("Shop", "prod/finance").
    pub folder: Option<String>,
    /// When it was last connected (unix seconds): saved rows are listed
    /// last used first, and one connected before "Signed in last time".
    pub last_used: Option<i64>,
    /// Its sign-in result is from an earlier scan (`Origin.last_sign_in`),
    /// not tried in this one: "Signed in last time".
    pub earlier: bool,
    /// Its server didn't answer the last reachability check
    /// (`Discovery::reach`, phase 11f amendment): "Not answering", ochre.
    pub not_answering: bool,
    /// The same database and user saved again under another connection
    /// (phase 15f), kept-both pairs included: each one's id and name, in the
    /// row menu's order, for one "Merge with {other}…" row action each.
    pub twins: Vec<(uuid::Uuid, SharedString)>,
}

impl ConnInfo {
    /// The sign-in, for a connection that isn't open.
    pub fn sign(&self) -> Option<&Sign> {
        match &self.state {
            ConnState::Sign(s) => Some(s),
            _ => None,
        }
    }

    /// Enter opens Edit at the password instead of connecting.
    pub fn needs_password(&self) -> bool {
        self.sign().is_some_and(Sign::needs_password)
    }
}

/// The Connections header's right side: "12 in 3 groups", "4" with no
/// groups; "12 so far in 3 groups" while a scan runs.
pub fn connections_meta(connections: usize, groups: usize, scanning: bool) -> String {
    let count = if scanning { format!("{connections} so far") } else { connections.to_string() };
    match groups {
        0 => count,
        1 => format!("{count} in 1 group"),
        n => format!("{count} in {n} groups"),
    }
}

/// How a group path reads: "prod / finance".
pub fn folder_label(path: &str) -> String {
    path.replace('/', " / ")
}

/// The strip above the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Strip {
    /// "Finding and importing · reading MySQL Workbench", "9 of 17 places ·
    /// 19 found", with Stop.
    Scanning { now: Option<String>, done: usize, total: usize, found: usize, fraction: f32 },
    /// "Looked in 17 places 2 min ago · 23 found", with Scan again.
    Done { places: usize, ago: Option<String>, found: usize },
    /// Never scanned: Scan to find them.
    Never,
}

impl Strip {
    pub fn text(&self) -> (SharedString, SharedString) {
        match self {
            Strip::Scanning { now, done, total, found, .. } => {
                let lead = match now {
                    Some(now) => format!("reading {now}"),
                    None => "starting".into(),
                };
                (lead.into(), format!("{done} of {total} places · {found} found").into())
            }
            Strip::Done { places, ago, found } => {
                let looked = match ago {
                    Some(ago) => format!("Looked in {places} places {ago}"),
                    None => format!("Looked in {places} places"),
                };
                (looked.into(), format!("{found} found").into())
            }
            Strip::Never => ("Jnana hasn’t looked for databases on this computer yet".into(), SharedString::default()),
        }
    }
}

/// The strip for Discovery's progress (`finished_at` in unix seconds).
pub fn strip(running: bool, now_reading: Option<String>, done: usize, total: usize, found: usize, finished_at: Option<i64>, now: i64) -> Strip {
    if running {
        let fraction = if total == 0 { 0.0 } else { done as f32 / total as f32 };
        return Strip::Scanning { now: now_reading, done, total, found, fraction };
    }
    match finished_at {
        Some(at) => Strip::Done { places: total, ago: Some(ago(now - at)), found },
        // Looked before, its time not known: still "Looked in 17 places".
        None if found > 0 || done > 0 => Strip::Done { places: total, ago: None, found },
        None => Strip::Never,
    }
}

/// One line of the details panel.
pub type Fact = (SharedString, SharedString);

/// The details panel of a connection that isn't open (boards
/// `ConnPlusMenu`, `ConnPlusScanning`).
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    /// Under the name: "Signs in as shop_ro · tried read only 2 min ago".
    pub status: Option<Status>,
    pub facts: Vec<Fact>,
    /// A warning or the fix, under the facts.
    pub note: Option<Status>,
}

/// What the details need of the profile.
pub struct ProfileFacts {
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub environment: Option<Environment>,
    pub read_only: bool,
    /// `user@bastion:2222`, the jumps after "via".
    pub ssh: Option<String>,
    pub tls: String,
    /// Its group's path.
    pub group: Option<String>,
    /// The schema it opens in (`ConnectionProfile::opens_in`).
    pub opens_in: Option<String>,
    /// "yesterday", "2 min ago".
    pub last_used: Option<String>,
}

fn fact(k: &str, v: impl Into<SharedString>) -> Fact {
    (SharedString::from(k.to_string()), v.into())
}

/// The details of a found or saved connection.
///
/// Board `ConnGroups`: Group, Opens in, Host, Server, Through, Last used;
/// never where it was found (`ConnNoSource`).
pub fn details(info: &ConnInfo, p: &ProfileFacts, now: i64) -> Details {
    let tried = info.tried_at.map(|t| format!(", tried read only {}", ago(now - t))).unwrap_or_default();
    let sign = info.sign().cloned().unwrap_or(Sign::Untried);
    let s = |mark, text: String, tone| Some(Status { mark, text: text.into(), tone });
    let status = match &sign {
        Sign::Ok { user, .. } => s("✓", format!("Signs in as {user}{tried}"), Tone::Success),
        Sign::Trying => s("○", "Trying sign-in, read only…".into(), Tone::Muted),
        Sign::NoPassword => s("!", "Needs a password".into(), Tone::Warning),
        Sign::Refused { .. } => s("✕", format!("Saved password refused{tried}"), Tone::Danger),
        Sign::Unreachable { .. } => s("!", format!("Not answering{tried}"), Tone::Warning),
        Sign::NeedsYou { what } => s("!", what.clone(), Tone::Warning),
        Sign::Untried => None,
    };
    let mut facts = Vec::new();
    if let Some(group) = &p.group {
        facts.push(fact("Group", folder_label(group)));
    }
    // Board ConnGroups: Group, Opens in, Host, …; a refused one says who
    // it tried as after the host.
    let refused = matches!(sign, Sign::Refused { .. }) && !p.user.is_empty();
    if !refused && let Some(schema) = &p.opens_in {
        let at = if p.database.is_empty() { schema.clone() } else { format!("{} › {schema}", p.database) };
        facts.push(fact("Opens in", at));
    }
    let host = if p.host.is_empty() { String::new() } else { format!("{}:{}", p.host, p.port) };
    if !host.is_empty() {
        facts.push(fact("Host", host));
    }
    if refused {
        facts.push(fact("Tried as", p.user.clone()));
    } else if p.opens_in.is_none() && !p.database.is_empty() {
        facts.push(fact("Database", p.database.clone()));
    }
    let server = match &sign {
        Sign::Ok { server, .. } => Some(server.clone()),
        Sign::Refused { server: Some(server), .. } => Some(format!("{server}, answered")),
        _ => None,
    };
    if let Some(server) = server.filter(|s| !s.is_empty()) {
        facts.push(fact("Server", server));
    }
    match &sign {
        Sign::Refused { message, .. } => facts.push(fact(&format!("{} said", engine_word(p.engine)), message.clone())),
        Sign::Unreachable { message } => facts.push(fact("Error", message.clone())),
        _ => {}
    }
    if let Some(ssh) = &p.ssh {
        facts.push(fact("Through", format!("SSH {ssh}")));
    }
    if !p.tls.is_empty() {
        facts.push(fact("TLS", p.tls.clone()));
    }
    if let Some(env) = p.environment {
        let text = if p.read_only { format!("{} · read only", env.label()) } else { env.label().to_string() };
        facts.push(fact("Environment", text));
    } else if p.read_only {
        facts.push(fact("Safety", "Read only"));
    }
    if let Some(used) = &p.last_used {
        facts.push(fact("Last used", used.clone()));
    }
    let note = match &sign {
        Sign::Refused { .. } => s(
            "✕",
            "The host answered, so the address is right: only the password is wrong. It may have changed since it was saved.".into(),
            Tone::Danger,
        ),
        Sign::Unreachable { .. } => s(
            "!",
            "The host didn’t answer. Check the address, or the VPN or SSH tunnel it needs.".into(),
            Tone::Warning,
        ),
        Sign::NoPassword => s("–", "Enter the password once; Jnana keeps it.".into(), Tone::Muted),
        _ => None,
    };
    Details { status, facts, note }
}

/// The engine as "Oracle said" names it.
pub fn engine_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql => "MySQL",
        Engine::Oracle => "Oracle",
    }
}

/// What the details of an open connection need (board `ConnPlusSwitch`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenFacts {
    /// "Connected as postgres".
    pub user: Option<String>,
    /// Last picked in the palette (unix seconds).
    pub last_on: Option<i64>,
    pub sessions: usize,
    pub limit: u8,
    pub running: usize,
    /// Sessions with a transaction open, and the changes not committed.
    pub transactions: usize,
    pub changes: u64,
    /// A transaction holds writes Jnana couldn't count (phase 14n).
    pub uncounted: bool,
    pub tabs: Vec<String>,
    pub database: String,
    pub schema: String,
    pub server: String,
    pub environment: Option<Environment>,
    pub read_only: bool,
}

/// The details of an open connection.
pub fn open_details(info: &ConnInfo, o: &OpenFacts, now: i64) -> Details {
    let status = match &info.state {
        ConnState::Connected => Some(Status {
            mark: "✓",
            text: match &o.user {
                Some(user) if !user.is_empty() => format!("Connected as {user}").into(),
                _ => "Connected".into(),
            },
            tone: Tone::Success,
        }),
        ConnState::Connecting => Some(Status { mark: "○", text: "Connecting…".into(), tone: Tone::Muted }),
        ConnState::NotAnswering => Some(Status { mark: "!", text: "Not answering".into(), tone: Tone::Warning }),
        ConnState::Failed(why) => Some(Status { mark: "✕", text: why.lines().next().unwrap_or_default().to_string().into(), tone: Tone::Danger }),
        ConnState::Sign(_) => None,
    };
    let mut facts = Vec::new();
    if let Some(t) = o.last_on {
        facts.push(fact("Last on it", ago(now - t)));
    }
    if o.sessions > 0 {
        let mut text = format!("{} of {}", o.sessions, o.limit);
        if o.running > 0 {
            text.push_str(&format!(" · {} running", o.running));
        }
        facts.push(fact("Sessions", text));
    }
    let txn = match (o.transactions, o.changes) {
        (0, _) => "None".to_string(),
        _ if o.uncounted => format!("Open · {}", jnana_terminal::prompt::writes_text(0, true)),
        (_, 0) => "Open".to_string(),
        (_, 1) => "Open · 1 change not committed".to_string(),
        (_, n) => format!("Open · {n} changes not committed"),
    };
    facts.push(fact("Transaction", txn));
    if !o.tabs.is_empty() {
        facts.push(fact("Tabs in it", o.tabs.join(", ")));
    }
    if !o.database.is_empty() {
        let db = if o.schema.is_empty() || o.schema == o.database {
            o.database.clone()
        } else {
            format!("{} · schema {}", o.database, o.schema)
        };
        facts.push(fact("Database", db));
    }
    if !o.server.is_empty() {
        facts.push(fact("Server", o.server.clone()));
    }
    let env = o.environment.map(|e| e.label().to_string()).unwrap_or_else(|| "None".into());
    facts.push(fact("Environment", if o.read_only { format!("{env} · read only") } else { env }));
    let note = (o.transactions > 0).then(|| Status {
        mark: "!",
        text: "A transaction is open there: switching keeps it as it is.".into(),
        tone: Tone::Warning,
    });
    Details { status, facts, note }
}

/// Orders a list of connections: Open by when each was in front (the tab
/// you are on last); the others (one of the user's groups) just found
/// first, then last connected, last picked in the palette, by sign-in.
/// Ties by name.
pub fn order_group(group: ConnGroup, rows: &mut [(usize, &ConnInfo, &str, bool, Option<i64>)]) {
    // (index, info, name, current, used)
    rows.sort_by(|a, b| {
        let name = || a.2.to_lowercase().cmp(&b.2.to_lowercase());
        match group {
            ConnGroup::Open => a.3.cmp(&b.3).then(a.1.visit.cmp(&b.1.visit)).then(b.4.cmp(&a.4)).then_with(name),
            ConnGroup::Saved | ConnGroup::Found => b
                .1
                .fresh
                .cmp(&a.1.fresh)
                .then(b.1.last_used.cmp(&a.1.last_used))
                .then(b.4.cmp(&a.4))
                .then(a.1.sign().map(Sign::rank).cmp(&b.1.sign().map(Sign::rank)))
                .then_with(name),
        }
    });
}

/// Moves the selected entry (`pin`: its key's position in `order`) back to
/// where it was in its group, so it doesn't jump while the others re-sort.
pub fn pin_in_place<T: PartialEq>(order: &mut Vec<T>, selected: &T, was_at: usize) {
    let Some(now_at) = order.iter().position(|t| t == selected) else { return };
    if now_at == was_at {
        return;
    }
    let item = order.remove(now_at);
    order.insert(was_at.min(order.len()), item);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(group: ConnGroup, state: ConnState) -> ConnInfo {
        ConnInfo {
            group,
            engine: Engine::Postgres,
            mark: jnana_db::EngineMark::Postgres,
            address: "localhost:5432/shop".into(),
            state,
            fresh: false,
            visit: u32::MAX,
            tried_at: None,
            folder: None,
            last_used: None,
            earlier: false,
            not_answering: false,
            twins: Vec::new(),
        }
    }

    fn ok() -> Sign {
        Sign::Ok { user: "shop_ro".into(), server: "PostgreSQL 16.4".into() }
    }

    #[test]
    fn statuses_read_as_drawn() {
        let text = |g, s: ConnState| row_status(g, &s).map(|s| format!("{} {}", s.mark, s.text));
        assert_eq!(text(ConnGroup::Open, ConnState::Connected).as_deref(), Some("✓ Connected"));
        assert_eq!(text(ConnGroup::Found, ConnState::Sign(ok())).as_deref(), Some("✓ Signs in"));
        assert_eq!(text(ConnGroup::Saved, ConnState::Sign(ok())).as_deref(), Some("✓ Signed in last time"));
        assert_eq!(text(ConnGroup::Found, ConnState::Sign(Sign::NoPassword)).as_deref(), Some("! Needs a password"));
        let refused = Sign::Refused { message: "ORA-01017".into(), server: None };
        assert_eq!(text(ConnGroup::Found, ConnState::Sign(refused)).as_deref(), Some("✕ Password refused"));
        assert_eq!(text(ConnGroup::Found, ConnState::Sign(Sign::Unreachable { message: "timed out".into() })).as_deref(), Some("! Not answering"));
        let keyring = Sign::NeedsYou { what: "Keyring asks first".into() };
        assert_eq!(text(ConnGroup::Found, ConnState::Sign(keyring)).as_deref(), Some("! Keyring asks first"));
        assert_eq!(text(ConnGroup::Found, ConnState::Sign(Sign::Trying)).as_deref(), Some("○ Trying sign-in…"));
        assert_eq!(text(ConnGroup::Saved, ConnState::Sign(Sign::Untried)), None);
        let before = ConnInfo { last_used: Some(5), ..info(ConnGroup::Saved, ConnState::Sign(Sign::Untried)) };
        assert_eq!(status_of(&before).map(|s| s.text.to_string()).as_deref(), Some("Signed in last time"), "connected before");
        let found = ConnInfo { last_used: Some(5), ..info(ConnGroup::Found, ConnState::Sign(Sign::Untried)) };
        assert_eq!(status_of(&found), None, "found ones say what their sign-in try said");
        let earlier = ConnInfo { earlier: true, ..info(ConnGroup::Found, ConnState::Sign(ok())) };
        assert_eq!(status_of(&earlier).map(|s| s.text.to_string()).as_deref(), Some("Signed in last time"), "not tried this run");
        assert_eq!(status_of(&info(ConnGroup::Found, ConnState::Sign(ok()))).map(|s| s.text.to_string()).as_deref(), Some("Signs in"));
        assert!(Sign::NoPassword.needs_password() && !ok().needs_password());
        let down = ConnInfo { not_answering: true, ..info(ConnGroup::Saved, ConnState::Sign(ok())) };
        assert_eq!(status_of(&down).map(|s| (s.text.to_string(), s.tone)), Some(("Not answering".into(), Tone::Warning)), "board ConnReachEntry");
    }

    #[test]
    fn found_ones_sort_by_sign_in_just_found_first() {
        let mk = |sign: Sign, fresh: bool| ConnInfo { fresh, ..info(ConnGroup::Found, ConnState::Sign(sign)) };
        let infos = [
            mk(Sign::Unreachable { message: String::new() }, false),
            mk(ok(), false),
            mk(Sign::Refused { message: String::new(), server: None }, false),
            mk(Sign::Trying, true),
            mk(Sign::NoPassword, false),
            mk(Sign::NeedsYou { what: "x".into() }, false),
            mk(ok(), false),
        ];
        let names = ["crm", "shop-prod", "BILL", "shop-staging", "analytics", "keyring", "reports"];
        let mut rows: Vec<_> = infos.iter().enumerate().map(|(i, info)| (i, info, names[i], false, None)).collect();
        order_group(ConnGroup::Found, &mut rows);
        let order: Vec<&str> = rows.iter().map(|r| r.2).collect();
        assert_eq!(order, vec!["shop-staging", "reports", "shop-prod", "keyring", "analytics", "BILL", "crm"]);
    }

    #[test]
    fn open_ones_are_last_used_first_with_this_tab_last() {
        let mk = |visit| ConnInfo { visit, ..info(ConnGroup::Open, ConnState::Connected) };
        let infos = [mk(0), mk(1), mk(2)];
        // shop-maria is the tab you are on (visited last).
        let mut rows = vec![(0, &infos[0], "shop-maria", true, None), (1, &infos[1], "shop-pg", false, None), (2, &infos[2], "ora-free", false, None)];
        order_group(ConnGroup::Open, &mut rows);
        let order: Vec<&str> = rows.iter().map(|r| r.2).collect();
        assert_eq!(order, vec!["shop-pg", "ora-free", "shop-maria"], "board ConnPlusSwitch");
        let saved = |last_used| ConnInfo { last_used, ..info(ConnGroup::Saved, ConnState::Sign(Sign::Untried)) };
        let infos = [saved(None), saved(None)];
        let mut rows = vec![(0, &infos[0], "b", false, Some(5)), (1, &infos[1], "a", false, Some(9))];
        order_group(ConnGroup::Saved, &mut rows);
        assert_eq!(rows[0].2, "a", "saved: last picked first");
        let infos = [saved(Some(100)), saved(Some(300)), saved(None)];
        let mut rows = vec![(0, &infos[0], "a", false, Some(999)), (1, &infos[1], "b", false, None), (2, &infos[2], "c", false, None)];
        order_group(ConnGroup::Saved, &mut rows);
        let order: Vec<&str> = rows.iter().map(|r| r.2).collect();
        assert_eq!(order, vec!["b", "a", "c"], "saved: last connected first (ProfileStore::touch)");
    }

    #[test]
    fn the_selected_row_stays_where_it_was() {
        let mut order = vec!["a", "b", "c", "d"];
        pin_in_place(&mut order, &"d", 1);
        assert_eq!(order, vec!["a", "d", "b", "c"]);
        let mut order = vec!["a", "b"];
        pin_in_place(&mut order, &"a", 5);
        assert_eq!(order, vec!["b", "a"], "clamped to the end");
        let mut order = vec!["a"];
        pin_in_place(&mut order, &"z", 0);
        assert_eq!(order, vec!["a"], "gone: nothing to pin");
    }

    #[test]
    fn headers_and_strip_read_as_drawn() {
        assert_eq!(connections_meta(12, 3, false), "12 in 3 groups", "board ConnGroups");
        assert_eq!(connections_meta(4, 0, false), "4");
        assert_eq!(connections_meta(5, 1, true), "5 so far in 1 group");
        assert_eq!(folder_label("prod/finance"), "prod / finance");
        let done = strip(false, None, 17, 17, 23, Some(1_000), 1_120);
        assert_eq!(done.text(), ("Looked in 17 places 2 min ago".into(), "23 found".into()));
        let running = strip(true, Some("MySQL Workbench".into()), 9, 17, 19, None, 0);
        assert_eq!(running.text(), ("reading MySQL Workbench".into(), "9 of 17 places · 19 found".into()));
        assert_eq!(strip(false, None, 0, 17, 0, None, 0), Strip::Never);
        // QA 11e: places read, nothing found, no time kept: not "hasn't looked".
        assert_eq!(strip(false, None, 17, 17, 0, None, 0), Strip::Done { places: 17, ago: None, found: 0 });
    }

    #[test]
    fn details_never_say_where_it_was_found() {
        let refused = ConnInfo {
            engine: Engine::Oracle,
            mark: jnana_db::EngineMark::Oracle,
            tried_at: Some(0),
            folder: Some("Billing".into()),
            ..info(ConnGroup::Found, ConnState::Sign(Sign::Refused { message: "ORA-01017: invalid username/password".into(), server: Some("Oracle 19c".into()) }))
        };
        let p = ProfileFacts {
            engine: Engine::Oracle,
            host: "ora-bill".into(),
            port: 1521,
            database: "BILL".into(),
            user: "billing_app".into(),
            environment: None,
            read_only: false,
            ssh: None,
            tls: String::new(),
            group: Some("Billing".into()),
            opens_in: None,
            last_used: Some("yesterday".into()),
        };
        let d = details(&refused, &p, 60);
        assert_eq!(d.status.as_ref().map(|s| s.text.to_string()).as_deref(), Some("Saved password refused, tried read only 1 min ago"));
        let keys: Vec<&str> = d.facts.iter().map(|(k, _)| k.as_ref()).collect();
        assert_eq!(keys, vec!["Group", "Host", "Tried as", "Server", "Oracle said", "Last used"]);
        assert_eq!(d.facts[3].1, "Oracle 19c, answered");
        assert!(d.note.unwrap().text.ends_with("since it was saved."), "no source named (ConnNoSource)");

        let ok = ConnInfo { folder: Some("Shop".into()), ..info(ConnGroup::Saved, ConnState::Sign(ok())) };
        let p = ProfileFacts {
            engine: Engine::Postgres,
            host: "db1.shop.internal".into(),
            port: 5432,
            database: "shop".into(),
            user: "shop_ro".into(),
            environment: None,
            read_only: false,
            ssh: Some("bastion:2222 as ravi".into()),
            tls: String::new(),
            group: Some("Shop".into()),
            opens_in: Some("sales".into()),
            last_used: Some("yesterday".into()),
        };
        let d = details(&ok, &p, 0);
        let pairs: Vec<(String, String)> = d.facts.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let want = [
            ("Group", "Shop"),
            ("Opens in", "shop › sales"),
            ("Host", "db1.shop.internal:5432"),
            ("Server", "PostgreSQL 16.4"),
            ("Through", "SSH bastion:2222 as ravi"),
            ("Last used", "yesterday"),
        ];
        assert_eq!(pairs, want.map(|(k, v)| (k.to_string(), v.to_string())).to_vec(), "board ConnGroups");
    }

    #[test]
    fn an_open_one_warns_of_its_transaction() {
        let o = OpenFacts { sessions: 3, limit: 4, running: 1, transactions: 1, changes: 2, database: "shop".into(), schema: "public".into(), ..Default::default() };
        let d = open_details(&info(ConnGroup::Open, ConnState::Connected), &o, 0);
        let get = |k: &str| d.facts.iter().find(|(key, _)| key.as_ref() == k).map(|(_, v)| v.to_string());
        assert_eq!(get("Sessions").as_deref(), Some("3 of 4 · 1 running"));
        assert_eq!(get("Transaction").as_deref(), Some("Open · 2 changes not committed"));
        assert_eq!(get("Database").as_deref(), Some("shop · schema public"));
        assert!(d.note.is_some());
    }

    #[test]
    fn an_uncounted_transaction_is_not_zero_changes() {
        let o = OpenFacts { sessions: 1, limit: 4, transactions: 1, changes: 0, uncounted: true, ..Default::default() };
        let d = open_details(&info(ConnGroup::Open, ConnState::Connected), &o, 0);
        let txn = d.facts.iter().find(|(key, _)| key.as_ref() == "Transaction").map(|(_, v)| v.to_string());
        assert_eq!(txn.as_deref(), Some("Open · writes not counted"));
    }
}
