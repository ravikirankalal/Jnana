//! Phase 15b: two saved copies of one database. The pure planner: whether a
//! pair merges by itself (`Auto`), asks the user (`Ask`: something about
//! safety differs) or waits (`Wait`: both open, a transaction, an agent's
//! request), and the merged profile a choice gives. No store, no I/O: the
//! [`crate::ProfileStore`] calls it and applies what it says.

use std::collections::BTreeMap;

use jnana_db::{AgentAccess, ConnectionProfile, Environment, TlsMode};
use uuid::Uuid;

/// What is open right now, for [`plan`]: the connected profiles, those
/// with a transaction running, those an agent has a request open on, and
/// each profile's agent access (`AgentPrefs::access_to`).
#[derive(Debug, Clone, Default)]
pub struct OpenState {
    pub connected: Vec<Uuid>,
    pub in_transaction: Vec<Uuid>,
    pub agent_request: Vec<Uuid>,
    /// Held by an agent: the merge waits when the two are held by different
    /// agents (decision 10).
    pub held_by: BTreeMap<Uuid, String>,
    pub access: BTreeMap<Uuid, AgentAccess>,
}

/// Which password stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordPick {
    /// The kept copy's.
    Kept,
    /// The dropped copy's (it signed in last, or the user chose it).
    Dropped,
    /// Both sign in: the sheet asks.
    Ask,
}

/// One safety setting the two copies disagree on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    /// Only when one side is Production (decision 2).
    Environment { kept: Option<Environment>, dropped: Option<Environment> },
    ReadOnly { kept: bool, dropped: bool },
    ConfirmCommits { kept: bool, dropped: bool },
    AgentAccess { kept: AgentAccess, dropped: AgentAccess },
    /// TLS mode, CA or client certificate (decision 13).
    Tls { kept: TlsMode, dropped: TlsMode },
}

impl Difference {
    /// The setting's name, as the sheet lists it.
    pub fn label(&self) -> &'static str {
        match self {
            Difference::Environment { .. } => "Environment",
            Difference::ReadOnly { .. } => "Read only",
            Difference::ConfirmCommits { .. } => "Confirm commits",
            Difference::AgentAccess { .. } => "Agent access",
            Difference::Tls { .. } => "TLS",
        }
    }
}

/// Why a merge waits for the next launch (or scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitReason {
    BothOpen,
    Transaction(Uuid),
    AgentRequest(Uuid),
    /// Each copy is held by a different agent.
    HeldByTwoAgents,
}

impl WaitReason {
    pub fn text(&self) -> &'static str {
        match self {
            WaitReason::BothOpen => "both copies are open",
            WaitReason::Transaction(_) => "a transaction is open on one of them",
            WaitReason::AgentRequest(_) => "an agent's request is open on one of them",
            WaitReason::HeldByTwoAgents => "two agents each hold one of them",
        }
    }
}

/// What [`plan`] says about a pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergePlan {
    /// Nothing safety-related differs: merged by itself, with Undo.
    Auto { keep: Uuid, drop: Uuid, password: PasswordPick },
    /// Something safety-related differs: never merged silently.
    Ask { keep: Uuid, drop: Uuid, differences: Vec<Difference>, password: PasswordPick },
    Wait { reason: WaitReason },
}

impl MergePlan {
    pub fn pair(&self) -> Option<(Uuid, Uuid)> {
        match self {
            MergePlan::Auto { keep, drop, .. } | MergePlan::Ask { keep, drop, .. } => Some((*keep, *drop)),
            MergePlan::Wait { .. } => None,
        }
    }
}

/// The safety values a merged connection gets.
#[derive(Debug, Clone, PartialEq)]
pub struct Safety {
    pub environment: Option<Environment>,
    pub read_only: bool,
    pub confirm_commits: bool,
    pub access: AgentAccess,
    /// The TLS mode with the certificates that go with it, from one copy.
    pub tls_from: Uuid,
}

/// How the user (or the automatic pass) merges.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeChoice {
    /// The stricter of each safety setting (the sheet's default).
    Stricter { password: PasswordPick },
    /// "Choose each setting…".
    Each { safety: Safety, password: PasswordPick },
}

/// The environment Keep both gives the two variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvChoice {
    /// Both get this one.
    Both(Option<Environment>),
    /// Each keeps its own (they already agree, or the user chose so).
    AsTheyAre,
}

/// What a merge changed, kept in memory until quit so Undo restores both
/// copies exactly (the dropped password included).
#[derive(Debug, Clone)]
pub struct MergeUndo {
    /// The kept profile before the merge, and as the merge left it (Undo
    /// does nothing when it changed since).
    pub kept_before: ConnectionProfile,
    pub kept_after: ConnectionProfile,
    /// The dropped profile, with its password, and its place in the list.
    pub dropped: ConnectionProfile,
    pub dropped_index: usize,
    /// The pair was kept both before ("Merge with…" on it removed that).
    pub was_kept_both: bool,
    pub history: Option<jnana_db::history::MovedHistory>,
    pub agents: Option<jnana_db::agents::MovedAgentPrefs>,
    /// Merged by itself (the toast) or by the user (the sheet).
    pub automatic: bool,
}

impl MergeUndo {
    pub fn kept(&self) -> Uuid {
        self.kept_after.id
    }

    pub fn dropped_id(&self) -> Uuid {
        self.dropped.id
    }

    /// The dropped copy, as the toast describes it ("APP@localhost/FREEPDB1,
    /// found in SQL Developer").
    pub fn dropped_description(&self) -> String {
        let p = &self.dropped;
        let target = format!("{}@{}/{}", p.user, if p.host.is_empty() { "localhost" } else { &p.host }, p.database);
        match &p.origin {
            Some(o) if !o.sources.is_empty() => format!("{}, found in {}", if p.name.is_empty() { &target } else { &p.name }, o.sources[0].label),
            _ if p.name.is_empty() => target,
            _ => format!("{} ({target})", p.name),
        }
    }

    /// The dropped copy in words beside the kept one's `kept_name` (QA D5):
    /// its own name when it had a different one, else where it came from
    /// ("the copy found in DBeaver (APP@localhost/FREEPDB1)") or "the
    /// second copy (…)", never the kept connection's name.
    pub fn dropped_description_beside(&self, kept_name: &str) -> String {
        let p = &self.dropped;
        let target = format!("{}@{}/{}", p.user, if p.host.is_empty() { "localhost" } else { &p.host }, p.database);
        let own = !p.name.trim().is_empty() && p.name != kept_name && p.display_name() != kept_name;
        match &p.origin {
            _ if own => format!("{} ({target})", p.name),
            Some(o) if !o.sources.is_empty() => format!("The copy found in {} ({target})", o.sources[0].label),
            _ => format!("The second copy ({target})"),
        }
    }
}

/// Whether the user named `p` (a profile they made, with a name), as
/// against one a scan or an import brought with its generated name, or
/// one saved without a name (it shows as its target).
pub fn named(p: &ConnectionProfile) -> bool {
    p.origin.is_none() && !p.name.trim().is_empty()
}

/// Strictness of an agent's access: lower is stricter.
fn access_rank(a: AgentAccess) -> u8 {
    match a {
        AgentAccess::None => 0,
        AgentAccess::ReadOnly => 1,
        AgentAccess::AskWrites => 2,
        AgentAccess::ReadWrite => 3,
    }
}

/// Strictness of TLS: higher is stricter.
fn tls_rank(t: TlsMode) -> u8 {
    match t {
        TlsMode::Off => 0,
        TlsMode::Prefer => 1,
        TlsMode::Require => 2,
        TlsMode::VerifyCa => 3,
        TlsMode::VerifyFull => 4,
    }
}

fn is_prod(e: Option<Environment>) -> bool {
    e == Some(Environment::Production)
}

/// The safety settings `kept` and `dropped` disagree on (decision 2, 13).
pub fn differences(kept: &ConnectionProfile, dropped: &ConnectionProfile, open: &OpenState) -> Vec<Difference> {
    let mut out = Vec::new();
    if is_prod(kept.environment) != is_prod(dropped.environment) {
        out.push(Difference::Environment { kept: kept.environment, dropped: dropped.environment });
    }
    if kept.read_only != dropped.read_only {
        out.push(Difference::ReadOnly { kept: kept.read_only, dropped: dropped.read_only });
    }
    if kept.confirm_commits != dropped.confirm_commits {
        out.push(Difference::ConfirmCommits { kept: kept.confirm_commits, dropped: dropped.confirm_commits });
    }
    let access = |id: Uuid| open.access.get(&id).copied();
    if let (Some(a), Some(b)) = (access(kept.id), access(dropped.id))
        && a != b
    {
        out.push(Difference::AgentAccess { kept: a, dropped: b });
    }
    if jnana_db::found::tls_differs(kept, dropped) {
        out.push(Difference::Tls { kept: kept.tls_mode, dropped: dropped.tls_mode });
    }
    out
}

/// Which copy stays: the older (earlier in the saved list, `order`).
pub fn keep_and_drop(a: &ConnectionProfile, b: &ConnectionProfile, order: &[Uuid]) -> (Uuid, Uuid) {
    let at = |id: Uuid| order.iter().position(|o| *o == id).unwrap_or(usize::MAX);
    let (ia, ib) = (at(a.id), at(b.id));
    let a_first = match ia.cmp(&ib) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        // Not in the list (a test): the one used longest ago, else the id.
        std::cmp::Ordering::Equal => match (a.last_used, b.last_used) {
            (Some(x), Some(y)) if x != y => x < y,
            (None, Some(_)) => false,
            (Some(_), None) => true,
            _ => a.id < b.id,
        },
    };
    if a_first { (a.id, b.id) } else { (b.id, a.id) }
}

/// The password that stays, from Discovery's sign-in state: the one that
/// signed in last; both: ask; one refused or unreachable: the other;
/// neither tried: the kept one's.
pub fn password_pick(kept: &ConnectionProfile, dropped: &ConnectionProfile) -> PasswordPick {
    use jnana_db::found::SignInKind;
    if kept.password == dropped.password {
        return PasswordPick::Kept;
    }
    // An empty password never wins over a saved one.
    if kept.password.is_empty() {
        return PasswordPick::Dropped;
    }
    if dropped.password.is_empty() {
        return PasswordPick::Kept;
    }
    let sign_in = |p: &ConnectionProfile| p.origin.as_ref().and_then(|o| o.last_sign_in);
    match (sign_in(kept), sign_in(dropped)) {
        (Some((SignInKind::Ok, _)), Some((SignInKind::Ok, _))) => PasswordPick::Ask,
        (Some((SignInKind::Ok, _)), _) => PasswordPick::Kept,
        (_, Some((SignInKind::Ok, _))) => PasswordPick::Dropped,
        _ => PasswordPick::Kept,
    }
}

/// The plan for a pair `a`, `b` of the same target (the caller checked
/// `same_target` and kept-both). `order`: the saved list's ids, oldest
/// first.
pub fn plan(a: &ConnectionProfile, b: &ConnectionProfile, order: &[Uuid], open: &OpenState) -> MergePlan {
    if open.connected.contains(&a.id) && open.connected.contains(&b.id) {
        return MergePlan::Wait { reason: WaitReason::BothOpen };
    }
    for id in [a.id, b.id] {
        if open.in_transaction.contains(&id) {
            return MergePlan::Wait { reason: WaitReason::Transaction(id) };
        }
        if open.agent_request.contains(&id) {
            return MergePlan::Wait { reason: WaitReason::AgentRequest(id) };
        }
    }
    if let (Some(x), Some(y)) = (open.held_by.get(&a.id), open.held_by.get(&b.id))
        && x != y
    {
        return MergePlan::Wait { reason: WaitReason::HeldByTwoAgents };
    }
    let (keep, drop) = keep_and_drop(a, b, order);
    let (kept, dropped) = if keep == a.id { (a, b) } else { (b, a) };
    let differences = differences(kept, dropped, open);
    let password = password_pick(kept, dropped);
    if differences.is_empty() && password != PasswordPick::Ask {
        MergePlan::Auto { keep, drop, password }
    } else {
        MergePlan::Ask { keep, drop, differences, password }
    }
}

/// The stricter of each safety setting (the sheet's default, "Stricter").
pub fn stricter(kept: &ConnectionProfile, dropped: &ConnectionProfile, open: &OpenState) -> Safety {
    let access = |id: Uuid| open.access.get(&id).copied().unwrap_or(AgentAccess::None);
    let (ak, ad) = (access(kept.id), access(dropped.id));
    Safety {
        environment: if is_prod(kept.environment) || is_prod(dropped.environment) { Some(Environment::Production) } else { named_first(kept, dropped).environment },
        read_only: kept.read_only || dropped.read_only,
        confirm_commits: kept.confirm_commits || dropped.confirm_commits,
        access: if access_rank(ak) <= access_rank(ad) { ak } else { ad },
        tls_from: if tls_rank(dropped.tls_mode) > tls_rank(kept.tls_mode) { dropped.id } else { kept.id },
    }
}

/// The copy whose non-safety values win: the named one; both or neither
/// named, the kept one (decision 14).
fn named_first<'a>(kept: &'a ConnectionProfile, dropped: &'a ConnectionProfile) -> &'a ConnectionProfile {
    if named(dropped) && !named(kept) { dropped } else { kept }
}

/// The one profile a merge leaves, under the kept id: the named copy's
/// values, `safety`, TLS from `safety.tls_from`, the password `password`
/// picks (Ask falls back to the kept one's), and both copies' places.
pub fn merged_profile(kept: &ConnectionProfile, dropped: &ConnectionProfile, safety: &Safety, password: PasswordPick) -> ConnectionProfile {
    let base = named_first(kept, dropped);
    let other = if std::ptr::eq(base, kept) { dropped } else { kept };
    let mut out = base.clone();
    out.id = kept.id;
    // An empty name, group or colour never wins over the other copy's.
    if out.name.trim().is_empty() {
        out.name = other.name.clone();
    }
    if out.group.is_none() {
        out.group = other.group.clone();
    }
    if out.color.is_none() {
        out.color = other.color.clone();
    }
    // The target stays the kept one's (they are the same target).
    out.host = kept.host.clone();
    out.port = kept.port;
    out.database = kept.database.clone();
    out.user = kept.user.clone();
    out.ssh = kept.ssh.clone();
    out.environment = safety.environment;
    out.read_only = safety.read_only;
    out.confirm_commits = safety.confirm_commits;
    let tls = if safety.tls_from == dropped.id { dropped } else { kept };
    out.tls_mode = tls.tls_mode;
    out.ca_cert = tls.ca_cert.clone();
    out.client_cert = tls.client_cert.clone();
    out.client_key = tls.client_key.clone();
    let pw = if password == PasswordPick::Dropped { dropped } else { kept };
    out.password = pw.password.clone();
    out.password_source = pw.password_source;
    out.last_used = kept.last_used.max(dropped.last_used);
    // Places: the found copy's origin, with the other's sources added.
    out.origin = match (&kept.origin, &dropped.origin) {
        (Some(k), Some(d)) => {
            let mut o = k.clone();
            for s in &d.sources {
                if !o.sources.contains(s) {
                    o.sources.push(s.clone());
                }
            }
            o.scripts = o.scripts.max(d.scripts);
            o.history = o.history.max(d.history);
            Some(o)
        }
        (Some(o), None) | (None, Some(o)) => {
            // A user's own profile keeps no origin: the found copy's places
            // go to `also_in` (15a); a found one keeps its own.
            if base.origin.is_none() {
                let mut also = out.also_in.clone().unwrap_or_default();
                for s in &o.sources {
                    if !also.sources.contains(s) {
                        also.sources.push(s.clone());
                    }
                }
                also.scripts = also.scripts.max(o.scripts);
                also.history = also.history.max(o.history);
                out.also_in = Some(also);
                None
            } else {
                Some(o.clone())
            }
        }
        (None, None) => None,
    };
    out
}

/// The safety a choice gives.
pub fn safety_of(choice: &MergeChoice, kept: &ConnectionProfile, dropped: &ConnectionProfile, open: &OpenState) -> (Safety, PasswordPick) {
    match choice {
        MergeChoice::Stricter { password } => (stricter(kept, dropped, open), *password),
        MergeChoice::Each { safety, password } => (safety.clone(), *password),
    }
}

/// Keep both: the environment both variants get, and Confirm commits on
/// for one that becomes Production (decision 5).
pub fn keep_both_profiles(a: &ConnectionProfile, b: &ConnectionProfile, env: EnvChoice) -> (ConnectionProfile, ConnectionProfile) {
    let mut a = a.clone();
    let mut b = b.clone();
    if let EnvChoice::Both(e) = env {
        for p in [&mut a, &mut b] {
            let becomes_prod = is_prod(e) && !is_prod(p.environment);
            p.environment = e;
            if becomes_prod {
                p.confirm_commits = true;
            }
        }
    }
    (a, b)
}

/// The rename Keep both suggests: only when the two names are equal, or a
/// name contradicts the environment (says "dev", "test", "local" or
/// "staging" on Production, or "prod" elsewhere). None otherwise.
pub fn suggested_rename(p: &ConnectionProfile, other: &ConnectionProfile) -> Option<String> {
    let lower = p.name.to_lowercase();
    let says_dev = ["dev", "test", "local", "staging", "stage"].iter().any(|w| lower.split(|c: char| !c.is_alphanumeric()).any(|t| t == *w));
    let says_prod = lower.split(|c: char| !c.is_alphanumeric()).any(|t| t == "prod" || t == "production");
    let env = p.environment;
    let contradicts = (is_prod(env) && says_dev) || (!is_prod(env) && env.is_some() && says_prod);
    if !contradicts && !p.name.eq_ignore_ascii_case(&other.name) {
        return None;
    }
    let suffix = match env {
        Some(e) => e.label().to_string(),
        None => "variant".to_string(),
    };
    let base: String = p
        .name
        .split(|c: char| c == ' ' || c == '-' || c == '_')
        .filter(|t| {
            let t = t.to_lowercase();
            !["dev", "test", "local", "staging", "stage", "prod", "production", "copy"].contains(&t.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ");
    let base = if base.trim().is_empty() { p.name.clone() } else { base };
    Some(format!("{} ({suffix})", base.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    fn origin(sign_in: Option<jnana_db::found::SignInKind>) -> jnana_db::found::Origin {
        jnana_db::found::Origin {
            key: String::new(),
            sources: Vec::new(),
            imported_at: std::time::SystemTime::now(),
            last_sign_in: sign_in.map(|k| (k, std::time::SystemTime::now())),
            scripts: 0,
            history: 0,
        }
    }

    fn profile(name: &str, host: &str) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = name.into();
        p.host = host.into();
        p.port = 5432;
        p.database = "shop".into();
        p.user = "postgres".into();
        p.password = "jnana".into();
        p
    }

    fn order(ps: &[&ConnectionProfile]) -> Vec<Uuid> {
        ps.iter().map(|p| p.id).collect()
    }

    #[test]
    fn an_unchanged_copy_merges_by_itself_into_the_older() {
        let a = profile("Shop", "localhost");
        let mut b = a.clone();
        b.id = Uuid::new_v4();
        b.name = "Shop copy".into();
        let plan = plan(&a, &b, &order(&[&a, &b]), &OpenState::default());
        assert_eq!(plan, MergePlan::Auto { keep: a.id, drop: b.id, password: PasswordPick::Kept });
    }

    #[test]
    fn an_environment_difference_asks_only_with_production() {
        let mut a = profile("Shop", "localhost");
        let mut b = profile("Shop local", "127.0.0.1");
        a.environment = Some(Environment::Development);
        b.environment = Some(Environment::Local);
        assert!(matches!(plan(&a, &b, &order(&[&a, &b]), &OpenState::default()), MergePlan::Auto { .. }));
        b.environment = Some(Environment::Production);
        let MergePlan::Ask { differences, .. } = plan(&a, &b, &order(&[&a, &b]), &OpenState::default()) else { panic!("asks") };
        assert!(matches!(differences.as_slice(), [Difference::Environment { .. }]));
    }

    #[test]
    fn each_safety_setting_asks() {
        let a = profile("Shop", "localhost");
        for change in 0..3 {
            let mut b = profile("Shop 2", "localhost");
            match change {
                0 => b.read_only = true,
                1 => b.confirm_commits = true,
                _ => b.tls_mode = TlsMode::VerifyFull,
            }
            assert!(matches!(plan(&a, &b, &order(&[&a, &b]), &OpenState::default()), MergePlan::Ask { .. }), "change {change}");
        }
        let b = profile("Shop 2", "localhost");
        let mut open = OpenState::default();
        open.access.insert(a.id, AgentAccess::ReadWrite);
        open.access.insert(b.id, AgentAccess::ReadOnly);
        assert!(matches!(plan(&a, &b, &order(&[&a, &b]), &open), MergePlan::Ask { .. }), "agent access");
    }

    #[test]
    fn both_open_or_a_transaction_waits() {
        let a = profile("Shop", "localhost");
        let b = profile("Shop 2", "localhost");
        let open = OpenState { connected: vec![a.id, b.id], ..Default::default() };
        assert_eq!(plan(&a, &b, &[], &open), MergePlan::Wait { reason: WaitReason::BothOpen });
        let open = OpenState { in_transaction: vec![b.id], ..Default::default() };
        assert_eq!(plan(&a, &b, &[], &open), MergePlan::Wait { reason: WaitReason::Transaction(b.id) });
        let mut open = OpenState::default();
        open.held_by.insert(a.id, "Claude Code".into());
        open.held_by.insert(b.id, "Cursor".into());
        assert_eq!(plan(&a, &b, &[], &open), MergePlan::Wait { reason: WaitReason::HeldByTwoAgents });
    }

    #[test]
    fn the_password_that_signed_in_stays() {
        use jnana_db::found::SignInKind;
        let found = |kind: SignInKind, pw: &str| {
            let mut p = profile("APP@localhost", "localhost");
            p.password = pw.into();
            p.origin = Some(origin(Some(kind)));
            p
        };
        assert_eq!(password_pick(&found(SignInKind::Ok, "a"), &found(SignInKind::Ok, "b")), PasswordPick::Ask);
        assert_eq!(password_pick(&found(SignInKind::Refused, "a"), &found(SignInKind::Ok, "b")), PasswordPick::Dropped);
        assert_eq!(password_pick(&found(SignInKind::Ok, "a"), &found(SignInKind::Unreachable, "b")), PasswordPick::Kept);
        assert_eq!(password_pick(&found(SignInKind::Untried, "a"), &found(SignInKind::Untried, "b")), PasswordPick::Kept);
    }

    /// QA D5: the toast names the dropped copy by its own name, or by
    /// where it was found, never by the kept connection's name.
    #[test]
    fn the_dropped_copy_is_named_in_its_own_words() {
        let kept = profile("Local Oracle", "localhost");
        let undo = |dropped: ConnectionProfile| MergeUndo {
            kept_before: kept.clone(),
            kept_after: kept.clone(),
            dropped,
            dropped_index: 1,
            was_kept_both: false,
            history: None,
            agents: None,
            automatic: true,
        };
        let own = undo(profile("Oracle (old)", "127.0.0.1"));
        assert!(own.dropped_description_beside("Local Oracle").starts_with("Oracle (old) ("));
        let same = undo(profile("Local Oracle", "127.0.0.1"));
        let line = same.dropped_description_beside("Local Oracle");
        assert!(line.starts_with("The second copy ("), "{line}");
        let mut found = profile("Local Oracle", "127.0.0.1");
        let mut o = origin(None);
        o.sources.push(jnana_db::found::SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false });
        found.origin = Some(o);
        let line = undo(found).dropped_description_beside("Local Oracle");
        assert!(line.starts_with("The copy found in DBeaver ("), "{line}");
        assert!(!line.contains("Local Oracle"), "{line}");
    }

    /// The saved password survives a merge: an empty one never wins, the
    /// kept copy's or the dropped one's, whatever the sign-ins said.
    #[test]
    fn an_empty_password_never_wins_a_merge() {
        use jnana_db::found::SignInKind;
        let found = |kind: SignInKind, pw: &str| {
            let mut p = profile("APP@localhost", "localhost");
            p.password = pw.into();
            p.origin = Some(origin(Some(kind)));
            p
        };
        for (k, d) in [(SignInKind::Untried, SignInKind::Untried), (SignInKind::Ok, SignInKind::NoPassword), (SignInKind::Refused, SignInKind::Untried)] {
            assert_eq!(password_pick(&found(k, ""), &found(d, "secret")), PasswordPick::Dropped, "{k:?}/{d:?}");
            assert_eq!(password_pick(&found(d, "secret"), &found(k, "")), PasswordPick::Kept, "{d:?}/{k:?}");
        }
        let (kept, dropped) = (found(SignInKind::Untried, ""), found(SignInKind::Untried, "secret"));
        let safety = stricter(&kept, &dropped, &OpenState::default());
        let merged = merged_profile(&kept, &dropped, &safety, password_pick(&kept, &dropped));
        assert_eq!((merged.id, merged.password.as_str()), (kept.id, "secret"));
    }

    #[test]
    fn the_named_copy_s_values_win_under_the_older_id() {
        // Case (b): found first, then typed by hand with a name.
        let mut found = profile("APP@localhost/FREEPDB1", "localhost");
        found.origin = Some(origin(None));
        let mut typed = profile("Local Oracle", "127.0.0.1");
        typed.environment = Some(Environment::Local);
        let plan = plan(&found, &typed, &order(&[&found, &typed]), &OpenState::default());
        let MergePlan::Auto { keep, .. } = plan else { panic!("auto: {plan:?}") };
        assert_eq!(keep, found.id, "the older id stays");
        let safety = stricter(&found, &typed, &OpenState::default());
        let merged = merged_profile(&found, &typed, &safety, PasswordPick::Kept);
        assert_eq!((merged.id, merged.name.as_str(), merged.environment), (found.id, "Local Oracle", Some(Environment::Local)));
    }

    /// The user's store, 10 Dec: an older copy saved without a name (it
    /// shows as its target) and a newer "Local Oracle" the user named. The
    /// older id stays; the name is the one the user typed, never "".
    #[test]
    fn an_unnamed_older_copy_keeps_its_id_and_takes_the_typed_name() {
        for older_found in [false, true] {
            let mut older = profile("", "localhost");
            if older_found {
                older.origin = Some(origin(None));
            }
            let mut typed = profile("Local Oracle", "localhost");
            typed.group = Some("local".into());
            assert!(!named(&older), "an empty name isn't a name (found: {older_found})");
            let open = OpenState::default();
            let MergePlan::Auto { keep, drop, .. } = plan(&older, &typed, &order(&[&older, &typed]), &open) else { panic!("auto") };
            assert_eq!((keep, drop), (older.id, typed.id), "the older id stays");
            let merged = merged_profile(&older, &typed, &stricter(&older, &typed, &open), PasswordPick::Kept);
            assert_eq!((merged.id, merged.name.as_str(), merged.group.as_deref()), (older.id, "Local Oracle", Some("local")));
            // A user's own copy stays theirs: no origin from a found one.
            assert!(merged.origin.is_none(), "found: {older_found}");
        }
    }

    #[test]
    fn an_empty_name_never_wins_even_when_neither_is_named() {
        let mut a = profile("", "localhost");
        a.origin = Some(origin(None));
        let mut b = profile("APP@localhost/FREEPDB1", "localhost");
        b.origin = Some(origin(None));
        let merged = merged_profile(&a, &b, &stricter(&a, &b, &OpenState::default()), PasswordPick::Kept);
        assert_eq!((merged.id, merged.name.as_str()), (a.id, "APP@localhost/FREEPDB1"));
    }

    #[test]
    fn the_stricter_preset_keeps_tls_and_production() {
        let a = profile("Ledger", "localhost");
        let mut b = profile("Ledger 2", "localhost");
        b.environment = Some(Environment::Production);
        b.tls_mode = TlsMode::VerifyFull;
        let mut open = OpenState::default();
        open.access.insert(a.id, AgentAccess::ReadWrite);
        open.access.insert(b.id, AgentAccess::None);
        let s = stricter(&a, &b, &open);
        assert_eq!((s.environment, s.access, s.tls_from), (Some(Environment::Production), AgentAccess::None, b.id));
        assert_eq!(merged_profile(&a, &b, &s, PasswordPick::Kept).tls_mode, TlsMode::VerifyFull);
    }

    #[test]
    fn keep_both_makes_production_agree_with_confirm_commits() {
        let a = profile("Ledger", "localhost");
        let b = profile("ledger-dev", "localhost");
        let (a2, b2) = keep_both_profiles(&a, &b, EnvChoice::Both(Some(Environment::Production)));
        assert!(a2.confirm_commits && b2.confirm_commits);
        assert_eq!((a2.environment, b2.environment), (Some(Environment::Production), Some(Environment::Production)));
        assert!(suggested_rename(&b2, &a2).is_some(), "ledger-dev on Production contradicts its name");
        assert!(suggested_rename(&a2, &b2).is_none());
    }
}
