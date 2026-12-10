//! Phase 15d: the dialog's footer line when the form describes a connection
//! that is already saved ("Already saved as Local Oracle."). Pure: the
//! dialog calls [`twin_line`] on every render with the form's profile and
//! the saved list, so the line follows each field change with no I/O.

use jnana_db::{ConnectionProfile, found};
use uuid::Uuid;

/// Which dialog is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TwinKind {
    New,
    /// Edit connection of this saved id: it never matches itself.
    Edit(Uuid),
    /// Duplicate… of this saved id: the source is the match it names first.
    Duplicate(Uuid),
}

/// The footer line and the connection it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TwinLine {
    pub other: Uuid,
    /// The saved connection's display name, for "Open {name}".
    pub name: String,
    /// In the foreground colour: "Already saved as Local Oracle."
    pub lead: String,
    /// Muted, after the lead.
    pub detail: String,
}

/// Copy for each dialog, from the approved canvas (Dialog.dc.html).
pub(crate) const DUPLICATE_DETAIL: &str = "Change the environment, safety or user to make it a variant; Jnana won’t merge them by itself.";
pub(crate) const ORACLE_CASE: &str = "(Oracle users ignore case)";

/// The saved connection the form matches by `same_target`, and the line to
/// show; `None` when nothing matches or the form isn't complete enough to
/// compare (no host, or no user).
pub(crate) fn twin_line(kind: TwinKind, form: &ConnectionProfile, saved: &[ConnectionProfile]) -> Option<TwinLine> {
    if (form.host.trim().is_empty() && form.engine != jnana_db::Engine::Oracle) || form.user.trim().is_empty() {
        return None;
    }
    let own = match kind {
        TwinKind::Edit(id) => Some(id),
        _ => None,
    };
    let candidates = saved.iter().filter(|p| p.id != form.id && Some(p.id) != own && found::same_target(p, form));
    let other = match kind {
        // The source first: that's the one the user copied.
        TwinKind::Duplicate(source) => {
            let all: Vec<&ConnectionProfile> = candidates.collect();
            all.iter().find(|p| p.id == source).or_else(|| all.first()).copied()?
        }
        _ => candidates.min_by_key(|p| saved.iter().position(|s| s.id == p.id))?,
    };
    let name = other.display_name();
    let case = found::case_only_match(other, form);
    let (lead, detail) = match kind {
        TwinKind::New => {
            let detail = if case { format!("Same database and user {ORACLE_CASE}.") } else { "Same database and user.".to_string() };
            (format!("Already saved as {name}."), detail)
        }
        TwinKind::Edit(_) => {
            let detail = if case { ORACLE_CASE.to_string() } else { String::new() };
            (format!("Same database and user as {name}."), detail)
        }
        TwinKind::Duplicate(_) => {
            let detail = if case { format!("{ORACLE_CASE} {DUPLICATE_DETAIL}") } else { DUPLICATE_DETAIL.to_string() };
            (format!("Same database and user as {name}."), detail)
        }
    };
    Some(TwinLine { other: other.id, name, lead, detail })
}

/// Duplicate…'s proposed name (QA D-F): "Ledger copy", or "Ledger copy 2",
/// "Ledger copy 3"… when that is taken.
pub(crate) fn copy_name(source: &str, taken: &[String]) -> String {
    let first = format!("{source} copy");
    if !taken.iter().any(|t| *t == first) {
        return first;
    }
    (2..).map(|n| format!("{source} copy {n}")).find(|name| !taken.contains(name)).unwrap_or(first)
}

/// Every saved connection the form matches by `same_target` (QA D4: Save
/// anyway keeps it apart from each of them), oldest first.
pub(crate) fn all_twins(kind: TwinKind, form: &ConnectionProfile, saved: &[ConnectionProfile]) -> Vec<Uuid> {
    let own = match kind {
        TwinKind::Edit(id) => Some(id),
        _ => None,
    };
    saved.iter().filter(|p| p.id != form.id && Some(p.id) != own && found::same_target(p, form)).map(|p| p.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    /// QA 6 (decision 9): kept-both pairs still offer Merge with…, so the
    /// footer promises only that Jnana won't merge them by itself.
    #[test]
    fn the_duplicate_footer_promises_no_automatic_merge_only() {
        assert!(DUPLICATE_DETAIL.ends_with("Jnana won’t merge them by itself."));
        assert!(!DUPLICATE_DETAIL.contains("offer"));
    }

    /// QA D-F: Duplicate… numbers the copy when "X copy" exists.
    #[test]
    fn a_duplicate_takes_the_next_free_copy_name() {
        assert_eq!(copy_name("Ledger", &[]), "Ledger copy");
        let taken = vec!["Ledger".to_string(), "Ledger copy".to_string(), "Ledger copy 2".to_string()];
        assert_eq!(copy_name("Ledger", &taken), "Ledger copy 3");
    }

    /// QA D4: a form matching two saved copies names the oldest and keeps
    /// apart from both.
    #[test]
    fn save_anyway_keeps_apart_from_every_twin() {
        let a = profile("A", Engine::Postgres, "db", "shop", "app");
        let b = profile("B", Engine::Postgres, "db", "shop", "app");
        let c = profile("C", Engine::Postgres, "db", "other", "app");
        let form = profile("", Engine::Postgres, "db", "shop", "app");
        let saved = vec![a.clone(), b.clone(), c];
        assert_eq!(twin_line(TwinKind::New, &form, &saved).map(|l| l.other), Some(a.id));
        assert_eq!(all_twins(TwinKind::New, &form, &saved), vec![a.id, b.id]);
    }

    fn profile(name: &str, engine: Engine, host: &str, db: &str, user: &str) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(engine);
        p.name = name.into();
        p.host = host.into();
        p.database = db.into();
        p.user = user.into();
        p
    }

    #[test]
    fn new_names_the_saved_connection() {
        let saved = vec![profile("Shop", Engine::Postgres, "localhost", "shop", "postgres")];
        let form = profile("", Engine::Postgres, "localhost", "shop", "postgres");
        let line = twin_line(TwinKind::New, &form, &saved).expect("a line");
        assert_eq!(line.lead, "Already saved as Shop.");
        assert_eq!(line.detail, "Same database and user.");
        assert_eq!(line.other, saved[0].id);
    }

    #[test]
    fn a_different_user_is_no_twin() {
        let saved = vec![profile("Shop", Engine::Postgres, "localhost", "shop", "postgres")];
        let form = profile("", Engine::Postgres, "localhost", "shop", "app");
        assert!(twin_line(TwinKind::New, &form, &saved).is_none());
    }

    #[test]
    fn oracle_says_when_case_alone_matched() {
        let saved = vec![profile("Local Oracle", Engine::Oracle, "localhost", "FREEPDB1", "APP")];
        let form = profile("", Engine::Oracle, "localhost", "FREEPDB1", "app");
        let line = twin_line(TwinKind::New, &form, &saved).expect("a line");
        assert_eq!(line.detail, "Same database and user (Oracle users ignore case).");
    }

    #[test]
    fn edit_never_names_itself() {
        let me = profile("Shop", Engine::Postgres, "localhost", "shop", "postgres");
        let saved = vec![me.clone()];
        assert!(twin_line(TwinKind::Edit(me.id), &me, &saved).is_none());
        let other = profile("Shop 2", Engine::Postgres, "localhost", "shop", "postgres");
        let saved = vec![me.clone(), other.clone()];
        let line = twin_line(TwinKind::Edit(me.id), &me, &saved).expect("a line");
        assert_eq!(line.other, other.id);
        assert_eq!(line.lead, "Same database and user as Shop 2.");
    }

    #[test]
    fn duplicate_names_its_source_with_the_nudge() {
        let source = profile("Ledger", Engine::Postgres, "db.example.internal", "ledger", "app_ledger");
        let mut copy = source.clone();
        copy.id = Uuid::new_v4();
        copy.name = "Ledger copy".into();
        let saved = vec![source.clone()];
        let line = twin_line(TwinKind::Duplicate(source.id), &copy, &saved).expect("a line");
        assert_eq!(line.lead, "Same database and user as Ledger.");
        assert_eq!(line.detail, DUPLICATE_DETAIL);
        copy.user = "someone_else".into();
        assert!(twin_line(TwinKind::Duplicate(source.id), &copy, &saved).is_none());
    }
}
