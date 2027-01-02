//! KindMark: what an Agent-panel entry is about, as one small glyph (board
//! "agent-kinds"). The kind says what was touched (a statement, a file, a
//! connection, a transaction, the catalog, access), never how it ended: the
//! outcome stays with the StateMark on the row's second line, and who did it
//! with the AgentMark / YouMark beside the clock. Its spoken name is in the
//! past ("Rolled back") only for what happened.
//!
//! One glyph per kind, mostly in the muted icon ink (restraint: the shape is
//! the information), in the row's fixed 1 rem column. Colour says only what
//! changes things: a run that reads is the primary green of the toolbar's
//! Run, a write yellow, a delete red, what never ran grey. [`EntryKind::family`] groups the kinds the way the legend and a
//! future filter would; a family's kinds share their subject, not a glyph.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, rems};

use crate::system::{SectionHeader, Tone, words};
use crate::{Accent, AppIcon};

/// What an entry is about, grouped by family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    // Statements.
    /// A statement sent to the server.
    Run,
    /// A statement's plan.
    Explain,
    // Files.
    OpenFile,
    CreateFile,
    EditFile,
    SaveFile,
    /// Move or rename.
    MoveFile,
    DeleteFile,
    /// Every statement of a file, run in order.
    RunFile,
    /// The agent gives the file back to the user.
    ReleaseFile,
    // Connections.
    Connect,
    Reconnect,
    /// Release or close: the plug comes out.
    Disconnect,
    /// A terminal opened for the agent.
    Terminal,
    // Transactions.
    Commit,
    RollBack,
    /// Held until the user commits or rolls back.
    WaitForCommit,
    // The catalog and what the agent only looked at.
    Catalog,
    /// A read of a terminal's output.
    Read,
    // Access.
    /// The user allowed something (green): once, always, or the agent's use
    /// of Jnana.
    Access,
    /// The user denied something (red).
    Deny,
    /// A question the agent put to the user.
    Ask,
    /// The agent left.
    Left,
}

/// Who a kind belongs with, for the legend (and a filter, later).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KindFamily {
    Statements,
    Files,
    Connections,
    Transactions,
    Looking,
    Access,
}

impl KindFamily {
    pub const ALL: [KindFamily; 6] = [Self::Statements, Self::Files, Self::Connections, Self::Transactions, Self::Looking, Self::Access];

    /// The family's name, as the legend shows it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Statements => "Statements",
            Self::Files => "Files",
            Self::Connections => "Connections",
            Self::Transactions => "Transactions",
            Self::Looking => "Looking",
            Self::Access => "Access",
        }
    }
}

impl EntryKind {
    pub const ALL: [EntryKind; 23] = [
        Self::Run,
        Self::Explain,
        Self::OpenFile,
        Self::CreateFile,
        Self::EditFile,
        Self::SaveFile,
        Self::MoveFile,
        Self::DeleteFile,
        Self::RunFile,
        Self::ReleaseFile,
        Self::Connect,
        Self::Reconnect,
        Self::Disconnect,
        Self::Terminal,
        Self::Commit,
        Self::RollBack,
        Self::WaitForCommit,
        Self::Catalog,
        Self::Read,
        Self::Access,
        Self::Deny,
        Self::Ask,
        Self::Left,
    ];

    pub fn family(self) -> KindFamily {
        match self {
            Self::Run | Self::Explain => KindFamily::Statements,
            Self::OpenFile | Self::CreateFile | Self::EditFile | Self::SaveFile | Self::MoveFile | Self::DeleteFile | Self::RunFile | Self::ReleaseFile => KindFamily::Files,
            Self::Connect | Self::Reconnect | Self::Disconnect | Self::Terminal => KindFamily::Connections,
            Self::Commit | Self::RollBack | Self::WaitForCommit => KindFamily::Transactions,
            Self::Catalog | Self::Read => KindFamily::Looking,
            Self::Access | Self::Deny | Self::Ask | Self::Left => KindFamily::Access,
        }
    }

    /// Its glyph: the concept's own icon, so the same shape means the same
    /// thing in the toolbar, the palette and here.
    pub fn icon(self) -> AppIcon {
        match self {
            Self::Run => AppIcon::Run,
            Self::Explain => AppIcon::Explain,
            Self::OpenFile => AppIcon::Scripts,
            Self::CreateFile => AppIcon::FileCreate,
            Self::EditFile => AppIcon::FileEdit,
            Self::SaveFile => AppIcon::FileSave,
            Self::MoveFile => AppIcon::FileMove,
            Self::DeleteFile => AppIcon::FileDelete,
            Self::RunFile => AppIcon::RunScript,
            Self::ReleaseFile => AppIcon::FileRelease,
            Self::Connect => AppIcon::Connections,
            Self::Reconnect => AppIcon::Reconnect,
            Self::Disconnect => AppIcon::Release,
            Self::Terminal => AppIcon::Terminal,
            Self::Commit => AppIcon::Commit,
            Self::RollBack => AppIcon::RolledBack,
            Self::WaitForCommit => AppIcon::Lasts,
            Self::Catalog => AppIcon::Catalog,
            Self::Read => AppIcon::Watch,
            Self::Access => AppIcon::Access,
            Self::Deny => AppIcon::Refused,
            Self::Ask => AppIcon::Ask,
            Self::Left => AppIcon::Left,
        }
    }

    /// It takes something away (the user's rule: red): a file deleted, a
    /// connection released. Its glyph says so too (the file with its ×, the
    /// plug pulled out), and its words, so colour is never alone.
    pub fn removes(self) -> bool {
        matches!(self, Self::DeleteFile | Self::Disconnect)
    }

    /// Its words: the legend's label and the mark's accessible name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Run => "Ran a statement",
            Self::Explain => "Explained a statement",
            Self::OpenFile => "Opened a file",
            Self::CreateFile => "Created a file",
            Self::EditFile => "Edited a file",
            Self::SaveFile => "Saved a file",
            Self::MoveFile => "Moved a file",
            Self::DeleteFile => "Deleted a file",
            Self::RunFile => "Ran a file",
            Self::ReleaseFile => "Gave a file back",
            Self::Connect => "Connected",
            Self::Reconnect => "Reconnected",
            Self::Disconnect => "Released a connection",
            Self::Terminal => "Opened or named a terminal",
            Self::Commit => "Committed",
            Self::RollBack => "Rolled back",
            Self::WaitForCommit => "Waited for your decision",
            Self::Catalog => "Looked up the catalog",
            Self::Read => "Read a terminal",
            Self::Access => "Allowed",
            Self::Deny => "Denied",
            Self::Ask => "Asked you",
            Self::Left => "Left",
        }
    }

    /// The words where it didn't happen, or hasn't yet: what it is about,
    /// never [`Self::label`]'s "Rolled back" or "Committed".
    pub fn asked(self) -> &'static str {
        match self {
            Self::Run => "A statement",
            Self::Explain => "A statement's plan",
            Self::OpenFile => "Open a file",
            Self::CreateFile => "Create a file",
            Self::EditFile => "Edit a file",
            Self::SaveFile => "Save a file",
            Self::MoveFile => "Move a file",
            Self::DeleteFile => "Delete a file",
            Self::RunFile => "Run a file",
            Self::ReleaseFile => "Give a file back",
            Self::Connect => "Connect",
            Self::Reconnect => "Reconnect",
            Self::Disconnect => "Release a connection",
            Self::Terminal => "Open or name a terminal",
            Self::Commit => "Commit",
            Self::RollBack => "Roll back",
            Self::WaitForCommit => "Wait for your decision",
            Self::Catalog => "Catalog look-up",
            Self::Read => "Terminal read",
            // These are the user's answer, the question and the leaving
            // themselves: each happened.
            Self::Access | Self::Deny | Self::Ask | Self::Left => self.label(),
        }
    }
}

/// An entry's kind glyph, in the row's 1 rem column.
#[derive(IntoElement)]
pub struct KindMark {
    id: SharedString,
    kind: EntryKind,
    write: bool,
    not_run: bool,
    not_done: bool,
    deletes: bool,
}

impl KindMark {
    /// `id` is unique per mark (its row's id with a suffix).
    pub fn new(id: impl Into<SharedString>, kind: EntryKind) -> Self {
        Self { id: id.into(), kind, write: false, not_run: false, not_done: false, deletes: false }
    }

    /// A run whose statement deletes rows (DELETE, TRUNCATE, DROP): the
    /// same glyph in the red a deleted file has, over the write yellow.
    pub fn deletes(mut self, deletes: bool) -> Self {
        self.deletes = deletes;
        self
    }

    /// It never happened (denied, refused, not run): the glyph stays, in
    /// muted ink whatever its kind, so a delete that was denied never looks
    /// like one that took something away. Its name is [`EntryKind::asked`].
    pub fn not_run(mut self, not_run: bool) -> Self {
        self.not_run = not_run;
        self
    }

    /// It didn't do what its kind says (failed, still waiting or running, a
    /// COMMIT that rolled back): named [`EntryKind::asked`], its ink kept.
    pub fn not_done(mut self, not_done: bool) -> Self {
        self.not_done = not_done;
        self
    }

    /// The entry changes the database or a file (a write): the same glyph in
    /// the ochre the terminal's write bar uses. A read stays muted. The glyph
    /// never changes, so a statement that ran never looks like an edit.
    pub fn write(mut self, write: bool) -> Self {
        self.write = write;
        self
    }

    /// Its ink: red for what takes something away (a file deleted, a
    /// connection released), ochre for a write, the primary green for a run
    /// that reads, muted for any other read.
    pub fn ink(&self, cx: &App) -> gpui_kit::Hsla {
        if self.not_run {
            Tone::Muted.fg(cx)
        } else if self.kind.removes() || self.kind == EntryKind::Deny || self.deletes {
            Tone::Danger.fg(cx)
        } else if self.kind == EntryKind::Access {
            // What you allowed (the user's rule: green).
            Tone::Success.fg(cx)
        } else if self.kind == EntryKind::Terminal {
            // The violet a terminal already has on its tab (decision 10).
            Accent::TabTerminal.color(cx)
        } else if matches!(self.kind, EntryKind::SaveFile | EntryKind::Connect | EntryKind::Reconnect) {
            // Saved to disk, connected, reconnected: done and in place (the
            // user's rule: green).
            Tone::Success.fg(cx)
        } else if self.write {
            Tone::Warning.fg(cx)
        } else if matches!(self.kind, EntryKind::Run | EntryKind::RunFile) {
            // A run that only reads: the green of the toolbar's primary Run;
            // one that edits is the write yellow above.
            cx.theme().primary
        } else {
            Tone::Muted.fg(cx)
        }
    }
}

impl RenderOnce for KindMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = self.ink(cx);
        let words = if self.not_run || self.not_done { self.kind.asked() } else { self.kind.label() };
        h_flex()
            .id(self.id)
            .role(Role::Image)
            .aria_label(if self.deletes { format!("{words} (deletes)") } else if self.write { format!("{words} (write)") } else { words.to_string() })
            .test_support()
            .flex_none()
            .w(rems(1.0))
            .justify_center()
            .items_center()
            .child(Icon::new(self.kind.icon()).small().text_color(ink))
    }
}

/// The key to every kind: each family's name and its kinds, glyph and words,
/// in three columns (it is read once, then the panel needs no key).
#[derive(IntoElement)]
pub struct KindLegend {
    id: SharedString,
}

impl KindLegend {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into() }
    }
}

impl RenderOnce for KindLegend {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let id = self.id;
        let family = |family: KindFamily| {
            v_flex()
                .id(SharedString::from(format!("{id}-{}", family.name().to_lowercase())))
                .w_full()
                .pb_2()
                .child(SectionHeader::new(format!("{id}-{}-head", family.name().to_lowercase()), family.name()))
                .children(EntryKind::ALL.iter().copied().filter(move |k| k.family() == family).map(|k| {
                    h_flex()
                        .px(rems(0.875))
                        .py_1()
                        .gap_2()
                        .items_center()
                        .child(KindMark::new(format!("{id}-{k:?}"), k))
                        .child(words(k.label()).id(SharedString::from(format!("{id}-{k:?}-words"))).text_sm())
                }))
        };
        h_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .items_start()
            .child(v_flex().flex_1().child(family(KindFamily::Statements)).child(family(KindFamily::Connections)))
            .child(v_flex().flex_1().child(family(KindFamily::Files)))
            .child(v_flex().flex_1().child(family(KindFamily::Transactions)).child(family(KindFamily::Looking)).child(family(KindFamily::Access)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    /// Every kind has a glyph of its own: two kinds sharing one would read
    /// as the same thing at a glance, which is what the marks are for.
    #[test]
    fn every_kind_has_its_own_glyph_and_words() {
        use gpui_kit::assets::IconNamed as _;
        let paths: HashSet<_> = EntryKind::ALL.iter().map(|k| k.icon().path()).collect();
        assert_eq!(paths.len(), EntryKind::ALL.len(), "two kinds share a glyph");
        let words: HashSet<_> = EntryKind::ALL.iter().map(|k| k.label()).collect();
        assert_eq!(words.len(), EntryKind::ALL.len(), "two kinds share their words");
        let all: HashSet<_> = EntryKind::ALL.iter().collect();
        assert_eq!(all.len(), EntryKind::ALL.len());
    }

    /// Each family is named and none is empty, so the legend has no gap.
    #[test]
    fn every_family_has_kinds() {
        for family in KindFamily::ALL {
            assert!(EntryKind::ALL.iter().any(|k| k.family() == family), "{family:?} has no kinds");
        }
        assert!(EntryKind::ALL.iter().all(|k| KindFamily::ALL.contains(&k.family())));
    }

    /// The key lists every kind once, under its family.
    #[gpui_kit::test]
    fn the_key_words_every_kind_once(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 400., |_, _| KindLegend::new("key").into_any_element());
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            for kind in EntryKind::ALL {
                assert_eq!(labels.iter().filter(|l| l.as_str() == kind.label()).count(), 1, "{kind:?}");
            }
            for family in KindFamily::ALL {
                assert_eq!(labels.iter().filter(|l| l.as_str() == family.name()).count(), 1, "{family:?}");
            }
        });
    }

    /// A write is the same glyph in ochre, a run that reads in green; and it says
    /// so to assistive tech, since colour never carries it alone.
    #[gpui_kit::test]
    fn a_write_is_the_same_glyph_in_ochre(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let read = KindMark::new("r", EntryKind::Run);
            let write = KindMark::new("w", EntryKind::Run).write(true);
            assert_eq!(read.ink(cx), cx.theme().primary, "a run that reads is the Run button's green");
            assert_eq!(write.ink(cx), cx.theme().warning);
            assert_eq!(KindMark::new("r", EntryKind::Catalog).ink(cx), cx.theme().muted_foreground, "other reads stay muted");
        });
        let window = harness::mount(cx, |_, _| KindMark::new("w", EntryKind::Run).write(true).into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(window.find("w").label(), Some("Ran a statement (write)")));
    }

    /// What takes something away is red, whatever else it is.
    #[gpui_kit::test]
    fn a_deleted_file_and_a_released_connection_are_red(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let red = cx.theme().danger;
            for kind in [EntryKind::DeleteFile, EntryKind::Disconnect] {
                assert!(kind.removes());
                assert_eq!(KindMark::new("k", kind).ink(cx), red, "{kind:?}");
                assert_eq!(KindMark::new("k", kind).write(true).ink(cx), red, "{kind:?} stays red when it also writes");
            }
            assert_eq!(EntryKind::ALL.iter().filter(|k| k.removes()).count(), 2);
            assert_ne!(KindMark::new("k", EntryKind::EditFile).write(true).ink(cx), red);
        });
    }

    /// A denied delete never took anything away: its glyph is muted.
    #[gpui_kit::test]
    fn what_never_ran_is_muted(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let muted = cx.theme().muted_foreground;
            assert_eq!(KindMark::new("k", EntryKind::DeleteFile).not_run(true).ink(cx), muted);
            assert_eq!(KindMark::new("k", EntryKind::Connect).not_run(true).ink(cx), muted);
            assert_ne!(KindMark::new("k", EntryKind::DeleteFile).ink(cx), muted);
        });
    }

    /// A statement or file run that only reads is the primary green; one
    /// that writes is the write yellow.
    #[gpui_kit::test]
    fn a_run_that_reads_is_green_and_one_that_writes_is_yellow(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let (green, yellow) = (cx.theme().primary, cx.theme().warning);
            for kind in [EntryKind::Run, EntryKind::RunFile] {
                assert_eq!(KindMark::new("k", kind).ink(cx), green, "{kind:?} reads");
                assert_eq!(KindMark::new("k", kind).write(true).ink(cx), yellow, "{kind:?} writes");
                assert_eq!(KindMark::new("k", kind).not_run(true).ink(cx), cx.theme().muted_foreground, "{kind:?} never ran");
            }
            assert_ne!(green, yellow);
        });
    }

    /// Allowed is green, denied is red, and a not-run entry stays grey.
    #[gpui_kit::test]
    fn allowed_is_green_and_denied_is_red(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            assert_eq!(KindMark::new("k", EntryKind::Access).ink(cx), cx.theme().success);
            assert_eq!(KindMark::new("k", EntryKind::Deny).ink(cx), cx.theme().danger);
            assert_eq!(KindMark::new("k", EntryKind::Deny).not_run(true).ink(cx), cx.theme().muted_foreground);
        });
    }

    /// A terminal is the violet its tab already has.
    #[gpui_kit::test]
    fn a_terminal_is_its_tabs_violet(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            assert_eq!(KindMark::new("k", EntryKind::Terminal).ink(cx), Accent::TabTerminal.color(cx));
            assert_eq!(KindMark::new("k", EntryKind::Terminal).write(true).ink(cx), Accent::TabTerminal.color(cx));
            // A run that deletes rows is red, not the write yellow; one that
            // never ran stays muted.
            let red = cx.theme().danger;
            assert_eq!(KindMark::new("k", EntryKind::Run).write(true).deletes(true).ink(cx), red);
            assert_eq!(KindMark::new("k", EntryKind::Run).write(true).deletes(true).not_run(true).ink(cx), cx.theme().muted_foreground);
        });
    }

    /// A saved file, a connect and a reconnect are green, whatever else
    /// they are.
    #[gpui_kit::test]
    fn a_saved_file_and_a_connection_made_are_green(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let green = cx.theme().success;
            for kind in [EntryKind::Connect, EntryKind::Reconnect] {
                assert_eq!(KindMark::new("k", kind).ink(cx), green, "{kind:?}");
            }
            assert_eq!(KindMark::new("k", EntryKind::SaveFile).ink(cx), green);
            assert_eq!(KindMark::new("k", EntryKind::SaveFile).write(true).ink(cx), green, "green, not the write ochre");
            assert_ne!(KindMark::new("k", EntryKind::EditFile).write(true).ink(cx), green);
        });
    }

    /// A ROLLBACK or COMMIT that was denied, or hasn't happened, is never
    /// named as one that did.
    #[gpui_kit::test]
    fn a_mark_of_what_didnt_happen_names_what_was_asked(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(KindMark::new("denied", EntryKind::RollBack).not_run(true))
                .child(KindMark::new("failed", EntryKind::Commit).not_done(true))
                .child(KindMark::new("ran", EntryKind::RollBack))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("denied").label(), Some("Roll back"));
            assert_eq!(window.find("failed").label(), Some("Commit"));
            assert_eq!(window.find("ran").label(), Some("Rolled back"));
        });
    }

    /// The mark is an image named for its kind, in the row's 1 rem column,
    /// carrying no words of its own.
    #[gpui_kit::test]
    fn the_mark_is_a_named_image_in_a_one_rem_column(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| KindMark::new("kind", EntryKind::EditFile).into_any_element());
        harness::look(cx, window, |window, _| {
            let mark = window.find("kind");
            assert_eq!(mark.label(), Some("Edited a file"));
            assert_eq!(mark.role(), Some(Role::Image));
            let rem = window.rem_size() / px(1.);
            let b = mark.bounds();
            assert!(((b.size.width / px(1.)) - rem).abs() <= 0.5, "one rem wide");
            assert!(harness::labels(window).is_empty(), "a glyph, not words");
        });
    }
}
