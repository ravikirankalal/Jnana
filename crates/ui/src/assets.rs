//! [`JnanaAssets`]: the embedded icon files, served over GPUI Kit's default set.
//!
//! Not here: which concept each glyph stands for (`crate::icons`), fonts and
//! themes (`crate::theme`).

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Jnana's icons layered over GPUI Kit's default icon set: the Lucide glyphs
/// the kit catalogues but does not embed by default, and Jnana's own two.
/// [`crate::AppIcon`] is the only place that names these paths.
pub struct JnanaAssets;

// Embedded straight from the kit's Lucide catalogue, so they are the same
// drawings as every icon the components already show.
gpui_kit::assets::icon_assets!(
    Lucide,
    [Table, View, KeyRound, FilePlay, ListTree, RotateCcwClock, Download, ListFilter, Pin, CircleStop, RefreshCw, Maximize2, Minimize2, FileCode,
     Columns2, Activity, ListIndentIncrease, TextWrap, TextSearch, ArrowDownWideNarrow, Braces, CornerDownLeft,
     Database, FileText, RotateCw, LoaderCircle, Pencil, Pill, Code, SquareTerminal, Layers, Lock, SquareArrowOutUpRight, Command, Clock, ListEnd, GitCommitHorizontal, Bot, FolderPlus, Plug, Shield,
     // The hold line's Release (canvas agent-status): not embedded by the
     // kit, so it drew an empty square (live retest 4).
     Unplug,
     // Agent activity (canvas "Jnana: shared components", 11 Dec 2026).
     Link, MessageCircleQuestionMark, GitMerge, Ban, FlaskConical, LogOut,
     // What the agent was told (phase 17 told buttons).
     MessageSquareText,
     // The bar end's tab list (phase 21): not embedded by the kit, so it
     // drew nothing ("could not find asset at path icons/list.svg").
     List,
     // Phase 22 (DS22): Aggregation's Σ, the header marks' sort and filter.
     Sigma, ArrowUpDown, Funnel,
     // The Agent panel's kind marks (board agent-kinds): each file
     // operation, the catalog look-up.
     FilePlus, FilePen, Save, FileX, FileOutput, FolderInput, DatabaseSearch,
     // The agent's glyph candidates (board identity-colors, phase 25): not
     // embedded by the kit, so they drew nothing. Drop the ones not chosen.
     Sparkles, BrainCircuit, Orbit, WandSparkles, Atom, CircuitBoard, Workflow,
     // Crash and bug reports (board crash-reports, phase 27).
     Bug, Laptop, FingerprintPattern, Send,
     // Editing a schema (board edit-schema, phase 35): the bin, a foreign
     // key, the kinds of keys and what a column holds.
     Trash, KeySquare, ListOrdered, EqualNot, ListChecks, Type, Hash, ToggleLeft, Calendar, Binary, Shapes]
);

/// Drawn for Jnana on Lucide's 24-unit grid (2-unit round stroke, no fill,
/// `currentColor`). Named `jnana-*` so they can never shadow a catalogue icon.
const OWN: &[(&str, &[u8])] = &[
    // The brand mark as `BrandMark` draws it at rest, in two layers so each
    // takes its own colour: the paths of `brand/logo/jnana-mark.svg`.
    ("brand/mark-ink.svg", include_bytes!("../assets/brand/mark-ink.svg")),
    ("brand/mark-lit.svg", include_bytes!("../assets/brand/mark-lit.svg")),
    // Every line as wide as a row gap, and the same with three equal faces
    // (the app's rail).
    ("brand/mark-even-ink.svg", include_bytes!("../assets/brand/mark-even-ink.svg")),
    ("brand/mark-even-lit.svg", include_bytes!("../assets/brand/mark-even-lit.svg")),
    ("brand/mark-wide-ink.svg", include_bytes!("../assets/brand/mark-wide-ink.svg")),
    ("brand/mark-wide-lit.svg", include_bytes!("../assets/brand/mark-wide-lit.svg")),
    ("icons/jnana-mark.svg", include_bytes!("../assets/icons/jnana-mark.svg")),
    ("icons/jnana-materialized-view.svg", include_bytes!("../assets/icons/jnana-materialized-view.svg")),
    // A filled stop square, as the Run file button draws it while a file runs.
    ("icons/jnana-stop.svg", include_bytes!("../assets/icons/jnana-stop.svg")),
    ("icons/jnana-power.svg", include_bytes!("../assets/icons/jnana-power.svg")),
    ("icons/jnana-code-run.svg", include_bytes!("../assets/icons/jnana-code-run.svg")),
    // Database marks (phase 11f): sources and licences in engines/NOTICE.md.
    ("icons/engines/postgresql.svg", include_bytes!("../assets/icons/engines/postgresql.svg")),
    ("icons/engines/mysql.svg", include_bytes!("../assets/icons/engines/mysql.svg")),
    ("icons/engines/mariadb.svg", include_bytes!("../assets/icons/engines/mariadb.svg")),
    ("icons/engines/oracle.svg", include_bytes!("../assets/icons/engines/oracle.svg")),
];

impl AssetSource for JnanaAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = OWN.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = Lucide.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(Lucide.list(path)?);
        all.extend(OWN.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(*p)));
        all.sort();
        all.dedup();
        Ok(all)
    }
}
