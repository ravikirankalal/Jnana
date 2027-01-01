//! The window's pane layout, remembered across restarts: the sidebar and the
//! inspector (shown or not, and their widths) and where the output panel is
//! docked, with its size. Layout only; which tabs were open is not kept here.
//!
//! Kept in `layout.json` next to the preferences, written whenever the layout
//! changes. A missing or unreadable file means the default layout.

use std::path::PathBuf;

use gpui_kit::{App, Global, Pixels, px};
use serde::{Deserialize, Serialize};

use crate::AppPrefs;

const LAYOUT_FILE: &str = "layout.json";

/// Where the output panel (Results, Messages, Activity, Plan) sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputDock {
    /// Under the editor.
    #[default]
    Bottom,
    /// Beside the editor, at its right.
    Right,
}

impl OutputDock {
    /// The other side: what Dock output (⇧⌘\) switches to.
    pub fn toggled(self) -> Self {
        match self {
            Self::Bottom => Self::Right,
            Self::Right => Self::Bottom,
        }
    }
}

/// The pane layout of the window. Sizes are logical pixels; `None` means the
/// pane's default size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneLayout {
    sidebar_visible: bool,
    sidebar_width: Option<f32>,
    inspector_visible: bool,
    inspector_width: Option<f32>,
    output_dock: OutputDock,
    /// The editor's height over an output panel docked at the bottom.
    editor_height: Option<f32>,
    /// The width of an output panel docked at the right.
    output_width: Option<f32>,
    /// The height of a table tab's docked Activity over its grid, shared
    /// by every table tab.
    docked_height: Option<f32>,
    /// The panel a tab brings in the inspector's place (an Edit schema tab's
    /// "What runs"): its own setting, one for all such tabs.
    page_panel_visible: bool,
    page_panel_width: Option<f32>,
    /// The share of an Edit schema tab's height its lower part has, one for
    /// all; `None`: the default.
    draft_split: Option<f32>,
    /// Table details' "Frequently used" columns are folded, for all tables.
    frequent_folded: bool,
    /// Its "All columns" are folded, likewise.
    all_columns_folded: bool,
    /// The Agent page was the panel last chosen: with no connection open it
    /// is what comes back.
    agent_page: bool,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self {
            sidebar_visible: true,
            sidebar_width: None,
            inspector_visible: false,
            inspector_width: None,
            output_dock: OutputDock::Bottom,
            editor_height: None,
            output_width: None,
            docked_height: None,
            page_panel_visible: false,
            page_panel_width: None,
            draft_split: None,
            frequent_folded: false,
            all_columns_folded: false,
            agent_page: false,
        }
    }
}

struct LayoutGlobal {
    layout: PaneLayout,
    path: Option<PathBuf>,
}

impl Global for LayoutGlobal {}

/// The saved layout: what of it can be read, else the default.
fn load(path: &std::path::Path) -> PaneLayout {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            jnana_db::files::note_read(path, e.kind() == std::io::ErrorKind::NotFound);
            return PaneLayout::default();
        }
    };
    let whole = std::str::from_utf8(&bytes).ok().and_then(PaneLayout::from_json);
    jnana_db::files::note_read(path, whole.is_some());
    whole.or_else(|| jnana_db::files::salvage(&bytes).map(|(layout, _)| layout)).unwrap_or_default()
}

pub(crate) fn init(cx: &mut App) {
    let path = AppPrefs::global(cx).store().map(|s| s.dir().join(LAYOUT_FILE));
    let layout = path.as_deref().map(load).unwrap_or_default();
    cx.set_global(LayoutGlobal { layout, path });
}

/// For the crate's own headless tests: the default layout, kept nowhere,
/// so a test never sees the developer's remembered sizes (a docked panel
/// they dragged to 314 px) and never writes theirs.
#[cfg(test)]
pub(crate) fn init_isolated(cx: &mut App) {
    cx.set_global(LayoutGlobal { layout: PaneLayout::default(), path: None });
}

fn size(value: Option<f32>) -> Option<Pixels> {
    value.filter(|v| v.is_finite() && *v > 0.).map(px)
}

/// A size worth keeping: drawn, and not a collapsed panel.
fn keep(size: Pixels) -> Option<f32> {
    let v = f32::from(size);
    (v.is_finite() && v >= 1.).then_some(v.round())
}

impl PaneLayout {
    /// The layout of the window, as last left.
    pub fn global(cx: &App) -> &Self {
        &cx.global::<LayoutGlobal>().layout
    }

    /// Changes the layout and saves it when something changed. Does not
    /// redraw: the caller that changed the layout notifies its own view.
    pub fn update(cx: &mut App, edit: impl FnOnce(&mut PaneLayout)) {
        let global = cx.global_mut::<LayoutGlobal>();
        let before = global.layout.clone();
        edit(&mut global.layout);
        if global.layout == before {
            return;
        }
        if let Some(path) = &global.path
            && let Err(e) = jnana_db::files::save_keeping_fields::<PaneLayout>(path, || {
                Ok(write_atomically(path, &global.layout.to_json())?)
            })
        {
            log::warn!("couldn't save the pane layout to {}: {e:#}", path.display());
        }
    }

    fn from_json(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn is_sidebar_visible(&self) -> bool {
        self.sidebar_visible
    }

    pub fn set_sidebar_visible(&mut self, visible: bool) {
        self.sidebar_visible = visible;
    }

    pub fn sidebar_width(&self) -> Option<Pixels> {
        size(self.sidebar_width)
    }

    /// Whether the left panel is narrow (phase 21, decision 16; its minimum
    /// is 188px): its lines shorten their words.
    pub fn is_sidebar_narrow(&self) -> bool {
        self.sidebar_width().is_some_and(|w| w < gpui_kit::px(220.))
    }

    pub fn set_sidebar_width(&mut self, width: Pixels) {
        if let Some(w) = keep(width) {
            self.sidebar_width = Some(w);
        }
    }

    pub fn is_inspector_visible(&self) -> bool {
        self.inspector_visible
    }

    pub fn set_inspector_visible(&mut self, visible: bool) {
        self.inspector_visible = visible;
    }

    pub fn inspector_width(&self) -> Option<Pixels> {
        size(self.inspector_width)
    }

    pub fn set_inspector_width(&mut self, width: Pixels) {
        if let Some(w) = keep(width) {
            self.inspector_width = Some(w);
        }
    }

    pub fn is_frequent_folded(&self) -> bool {
        self.frequent_folded
    }

    pub fn set_frequent_folded(&mut self, folded: bool) {
        self.frequent_folded = folded;
    }

    pub fn is_all_columns_folded(&self) -> bool {
        self.all_columns_folded
    }

    pub fn set_all_columns_folded(&mut self, folded: bool) {
        self.all_columns_folded = folded;
    }

    pub fn is_agent_page(&self) -> bool {
        self.agent_page
    }

    pub fn set_agent_page(&mut self, chosen: bool) {
        self.agent_page = chosen;
    }

    pub fn is_page_panel_visible(&self) -> bool {
        self.page_panel_visible
    }

    pub fn set_page_panel_visible(&mut self, visible: bool) {
        self.page_panel_visible = visible;
    }

    pub fn page_panel_width(&self) -> Option<Pixels> {
        size(self.page_panel_width)
    }

    pub fn set_page_panel_width(&mut self, width: Pixels) {
        if let Some(w) = keep(width) {
            self.page_panel_width = Some(w);
        }
    }

    pub fn draft_split(&self) -> Option<f32> {
        self.draft_split
    }

    pub fn set_draft_split(&mut self, share: Option<f32>) {
        self.draft_split = share;
    }

    pub fn output_dock(&self) -> OutputDock {
        self.output_dock
    }

    pub fn set_output_dock(&mut self, dock: OutputDock) {
        self.output_dock = dock;
    }

    /// The editor's height over an output panel docked at the bottom.
    pub fn editor_height(&self) -> Option<Pixels> {
        size(self.editor_height)
    }

    pub fn set_editor_height(&mut self, height: Pixels) {
        if let Some(h) = keep(height) {
            self.editor_height = Some(h);
        }
    }

    /// The width of an output panel docked at the right.
    pub fn output_width(&self) -> Option<Pixels> {
        size(self.output_width)
    }

    pub fn set_output_width(&mut self, width: Pixels) {
        if let Some(w) = keep(width) {
            self.output_width = Some(w);
        }
    }

    /// The height of a table tab's docked panel (its Activity), the same in
    /// every table tab.
    pub fn docked_height(&self) -> Option<Pixels> {
        size(self.docked_height)
    }

    pub fn set_docked_height(&mut self, height: Pixels) {
        if let Some(h) = keep(height) {
            self.docked_height = Some(h);
        }
    }
}

/// Writes through a temporary file and a rename, so a crash never leaves a
/// half-written layout behind.
fn write_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_show_the_sidebar_and_dock_the_output_at_the_bottom() {
        let layout = PaneLayout::default();
        assert!(layout.is_sidebar_visible());
        assert!(!layout.is_inspector_visible());
        assert_eq!(layout.output_dock(), OutputDock::Bottom);
        assert_eq!(layout.sidebar_width(), None);
    }

    #[test]
    fn round_trips_and_tolerates_missing_or_unknown_fields() {
        let mut layout = PaneLayout::default();
        layout.set_sidebar_visible(false);
        layout.set_sidebar_width(px(301.4));
        layout.set_inspector_visible(true);
        layout.set_output_dock(OutputDock::Right);
        layout.set_output_width(px(520.));
        layout.set_docked_height(px(184.));
        let back = PaneLayout::from_json(&layout.to_json()).unwrap();
        assert_eq!(back, layout);
        assert_eq!(back.sidebar_width(), Some(px(301.)));
        assert_eq!(back.docked_height(), Some(px(184.)));
        assert!(layout.to_json().contains("\"right\""));

        let partial = PaneLayout::from_json(r#"{ "output_dock": "right", "future_field": 1 }"#).unwrap();
        assert_eq!(partial.output_dock(), OutputDock::Right);
        assert!(partial.is_sidebar_visible());
        assert!(PaneLayout::from_json("not json").is_none());
    }

    #[test]
    fn collapsed_sizes_are_not_kept() {
        let mut layout = PaneLayout::default();
        layout.set_inspector_width(px(280.));
        layout.set_inspector_width(px(0.));
        assert_eq!(layout.inspector_width(), Some(px(280.)));
    }

    #[test]
    fn dock_toggles_between_its_two_sides() {
        assert_eq!(OutputDock::Bottom.toggled(), OutputDock::Right);
        assert_eq!(OutputDock::Right.toggled(), OutputDock::Bottom);
    }
}
