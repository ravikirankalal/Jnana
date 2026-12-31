//! Doors the shell opens for this crate's views: dialogs that live in the
//! app (they need Scripts and History, which depend on this crate).

use std::path::PathBuf;

use gpui_kit::{App, Global, Window};
use uuid::Uuid;

type Door = fn(&mut Window, &mut App);
type ConnectionDoor = fn(Uuid, &mut Window, &mut App);
type FolderDoor = fn(Uuid, &App) -> Option<PathBuf>;

#[derive(Default)]
struct Doors {
    import_dbeaver: Option<Door>,
    open_connection: Option<ConnectionDoor>,
    scripts_folder: Option<FolderDoor>,
}

impl Global for Doors {}

/// The shell registers Import from DBeaver… here at startup.
pub fn set_import_dbeaver(door: Door, cx: &mut App) {
    cx.default_global::<Doors>().import_dbeaver = Some(door);
}

/// Opens Import from DBeaver… (nothing when the shell registered none).
pub fn open_import_dbeaver(window: &mut Window, cx: &mut App) {
    if let Some(door) = cx.try_global::<Doors>().and_then(|d| d.import_dbeaver) {
        door(window, cx);
        // Drawn on this frame, not on the next input (QA #4).
        window.refresh();
    }
}

/// The shell registers where a connection's own scripts are kept.
pub fn set_scripts_folder(door: FolderDoor, cx: &mut App) {
    cx.default_global::<Doors>().scripts_folder = Some(door);
}

/// The folder of connection `id`'s own scripts, without reading it.
pub(crate) fn scripts_folder(id: Uuid, cx: &App) -> Option<PathBuf> {
    cx.try_global::<Doors>().and_then(|d| d.scripts_folder).and_then(|door| door(id, cx))
}

/// The shell registers how a connection opens (its tab, then connect).
pub fn set_open_connection(door: ConnectionDoor, cx: &mut App) {
    cx.default_global::<Doors>().open_connection = Some(door);
}

/// Opens connection `id` the way the shell does (nothing when it
/// registered none).
pub fn open_connection(id: Uuid, window: &mut Window, cx: &mut App) {
    if let Some(door) = cx.try_global::<Doors>().and_then(|d| d.open_connection) {
        door(id, window, cx);
        window.refresh();
    }
}
