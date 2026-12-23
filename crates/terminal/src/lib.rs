//! Terminal tabs (phase 6): a SQL prompt on its connection, the way the
//! engine's own client works (psql, mysql, SQL*Plus), drawn by Jnana. One
//! block per input with its output; ↵ runs a complete statement; ⌃R
//! searches History; the clients' file commands read and write files, and
//! nothing ever starts a program (decisions 1–11, docs/PHASE6.md).

pub mod agent_text;
pub mod block;
mod complete;
pub mod files;
pub mod grid_host;
mod highlight;
pub mod history;
pub mod names;
mod messages;
pub mod prompt;
pub mod record;
mod search;
pub mod suggest;
pub mod settings;
pub mod store;
pub mod write_report;
pub mod txn_line;
mod tab;
mod warm;

/// The engine console (db-owner): parsing, completeness, prompts, native
/// formatting. The terminal performs its steps.
pub use jnana_db::console;

use gpui_kit::{App, actions};
use jnana_ui::actions::{RESULTS_CONTEXT, key_binding};

pub use block::{Affected, Block, RanAs, BlockAgent, BlockName, CodeRunStep, CopyFormat, CopyPart, Line, LineKind, Mark, NameBy, RunBy, ShowAs, Table};
pub use search::HistorySearch;
/// The prompt's highlighting of a statement, shared with a tab's Activity.
pub use tab::statement_styles;
/// Test support: what a chosen whole query shows at the prompt.
#[cfg(any(test, feature = "test-support"))]
pub use tab::ReplaceShown;
pub use tab::{AgentReconnect, CancelOpen, CONNECT_TIMEOUT, LinkState, Offline, StatusTone};
pub use store::set_dir;
pub use agent_text::AgentOutput;
/// Phase 17d: an agent's code run in the terminal.
pub use tab::{CodeRunEnded, CODE_RUN_ENDED, CODE_RUN_STOPPED};
/// Phase 17i: the agent's registered name and details.
pub use tab::AgentIdentity;
/// Phase 20: a block as the Agent panel reads it.
pub use tab::{BlockFacts, MarginStatus};
pub use block::{TxnEnd, TxnState};
pub use tab::{no_terminator_text, ConfirmAnswer, ConfirmBy, AgentLine, ApprovalAnswer, ApprovalKind, ApprovalSummary, RunMark, Ask, AskOutcome, HistoryHit, LastAgent, RolledBack, RolledBackWhen, AgentAllowance, AutoCommit, TabAllowances, WriteCheck, TerminalEvent, TerminalTab, TxnSummary};

actions!(
    jnana_terminal,
    [
        /// Open a terminal on the front connection (⌃`).
        OpenTerminal,
        /// ↵: run a complete input, else a new line.
        Submit,
        /// ⇧↵: always a new line.
        NewLine,
        /// ⇥ at the prompt: take the highlighted completion, else complete
        /// the word (one candidate) or its common prefix and show the menu.
        Complete,
        /// Esc / ⌃C: cancel the run, else clear the input.
        Interrupt,
        /// ↑ / ↓ on an empty prompt: this tab's inputs.
        HistoryUp,
        HistoryDown,
        /// → at the end of the prompt's line: takes all of the grey text
        /// while it shows, else moves the caret as today (phase 13c).
        SuggestRight,
        /// ⌘→ / Ctrl+→: takes all of the grey text while it shows.
        SuggestTakeAll,
        /// Ctrl+Space (⌥Esc on a Mac): opens the suggestion list now.
        SuggestOpen,
        /// ⌘L: clear the blocks.
        ClearBlocks,
        /// ⌘↑ / ⌘↓: the block before or after.
        PrevBlock,
        NextBlock,
        /// Shift+F10 (↵ too in a tab's Activity): the chosen block's menu.
        OpenBlockMenu,
        /// ⌃R: search History.
        SearchHistory,
        /// ⌘C with a block selected: the copy menu.
        CopyBlock,
        /// This terminal's settings sheet (the status header's Settings,
        /// ⌘K → Terminal settings).
        OpenSettings,
        /// Reset this terminal's settings to the defaults (asks first).
        ResetSettings,
        /// ↵ while a card waits (boards WC, AN7): Allow on the write card,
        /// Run on the Run box.
        CardAllow,
        /// ⌘↵ while the write card waits: Always allow writes (its ▾ menu).
        CardAlwaysAllow,
    ]
);

/// Key context added to the tab while a card waits under a statement (the
/// write card, the Run box): its keys outrank the tab's own.
pub(crate) const CARD_CONTEXT: &str = "TerminalCard";

/// Key context of a terminal tab.
pub const CONTEXT: &str = "Terminal";
/// Key context of the prompt's own wrapper (not of other fields in the tab,
/// such as ⌃R's search box or the settings sheet's filter).
pub(crate) const PROMPT_CONTEXT: &str = "TerminalPrompt";
/// The prompt's editor: bindings here outrank the editor's. `>` matches any
/// descendant, so `Terminal > Input` would also take Tab, ↑↓ and ↵ from
/// every other field inside the tab.
const PROMPT: &str = "TerminalPrompt > Input";

pub fn init(cx: &mut App) {
    // The first result a terminal draws no longer pays for loading the
    // mono font and its fallbacks (measured 8.3 s, then 2 ms).
    warm::start(cx);
    store::init(cx);
    search::init(cx);
    let mut bindings = vec![key_binding("ctrl-`", Box::new(OpenTerminal), None, cx)];
    for context in [CONTEXT, PROMPT] {
        bindings.extend([
            key_binding("secondary-c", Box::new(CopyBlock), Some(context), cx),
            key_binding("secondary-l", Box::new(ClearBlocks), Some(context), cx),
            key_binding("secondary-up", Box::new(PrevBlock), Some(context), cx),
            key_binding("secondary-down", Box::new(NextBlock), Some(context), cx),
            key_binding("shift-f10", Box::new(OpenBlockMenu), Some(context), cx),
            key_binding("ctrl-r", Box::new(SearchHistory), Some(context), cx),
            key_binding("escape", Box::new(Interrupt), Some(context), cx),
            // After CopyBlock: on Linux ⌃C is also ⌘C, and Interrupt answers
            // first, passing it on when there is nothing to stop or clear.
            key_binding("ctrl-c", Box::new(Interrupt), Some(context), cx),
        ]);
    }
    // A query or table tab's Activity is a log of blocks too: the same keys
    // step through it, and open a block's menu (↵ only there: a terminal's ↵
    // is the prompt's).
    bindings.extend([
        key_binding("secondary-up", Box::new(PrevBlock), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-down", Box::new(NextBlock), Some(RESULTS_CONTEXT), cx),
        key_binding("enter", Box::new(OpenBlockMenu), Some(RESULTS_CONTEXT), cx),
        key_binding("shift-f10", Box::new(OpenBlockMenu), Some(RESULTS_CONTEXT), cx),
    ]);
    bindings.extend([
        key_binding("enter", Box::new(Submit), Some(PROMPT), cx),
        key_binding("shift-enter", Box::new(NewLine), Some(PROMPT), cx),
        // Over the editor's own Tab (indent): Tab completes, as in psql.
        key_binding("tab", Box::new(Complete), Some(PROMPT), cx),
        key_binding("up", Box::new(HistoryUp), Some(PROMPT), cx),
        key_binding("down", Box::new(HistoryDown), Some(PROMPT), cx),
        // Phase 13c: over the editor's own keys, which they fall back to
        // when nothing is suggested.
        key_binding("right", Box::new(SuggestRight), Some(PROMPT), cx),
        key_binding("secondary-right", Box::new(SuggestTakeAll), Some(PROMPT), cx),
        key_binding("ctrl-space", Box::new(SuggestOpen), Some(PROMPT), cx),
        // While a card waits (the prompt line hidden for the write card).
        // The Run box keeps the prompt: there ↵ in the prompt runs it.
        key_binding("enter", Box::new(CardAllow), Some(CARD_CONTEXT), cx),
        key_binding("secondary-enter", Box::new(CardAlwaysAllow), Some(CARD_CONTEXT), cx),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([key_binding("alt-escape", Box::new(SuggestOpen), Some(PROMPT), cx)]);
    }
    cx.bind_keys(bindings);
}
