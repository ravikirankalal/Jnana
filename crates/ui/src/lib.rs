//! App-wide UI foundations for Jnana: the Jnana Light/Dark themes, shared actions
//! and their key bindings, the icon vocabulary, the preferences global, the
//! bridge from GPUI tasks to the database runtime, and small domain components.

pub mod actions;
mod accents;
pub use accents::Accent;
mod agent_source;
pub mod agent_status;
pub mod intent;
mod assets;
mod brand;
mod card_keys;
pub use card_keys::{CARD_CONTEXT, CardAllow, CardKeys};
mod components;
mod history;
mod icons;
mod item_menu;
pub use item_menu::ItemAnchor;
mod layout;
mod mark_travel;
mod open_menus;
pub use open_menus::{menu_open_tracker, open_menu, set_menu_open};
mod open_questions;
pub use open_questions::{ask_question, question_open};
mod popup_trigger;
pub use popup_trigger::PopupTrigger;
mod prefs;
mod query_row;
mod renamed;
mod reveal;
pub use reveal::reveal_label;
pub mod sql_hl;
mod suggest;
pub mod system;
mod tab_line;
mod theme;
pub mod status;
pub mod tokens;

use std::future::Future;

use gpui_kit::App;

pub use agent_source::{agent_details, set_agent_details_source};
pub use agent_status::{AgentChip, AgentTone};
pub use assets::JnanaAssets;
pub use brand::{BrandMark, LOADING_TURN, MarkLines, MarkShade};
pub use mark_travel::{MarkPoint, mark_faces};
pub use components::{EngineBadge, Shortcut};
pub use history::HistoryCleared;
mod key_words;
pub use key_words::system_keys;
mod os_words;
pub use os_words::{error_words, io_words};
pub use icons::{AppIcon, engine_color, engine_icon, engine_mark, engine_mark_label};
pub use layout::{OutputDock, PaneLayout};
pub use prefs::AppPrefs;
pub use renamed::QueryRenamed;
pub use system::{
    AgentDetails, AgentMark, AgentTrigger, AllowChip, AnswerFacts, AnswerText, ConfirmPopover, DiffLine, DiffSign, Disclosure, EmptyState, EventRow,
    Fact, FactList, FactLook, HoldLine, IconButton, PANEL_FILTER_CONTEXT, PanelBar, PanelFilter, PanelFilterField, panel_filter_button, Legend, LineDiff, LinkButton, NAME_RULE, NumberSetting, PointerRow, RAIL_SLOTS, RailHead,
    InfoMark, RunBand, RunHead, RunMark, RunPart, SLOT_SECS, SectionHeader, SettingGroup, SettingRow, Stamp, StatusDot, MarkKind, MarkShape, StateMark, tabular_figures, StatusHeader, StepRail, Tone, YouMark, divider,
    CountBadge, ColumnHeader, MarkWords, SortMark, mark_words,
    DOCKED_CONTEXT, DOCKED_DEFAULT, DOCKED_MIN, DockedPanel, DockedSplit, docked_split, NO_OTHER_VIEWS, ValueFooter, ValueRow, ValueState, ViewRow,
    ViewsFooter, ViewsHeading, EntryKind, KindMark, FormField, ProgressBar, Tag, AgentLine, LineWho, RailPart, RailTone,
};
pub use query_row::{QueryMark, QueryRow, RunTick, full_text as query_full_text};
pub use sql_hl::compact as compact_sql;
pub use suggest::{
    GhostColors, GhostKey, HintLabel, HintMark, ROW_INSET as SUGGESTION_ROW_INSET, SuggestKey, SuggestionFooter, SuggestionList,
    SuggestionRow, SuggestionRule, ghost_colors,
};
pub use tab_line::{ACTIVE_TAB_LINE, ACTIVE_TAB_LINE_ID, BAR_CHEVRON, BAR_ICON, TAB_CLOSE_ICON, TAB_HEIGHT, TITLE_BAR_HEIGHT, TAB_ICON, TAB_INSET, TAB_LABEL_SIZE, TAB_STATE_SLOT, TAB_BORDER, TAB_CLOSE_ROOM, TAB_CLOSE_ROOM_MARKED, TAB_ICON_EXTENT, TabKind, TabMenuEntry,
    active_tab_line_color, bar_chevron_button, bar_icon_button, tab_close_button, tab_icon, tab_icon_box, tab_icon_size, bar_glyph_size, tab_kind_icon, tab_label, tab_line_env_color, tab_overflow_menu, tab_prefix, tab_state_slot, tab_suffix, tab_title_mark,
};
pub use theme::{NOTIFICATION_BOTTOM, apply_theme_mode, environment_color, environment_word};

/// The height of every header row that sits beside a tab bar: the kit's
/// default tab bar is a fixed 32px (independent of the text size), so rows
/// that line up with it (sidebar filter, location row, inspector header)
/// use this instead of a text-relative height.
pub const BAR_HEIGHT: gpui_kit::Pixels = gpui_kit::px(32.);

/// The width of the sidebar's view rail (Database, Scripts): fixed like the
/// tab bars it meets, whatever the text size. Phase 21 (decision 12): 44px,
/// its icons on one centre line at x = 22.
pub const RAIL_WIDTH: gpui_kit::Pixels = gpui_kit::px(44.);

/// The rail's buttons (decision 12): 36px squares holding 20px icons, larger
/// than the tab bar's (the user, 27 Dec 2026; 18px before, drawn at 15).
pub const RAIL_BUTTON: gpui_kit::Pixels = gpui_kit::px(36.);
pub const RAIL_ICON: gpui_kit::Pixels = gpui_kit::px(20.);

/// A database's mark beside a connection's two lines (the connection header,
/// the first page's rows): twice the 14px of a one-line row's (the user, 27
/// Dec 2026).
pub const TWO_LINE_MARK: gpui_kit::Rems = gpui_kit::rems(28. / 15.);

/// Initializes the themes, preferences and key bindings. Call after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    // Start the database runtime eagerly so the first query does not pay for it.
    let _ = jnana_db::runtime();
    prefs::init(cx);
    layout::init(cx);
    history::init(cx);
    renamed::init(cx);
    theme::init(cx);
    actions::bind_keys(cx);
    system::bind_answer_keys(cx);
}

/// [`on_tokio`] for what a Cancel must end at once (a connect, a test of
/// one): dropping the future stops the work on the runtime too, with whatever
/// it started (an SSH `ProxyCommand`'s program). Never for work that writes.
pub fn on_tokio_stoppable<C: ?Sized, F>(cx: &C, fut: F) -> impl Future<Output = F::Output> + 'static + use<C, F>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    struct OnDrop<F: FnMut()>(F);
    impl<F: FnMut()> Drop for OnDrop<F> {
        fn drop(&mut self) {
            (self.0)();
        }
    }
    let _ = cx;
    let handle = jnana_db::spawn(fut);
    let task = handle.abort_handle();
    // Nothing to stop once it has answered.
    let stop = OnDrop(move || task.abort());
    async move {
        let _stop = stop;
        match handle.await {
            Ok(out) => out,
            Err(e) => {
                log::error!("a database task did not answer: {e}");
                std::future::pending().await
            }
        }
    }
}

/// Runs `fut` on the database (tokio) runtime and returns a future that any
/// executor can await, typically a GPUI `cx.spawn` task. The UI thread never
/// blocks on the network: it only polls the join handle.
///
/// `cx` may be any GPUI context (`App`, `Context<T>`, `AsyncApp`, …); it only
/// documents that the call happens on the UI side.
///
/// Runs and metadata reads don't need it: their `RunDone` and `MetaTicket`
/// futures are awaited directly.
///
/// ```ignore
/// cx.spawn(async move |this, cx| {
///     let done = on_tokio(cx, async move { session.commit(txn).await }).await;
///     this.update(cx, |this, cx| { /* apply */ })
/// })
/// ```
pub fn on_tokio<C: ?Sized, F>(_cx: &C, fut: F) -> impl Future<Output = F::Output> + 'static
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let handle = jnana_db::spawn(fut);
    async move {
        match handle.await {
            Ok(out) => out,
            // Never carried on into the window, which it would take down. The
            // panic hook has reported it. Connecting, running, metadata reads
            // and COMMIT turn their own panics into errors before this; for
            // what else is left, no answer comes.
            Err(e) => {
                log::error!("a database task did not answer: {e}");
                std::future::pending().await
            }
        }
    }
}
