//! Doors the shell opens for this crate's views: dialogs that live in the
//! app (they need Scripts and History, which depend on this crate).

use gpui_kit::{App, Global, Window};

type Door = fn(&mut Window, &mut App);

#[derive(Default)]
struct Doors {
    import_dbeaver: Option<Door>,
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
