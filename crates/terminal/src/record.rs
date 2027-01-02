//! Where a terminal's runs say where they came from (phase 7 seam).
//!
//! Recording is automatic in the db layer (History through
//! `UserSession::start_console`, `copy_in`, `copy_out`); callers only name
//! the source. Every run a terminal starts takes its [`RunRequest`] from
//! [`request`], which names it `RunSource::Terminal { title }`.

use std::path::PathBuf;

use jnana_db::history::RunSource;
use jnana_db::{ConfirmToken, RunRequest, Who};

/// The request for a run of `who` in terminal `title` (the tab's title): the
/// token of an answered confirmation, and the `.sql` file the statement came
/// from (`\i`); the source is the terminal either way.
pub fn request(who: Who, title: &str, token: Option<ConfirmToken>, file: Option<PathBuf>) -> RunRequest {
    RunRequest {
        token,
        source_file: file,
        source: Some(RunSource::Terminal { title: title.into() }),
        ..RunRequest::of(who)
    }
}

/// `request` with the statement's query name for History (phase 12d): its
/// name, who gave it, the name before a rename, and an agent's reason. No
/// name, no entry.
pub fn named(mut request: RunRequest, name: Option<&crate::block::BlockName>, reason: Option<String>) -> RunRequest {
    request.names = crate::names::api::run_names(name, reason);
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_run_names_its_tab_even_from_a_file() {
        let r = request(Who::You, "Terminal 2", None, Some("/tmp/a.sql".into()));
        assert_eq!(r.run_source(), RunSource::Terminal { title: "Terminal 2".into() });
        assert_eq!(r.source_file.as_deref(), Some(std::path::Path::new("/tmp/a.sql")));
    }
}
