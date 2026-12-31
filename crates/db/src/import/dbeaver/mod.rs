//! Reading a DBeaver workspace: where it is ([`locate`]), its connections
//! ([`connections`], from `data-sources*.json`), their saved passwords
//! ([`credentials`], from `credentials-config.json`), and its SQL scripts
//! with the connection each belongs to ([`scripts`]).
//!
//! DBeaver's query history is an H2 database that only its paid editions
//! keep across restarts; it has no Rust reader, so it is not imported. The
//! scripts' statements stand in for it.

pub mod connections;
pub mod credentials;
pub mod locate;
pub mod plan;
pub mod scripts;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use connections::{Imported, Unsupported};
pub use locate::{Looked, Place};
pub use plan::{PlanRow, plan, statements, statements_as};
pub use scripts::Script;

/// One DBeaver project: a folder holding `.dbeaver/data-sources*.json`
/// ("General" by default).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub dir: PathBuf,
}

/// A DBeaver workspace (`DBeaverData/workspace6`) and its projects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// The folder the user would recognise: `DBeaverData`, or what they chose.
    pub root: PathBuf,
    pub projects: Vec<Project>,
}

/// Everything read from a workspace, before the user chooses.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub connections: Vec<Imported>,
    /// Connections Jnana can't use (SQLite, SQL Server, …): named, not imported.
    pub unsupported: Vec<Unsupported>,
    pub scripts: Vec<Script>,
    /// Whether saved passwords could be read (false when DBeaver protects
    /// them with a master password, or there are none).
    pub passwords_readable: bool,
    /// Plain-words notes for the whole workspace ("Saved passwords are
    /// protected by a master password; Jnana will ask for each").
    pub notes: Vec<String>,
    /// A project's connections or a folder of scripts couldn't be read: what
    /// is not here may still be there.
    pub incomplete: bool,
}

impl Found {
    /// Connections that come with a saved password.
    pub fn with_password(&self) -> usize {
        self.connections.iter().filter(|c| !c.profile.password.is_empty()).count()
    }
}

/// Reads every project of `ws`. A project whose files can't be read adds a
/// note; the others still come through.
pub fn read(ws: &Workspace) -> Found {
    let mut found = Found::default();
    let mut any_creds = false;
    for project in &ws.projects {
        let meta = project.dir.join(".dbeaver");
        let creds = match credentials::read(&meta.join("credentials-config.json")) {
            Ok(Some(c)) => {
                any_creds = true;
                found.passwords_readable = true;
                c
            }
            Ok(None) => credentials::Credentials::default(),
            Err(e) => {
                any_creds = true;
                found.notes.push(format!("{}: {e}", project.name));
                credentials::Credentials::default()
            }
        };
        match connections::read_project(&meta, &creds) {
            Ok((mut ok, mut no)) => {
                for c in &mut ok {
                    c.project = project.name.clone();
                }
                found.connections.append(&mut ok);
                found.unsupported.append(&mut no);
            }
            Err(e) => {
                found.incomplete = true;
                found.notes.push(format!("{}: {e}", project.name));
            }
        }
        let (scripts, unread) = scripts::read_project(&project.dir);
        found.incomplete |= unread;
        found.scripts.extend(scripts);
    }
    if any_creds && !found.passwords_readable {
        found.notes.push("Saved passwords are protected by DBeaver's master password, so Jnana asks for each one the first time you connect.".into());
    }
    found
}

/// The projects under a workspace folder: each subfolder with
/// `.dbeaver/data-sources*.json`, "General" first.
pub fn projects_in(workspace: &Path) -> Vec<Project> {
    let mut out: Vec<Project> = std::fs::read_dir(workspace)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && connections::has_data_sources(&p.join(".dbeaver")))
        .map(|dir| Project { name: dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), dir })
        .collect();
    out.sort_by(|a, b| (a.name != "General", &a.name).cmp(&(b.name != "General", &b.name)));
    out
}
