//! Jnana's mocks, in Rust. A board is one screen (or one part of one) in a
//! fixed state, built only from `jnana_ui::system` components plus layout:
//! the same components, with the same names and props, that the real
//! screen is built from. No database, no app state, no async. A board is
//! the spec; the screen that implements it is the same code driven by real
//! state.
//!
//! The process (it replaced the old JS canvases, which are gone from the
//! repository; git keeps them):
//! 1. A component the feature needs that `jnana_ui::system` lacks (or one
//!    that must change) is added or changed there first, with its test.
//! 2. The feature's boards go here: one module per feature, each board a
//!    [`Board`] with its entry points, listed in [`boards`].
//! 3. The boards are rendered to PNGs (`cargo test -p jnana-mocks --test
//!    boards`, dark first) and shown for approval; in a debug build they
//!    are also in the app (palette: Show mocks).
//! 4. The screen is built from the same components.
//!
//! Boards are shaped for a later board test: each renders from a fixed
//! state with no app state, async or database, under a root id the screen
//! shares, so a future phase can drive the real screen into a board's state
//! and compare what each draws. Nothing does that comparison yet.
//!
//! [`example`] is the template every feature copies.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div, px};

pub mod activity_open;
pub mod agent_kinds;
pub mod agent_reasons;
pub mod app_update;
pub mod bands_notes_segments;
pub mod bar_buttons;
pub mod cell_editing;
pub mod chips_facts_headings;
pub mod close_connection;
pub mod commit_extend;
pub mod compact_rows;
pub mod connection_form;
pub mod crash_reports;
pub mod dialog_fields_pages;
pub mod dots_adoption;
pub mod edge_sides;
pub mod edit_edges;
pub mod edit_flow;
pub mod edit_schema;
pub mod editor_tools;
pub mod error_note;
pub mod foreign_keys;
pub mod schema_map;
pub mod identity_colors;
pub mod example;
pub mod file_letters;
pub mod light_theme;
pub mod list_rows_meta;
pub mod marks;
pub mod menu_bar;
pub mod menu_rows_scan;
pub mod panel_marks;
pub mod q23;
pub mod rail_mark;
pub mod result_activity;
pub mod result_collapse;
pub mod result_tabs;
pub mod rows_headers;
pub mod saved_rows;
pub mod running_mark;
pub mod shared_transaction;
pub mod ssh_tunnel;
pub mod start_view;
pub mod statement_unit;
pub mod status_name;
pub mod table_details;
pub mod table_query_bar;
pub mod table_result_bar;
pub mod tabs_from_panel;
pub mod connections_rows;
pub mod terminal_fonts;
pub mod terminal_line;
pub mod terminal_long_query;
pub mod tabs_overflow;
pub mod tabs_reorder;
pub mod terminal_result_grid;
pub mod terminal_zero_row;
pub mod toolbar_buttons;
pub mod toolbar_buttons_more;
pub mod update_progress;
pub mod whole_value;

/// One place a feature opens from (the user's standing rule: every mock
/// lists them all), what it opens there, and whether that place is new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryPoint {
    /// "⌘⇧A", "Palette: Show agent activity", "the strip's ⋯ menu",
    /// "an error line's Reconnect", "first run".
    pub place: &'static str,
    /// What it opens: "the Agent page on the connection in front".
    pub opens: &'static str,
    /// A place this feature adds (checked against the shortcut map and the
    /// code for clashes before approval).
    pub new: bool,
}

/// One mock: a screen in one fixed state.
#[derive(Clone, Copy)]
pub struct Board {
    /// Unique, kebab-case: the PNG is `mock-<id>-<theme>.png`.
    pub id: &'static str,
    /// The phase it belongs to ("22").
    pub phase: &'static str,
    pub title: &'static str,
    /// What the board shows and what to look at.
    pub note: &'static str,
    pub entry_points: &'static [EntryPoint],
    /// The frame, in px: the size the screen has where it lives (a sidebar
    /// panel is 370 wide).
    pub size: (f32, f32),
    /// The id of the board's outermost element, which the screen's root
    /// carries too (for the later board test).
    pub root: &'static str,
    /// The board itself. Components and layout only; every value fixed.
    pub render: fn(&mut Window, &mut App) -> AnyElement,
}

/// Every board, in review order.
pub fn boards() -> &'static [Board] {
    &[example::SESSIONS, q23::RESULTS_CLOSED, q23::ACTIVITY_OPEN, q23::RUN_FAILED, q23::AGENT_IN_FILE, q23::AGENT_RELEASED, q23::NOT_SENT, q23::STOPPED_AT_CONFIRMATION, q23::TRANSACTION_NEWS, q23::TRANSACTION_NEWS_UNCOUNTED, q23::TRANSACTION_UNKNOWN, q23::MOVE_TO, agent_kinds::LIST, agent_kinds::RUN, agent_kinds::KEY, marks::MARKS, rows_headers::ROWS_HEADERS, bands_notes_segments::BANDS_NOTES_SEGMENTS, list_rows_meta::LIST_ROWS_META, menu_rows_scan::MENU_ROWS_SCAN, toolbar_buttons::TOOLBAR_BUTTONS, toolbar_buttons_more::TOOLBAR_BUTTONS_MORE, bar_buttons::BAR_BUTTONS, error_note::ERROR_NOTE, dots_adoption::DOTS_ADOPTION,chips_facts_headings::CHIPS_FACTS_HEADINGS, dialog_fields_pages::DIALOG_FIELDS_PAGES, terminal_line::LINE, terminal_line::NARROW, terminal_fonts::FONTS, connections_rows::ROWS, terminal_result_grid::GRID, terminal_zero_row::ZERO_ROW,identity_colors::IDENTITY_COLORS, tabs_overflow::TABS_OVERFLOW, tabs_reorder::TABS_REORDER, app_update::APP_UPDATE, crash_reports::CRASH_REPORTS, rail_mark::RAIL_MARK, light_theme::LIGHT_THEME,running_mark::RUNNING_MARK,update_progress::UPDATE_PROGRESS,result_activity::RESULT_ACTIVITY, result_tabs::RESULT_TABS, result_collapse::RESULT_COLLAPSE, menu_bar::MENU_BAR, compact_rows::COMPACT_ROWS, commit_extend::COMMIT_EXTEND, table_query_bar::TABLE_QUERY_BAR, statement_unit::STATEMENT_UNIT, saved_rows::SAVED_ROWS, edit_flow::EDIT_FLOW, edit_edges::EDIT_EDGES, cell_editing::CELL_EDITING, agent_reasons::AGENT_REASONS, activity_open::ACTIVITY_OPEN_RESULTS, close_connection::CLOSE_CONNECTION, connection_form::CONNECTION_FORM, start_view::START_VIEW, foreign_keys::FOREIGN_KEYS, schema_map::SCHEMA_MAP, edit_schema::EDIT_SCHEMA, table_result_bar::TABLE_RESULT_BAR, panel_marks::PANEL_MARKS, table_details::TABLE_DETAILS, start_view::UNREAD_CONNECTIONS, ssh_tunnel::new_server::SSH_NEW_SERVER, ssh_tunnel::server_asks::SSH_SERVER_ASKS, ssh_tunnel::program::SSH_PROGRAM, ssh_tunnel::page::SSH_TEST_TUNNEL, edge_sides::EDGE_SIDES, tabs_from_panel::TABS_FROM_PANEL, whole_value::WHOLE_VALUE, editor_tools::EDITOR_TOOLS, table_details::places::PANEL_PLACES, status_name::STATUS_NAME, terminal_long_query::LONG_QUERY, file_letters::FILE_LETTERS, shared_transaction::SHARED_TRANSACTION]
}

/// The board by its id.
pub fn board(id: &str) -> Option<&'static Board> {
    boards().iter().find(|b| b.id == id)
}

/// The board in its frame: its size, on the theme's background, as the
/// PNGs and the app's Mocks view draw it.
pub fn frame(board: &Board, window: &mut Window, cx: &mut App) -> AnyElement {
    let background = cx.theme().background;
    div()
        .id("mock-frame")
        .flex_none()
        .w(px(board.size.0))
        .h(px(board.size.1))
        .overflow_hidden()
        .bg(background)
        .child((board.render)(window, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_board_is_listed_once_and_says_where_it_opens_from() {
        let mut ids: Vec<&str> = boards().iter().map(|b| b.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), boards().len(), "board ids are unique");
        for b in boards() {
            assert!(!b.entry_points.is_empty(), "{}: every mock lists its entry points", b.id);
            assert!(!b.title.is_empty() && !b.note.is_empty() && !b.phase.is_empty(), "{}: titled", b.id);
            assert!(b.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{}: kebab-case", b.id);
        }
    }

    /// With accessibility on, gpui panics on two elements of one id under one
    /// parent. A headless window can't turn it on (the test platform takes no
    /// activation callback), so this looks for the same clash in what the
    /// frame painted: every `Label` records its text under its path of ids, so
    /// two texts on one path are two nodes of one id. It sees labels only, the
    /// kind that has clashed (one helper line drawing many); two buttons or
    /// marks given one id by hand are still found only by running with
    /// accessibility on. Returns how many texts it saw (none on the boards of
    /// the terminal's own line, which paints its text itself).
    fn ids_are_unique(board: &Board, window: &Window, faults: &mut Vec<String>) -> usize {
        let texts = gpui_kit::base::test_support::texts(window);
        let mut seen = std::collections::HashMap::new();
        for text in &texts {
            if let Some(first) = seen.insert(text.path().to_vec(), text.text().to_string()) {
                faults.push(format!("{}: one id for two labels, {first:?} and {:?}, at {:?}", board.id, text.text(), text.path()));
            }
        }
        texts.len()
    }

    /// The frame clips what is past `Board::size`: the board as a whole fits
    /// it. Text alone is not asked: a list that scrolls holds some below.
    fn fits_its_size(board: &Board, window: &Window, faults: &mut Vec<String>) {
        use gpui_kit::test::TestWindowExt as _;
        let (w, h) = board.size;
        for root in window.find_all(board.root) {
            let at = root.bounds();
            if at.bottom() > px(h + 0.5) || at.right() > px(w + 0.5) {
                faults.push(format!("{}: the content ends at {:?} x {:?}, the board at {w} x {h}", board.id, at.right(), at.bottom()));
            }
        }
    }

    /// A test app that never reads the user's settings.
    pub(crate) fn setup(cx: &mut gpui_kit::TestAppContext) {
        static SETTINGS: std::sync::Once = std::sync::Once::new();
        SETTINGS.call_once(|| {
            let dir = std::env::temp_dir().join(format!("jnana-mocks-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("create the settings folder");
            // SAFETY: set once, before any app of this process reads them.
            unsafe {
                std::env::set_var("JNANA_CONFIG_DIR", &dir);
                std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            }
        });
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            cx.set_reduce_motion(true);
        });
    }

    /// A window of the board's size showing it, drawn a few times: some
    /// components place things from the previous frame's layout.
    pub(crate) fn open(board: &'static Board, cx: &mut gpui_kit::TestAppContext) -> gpui_kit::AnyWindowHandle {
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, Context, Render, WindowBounds, WindowOptions, size};

        struct Host(&'static Board);
        impl Render for Host {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(frame(self.0, window, cx))
            }
        }

        let (w, h) = board.size;
        let (window, _host) = cx
            .update(|cx| {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host(board)))
            })
            .unwrap_or_else(|e| panic!("{}: open the window: {e:#}", board.id));
        let window: gpui_kit::AnyWindowHandle = window.into();
        for _ in 0..3 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap_or_else(|e| panic!("{}: draw: {e:#}", board.id));
            cx.run_until_parked();
        }
        window
    }

    /// Every board draws without a panic, dark and light, in a headless
    /// test window: no GPU, no PNG (the PNGs are rendered only when asked
    /// for, by `tests/boards.rs`).
    #[gpui_kit::test]
    fn every_board_draws_in_both_themes(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        use gpui_kit::component::{Theme, ThemeMode};

        setup(cx);
        let mut faults: Vec<String> = Vec::new();
        let mut texts = 0;
        for board in boards() {
            for theme in [ThemeMode::Dark, ThemeMode::Light] {
                cx.update(|cx| Theme::change(theme, None, cx));
                let window = open(board, cx);
                cx.update_window(window, |_, window, cx| {
                    use gpui_kit::test::TestWindowExt as _;
                    window.render_frame(cx);
                    // The same in both themes: told once.
                    if theme == ThemeMode::Dark {
                        texts += ids_are_unique(board, window, &mut faults);
                        fits_its_size(board, window, &mut faults);
                    }
                })
                .unwrap_or_else(|e| panic!("{}: check: {e:#}", board.id));
                cx.update_window(window, |_, window, _| window.remove_window()).ok();
            }
        }
        assert!(texts > boards().len(), "labels record their text, or the ids weren't checked: {texts}");
        // Every fault of every board in one run.
        assert!(faults.is_empty(), "{} faults:\n{}", faults.len(), faults.join("\n"));
    }
}
