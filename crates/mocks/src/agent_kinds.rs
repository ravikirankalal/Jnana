//! Phase 24: the Agent panel's entries, each with the glyph of what it is
//! about. Two boards: the panel's list as it would read, and the key to the
//! kinds.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The kind glyph is muted ink, because colour already
//!   means something on this list (the lapis agent, the steel run time, the
//!   ochre wait, the green commit, the rose rollback, the red failure) and a
//!   second colour code would fight the first. Shape alone tells the kinds.
//! - Type: the panel's own. Sans, 13 px medium for what happened, 12 px for
//!   the clock and the outcome, tabular figures so a column of clocks lines
//!   up.
//! - Layout: the left edge says what (the kind), the right edge says who and
//!   when, the second line says how it ended. Today the left edge is the
//!   agent's own bot on every row of a panel that is about one agent, so it
//!   says nothing a row's neighbour doesn't. Moving who to the clock's side
//!   costs the row nothing: same 1 rem column, same indent, same hairlines.
//! - Principles: one bold idea, the column of kinds as a spine to scan down
//!   (a dozen files and statements read as a pattern before they read as
//!   words); restraint everywhere else.
//!
//! Reviewed against the defaults it could fall into and revised: (1) a
//! colour per family (a rainbow of icons: the SaaS tell, and it would
//! double-encode the outcome colours); (2) a tinted chip behind each glyph
//! (the rule for AgentMark and YouMark is no box, badge or fill); (3) both
//! marks leading the row (two glyphs before the words is noise). Kept: one
//! muted glyph, bare, in the column the bot used.

use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div};
use jnana_ui::system::{AgentLine, EntryKind, KindLegend, LineWho, MarkKind, SectionHeader};

use crate::{Board, EntryPoint};

/// The registered name of the agent on these boards.
const AGENT: &str = "LedgerBot";

/// Where the Agent panel opens from: all existing; the board changes what
/// its rows look like, not how it is reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "⌘⇧A", opens: "the Agent panel on the connection in front", new: false },
    EntryPoint { place: "Palette: Show agent activity", opens: "the same panel", new: false },
    EntryPoint { place: "the status bar's agent dot and words", opens: "the panel, with the entry that needs you selected", new: false },
    EntryPoint { place: "a wait notification (click)", opens: "the panel on the step that is waiting", new: false },
    EntryPoint { place: "⌘F with focus in the panel", opens: "the panel's own filter (decision 3: it also matches a kind's name)", new: false },
];

pub const LIST: Board = Board {
    id: "agent-kinds-list",
    phase: "24",
    title: "Agent panel: each entry's kind, by its own glyph",
    note: "The Agent panel's list, newest first, as an agent (LedgerBot) and its user work on one connection: a statement waiting for you, a commit of yours, a failed file run, edits and saves, a delete that waits for your card, a rename, a new file, a catalog look-up, a connect, a reconnect after a lost session, the agent releasing its connection (newest), a terminal, an access decision. \
           What changed: the left column used to hold the agent's bot on every row; it now holds the kind (a statement's play mark, a file's own glyph for open, create, edit, save, move, delete, run, give back), and who did it (the bot for LedgerBot, the person for you, the bot muted for Jnana) moves to the right, beside the clock. Nothing else moves: the column is still 1 rem, the second line still starts under the words, the outcome is still the mark and word under them, and the commits are still the ✓✓ alone. \
           Read or write (the user's rule): the glyph never changes, only its ink. A read is muted; a write (a commit, the update, an edit, a save, a new file, a move, a delete waiting for your card) is the same glyph in the ochre the terminal's write bar already uses, so a statement that ran never looks like an edit. The ink is never the only signal: the mark's accessible name ends \"(write)\". The kind is muted otherwise, so the outcome keeps the other colours. \
           Decisions for approval: (1) who moves beside the clock rather than staying left beside the kind; (2) the filter (⌘F) also matches a kind's name, so \"file\" finds every file operation. \
           Scaffold: the panel's header, the hold line and the run heads are not drawn; a code run's steps keep their step numbers in this column (unchanged).",
    entry_points: OPENS,
    size: (370., 790.),
    root: "agent-kinds-list",
    render: list,
};

pub const KEY: Board = Board {
    id: "agent-kinds-key",
    phase: "24",
    title: "Agent panel: the kinds and their glyphs",
    note: "Every kind once, under its family: statements (run, dry run, explain), files (open, create, edit, save, move, delete, run, give back), connections (connect, reconnect, release, terminal), transactions (commit, roll back, wait for your decision), looking (catalog, read a terminal), access (decision, question, left). Twenty-three glyphs, none shared; each is the glyph that concept already has elsewhere (the run mark of the toolbar, the scripts file, the plug of Connections) or, for the file operations, the catalogue's own file-plus, file-pen, save, folder-input, file-x and file-output. \
           Not drawn in the panel itself: the key is for review. In the app the glyph's name is its hover tooltip and its accessible label (\"Edited a file\"). \
           Decision for approval: a kind per operation for files (eight glyphs) rather than one file glyph for all; collapsing them is a one-line change if it is too many.",
    entry_points: OPENS,
    size: (760., 330.),
    root: "agent-kinds-key",
    render: key,
};

fn agent() -> LineWho {
    LineWho::Agent(AGENT.into())
}

fn list(_: &mut Window, _: &mut App) -> AnyElement {
    v_flex()
        .id(LIST.root)
        .w_full()
        .child(SectionHeader::new("agent-kinds-list-header", "Agent activity").meta("LedgerBot · shop"))
        .child(
            v_flex()
                .w_full()
                .pt_2()
                .child(AgentLine::new("kinds-0", EntryKind::Disconnect, "Released the connection to shop", agent(), "15:25:12"))
                .child(AgentLine::new("kinds-1", EntryKind::DeleteFile, "Wants to delete old_refunds.sql", agent(), "15:24:50").state(MarkKind::Waiting, "Waiting for you").also("your card is open").writes())
                .child(AgentLine::new("kinds-2", EntryKind::Commit, "Committed “Fix refund totals”", LineWho::You, "15:24:31").state(MarkKind::Committed, "Committed").hairline().writes())
                .child(AgentLine::new("kinds-3", EntryKind::Run, "Fix refund totals", agent(), "15:24:20").run_time("9 ms").state(MarkKind::Uncommitted, "Uncommitted").hairline().writes())
                .child(AgentLine::new("kinds-4", EntryKind::Run, "Check refund totals", agent(), "15:24:02").run_time("12 ms").hairline())
                .child(AgentLine::new("kinds-5", EntryKind::EditFile, "Edited late_refunds.sql", agent(), "15:23:48").also("3 lines").hairline().writes())
                .child(AgentLine::new("kinds-6", EntryKind::SaveFile, "Saved late_refunds.sql", agent(), "15:23:30").hairline().writes())
                .child(AgentLine::new("kinds-7", EntryKind::RunFile, "Ran late_refunds.sql", agent(), "15:23:12").run_time("41 ms").state(MarkKind::Failed, "Failed").also("column does not exist").hairline())
                .child(AgentLine::new("kinds-8", EntryKind::CreateFile, "Created late_refunds.sql", agent(), "15:22:58").hairline().writes())
                .child(AgentLine::new("kinds-9", EntryKind::MoveFile, "Moved refunds.sql to finance", agent(), "15:22:44").hairline().writes())
                .child(AgentLine::new("kinds-10", EntryKind::Catalog, "Looked up the refunds columns", agent(), "15:22:31").run_time("4 ms").hairline())
                .child(AgentLine::new("kinds-10b", EntryKind::Reconnect, "Reconnected to shop", agent(), "15:22:18").state(MarkKind::Completed, "Connected").also("its session was lost").hairline())
                .child(AgentLine::new("kinds-11", EntryKind::Connect, "Connected to shop", agent(), "15:22:05").state(MarkKind::Completed, "Connected").hairline())
                .child(AgentLine::new("kinds-12", EntryKind::Terminal, "Opened Terminal 2", agent(), "15:22:01").quiet().hairline())
                .child(AgentLine::new("kinds-13", EntryKind::Access, "You allowed LedgerBot to use Jnana", LineWho::You, "15:21:44").quiet().hairline()),
        )
        .test_support()
        .into_any_element()
}

fn key(_: &mut Window, _: &mut App) -> AnyElement {
    div().id(KEY.root).w_full().pt_2().child(KindLegend::new("agent-kinds-key-legend")).test_support().into_any_element()
}
