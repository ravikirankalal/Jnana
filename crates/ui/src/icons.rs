//! Jnana's icon vocabulary: one glyph per concept, on every surface.
//!
//! Call sites name the concept (`AppIcon::Table`, `AppIcon::Error`), never the
//! glyph, so a table looks the same in the tree and the palette and an error
//! looks the same in Messages, History and the status bar. The family is
//! Lucide, GPUI Kit's own icon set; the two glyphs it lacks are drawn on its
//! grid in `assets/icons/` (see [`crate::JnanaAssets`]). `docs/DESIGN.md` has
//! the table of concepts.
//!
//! Sort affordances and the kit's own disclosure chrome stay as `IconName`
//! at their call sites; a disclosure Jnana draws itself uses
//! [`AppIcon::Expanded`] and [`AppIcon::Collapsed`].

use gpui_kit::SharedString;
use gpui_kit::assets::{IconName as Lucide, IconNamed};
use jnana_db::ObjectKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppIcon {
    /// The Jnana mark.
    Brand,
    /// The Connections page on the rail (phase 11f).
    Connections,
    /// Release an agent's connection (the Agent page's hold line, the
    /// strip's ⋯ menu): Unplug, the opposite of Connections' Plug.
    Release,
    /// New group, on the Connections page's toolbar.
    NewGroup,
    /// Database marks (phase 11f): which database a connection is.
    EnginePostgres,
    EngineMySql,
    EngineMariaDb,
    EngineOracle,

    // Schema objects.
    Schema,
    /// An expanded schema.
    SchemaOpen,
    Table,
    View,
    MaterializedView,
    PrimaryKey,

    /// A query tab: the SQL it holds.
    Query,

    // Commands.
    /// Run the statement at the cursor.
    Run,
    /// Run the whole editor.
    RunScript,
    /// Cancel a run; also marks a fetch the row limit stopped.
    Stop,
    /// Explain a statement; the plan it produces.
    Explain,
    History,
    Export,
    /// Find across tables and commands.
    Search,
    /// Narrow the list in place.
    Filter,
    /// The bar end's tab list (phase 21, board KD): every tab of the
    /// connection, and Recently closed.
    TabList,
    /// Pin a result column at the grid's left edge; marks a pinned column.
    Pin,
    /// Copy to the clipboard.
    Copy,
    /// Insert into the editor at the cursor (inspector column rows).
    Insert,
    /// Something was just copied (the confirmation beside a copy command).
    Copied,
    /// Results as plain text (the Raw view).
    RawText,
    /// Add a table to the sidebar's Favorites (an outline star).
    Favorite,
    /// Marks a favorite table; removes it when clicked (a filled star).
    Favorited,
    /// New tab, new connection.
    Add,
    Close,
    /// Open a fresh session for a connection that failed, dropped or was closed.
    Reconnect,
    Preferences,
    Sidebar,
    /// The inspector pane at the window's right edge (table details).
    Inspector,
    /// The output panel under (or beside) the editor.
    OutputPanel,
    /// The output panel docked beside the editor.
    DockRight,
    /// The Activity log.
    Activity,
    /// Give a pane the whole area; and its way back.
    Maximize,
    Restore,
    /// Back and forward through the query tabs visited.
    Back,
    Forward,
    /// Reformat the SQL in the editor.
    Format,
    /// Wrap long lines in the editor.
    WordWrap,
    /// Find in the editor's SQL.
    Find,
    /// More commands for a region, in a menu.
    More,
    /// How a list is grouped and sorted (the sidebar's Group and sort menu).
    GroupSort,

    // Status. Always next to text: colour and glyph never carry it alone.
    Success,
    Warning,
    Error,
    Info,
    /// The sidebar's Database view (rail).
    Database,
    /// The sidebar's Scripts view (rail), and a script file.
    Scripts,
    /// Refresh a sidebar view, a schema or a folder.
    Refresh,
    /// The arc that spins while a view refreshes.
    Refreshing,
    /// A filled square: cancel the file run (the Run file button while it runs).
    StopFile,
    /// A connection that is not connected and waits for a click (the
    /// Restore card's power mark).
    Power,
    /// Phase 20 (ST24): a code run, the braces-and-play glyph drawn on
    /// Lucide's grid; only on the Agent panel's run heads, in code cyan.
    CodeRun,
    /// A connection's scratch file and its tab.
    Scratch,
    /// Switch to the light theme.
    Sun,
    /// Switch to the dark theme.
    Moon,
    /// A terminal tab (Lucide square-terminal).
    Terminal,
    /// A terminal tab an agent works in (Lucide bot).
    Agent,
    /// An agent's access level (Lucide shield).
    Access,
    /// Something the user can watch (Lucide eye).
    Watch,
    /// How long something lasts (Lucide clock).
    Lasts,
    /// One surface's own settings (the terminal's settings sheet); the
    /// app's are [`AppIcon::Preferences`].
    Settings,
    /// Put settings back to their defaults.
    Reset,
    /// Something kept read-only.
    Lock,
    /// Open in a tab of its own (a run's SQL in a new query tab).
    OpenInTab,
    /// The command palette (⌘K), e.g. as where a query was run from.
    Palette,
    /// A disclosure that is open (a row showing its details).
    Expanded,
    /// A disclosure that is closed; the same chevron as [`AppIcon::Forward`].
    Collapsed,
    /// A chevron pointing up: the previous match in find, and a folded panel
    /// that opens upward ("Show panel"). The opposite of [`AppIcon::Expanded`].
    Up,
    /// Results not kept (Keep results off).
    ResultsOff,
    /// A statement that writes (DML or DDL).
    Write,

    // Agent activity (canvas "Jnana: shared components", 11 Dec 2026).
    /// The user, on a Stamp ("You allowed it at 16:41:18"): Lucide user.
    You,
    /// The exact answer an agent got (the `{ }` button): Lucide braces,
    /// the same glyph as [`AppIcon::RawText`] (both are "the text as it is").
    Answer,
    /// What an agent holds (the hold line): Lucide link.
    Hold,
    /// A kind that is always allowed (the Always allowed chip and its
    /// menu): Lucide check, the same glyph as [`AppIcon::Copied`].
    Allowed,
    /// A grid's deleted rows, beside their count, as [`AppIcon::Add`] stands
    /// by the inserted ones: Lucide minus.
    Delete,
    /// An agent's question to the user: Lucide message-circle-question.
    Ask,
    /// What the agent was told (the told buttons, phase 17): Lucide
    /// message-square-text.
    Told,
    /// A connection merged into another: Lucide git-merge.
    Merged,
    /// Refused or not run: Lucide ban.
    Refused,
    /// An agent left (its session ended): Lucide log-out.
    Left,
    /// A transaction rolled back: Lucide undo.
    RolledBack,
    /// Phase 22 (DS22): compute a value (Aggregation's Σ): Lucide sigma.
    Compute,
    /// A column header's sort mark, not sorted: Lucide arrow-up-down.
    SortIdle,
    /// Sorted ascending: Lucide arrow-up.
    SortUp,
    /// Sorted descending: Lucide arrow-down.
    SortDown,
    /// A column header's filter mark: Lucide funnel (the query bar's own
    /// Filter stays list-filter).
    ColumnFilter,
    /// Follow a foreign key to the rows it points to (board
    /// "foreign-keys"): Lucide arrow-right.
    Follow,
    /// A table's schema tab: its columns and related tables (board
    /// "schema-map"): Lucide layers.
    SchemaMap,

    // The Agent panel's kind marks (board agent-kinds): what an entry is
    // about, by its own glyph. The rest of the kinds reuse the glyphs above.
    /// A new file: Lucide file-plus.
    FileCreate,
    /// An edit to a file's text: Lucide file-pen.
    FileEdit,
    /// A file saved to disk: Lucide save.
    FileSave,
    /// A file moved or renamed: Lucide folder-input.
    FileMove,
    /// A file deleted: Lucide file-x.
    FileDelete,
    /// A file given back to the user: Lucide file-output.
    FileRelease,
    /// A transaction committed: Lucide git-commit-horizontal.
    Commit,
    /// A look at the catalog (objects, columns): Lucide database-search.
    Catalog,

    // Crash and bug reports (board "crash-reports", phase 27).
    /// A crash or bug report: Lucide bug.
    Bug,
    /// The Mac a report comes from: Lucide laptop.
    Computer,
    /// A random id: Lucide fingerprint.
    Identity,
    /// Something sent: Lucide send.
    Send,

    // Editing a schema (board "edit-schema", phase 35).
    /// Drop a column, a key or an index: Lucide trash. ([`AppIcon::Delete`]
    /// is the minus beside a count of deleted rows, no command.)
    Drop,
    /// A foreign key: Lucide key-square, a key like [`AppIcon::PrimaryKey`]
    /// with another head, so the two tell apart without their colours.
    ForeignKey,
    /// An index: Lucide list-ordered.
    Index,
    /// A rule that values differ: Lucide equal-not.
    Unique,
    /// Rules a row is checked against: Lucide list-checks.
    Checks,
    /// What a column holds: text (Lucide type), numbers (hash), true or false
    /// (toggle-left), dates and times (calendar), what programs read (binary)
    /// and any other type (shapes).
    HoldsText,
    HoldsNumbers,
    HoldsTruth,
    HoldsTimes,
    HoldsStructure,
    HoldsOther,
}

impl AppIcon {
    pub const ALL: [AppIcon; 119] = [
        Self::Brand,
        Self::Connections,
        Self::Release,
        Self::NewGroup,
        Self::EnginePostgres,
        Self::EngineMySql,
        Self::EngineMariaDb,
        Self::EngineOracle,
        Self::Schema,
        Self::SchemaOpen,
        Self::Table,
        Self::View,
        Self::MaterializedView,
        Self::PrimaryKey,
        Self::Query,
        Self::Run,
        Self::RunScript,
        Self::Stop,
        Self::Explain,
        Self::History,
        Self::Export,
        Self::Search,
        Self::Filter,
        Self::TabList,
        Self::Pin,
        Self::Copy,
        Self::Insert,
        Self::Copied,
        Self::RawText,
        Self::Favorite,
        Self::Favorited,
        Self::Add,
        Self::Close,
        Self::Reconnect,
        Self::Preferences,
        Self::Sidebar,
        Self::Inspector,
        Self::OutputPanel,
        Self::DockRight,
        Self::Activity,
        Self::Maximize,
        Self::Restore,
        Self::Back,
        Self::Forward,
        Self::Format,
        Self::WordWrap,
        Self::Find,
        Self::More,
        Self::GroupSort,
        Self::Success,
        Self::Warning,
        Self::Error,
        Self::Info,
        Self::Database,
        Self::Scripts,
        Self::Refresh,
        Self::Refreshing,
        Self::StopFile,
        Self::Power,
        Self::CodeRun,
        Self::Scratch,
        Self::Sun,
        Self::Moon,
        Self::Terminal,
        Self::Agent,
        Self::Access,
        Self::Watch,
        Self::Lasts,
        Self::Settings,
        Self::Reset,
        Self::Lock,
        Self::OpenInTab,
        Self::Palette,
        Self::Expanded,
        Self::Collapsed,
        Self::Up,
        Self::ResultsOff,
        Self::Write,
        Self::You,
        Self::Answer,
        Self::Hold,
        Self::Allowed,
        Self::Ask,
        Self::Told,
        Self::Merged,
        Self::Refused,
        Self::Left,
        Self::RolledBack,
        Self::Compute,
        Self::SortIdle,
        Self::SortUp,
        Self::SortDown,
        Self::ColumnFilter,
        Self::Follow,
        Self::SchemaMap,
        Self::FileCreate,
        Self::FileEdit,
        Self::FileSave,
        Self::FileMove,
        Self::FileDelete,
        Self::FileRelease,
        Self::Commit,
        Self::Catalog,
        Self::Bug,
        Self::Computer,
        Self::Identity,
        Self::Send,
        Self::Delete,
        Self::Drop,
        Self::ForeignKey,
        Self::Index,
        Self::Unique,
        Self::Checks,
        Self::HoldsText,
        Self::HoldsNumbers,
        Self::HoldsTruth,
        Self::HoldsTimes,
        Self::HoldsStructure,
        Self::HoldsOther,
    ];

    /// The icon of a table, view or materialized view.
    pub fn for_object(kind: ObjectKind) -> Self {
        match kind {
            ObjectKind::Table => Self::Table,
            ObjectKind::View => Self::View,
            ObjectKind::MaterializedView => Self::MaterializedView,
        }
    }
}

impl AppIcon {
    /// The database mark of `mark` (phase 11f).
    pub fn engine(mark: jnana_db::EngineMark) -> Self {
        match mark {
            jnana_db::EngineMark::Postgres => Self::EnginePostgres,
            jnana_db::EngineMark::MySql => Self::EngineMySql,
            jnana_db::EngineMark::MariaDb => Self::EngineMariaDb,
            jnana_db::EngineMark::Oracle => Self::EngineOracle,
        }
    }
}

/// A connection's database mark as an icon, uncoloured (it draws in the
/// text colour). Product UI draws [`engine_icon`], in the brand colour.
pub fn engine_mark(mark: jnana_db::EngineMark) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::new(AppIcon::engine(mark))
}

/// A connection's database mark in its brand colour for the theme, the same
/// in every state (open, selected, closed): wherever a connection is named
/// by its database (tabs, sidebar header, status bar, ⌘K, Connections, Start
/// view, New connection). Its accessible label names the database.
pub fn engine_icon(mark: jnana_db::EngineMark, cx: &gpui_kit::App) -> gpui_kit::component::Icon {
    use gpui_kit::{Styled as _, component::ActiveTheme as _};
    engine_mark(mark).text_color(engine_color(mark, cx.theme().is_dark()))
}

/// The brand colour of a database mark (engine-icons canvas, option A).
///
/// A documented exception to "tokens only": the marks were drawn in the text
/// colour (phase 11f), and a row of tabs then looked alike; in its brand
/// colour the mark tells PostgreSQL from Oracle at a glance. The colours are
/// the brands' own, tuned per theme to stay 3:1 or better on chrome, the
/// background and a selected row. Defined here only, never at a call site.
/// The environment word (Production…) stays the signal for environment.
pub fn engine_color(mark: jnana_db::EngineMark, is_dark: bool) -> gpui_kit::Hsla {
    use jnana_db::EngineMark::*;
    let hex = match (mark, is_dark) {
        (Postgres, false) => 0x336791,
        (MySql, false) => 0x00758F,
        (MariaDb, false) => 0xA9634A,
        (Oracle, false) => 0xC74634,
        (Postgres, true) => 0x7FA6D6,
        (MySql, true) => 0x4DB3CC,
        (MariaDb, true) => 0xD58C6E,
        (Oracle, true) => 0xE06452,
    };
    gpui_kit::rgb(hex).into()
}

/// The database's name for a mark: "PostgreSQL", "MariaDB", …
pub fn engine_mark_label(mark: jnana_db::EngineMark) -> &'static str {
    match mark {
        jnana_db::EngineMark::Postgres => "PostgreSQL",
        jnana_db::EngineMark::MySql => "MySQL",
        jnana_db::EngineMark::MariaDb => "MariaDB",
        jnana_db::EngineMark::Oracle => "Oracle",
    }
}

/// Optical size in the title bar, the one row where unlike drawings stand
/// side by side: how much of its 24-unit square each glyph really fills.
impl AppIcon {
    /// How far the drawing reaches, stroke included, along its longer side,
    /// in units of the glyph's 24. Known for the icons the title bar draws:
    /// the boxed ones (path 3 to 21) reach 20, the others (path 2 to 22) 22.
    pub fn ink(self) -> f32 {
        match self {
            Self::Table | Self::View | Self::MaterializedView | Self::Terminal | Self::Sidebar | Self::Inspector | Self::TabList => 20.,
            _ => 22.,
        }
    }

    /// A small sign by nature (✕, +, …, chevrons): it keeps its own shape
    /// rather than growing to a picture's extent.
    pub fn is_sign(self) -> bool {
        matches!(self, Self::Add | Self::Close | Self::More | Self::Back | Self::Forward | Self::Expanded | Self::Up | Self::Collapsed)
    }
}

impl IconNamed for AppIcon {
    fn path(self) -> SharedString {
        let lucide = match self {
            Self::Brand => return "icons/jnana-mark.svg".into(),
            Self::EnginePostgres => return "icons/engines/postgresql.svg".into(),
            Self::EngineMySql => return "icons/engines/mysql.svg".into(),
            Self::EngineMariaDb => return "icons/engines/mariadb.svg".into(),
            Self::EngineOracle => return "icons/engines/oracle.svg".into(),
            // A view's eye in a table's closed frame: a query whose rows are stored.
            Self::MaterializedView => return "icons/jnana-materialized-view.svg".into(),
            Self::Schema => Lucide::Folder,
            Self::SchemaOpen => Lucide::FolderOpen,
            Self::Table => Lucide::Table,
            Self::View => Lucide::View,
            Self::PrimaryKey => Lucide::KeyRound,
            Self::Query => Lucide::FileCode,
            Self::Run => Lucide::Play,
            Self::RunScript => Lucide::FilePlay,
            Self::Stop => Lucide::CircleStop,
            Self::Explain => Lucide::ListTree,
            Self::History => Lucide::RotateCcwClock,
            Self::Export => Lucide::Download,
            Self::Search => Lucide::Search,
            Self::Filter => Lucide::ListFilter,
            Self::TabList => Lucide::List,
            Self::Pin => Lucide::Pin,
            Self::Copy => Lucide::Copy,
            Self::Insert => Lucide::CornerDownLeft,
            Self::Copied => Lucide::Check,
            Self::RawText => Lucide::Braces,
            Self::Favorite => Lucide::Star,
            Self::Favorited => Lucide::StarFill,
            Self::Add => Lucide::Plus,
            Self::Close => Lucide::Close,
            Self::Reconnect => Lucide::RefreshCw,
            Self::Preferences => Lucide::Settings,
            Self::Sidebar => Lucide::PanelLeft,
            Self::Inspector => Lucide::PanelRight,
            Self::OutputPanel => Lucide::PanelBottom,
            Self::DockRight => Lucide::Columns2,
            Self::Activity => Lucide::Activity,
            Self::Maximize => Lucide::Maximize2,
            Self::Restore => Lucide::Minimize2,
            Self::Back => Lucide::ChevronLeft,
            Self::Forward => Lucide::ChevronRight,
            Self::Format => Lucide::ListIndentIncrease,
            Self::WordWrap => Lucide::TextWrap,
            Self::Find => Lucide::TextSearch,
            Self::More => Lucide::Ellipsis,
            Self::GroupSort => Lucide::ArrowDownWideNarrow,
            Self::Success => Lucide::CircleCheck,
            Self::Warning => Lucide::TriangleAlert,
            Self::Error => Lucide::CircleX,
            Self::Info => Lucide::Info,
            Self::Database => Lucide::Database,
            Self::Connections => Lucide::Plug,
            Self::Release => Lucide::Unplug,
            Self::NewGroup => Lucide::FolderPlus,
            Self::Scripts => Lucide::FileText,
            Self::Refresh => Lucide::RotateCw,
            Self::Refreshing => Lucide::LoaderCircle,
            Self::StopFile => return "icons/jnana-stop.svg".into(),
            Self::Power => return "icons/jnana-power.svg".into(),
            Self::CodeRun => return "icons/jnana-code-run.svg".into(),
            Self::Scratch => Lucide::NotebookPen,
            Self::Sun => Lucide::Sun,
            Self::Moon => Lucide::Moon,
            Self::Terminal => Lucide::SquareTerminal,
            Self::Agent => Lucide::Sparkles,
            Self::Access => Lucide::Shield,
            Self::Watch => Lucide::Eye,
            Self::Lasts => Lucide::Clock,
            Self::Settings => Lucide::Settings2,
            Self::Reset => Lucide::Undo2,
            Self::Lock => Lucide::Lock,
            Self::OpenInTab => Lucide::SquareArrowOutUpRight,
            Self::Palette => Lucide::Command,
            Self::Expanded => Lucide::ChevronDown,
            Self::Collapsed => Lucide::ChevronRight,
            Self::Up => Lucide::ChevronUp,
            Self::ResultsOff => Lucide::EyeOff,
            Self::Write => Lucide::Pencil,
            Self::You => Lucide::User,
            Self::Answer => Lucide::Braces,
            Self::Hold => Lucide::Link,
            Self::Allowed => Lucide::Check,
            Self::Ask => Lucide::MessageCircleQuestionMark,
            Self::Told => Lucide::MessageSquareText,
            Self::Merged => Lucide::GitMerge,
            Self::Refused => Lucide::Ban,
            Self::Left => Lucide::LogOut,
            Self::RolledBack => Lucide::Undo,
            Self::Compute => Lucide::Sigma,
            Self::SortIdle => Lucide::ArrowUpDown,
            Self::SortUp => Lucide::ArrowUp,
            Self::SortDown => Lucide::ArrowDown,
            Self::ColumnFilter => Lucide::Funnel,
            Self::Follow => Lucide::ArrowRight,
            Self::SchemaMap => Lucide::Layers,
            Self::FileCreate => Lucide::FilePlus,
            Self::FileEdit => Lucide::FilePen,
            Self::FileSave => Lucide::Save,
            Self::FileMove => Lucide::FolderInput,
            Self::FileDelete => Lucide::FileX,
            Self::FileRelease => Lucide::FileOutput,
            Self::Commit => Lucide::GitCommitHorizontal,
            Self::Catalog => Lucide::DatabaseSearch,
            Self::Bug => Lucide::Bug,
            Self::Computer => Lucide::Laptop,
            Self::Identity => Lucide::FingerprintPattern,
            Self::Send => Lucide::Send,
            Self::Delete => Lucide::Minus,
            Self::Drop => Lucide::Trash,
            Self::ForeignKey => Lucide::KeySquare,
            Self::Index => Lucide::ListOrdered,
            Self::Unique => Lucide::EqualNot,
            Self::Checks => Lucide::ListChecks,
            Self::HoldsText => Lucide::Type,
            Self::HoldsNumbers => Lucide::Hash,
            Self::HoldsTruth => Lucide::ToggleLeft,
            Self::HoldsTimes => Lucide::Calendar,
            Self::HoldsStructure => Lucide::Binary,
            Self::HoldsOther => Lucide::Shapes,
        };
        lucide.path()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui_kit::AssetSource as _;

    use super::*;
    use crate::JnanaAssets;

    #[test]
    fn every_icon_is_bundled_and_follows_the_text_colour() {
        for icon in AppIcon::ALL {
            let path = icon.path();
            let bytes = JnanaAssets.load(&path).ok().flatten().unwrap_or_else(|| panic!("{icon:?}: {path} is not bundled"));
            let svg = std::str::from_utf8(&bytes).expect("an SVG is text");
            assert!(svg.contains("currentColor"), "{icon:?}: {path} must draw in currentColor");
            assert!(svg.contains(r#"viewBox="0 0 24 24""#), "{icon:?}: {path} is off the 24-unit grid");
        }
    }

    #[test]
    fn no_glyph_means_two_things() {
        // By design: a closed disclosure and Forward are the same chevron;
        // the exact answer and Raw are the text as it is; Allowed and
        // Copied are the same check.
        let shared = [AppIcon::Collapsed, AppIcon::Answer, AppIcon::Allowed];
        let paths: HashSet<SharedString> =
            AppIcon::ALL.iter().filter(|icon| !shared.contains(icon)).map(|icon| icon.path()).collect();
        assert_eq!(paths.len(), AppIcon::ALL.len() - shared.len());
        assert_eq!(AppIcon::Collapsed.path(), AppIcon::Forward.path());
        assert_eq!(AppIcon::Answer.path(), AppIcon::RawText.path());
        assert_eq!(AppIcon::Allowed.path(), AppIcon::Copied.path());
    }

    #[test]
    fn own_glyphs_match_the_lucide_stroke() {
        for path in ["icons/jnana-mark.svg", "icons/jnana-materialized-view.svg", "icons/jnana-power.svg", "icons/jnana-code-run.svg"] {
            let bytes = JnanaAssets.load(path).unwrap().unwrap();
            let svg = std::str::from_utf8(&bytes).unwrap();
            for attribute in [r#"fill="none""#, r#"stroke-width="2""#, r#"stroke-linecap="round""#, r#"stroke-linejoin="round""#] {
                assert!(svg.contains(attribute), "{path} lacks {attribute}");
            }
        }
    }

    #[test]
    fn a_favorite_is_a_filled_star() {
        // The outline offers "add"; the filled one marks a favorite. Both are
        // the kit's own Lucide stars, embedded by its default icon set.
        for (icon, filled) in [(AppIcon::Favorite, false), (AppIcon::Favorited, true)] {
            let bytes = JnanaAssets.load(&icon.path()).unwrap().unwrap();
            let svg = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(svg.contains(r#"fill="currentColor""#), filled, "{icon:?}");
        }
    }

    #[test]
    fn object_kinds_have_their_own_icons() {
        assert_eq!(AppIcon::for_object(ObjectKind::Table), AppIcon::Table);
        assert_eq!(AppIcon::for_object(ObjectKind::View), AppIcon::View);
        assert_eq!(AppIcon::for_object(ObjectKind::MaterializedView), AppIcon::MaterializedView);
    }

    /// The approved brand colours (engine-icons canvas A), one per database
    /// and theme, each its own.
    #[test]
    fn each_database_has_its_brand_colour_per_theme() {
        use jnana_db::EngineMark::*;
        let hex = |s: u32| -> gpui_kit::Hsla { gpui_kit::rgb(s).into() };
        for (mark, light, dark) in [(Postgres, 0x336791, 0x7FA6D6), (MySql, 0x00758F, 0x4DB3CC), (MariaDb, 0xA9634A, 0xD58C6E), (Oracle, 0xC74634, 0xE06452)] {
            assert_eq!(engine_color(mark, false), hex(light), "{mark:?} light");
            assert_eq!(engine_color(mark, true), hex(dark), "{mark:?} dark");
        }
        for dark in [false, true] {
            let all: Vec<gpui_kit::Hsla> = [Postgres, MySql, MariaDb, Oracle].into_iter().map(|m| engine_color(m, dark)).collect();
            for (i, a) in all.iter().enumerate() {
                assert!(all[i + 1..].iter().all(|b| b != a), "two databases share a colour ({dark})");
            }
        }
    }
}
