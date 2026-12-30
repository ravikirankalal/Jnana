//! Phase 24: the Agent panel's entries, each with the glyph of what it is
//! about. Two boards: the panel's list as it would read, and the key to the
//! kinds.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The kind glyph is muted ink, because colour already
//!   means something on this list (the violet agent, the steel run time, the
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
use jnana_ui::system::{AgentLine, AgentRun, EntryKind, KindLegend, LineWho, MarkKind, RailPart, RailTone, SectionHeader};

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
           Your answers are entries too. A call that waited for you is followed by your answer: \"You allowed deleting tmp_scratch.sql\" (yours, with your mark) under the agent's \"Deleted tmp_scratch.sql\". The first time you choose Always allow is its own entry (\"You chose Always allow for writes on shop\"). After that, what the agent does under that rule is just its entry: \"Fix refund totals\" ran as a write with no waiting line, no allowed line and no stamp, because nothing was asked. The agent's one waiting entry (the delete of old_refunds.sql) stays until you answer it. \
           Red (the user's rule): what takes something away, a deleted file and a released connection, is the same glyph in red, the waiting delete included. An edit's subline is a diffstat like a code review's (the user's rule): \"+2 −1\", the added lines in green and the removed in red, in place of \"3 lines\"; its accessible name reads \"2 added, 1 removed\". \
           Denials are entries too: \"You denied deleting archive_2023.sql\" (yours), and under it the agent's own entry, \"Wanted to delete archive_2023.sql\", which says \"Not run · you chose Deny\" and nothing more: it never ran, so it is listed as not run, never as a failure, and its delete glyph is muted, not red, because nothing was taken away. \
           Runs (the user's rule): a statement run or a file run that only reads is blue; one that writes stays the write yellow (\"Fix refund totals\" is yellow, \"Check refund totals\" and the file run are blue). \
           A file run counts what it holds on its subline (the user's rule): \"3 reads · 2 writes\", reads in the read blue and writes in the write yellow, singular at one (\"1 read\"). A file with any write is yellow like \"Ran late_refunds.sql\"; \"Ran refund_report.sql\" holds only reads (\"4 reads · 0 writes\") and is blue. \
           Violet (the user's rule): a terminal, the violet a terminal tab already has. \
           Green (the user's rule): a saved file, a connect and a reconnect, the same glyphs in green. Everything else is as below. \
           Read or write (the user's rule): the glyph never changes, only its ink. A read is muted; a write (a commit, the update, an edit, a save, a new file, a move, a delete waiting for your card) is the same glyph in the ochre the terminal's write bar already uses, so a statement that ran never looks like an edit. The ink is never the only signal: the mark's accessible name ends \"(write)\". The kind is muted otherwise, so the outcome keeps the other colours. \
           Selected state: the last statement that ran is selected by default (the commit here). \
           Decisions for approval: (1) who moves beside the clock rather than staying left beside the kind; (2) the filter (⌘F) also matches a kind's name, so \"file\" finds every file operation. \
           Scaffold: the panel's header, the hold line and the run heads are not drawn; a code run's steps keep their step numbers in this column (unchanged).",
    entry_points: OPENS,
    size: (370., 1270.),
    root: "agent-kinds-list",
    render: list,
};

pub const RUN: Board = Board {
    id: "agent-kinds-run",
    phase: "24",
    title: "Agent panel: the same work, as one code run",
    note: "The same work as agent-kinds-list, but done by one code run (c85) instead of separate calls: twelve steps, from connecting to the uncommitted update. \
           What makes them one piece: the run's head (the code mark in code cyan, its reason, when it began, and \"Run c85\" with one outcome mark per step, as the panel draws it today) and a thin cyan rule down the left of its steps, which hang from the head, numbered 1 to 12 in the column where who used to be. A step has no who mark: the head says who. Each step keeps its kind glyph (read muted, write ochre) and its own outcome line, so the run reads as one block and still shows what each step did: the connect and a terminal, the catalog look-up, the move, the new file, the edits and saves, the file run that failed, then the check and the update. \
           Outside the run, newest first: the agent releasing its connection, the delete waiting for your card, your commit, and below the run your two access decisions (the first Always allow for writes on shop, and letting LedgerBot use Jnana). They are separate entries, so they keep their who mark and no rule. Step 12's write ran with nothing asked, because the Always allow above covers it: no waiting line, no allowed line. \
           New: each run's head ends in a chevron, in the right-edge icon column, that folds its steps: down while they show (c85), right when folded (c84, three steps, only its head and strip remain; the strip still shows how each step went). \
           Decision for approval: the rule is the one new thing (everything else is today's head, strip and numbers). Rejected: a tinted background behind the whole run (a second block fill competing with the selected row's) and indenting the steps further (the column is already one who-width in).",
    entry_points: OPENS,
    size: (370., 1100.),
    root: "agent-kinds-run",
    render: run,
};

pub const KEY: Board = Board {
    id: "agent-kinds-key",
    phase: "24",
    title: "Agent panel: the kinds and their glyphs",
    note: "Every kind once, under its family: statements (run, explain), files (open, create, edit, save, move, delete, run, give back), connections (connect, reconnect, release, terminal), transactions (commit, roll back, wait for your decision), looking (catalog, read a terminal), access (allowed, denied, question, left). Allowed is green, denied red; a step that never ran stays grey. Twenty-three glyphs, none shared; each is the glyph that concept already has elsewhere (the run mark of the toolbar, the scripts file, the plug of Connections) or, for the file operations, the catalogue's own file-plus, file-pen, save, folder-input, file-x and file-output. \
           Not drawn in the panel itself: the key is for review. In the app the glyph's name is its hover tooltip and its accessible label (\"Edited a file\"). \
           Decision for approval: a kind per operation for files (eight glyphs) rather than one file glyph for all; collapsing them is a one-line change if it is too many.",
    entry_points: OPENS,
    size: (760., 360.),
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
                .child(AgentLine::new("kinds-2", EntryKind::Commit, "Committed “Fix refund totals”", LineWho::You, "15:24:31").state(MarkKind::Committed, "Committed").hairline().writes().rail(RailPart::Top, RailTone::Saved))
                .child(AgentLine::new("kinds-3", EntryKind::Run, "Fix refund totals", agent(), "15:24:20").run_time("9 ms").state(MarkKind::Uncommitted, "Uncommitted").hairline().writes().rail(RailPart::Middle, RailTone::Saved))
                .child(AgentLine::new("kinds-4", EntryKind::Run, "Check refund totals", agent(), "15:24:02").run_time("12 ms").state(MarkKind::Read, "Read").hairline().rail(RailPart::Bottom, RailTone::Saved))
                .child(AgentLine::new("kinds-4a", EntryKind::Run, "Count open refunds", agent(), "15:24:40").run_time("7 ms").state(MarkKind::Read, "Read").hairline())
                .child(AgentLine::new("kinds-4b", EntryKind::Run, "Count open refunds", agent(), "15:24:44").run_time("7 ms").state(MarkKind::RolledBack, "Rolled back").hairline())
                .child(AgentLine::new("kinds-4c", EntryKind::Run, "Close old refunds", agent(), "15:24:50").run_time("11 ms").state(MarkKind::Committed, "Committed").hairline().writes())
                .child(AgentLine::new("kinds-4e", EntryKind::Run, "Delete cancelled refunds", agent(), "15:24:58").run_time("14 ms").state(MarkKind::Committed, "Committed").hairline().writes().deletes())
                .child(AgentLine::new("kinds-4f", EntryKind::Run, "Add a note to refund 1042", agent(), "15:24:56").run_time("5 ms").state(MarkKind::Autocommitted, "Autocommitted").hairline().writes())
                .child(AgentLine::new("kinds-4g", EntryKind::Run, "Reset test refund 1043", LineWho::You, "15:24:57").run_time("6 ms").state(MarkKind::Committed, "Committed").hairline().writes())
                .child(AgentLine::new("kinds-4d",EntryKind::Run, "Close old refunds", agent(), "15:24:55").run_time("11 ms").state(MarkKind::RolledBack, "Rolled back").hairline().writes())
                .child(AgentLine::new("kinds-5", EntryKind::EditFile, "Edited late_refunds.sql", agent(), "15:23:48").diff(2, 1).hairline().writes())
                .child(AgentLine::new("kinds-5a", EntryKind::DeleteFile, "Deleted tmp_scratch.sql", agent(), "15:23:41").hairline().writes())
                .child(AgentLine::new("kinds-5b", EntryKind::Access, "You allowed deleting tmp_scratch.sql", LineWho::You, "15:23:40").hairline())
                .child(AgentLine::new("kinds-6", EntryKind::SaveFile, "Saved late_refunds.sql", agent(), "15:23:30").hairline().writes())
                .child(AgentLine::new("kinds-6a", EntryKind::DeleteFile, "Wanted to delete archive_2023.sql", agent(), "15:23:21").state(MarkKind::NotRun, "Not run").also("you chose Deny").hairline())
                .child(AgentLine::new("kinds-6b", EntryKind::Deny, "You denied deleting archive_2023.sql", LineWho::You, "15:23:20").hairline())
                .child(AgentLine::new("kinds-7", EntryKind::RunFile, "Ran late_refunds.sql", agent(), "15:23:12").run_time("41 ms").state(MarkKind::Failed, "Failed").counts(3, 2).failed(1).writes().hairline())
                .child(AgentLine::new("kinds-8", EntryKind::CreateFile, "Created late_refunds.sql", agent(), "15:22:58").hairline().writes())
                .child(AgentLine::new("kinds-8a", EntryKind::RunFile, "Ran refund_report.sql", agent(), "15:22:51").run_time("38 ms").state(MarkKind::Read, "Read").counts(4, 0).hairline())
                .child(AgentLine::new("kinds-9", EntryKind::MoveFile, "Moved refunds.sql to finance", agent(), "15:22:44").hairline().writes())
                .child(AgentLine::new("kinds-10", EntryKind::Catalog, "Looked up the refunds columns", agent(), "15:22:31").run_time("4 ms").hairline())
                .child(AgentLine::new("kinds-10b", EntryKind::Reconnect, "Reconnected to shop", agent(), "15:22:18").state(MarkKind::Completed, "Connected").also("its session was lost").hairline())
                .child(AgentLine::new("kinds-11", EntryKind::Connect, "Connected to shop", agent(), "15:22:05").state(MarkKind::Completed, "Connected").hairline())
                .child(AgentLine::new("kinds-12", EntryKind::Terminal, "Opened Terminal 2", agent(), "15:22:01").quiet().hairline())
                .child(AgentLine::new("kinds-12a", EntryKind::Access, "You chose Always allow for writes on shop", LineWho::You, "15:21:50").hairline())
                .child(AgentLine::new("kinds-13", EntryKind::Access, "You allowed LedgerBot to use Jnana", LineWho::You, "15:21:44").quiet().hairline()),
        )
        .test_support()
        .into_any_element()
}

fn run(_: &mut Window, _: &mut App) -> AnyElement {
    let step = |n: u32, kind: EntryKind, what: &'static str, at: &'static str| AgentLine::new(format!("run-{n}"), kind, what, agent(), at).step(n);
    v_flex()
        .id(RUN.root)
        .w_full()
        .child(SectionHeader::new("agent-kinds-run-header", "Agent activity").meta("LedgerBot · shop"))
        .child(
            v_flex()
                .w_full()
                .pt_2()
                .child(AgentLine::new("run-out-1", EntryKind::Disconnect, "Released the connection to shop", agent(), "15:25:12"))
                .child(AgentLine::new("run-out-2", EntryKind::DeleteFile, "Wants to delete old_refunds.sql", agent(), "15:24:50").state(MarkKind::Waiting, "Waiting for you").also("your card is open").writes().hairline())
                .child(AgentLine::new("run-out-3", EntryKind::Commit, "Committed “Fix refund totals”", LineWho::You, "15:24:31").state(MarkKind::Committed, "Committed").writes().hairline().rail(RailPart::Top, RailTone::Saved))
                .child(
                    AgentRun::new("agent-run-c85", "c85", "Fix refund totals", "15:22:05")
                        .hairline()
                        .strip([
                            MarkKind::Completed,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Failed,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Ran,
                            MarkKind::Uncommitted,
                        ])
                        .steps([
                            step(1, EntryKind::Connect, "Connected to shop", "15:22:05").state(MarkKind::Completed, "Connected"),
                            step(2, EntryKind::Terminal, "Opened Terminal 2", "15:22:08").quiet(),
                            step(3, EntryKind::Catalog, "Looked up the refunds columns", "15:22:31").run_time("4 ms"),
                            step(4, EntryKind::MoveFile, "Moved refunds.sql to finance", "15:22:44").writes(),
                            step(5, EntryKind::CreateFile, "Created late_refunds.sql", "15:22:58").writes(),
                            step(6, EntryKind::EditFile, "Edited late_refunds.sql", "15:23:05").diff(2, 1).writes(),
                            step(7, EntryKind::SaveFile, "Saved late_refunds.sql", "15:23:09").writes(),
                            step(8, EntryKind::RunFile, "Ran late_refunds.sql", "15:23:12").run_time("41 ms").state(MarkKind::Failed, "Failed").counts(3, 2).failed(1).writes(),
                            step(9, EntryKind::EditFile, "Edited late_refunds.sql", "15:23:48").diff(1, 1).writes(),
                            step(10, EntryKind::SaveFile, "Saved late_refunds.sql", "15:23:52").writes(),
                            step(11, EntryKind::Run, "Check refund totals", "15:24:02").run_time("12 ms").state(MarkKind::Read, "Read").rail(RailPart::Begin, RailTone::Open),
                            step(12, EntryKind::Run, "Fix refund totals", "15:24:20").run_time("9 ms").state(MarkKind::Uncommitted, "Uncommitted").writes().rail(RailPart::Middle, RailTone::Open),
                        ]),
                )
                .child(
                    AgentRun::new("agent-run-c84", "c84", "Count open refunds", "15:20:10")
                        .hairline()
                        .collapsed()
                        .strip([MarkKind::Completed, MarkKind::Ran, MarkKind::Ran])
                        .steps([
                            step(101, EntryKind::Connect, "Connected to shop", "15:20:10").state(MarkKind::Completed, "Connected"),
                            step(102, EntryKind::Run, "Count open refunds", "15:20:14").run_time("7 ms").state(MarkKind::Read, "Read"),
                            step(103, EntryKind::Run, "Count late refunds", "15:20:19").run_time("6 ms").state(MarkKind::Read, "Read"),
                        ]),
                )
                .child(AgentLine::new("run-out-3a", EntryKind::DeleteFile, "Wanted to delete archive_2023.sql", agent(), "15:21:58").state(MarkKind::NotRun, "Not run").also("you chose Deny").hairline())
                .child(AgentLine::new("run-out-3b", EntryKind::Deny, "You denied deleting archive_2023.sql", LineWho::You, "15:21:57").hairline())
                .child(AgentLine::new("run-out-4", EntryKind::Access, "You chose Always allow for writes on shop", LineWho::You, "15:21:50").hairline())
                .child(AgentLine::new("run-out-5", EntryKind::Access, "You allowed LedgerBot to use Jnana", LineWho::You, "15:21:44").quiet().hairline()),
        )
        .test_support()
        .into_any_element()
}

fn key(_: &mut Window, _: &mut App) -> AnyElement {
    div().id(KEY.root).w_full().pt_2().child(KindLegend::new("agent-kinds-key-legend")).test_support().into_any_element()
}
