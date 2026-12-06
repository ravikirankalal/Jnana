//! Where a DBeaver workspace can be: the usual folder for the platform, the
//! Flatpak and Snap sandboxes on Linux, or a folder or file the user chose.

use std::path::{Path, PathBuf};

use super::{Project, Workspace, projects_in};

/// A place Jnana looks, and what kind of install it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The `DBeaverData` folder.
    pub path: PathBuf,
    /// "Installed from a package", "Flatpak", "Snap".
    pub label: &'static str,
}

/// A place that was checked, for "Where Jnana looked".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    pub place: Place,
    pub found: bool,
}

/// The places DBeaver keeps its data on this platform, most likely first.
/// `home` is the user's home folder; `data` the platform's data folder
/// (`$XDG_DATA_HOME`, `%APPDATA%`); both are passed in so tests can point them anywhere.
pub fn places(home: &Path, data: Option<&Path>) -> Vec<Place> {
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        out.push(Place { path: home.join("Library/DBeaverData"), label: "Installed app" });
    } else if let Some(data) = data {
        out.push(Place { path: data.join("DBeaverData"), label: if cfg!(windows) { "Installed app" } else { "Installed from a package" } });
    }
    if cfg!(target_os = "linux") {
        out.push(Place { path: home.join(".var/app/io.dbeaver.DBeaverCommunity/data/DBeaverData"), label: "Flatpak" });
        out.push(Place { path: home.join("snap/dbeaver-ce/current/.local/share/DBeaverData"), label: "Snap" });
    }
    out
}

/// Looks in each of `places`; the first with a workspace wins.
pub fn find(places: &[Place]) -> (Option<Workspace>, Vec<Looked>) {
    let mut looked = Vec::new();
    let mut first = None;
    for place in places {
        let ws = open(&place.path).ok().filter(|w| !w.projects.is_empty());
        looked.push(Looked { place: place.clone(), found: ws.is_some() });
        if first.is_none() {
            first = ws;
        }
    }
    (first, looked)
}

/// Opens what the user chose: a `DBeaverData` folder, a workspace folder
/// (`workspace6`, or a custom `-data` folder), a project folder, its
/// `.dbeaver` folder, or a `data-sources*.json` file.
pub fn open(chosen: &Path) -> Result<Workspace, String> {
    if chosen.is_file() {
        let meta = chosen.parent().ok_or("That file has no folder.")?;
        if !super::connections::is_data_sources(chosen) {
            return Err("Choose DBeaver's data-sources.json, or a folder.".into());
        }
        let dir = if meta.file_name().is_some_and(|n| n == ".dbeaver") { meta.parent().unwrap_or(meta) } else { meta };
        return Ok(Workspace { root: chosen.to_path_buf(), projects: vec![project(dir, meta)] });
    }
    if !chosen.is_dir() {
        return Err(format!("Nothing at {}.", chosen.display()));
    }
    // .dbeaver itself, or a project folder.
    if chosen.file_name().is_some_and(|n| n == ".dbeaver") && super::connections::has_data_sources(chosen) {
        let dir = chosen.parent().unwrap_or(chosen);
        return Ok(Workspace { root: chosen.to_path_buf(), projects: vec![project(dir, chosen)] });
    }
    if super::connections::has_data_sources(&chosen.join(".dbeaver")) {
        return Ok(Workspace { root: chosen.to_path_buf(), projects: vec![project(chosen, &chosen.join(".dbeaver"))] });
    }
    // A workspace, or DBeaverData holding workspace6 (the newest workspaceN).
    let projects = projects_in(chosen);
    if !projects.is_empty() {
        return Ok(Workspace { root: chosen.to_path_buf(), projects });
    }
    let newest = std::fs::read_dir(chosen)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_prefix("workspace").and_then(|n| n.parse::<u32>().ok()).map(|n| (n, e.path()))
        })
        .max_by_key(|(n, _)| *n);
    if let Some((_, ws)) = newest {
        let projects = projects_in(&ws);
        if !projects.is_empty() {
            return Ok(Workspace { root: chosen.to_path_buf(), projects });
        }
    }
    Err(format!("No DBeaver connections in {}.", chosen.display()))
}

fn project(dir: &Path, _meta: &Path) -> Project {
    Project { name: dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "General".into()), dir: dir.to_path_buf() }
}
