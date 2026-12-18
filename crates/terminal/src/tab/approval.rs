//! An agent's write waiting for the user's OK (issue #85, canvas "Its write
//! waits for your OK, with a dry run"): on a connection where agents ask
//! before writes, the agent's input shows on its line with a card under it:
//! the dry run's outcome, Don't run (Esc) and Run it. On Production, Run it
//! asks for the connection's name. The agent's `run` tool waits for the
//! answer; this keeps the request and draws the card.

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _, DropdownButton};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, MouseButton, IntoElement as _, ParentElement as _, Pixels, Styled as _,
    Window, div, rems,
};
use jnana_db::console::{FileOp, Step};
use jnana_db::{Engine, StatementClass};

use super::TerminalTab;
use super::collab::AgentLine;

/// What an input would do, for the approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteCheck {
    /// It writes: data, schema, or a script file Jnana can't see into.
    pub writes: bool,
    /// Why it can't be dry-run, when it can't.
    pub no_dry_run: Option<String>,
}

/// How the dry run went, for the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DryRun {
    /// It ran and was rolled back: what it would change.
    RolledBack(crate::WriteReport),
    Failed(String),
    /// Not possible: why.
    NotPossible(String),
}

/// The user's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Run,
    /// Run it, and from now on let the agent write without asking, on
    /// every connection, Production too (board AC; the app stores it).
    RunAlways(jnana_db::AllowKind),
    DontRun,
}

/// Which run a card asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalKind {
    /// Production, step 1: may Jnana dry-run it? A click is enough.
    DryRun,
    /// The real run; `commits`: it runs and commits in one step.
    Real { commits: bool },
}

/// The prompt's kind (phase 19, canvas permit card). The user's call: the
/// Edit, Delete and Schema change cards are one write card ("Everything
/// should just get merged into one card, which is write access"), on every
/// connection, Production included. Code blocks too ("Separate type is not
/// needed for code block. This should also be covered under write.").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    /// Any write (UPDATE, INSERT, DELETE, TRUNCATE, CREATE, ALTER, DROP,
    /// GRANT…, a PL/SQL or DO block, a procedure call): ochre.
    Write,
}

impl PromptKind {
    /// The tag's word.
    pub fn word(self) -> &'static str {
        match self {
            PromptKind::Write => "Write",
        }
    }

    /// Its colour: the card's hairline, its tag and its Allow button.
    pub fn color(self, cx: &App) -> gpui_kit::Hsla {
        match self {
            PromptKind::Write => cx.theme().warning,
        }
    }
}

/// What the Commit bar's waiting line calls a held write (live QA D2): the
/// name the agent sent with it, else the name Jnana knows for it, else its
/// first line of SQL.
fn held_title(sent: Option<String>, known: Option<String>, sql: &str) -> String {
    sent.filter(|n| !n.trim().is_empty())
        .or(known)
        .unwrap_or_else(|| sql.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("--")).unwrap_or_default().to_string())
}

/// The card's foot line (phase 19): what Allow does, or why it waits.
/// Allow is permission to write, never to commit (canvas WR1–WR2): the
/// write commits with the agent's Autocommit, or when it sends COMMIT.
fn foot_line(dry_ask: bool, held: bool, connection: &str, agent: &str) -> String {
    match (held, dry_ask) {
        (true, _) => "Waits for your transaction: Commit or Roll back, then Allow.".into(),
        (false, true) => format!("Jnana runs it inside a transaction and rolls it back. Nothing changes in {connection}."),
        (false, false) => format!("Allow runs it. It commits with Autocommit, or when {agent} sends COMMIT."),
    }
}

/// One answer, kept as a line in the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerLine {
    pub text: String,
    pub declined: bool,
}

/// A waiting write, for the Agent page (phase 10): its step, the
/// statement, which run it asks about, whether Run it needs the name typed
/// (then it is answered in the terminal), and what its dry run showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSummary {
    pub step: Option<u32>,
    pub sql: String,
    /// The agent's name for the statement (its `name`), when it gave one.
    pub name: Option<String>,
    /// The code run's step that asked, when a code run did (17d).
    pub code_run: Option<crate::block::CodeRunStep>,
    pub kind: ApprovalKind,
    pub needs_name: bool,
    /// "Dry run: would update 3 rows. Waits for your OK."
    pub line: String,
    /// The kind the card's Always allow offers (enabled), `None` when it
    /// offers none (on Production it shows disabled: `needs_name`).
    pub offers_always: Option<jnana_db::AllowKind>,
}

/// A write waiting for the user's OK.
pub(crate) struct Approval {
    pub sql: String,
    pub step: Option<u32>,
    pub kind: ApprovalKind,
    /// Production: Run it waits for this name to be typed.
    pub confirm_name: Option<String>,
    pub typed: Option<Entity<InputState>>,
    /// The code-run step that asked (17d): the run's end closes the card.
    pub code_run: Option<crate::block::CodeRunStep>,
    /// The agent's reason: the card's one line (WC, crisp), not repeated
    /// beside the statement's title above it.
    pub reason: String,
    /// The card's Autocommit tick (WC): starts at the agent's mode in this
    /// terminal; what it shows at Allow decides that write. `None` on
    /// Production and read-only connections (no tick).
    pub tick: Option<bool>,
}

impl Approval {
    /// The card's kind: always the write card (whatever it writes, code
    /// blocks included; the same card on every connection).
    fn prompt(&self) -> PromptKind {
        PromptKind::Write
    }
}

/// The card's title and run button. Never Jnana's safety question: an
/// agent's statement is never asked one (the user's call, 16 Dec); the
/// write card or Always allow writes decides.
fn title_and_button(kind: ApprovalKind) -> (String, String) {
    match kind {
        ApprovalKind::DryRun => ("Try it first?".into(), "Dry run".into()),
        // Phase 19: one word on every kind, Production included; it runs
        // and commits.
        ApprovalKind::Real { .. } => ("Allow this write?".into(), "Allow".into()),
    }
}

/// The card's no button (13 Dec, the user's call: Deny, Always allow, Allow).
pub const DENY: &str = "Deny";
/// What the answer line says after Deny (shown in red).
const DENIED: &str = "you chose Deny";
/// Board WC: the ▾ menu's one item.
pub const ALWAYS_ALLOW_WRITES: &str = "Always allow writes";
/// The margin's words for a card's outcome (boards WC5, AN9), each with
/// its time: "Allowed · 18:40", "Always allowed · 18:41", "Denied · 18:42".
pub(super) const ALLOWED_WORD: &str = "Allowed";
pub(super) const ALWAYS_ALLOWED_WORD: &str = "Always allowed";
pub(crate) const DENIED_WORD: &str = "Denied";
/// A card or Run box whose wait ended unanswered (AN9).
pub(crate) const NO_ANSWER: &str = "Not run · no answer";

/// "{word} · 18:40", the margin's outcome words.
pub(super) fn decided(word: &str) -> String {
    format!("{word} · {}", now())
}

/// The card's tag-row title (boards WC, AN7): "Qa21Bot wants to write in
/// Shop", "Qa21Bot asks you to run this".
pub(crate) fn write_title(agent: &str, connection: &str) -> String {
    format!("{agent} wants to write in {connection}")
}
pub(crate) fn run_title(agent: &str) -> String {
    format!("{agent} asks you to run this")
}

/// The write card's tick's tooltip: what it decides for this write.
fn card_tick_tip(on: bool) -> &'static str {
    if on {
        "This write commits as it runs. Untick to keep it open until the agent sends COMMIT."
    } else {
        "This write stays open until the agent sends COMMIT. Tick to commit it as it runs."
    }
}

/// A button's key hint ("↵", "Esc"), faded beside its label.
fn key_hint(key: &'static str) -> gpui_kit::Div {
    div().ml(rems(0.4667)).opacity(0.72).text_size(rems(0.7333)).child(key)
}

/// The write colour's filled button (Allow, Run): dark ink on it in dark,
/// white in light. The custom variant rests at a 20 % tint, which read as
/// disabled (live QA, 13 Dec): callers fill it solid while enabled.
fn write_variant(color: gpui_kit::Hsla, cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    let ink = if theme.is_dark() { theme.background } else { theme.primary_foreground };
    ButtonCustomVariant::new(cx).color(color).foreground(ink).hover(color.opacity(0.9)).active(color.opacity(0.8))
}

/// The card's box (the write card and the Run box share it, WC and AN7):
/// the write colour's hairline border on the popover surface.
fn card_box(line: gpui_kit::Hsla, dashed: bool, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    v_flex()
        .mt(rems(0.5333))
        .max_w(rems(50.6667))
        .flex_1()
        .min_w_0()
        .font_family(theme.font_family.clone())
        .text_size(rems(0.8667))
        .line_height(rems(1.3333))
        .rounded(rems(0.5333))
        .border_1()
        .border_color(line)
        .when(dashed, |d| d.border_dashed())
        .bg(theme.popover)
        .overflow_hidden()
}

/// The card's tag row: the tag, the one title, and the Autocommit tick at
/// its end when there is one.
fn card_header(tag: AnyElement, title: String, tick: Option<AnyElement>, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .px(rems(0.9333))
        .pt(rems(0.6667))
        .pb(rems(0.4))
        .child(tag)
        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(title.clone()).test_text(title))
        .children(tick.map(|t| div().flex_none().child(t)))
}

/// The card's foot: a hairline, one muted line (the agent's reason,
/// truncated), then the buttons the caller adds.
fn card_footer(text: String, line: gpui_kit::Hsla, dashed: bool, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .mx(rems(0.9333))
        .pt(rems(0.5333))
        .pb(rems(0.6667))
        .border_t_1()
        .border_color(line)
        .when(dashed, |d| d.border_dashed())
        .text_size(rems(0.8))
        .text_color(theme.muted_foreground)
        .child(div().flex_1().min_w_0().truncate().child(text.clone()).test_text(text))
}

/// "17:21", for answer lines.
pub(super) fn now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// A failed block's message for the agent: the database's own error line
/// ("ORA-03405: …"), not SQL*Plus's "ERROR at line 1:" header, the echoed
/// statement or its `*` marker. Among `lines` (the block's error lines),
/// the first with an error code (`ORA-`, `PLS-`, `SP2-`, …), else the first
/// that isn't a header, a marker or blank.
pub(crate) fn failure_line<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    fn header(t: &str) -> bool {
        t.strip_prefix("ERROR at line ").and_then(|r| r.strip_suffix(':')).is_some_and(|n| n.trim().chars().all(|c| c.is_ascii_digit()))
    }
    fn coded(t: &str) -> bool {
        let Some((code, _)) = t.split_once(':') else { return false };
        let Some((prefix, digits)) = code.split_once('-') else { return false };
        (2..=4).contains(&prefix.len()) && prefix.chars().all(|c| c.is_ascii_uppercase()) && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
    }
    let kept: Vec<&str> = lines.map(str::trim).filter(|t| !t.is_empty() && !header(t) && !t.chars().all(|c| c == '*' || c.is_whitespace())).collect();
    kept.iter().find(|t| coded(t)).or(kept.first()).map(|t| t.to_string())
}

/// The answer line of an approval withdrawn because `why`, at `time`.
fn cancelled_line(why: &str, time: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    format!("Not run. Cancelled: {why} · {time}")
}

/// The line of an agent's held write (it waited on your transaction, so it
/// sits under your block) withdrawn because `why` (QA Run 3, D7): whose
/// write it was and its name, never read as your write's outcome.
/// "Qa19Bot's “Bump row 3” not run: its code run ended · 19:43".
fn held_cancelled_line(agent: &str, name: Option<&str>, why: &str, time: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    let why = why.strip_prefix("the agent's ").map(|r| format!("its {r}")).unwrap_or_else(|| why.to_string());
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => format!("{agent}'s “{name}” not run: {why} · {time}"),
        None => format!("{agent}'s write not run: {why} · {time}"),
    }
}

/// What [`TerminalTab::dry_run_outcome`] says of a dry run still running
/// when the agent's wait ended.
pub const DRY_RUN_RUNNING: &str = "The dry run is still running, so nothing was run for real yet; wait for it, or stop it.";

/// The statements `sql` has on `engine`; a last statement without its
/// terminator counts (the caller passes the agent's SQL with its final `;`
/// trimmed). A PL/SQL block ends at its `/`.
pub(crate) fn statement_count(sql: &str, engine: Engine) -> usize {
    let mut console = jnana_db::console::Console::new(engine);
    // SQL*Plus keeps an unterminated last statement in its buffer, even in
    // a script: a `/` line runs it (a SQL statement or a PL/SQL block).
    let ended = if engine == Engine::Oracle && console.completeness(sql) == jnana_db::console::Completeness::NeedMore {
        format!("{sql}\n/")
    } else {
        sql.to_string()
    };
    console.parse_script(&ended).iter().filter(|s| matches!(s, Step::Sql { .. })).count()
}

/// Why dry-run block `b` of the agent's `sql` proves nothing, when it ran
/// fewer of the agent's statements than `sql` has (the lines Jnana added
/// don't count), or `sql` has none.
pub(crate) fn dry_run_short(sql: &str, engine: Engine, b: &crate::Block) -> Option<String> {
    let norm = |s: &str| s.trim().trim_end_matches(';').trim().to_ascii_lowercase();
    let added: Vec<String> = b.agent.as_ref().map(|a| a.added.iter().map(|s| norm(s)).collect()).unwrap_or_default();
    let ran = b.statements.iter().filter(|s| !added.contains(&norm(s))).count();
    let expected = statement_count(sql, engine);
    if expected == 0 {
        Some("The dry run found no complete statement to run, so it shows nothing.".into())
    } else if ran < expected {
        Some(format!(
            "The dry run ran {ran} of the {expected} statement{} in the input, so it shows nothing; check how the input ends (a PL/SQL block ends with a line holding only /).",
            if expected == 1 { "" } else { "s" }
        ))
    } else {
        None
    }
}

fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql => "MySQL",
        Engine::Oracle => "Oracle",
    }
}

impl TerminalTab {
    /// Whether `text` writes, and whether a dry run can show what it would
    /// change (a transaction around it, rolled back).
    pub fn check_writes(&self, text: &str, _cx: &App) -> WriteCheck {
        let engine = self.engine();
        let steps = self.console.clone().parse(text);
        let mut writes = false;
        let mut why: Option<String> = None;
        for step in &steps {
            match step {
                Step::Sql { text, .. } | Step::Watch { text, .. } => match jnana_db::safety::classify(text, engine) {
                    StatementClass::Write => writes = true,
                    StatementClass::Ddl => {
                        writes = true;
                        if engine != Engine::Postgres {
                            why.get_or_insert(format!(
                                "{} commits as it runs on {}",
                                jnana_db::gate::implicit_commit_verb(text),
                                engine_name(engine)
                            ));
                        }
                    }
                    StatementClass::Transaction => {
                        why.get_or_insert("it starts or ends a transaction itself".into());
                    }
                    StatementClass::Read | StatementClass::Session => {}
                },
                Step::File(FileOp::Execute { .. } | FileOp::ReadData { .. }) => {
                    writes = true;
                    why.get_or_insert("it runs a file, which Jnana can't look into".into());
                }
                _ => {}
            }
        }
        // Inside an open transaction the dry run is wrapped in a savepoint
        // (14e), so an open transaction is no reason to skip it.
        WriteCheck { writes, no_dry_run: why }
    }

    /// Shows the agent's `text` on its line with a card under it: the ask
    /// to dry-run it (Production, step 1), or to run it for real.
    /// `confirm_name`: Production, where the real run needs the name typed.
    #[allow(clippy::too_many_arguments)]
    pub fn ask_approval(
        &mut self,
        text: &str,
        // Board WC: the card's one line (the agent's line above shows only
        // the statement's title).
        reason: &str,
        step: Option<u32>,
        kind: ApprovalKind,
        confirm_name: Option<String>,
        // Board AN5: the agent working in your own terminal (no `agent`
        // here): the card and the block are that agent's.
        guest: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.agent.is_none() && guest.is_none() {
            return Err("not an agent's terminal".into());
        }
        if self.collab.approval.is_some() {
            return Err("the user hasn't answered your last write yet".into());
        }
        self.collab.card_guest = guest.filter(|_| self.agent.is_none()).map(str::to_string);
        // Only the real run asks for the name.
        let confirm_name = confirm_name.filter(|_| matches!(kind, ApprovalKind::Real { .. }));
        let typed = confirm_name.as_ref().map(|name| {
            let placeholder = format!("Type {name} to allow");
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        });
        if let Some(typed) = &typed {
            cx.observe(typed, |_, _, cx| cx.notify()).detach();
            // The name goes here, not into the prompt.
            typed.update(cx, |s, cx| s.focus(window, cx));
        }
        // Shown whole: the card asks about it now.
        self.collab.line = Some(AgentLine::new(text.trim_end().to_string(), None));
        // WC: the tick starts at the agent's mode here; none where the
        // prompt has none (Production, read-only).
        let agent = self.card_agent().unwrap_or_default();
        if !agent.is_empty() {
            self.pin_agent_autocommit(&agent, cx);
        }
        let tick = (matches!(kind, ApprovalKind::Real { .. }) && self.shows_autocommit_tick(cx)).then(|| self.agent_autocommit(&agent, cx));
        self.collab.approval = Some(Approval {
            sql: text.trim_end().to_string(),
            step,
            kind,
            confirm_name,
            typed: typed.clone(),
            code_run: self.collab.code_run.clone(),
            reason: reason.trim().to_string(),
            tick,
        });
        self.collab.approval_answer = None;
        self.collab.card_autocommit = None;
        self.collab.tick_for_next_run = None;
        // While the card waits the prompt line is hidden (WC, AN): the keys
        // go to the card (↵ Allow, ⌘↵ Always allow writes, Esc Deny), so a
        // focused prompt hands its focus to the tab.
        if typed.is_none() && self.prompt_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        self.follow(cx);
        cx.notify();
        Ok(())
    }

    /// What the write card's Autocommit tick showed when the user answered
    /// Allow or Always allow (WC: it decided whether that write committed
    /// at once); `None` when the card had no tick (Production, read-only)
    /// or was denied. Readable after the card goes, until the next card.
    pub fn card_autocommit(&self) -> Option<bool> {
        self.collab.card_autocommit
    }

    /// Whether this connection shows an Autocommit tick at all: not on
    /// Production (it always confirms) nor a read-only connection.
    pub(super) fn shows_autocommit_tick(&self, cx: &App) -> bool {
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|p| !p.read_only && p.autocommit_tick().is_some())
    }

    /// Whether the prompt's editor has the keyboard.
    pub(super) fn prompt_focused(&self, window: &Window, cx: &App) -> bool {
        use gpui_kit::Focusable as _;
        self.editor.read(cx).focus_handle(cx).contains_focused(window, cx)
    }

    /// ↵ while a card waits: Allow on the write card, Run on the Run box.
    pub(super) fn on_card_allow(&mut self, _: &crate::CardAllow, window: &mut Window, cx: &mut Context<Self>) {
        if self.collab.approval.is_some() {
            self.answer_approval(true, cx);
        } else if self.collab.ask.is_some() {
            self.answer_ask(true, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// ⌘↵ while the write card waits: Always allow writes (its ▾ menu).
    /// Elsewhere it is the usual ⌘↵.
    pub(super) fn on_card_always(&mut self, _: &crate::CardAlwaysAllow, _: &mut Window, cx: &mut Context<Self>) {
        if self.collab.approval.is_some() {
            self.answer_always(cx);
        } else {
            cx.propagate();
        }
    }

    /// The waiting card's tick, flipped by the user.
    pub(super) fn set_card_tick(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(a) = self.collab.approval.as_mut()
            && a.tick.is_some()
        {
            a.tick = Some(on);
            cx.notify();
        }
    }

    /// Whether a card (the write card or the Run box) waits: the prompt
    /// line's Autocommit tick moves into it (WC, AN7).
    pub fn card_waits(&self) -> bool {
        self.collab.approval.is_some() || self.collab.ask.is_some()
    }

    /// Phase 19 (option 3): one connection holds one transaction, so while
    /// yours is open here the agent's real run waits: its card's Allow is
    /// off until you Commit or Roll back.
    pub fn approval_held(&self, cx: &App) -> bool {
        // Not the agent's own transaction (its BEGIN): its writes go in it.
        self.collab.approval.as_ref().is_some_and(|a| matches!(a.kind, ApprovalKind::Real { .. })) && self.txn(cx).is_some() && self.agent_own_txn().is_none()
    }

    /// 13 Dec (one prompt): the agent's write `sql` waits for your open
    /// transaction to end, with no card; the Commit bar says so, by `name`
    /// (the one the agent sent) when it has one.
    pub fn hold_write(&mut self, sql: &str, name: Option<String>, cx: &mut Context<Self>) {
        self.collab.held_write = Some(sql.to_string());
        self.collab.held_write_name = name.filter(|n| !n.trim().is_empty());
        self.collab.held_write_run = self.collab.code_run.clone();
        cx.notify();
    }

    /// The held write stops waiting (your transaction ended, or it was
    /// cancelled or timed out).
    pub fn release_held_write(&mut self, cx: &mut Context<Self>) {
        self.collab.held_write_name = None;
        self.collab.held_write_run = None;
        if self.collab.held_write.take().is_some() {
            cx.notify();
        }
    }

    /// The held write is withdrawn (`why`: "the agent's code run ended"):
    /// the Commit bar's waiting line goes at once, the terminal says it
    /// wasn't run, and the app's wait for your transaction sees it gone and
    /// answers cancelled (it never runs or gets a card later). Its SQL, if
    /// one was held.
    pub fn withdraw_held_write(&mut self, why: &str, cx: &mut Context<Self>) -> Option<String> {
        let sql = self.collab.held_write.take()?;
        let name = self.collab.held_write_name.take();
        self.collab.held_write_run = None;
        self.collab.line = None;
        // QA Run 3, D7: the line sits under your write's block (where the
        // held write waited), so it names whose write didn't run.
        let text = held_cancelled_line(&self.held_write_agent(), name.as_deref(), why, &now());
        self.add_answer(AnswerLine { text, declined: true });
        cx.notify();
        Some(sql)
    }

    /// Whether an agent's write waits on your transaction (no card).
    pub fn holds_write(&self) -> bool {
        self.collab.held_write.is_some()
    }

    /// The write held on your transaction, for the Agent panel's waiting
    /// row: its SQL, the name the agent sent, and the code run's step that
    /// asked (QA P20-5).
    pub fn held_write_summary(&self) -> Option<(String, Option<String>, Option<crate::block::CodeRunStep>)> {
        let sql = self.collab.held_write.clone()?;
        Some((sql, self.collab.held_write_name.clone(), self.collab.held_write_run.clone()))
    }

    /// Whether block `id` (a dry run) still runs: the agent's wait ended
    /// first, so the answer is `running` (with stop), not a failure.
    pub fn dry_run_running(&self, id: u64) -> bool {
        self.blocks.iter().any(|b| b.id == id && b.mark == crate::Mark::Running)
    }

    /// How the dry run in block `id` of the agent's `sql` went.
    pub fn dry_run_outcome(&self, id: u64, sql: &str) -> DryRun {
        let Some(b) = self.blocks.iter().find(|b| b.id == id) else { return DryRun::Failed("The dry run didn't finish.".into()) };
        match b.mark {
            // A dry run that ran fewer of the agent's statements than its
            // input has (a PL/SQL block cut off by a wrong terminator ran
            // nothing) showed nothing: never an OK for the real run.
            crate::Mark::Ok if let Some(why) = dry_run_short(sql, self.engine(), b) => DryRun::Failed(why),
            crate::Mark::Ok => DryRun::RolledBack(crate::WriteReport::of_block(b, sql, self.engine())),
            // The wait ended first: the dry run goes on (never an OK, and
            // not "It failed."). The caller answers it as running.
            crate::Mark::Running => DryRun::Failed(DRY_RUN_RUNNING.into()),
            _ => DryRun::Failed(
                failure_line(b.lines.iter().filter(|l| matches!(l.kind, crate::LineKind::Error | crate::LineKind::Refused)).map(|l| l.text.as_str()))
                    .unwrap_or_else(|| "It failed.".into()),
            ),
        }
    }

    /// The answer to the last approval, once given.
    pub fn approval_answer(&self) -> Option<ApprovalAnswer> {
        self.collab.approval_answer
    }

    /// The waiting write, for the Agent page.
    pub fn approval_summary(&self) -> Option<ApprovalSummary> {
        let a = self.collab.approval.as_ref()?;
        let line = match (&a.kind, self.collab.last_dry.as_ref()) {
            (ApprovalKind::DryRun, _) => "Runs in a transaction, then rolls back.".to_string(),
            (_, Some(DryRun::RolledBack(r))) => match r.rows {
                Some(n) => format!("Dry run: {}. Waits for your OK.", crate::write_report::rows_word(n)),
                None => "Dry run done. Waits for your OK.".to_string(),
            },
            (_, Some(DryRun::Failed(_))) => "Its dry run failed. Waits for your answer.".to_string(),
            _ => "Waits for your Allow.".to_string(),
        };
        // The agent's name for it, as its line and its denied block show it.
        let name = self.collab.line.as_ref().and_then(|l| l.title.clone()).or_else(|| self.approval_name(&a.sql)).filter(|n| !n.trim().is_empty());
        Some(ApprovalSummary { step: a.step, sql: a.sql.clone(), name, code_run: a.code_run.clone(), kind: a.kind, needs_name: a.confirm_name.is_some(), line, offers_always: match self.always_offer_for(a) {
            super::allow::AlwaysOffer::Offer(kind) => Some(kind),
            _ => None,
        } })
    }

    /// Whether an approval waits.
    pub fn awaits_approval(&self) -> bool {
        self.collab.approval.is_some() || self.collab.held_write.is_some()
    }

    /// The agent stopped waiting (no answer in time): the card goes, and
    /// nothing runs. Its statement stays as the agent's block, struck,
    /// "⊘ Not run · no answer" (AN9), and the prompt is back.
    pub fn withdraw_approval(&mut self, cx: &mut Context<Self>) {
        self.withdraw_with(format!("Not run. No answer in 10 minutes · {}", now()), NO_ANSWER.to_string(), cx);
    }

    /// The approval is withdrawn for another reason than the wait (the
    /// agent cancelled it, its session ended): the card's statement says
    /// "⊘ Not run · {why}"; a held write (no card) keeps its line under
    /// your block.
    pub fn withdraw_approval_because(&mut self, why: &str, cx: &mut Context<Self>) {
        // QA Run 3, D7: a held write (it waited on your transaction, under
        // your block) is named, so the line can't read as your write's.
        let text = match (&self.collab.held_write, &self.collab.approval) {
            (Some(_), None) => held_cancelled_line(&self.held_write_agent(), self.collab.held_write_name.as_deref(), why, &now()),
            _ => cancelled_line(why, &now()),
        };
        // Run 7 (B2): by its registered name, never "the agent".
        let who = self.held_write_agent();
        let why = why.trim().trim_end_matches('.');
        let why = match why.strip_prefix("the agent ") {
            Some(rest) => format!("{who} {rest}"),
            None => why.to_string(),
        };
        self.withdraw_with(text, format!("Not run · {why}"), cx);
    }

    /// Whose held write or card it is, by the name the agent registered
    /// ("Qa19Bot"), never its client's ("Claude Code"; live re-check of D7)
    /// nor "The agent" (Run 7, B2): this terminal's agent, the card's guest,
    /// else the agent of the latest agent block here.
    pub(super) fn held_write_agent(&self) -> String {
        self.card_agent_shown()
            .or_else(|| self.blocks.iter().rev().filter_map(|b| b.agent.as_ref()).next().map(|a| self.shown_agent_name(&a.name)))
            .or_else(|| self.identity.guests.values().next().cloned())
            .unwrap_or_else(|| "Agent".into())
    }

    /// Ends a held write with `held_text` (its line under your block) and
    /// a waiting card with `decided` (its statement's block state, WC5).
    fn withdraw_with(&mut self, held_text: String, decided: String, cx: &mut Context<Self>) {
        let held = self.collab.held_write.take().is_some();
        if held {
            self.collab.held_write_name = None;
            self.collab.held_write_run = None;
        }
        let card = self.collab.approval.take();
        if let Some(a) = card.as_ref() {
            self.push_card_block(a, decided, cx);
            self.collab.refocus_prompt = true;
        } else if held {
            self.add_answer(AnswerLine { text: held_text, declined: true });
        }
        if card.is_some() || held {
            self.collab.line = None;
            cx.notify();
        }
    }

    fn can_run_approved(&self, cx: &App) -> bool {
        if self.approval_held(cx) {
            return false;
        }
        match self.collab.approval.as_ref() {
            Some(a) => match (&a.confirm_name, &a.typed) {
                (Some(name), Some(typed)) => typed.read(cx).value().trim() == name.as_str(),
                _ => true,
            },
            None => false,
        }
    }

    pub(super) fn add_answer(&mut self, line: AnswerLine) {
        // An earlier answer whose run never came stays where it was given.
        let after = self.blocks.last().map(|b| b.id);
        if let Some(waiting) = self.collab.pending_answer.take() {
            self.collab.answers.push((after, waiting));
        }
        self.collab.answers.push((after, line));
    }

    /// The agent's block `id` starts: the answer that let it run goes
    /// under it.
    pub(super) fn place_pending_answer(&mut self, id: u64) {
        if let Some(line) = self.collab.pending_answer.take() {
            self.collab.answers.push((Some(id), line));
        }
    }

    /// Dry run / Run it / Run and commit, or Don't run (Esc). The real run
    /// on Production needs the name. The answer stays as one line.
    pub fn answer_approval(&mut self, run: bool, cx: &mut Context<Self>) {
        self.answer_approval_as(run, false, cx);
    }

    /// Always allow: run it, and the agent writes here without asking from
    /// now on (the app changes the connection's access).
    pub fn answer_always(&mut self, cx: &mut Context<Self>) {
        self.answer_approval_as(true, true, cx);
    }

    fn answer_approval_as(&mut self, run: bool, always: bool, cx: &mut Context<Self>) {
        if self.collab.approval.is_none() || (run && !self.can_run_approved(cx)) {
            return;
        }
        let always = match self.collab.approval.as_ref().map(|a| self.always_offer_for(a)) {
            Some(super::allow::AlwaysOffer::Offer(kind)) if always => Some(kind),
            _ => None,
        };
        let Some(a) = self.collab.approval.take() else { return };
        self.collab.approved_code_run = a.code_run.clone().filter(|_| run).map(|r| (a.step, r));
        self.collab.approval_answer = Some(match (run, always) {
            (false, _) => ApprovalAnswer::DontRun,
            (true, Some(kind)) => ApprovalAnswer::RunAlways(kind),
            (true, None) => ApprovalAnswer::Run,
        });
        // Boards WC, AN (the user, 16 Dec): once answered the card goes and
        // keeps nothing; the outcome is the block's own margin ("Allowed ·
        // 18:40", "Always allowed · 18:41", "⊘ Denied · 18:42"), and the
        // prompt comes back.
        let real = matches!(a.kind, ApprovalKind::Real { .. });
        if run {
            // The tick as it showed decides this write (WC).
            self.collab.card_autocommit = a.tick.filter(|_| real);
            self.collab.tick_for_next_run = a.tick.filter(|_| real);
            if real {
                self.collab.pending_decided = Some(decided(if always.is_some() { ALWAYS_ALLOWED_WORD } else { ALLOWED_WORD }));
            }
        } else {
            // Live QA (13 Dec): the denied statement stays as the agent's
            // own block, struck through.
            self.push_card_block(&a, decided(DENIED_WORD), cx);
        }
        self.collab.refocus_prompt = true;
        // The agent's line goes; its run (dry or real) draws the block.
        self.collab.line = None;
        cx.notify();
    }

    /// The card's agent line: the statement's name and the agent's reason,
    /// as on its block (live QA 13 Dec: a denied write kept neither).
    pub fn label_approval_line(&mut self, title: Option<String>, reason: &str, cx: &mut Context<Self>) {
        if let Some(line) = self.collab.line.as_mut() {
            line.title = title.filter(|t| !t.trim().is_empty());
            line.reason = Some(reason.to_string()).filter(|r| !r.trim().is_empty());
            cx.notify();
        }
    }

    /// The card's statement that never ran (denied, or its wait ended), as
    /// the agent's block: its name, reason and step as its line showed
    /// them, struck through, its margin saying `decided`.
    fn push_card_block(&mut self, a: &Approval, decided: String, cx: &mut Context<Self>) {
        let line = self.collab.line.as_ref();
        let reason = line.and_then(|l| l.reason.clone()).filter(|r| !r.is_empty()).unwrap_or_else(|| a.reason.clone());
        let title = line.and_then(|l| l.title.clone()).or_else(|| self.approval_name(&a.sql));
        self.push_unrun_block(None, &a.sql, title, reason, a.step, a.code_run.clone(), decided, cx);
    }

    /// The agent a card is for (its program's name): this terminal's, or
    /// the one working in your own terminal (AN5).
    pub(super) fn card_agent(&self) -> Option<String> {
        self.agent.as_ref().map(|a| a.name.to_string()).or_else(|| self.collab.card_guest.clone())
    }

    /// The name a card shows: this terminal's agent's registered name, or
    /// the guest's.
    pub(super) fn card_agent_shown(&self) -> Option<String> {
        self.agent_display_name().or_else(|| self.collab.card_guest.as_deref().map(|g| self.shown_agent_name(g)))
    }

    /// An agent's statement that was asked about and never sent (a denied
    /// write, a card or Run box whose wait ended): a block of its own,
    /// struck through, its margin saying `decided` (WC5, AN9). `who`: the
    /// guest agent that asked, else the card's agent.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_unrun_block(
        &mut self,
        who: Option<String>,
        sql: &str,
        title: Option<String>,
        reason: String,
        step: Option<u32>,
        code_run: Option<crate::block::CodeRunStep>,
        decided: String,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = who.or_else(|| self.card_agent()) else { return };
        // Its registered name: this terminal's agent's (17i), or the guest's
        // as the app gave it (Run 7, B2).
        let display = match self.agent.is_some() {
            true => self.agent_display_name(),
            false => self.guest_name(&agent),
        }
        .filter(|d| *d != agent);
        let id = self.next_block;
        self.next_block += 1;
        let mut b = crate::Block::new(id, self.native_prompt(cx), sql.trim_end().to_string());
        b.mark = crate::block::Mark::Cancelled;
        b.denied = true;
        b.decided = Some(decided);
        b.run_by = crate::block::RunBy::Agent;
        b.at = Some(self.block_at(cx));
        b.name = title.filter(|t| !t.is_empty()).map(|text| crate::block::BlockName { text, by: crate::block::NameBy::Agent(agent.clone()), was: None });
        b.agent = Some(crate::block::BlockAgent {
            name: agent,
            reason,
            step,
            from_history: false,
            dry_run: false,
            approved: None,
            added: Vec::new(),
            always_allowed: None,
            sent_by: None,
            code_run,
            display,
            autocommit: None,
        });
        self.blocks.push(b);
        self.save(cx);
    }

    /// What the card offers as Always allow for approval `a`: the kind its
    /// statement is (one kind only), on every connection (Production
    /// too), never on the dry-run question.
    pub(super) fn always_offer_for(&self, a: &Approval) -> super::allow::AlwaysOffer {
        let kind = jnana_db::AllowKind::of_script(&a.sql, self.engine());
        super::allow::always_offer(matches!(a.kind, ApprovalKind::DryRun), self.agent.as_ref().map(|g| g.ask_writes), kind)
    }

    /// The user's answers after block `id` (`None`: before the first).
    pub(super) fn render_answers(&self, after: Option<u64>, line_h: Pixels, cx: &Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        self.collab
            .answers
            .iter()
            .filter(|(a, _)| *a == after)
            .map(|(_, l)| {
                let _ = line_h;
                // Phase 18: a quiet meta line in the body's column.
                h_flex()
                    .gap_3()
                    .px_4()
                    .pb_2()
                    .when(!self.narrow(), |d| d.child(super::view::margin_column(theme)))
                    .child(
                        h_flex()
                            .gap_2()
                            .font_family(theme.font_family.clone())
                            .text_size(rems(0.8))
                            .text_color(theme.muted_foreground)
                            // Phase 19: "you chose Deny" in red; a
                            // withdrawn card (no answer, cancelled) muted.
                            .child({
                                let refused = l.declined && l.text.contains(DENIED);
                                let c = if refused { theme.danger } else if l.declined { theme.muted_foreground } else { theme.success };
                                div().text_color(c).child(if l.declined { "⊘" } else { "✓" })
                            })
                            .child(div().text_color(if l.declined && l.text.contains(DENIED) { theme.danger } else { theme.foreground }).child(l.text.clone())),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The name of the write an approval is about: its dry run's (the
    /// user's, if they renamed it), else the one the agent sent. The Commit
    /// bar says it when the write waits on your transaction.
    pub(super) fn approval_name(&self, sql: &str) -> Option<String> {
        let key = crate::tab::sql_key(&crate::names::strip_names(sql));
        self.collab.dry_named.get(&key).map(|n| n.text.clone()).or_else(|| self.collab.mark.names.first().map(|n| crate::names::clean(n))).filter(|n| !n.is_empty())
    }

    /// The write that waits on your open transaction: its name, else its
    /// first line (for the Commit bar's waiting line).
    pub(super) fn held_write_title(&self, cx: &App) -> Option<String> {
        let (sql, sent) = match &self.collab.held_write {
            Some(sql) if self.txn(cx).is_some() => (sql, self.collab.held_write_name.clone()),
            _ if self.approval_held(cx) => (&self.collab.approval.as_ref()?.sql, None),
            _ => return None,
        };
        Some(held_title(sent, self.approval_name(sql), sql))
    }

    /// The card under the agent's line.
    pub(super) fn render_approval(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let a = self.collab.approval.as_ref()?;
        let name = self.card_agent_shown()?;
        let theme = cx.theme();
        let connection = a.confirm_name.clone().unwrap_or_else(|| self.connection_name(cx));
        // Phase 19 (canvas permit card): the card asks only who, what kind
        // and where. The statement, its name and step are on the agent's
        // line above it; the dry run's outcome is in the agent's block.
        let dry_ask = matches!(a.kind, ApprovalKind::DryRun);
        let held = self.approval_held(cx);
        let kind = a.prompt();
        // One colour per card: the hairline, the tag and Allow. A dry-run
        // question is grey and dashed.
        let color = if dry_ask { theme.muted_foreground } else { kind.color(cx) };
        let line = if dry_ask { theme.border } else { color.opacity(0.5) };
        let (_, button) = title_and_button(a.kind);
        // Board WC (crisp): the tag, one title, and the Autocommit tick at
        // the row's end (not on Production or read-only).
        let title = if dry_ask { format!("{name} wants to try a write first on {connection}") } else { write_title(&name, &connection) };
        let tag = if dry_ask {
            super::view::tag("Dry run", color, None, true, theme)
        } else {
            super::view::tag(kind.word(), color, Some(color.opacity(if theme.is_dark() { 0.16 } else { 0.12 })), false, theme)
        };
        let tick = a.tick.map(|on| {
            Checkbox::new("approval-autocommit")
                .label("Autocommit")
                .checked(on)
                .small()
                .tooltip(card_tick_tip(on))
                .on_change(cx.listener(|this, v: &bool, _, cx| this.set_card_tick(*v, cx)))
                .into_any_element()
        });
        let header = card_header(tag, title, tick, theme);
        let mut rows: Vec<AnyElement> = Vec::new();
        if let (Some(typed), Some(want)) = (a.typed.clone(), a.confirm_name.clone()) {
            rows.push(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_none().text_color(theme.muted_foreground).child("Type"))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(want))
                    .child(div().flex_none().text_color(theme.muted_foreground).child("to allow"))
                    .child(div().w(rems(13.3333)).child(Input::new(&typed).small()))
                    .into_any_element(),
            );
        }
        let body = v_flex().gap(rems(0.2667)).px(rems(0.9333)).pb(rems(0.5333)).children(rows);
        let ok = self.can_run_approved(cx);
        let offer = self.always_offer_for(a);
        // Always allow writes (code blocks too): never on the dry-run question
        // or while your transaction holds it (Production alike).
        let always_kind = match offer {
            super::allow::AlwaysOffer::Offer(k) if !held => Some(k),
            _ => None,
        };
        // Board WC (crisp): one line, the agent's reason (truncated); why it
        // waits while your transaction holds it, or the dry run's promise.
        let foot = match (held, dry_ask) {
            (false, false) => a.reason.clone(),
            _ => foot_line(dry_ask, held, &connection, &name),
        };
        // 16 Dec (the user's call): Deny (Esc), then one kit DropdownButton,
        // Allow (↵) with ▾ "Always allow writes ⌘↵". Deny keeps its red
        // outline; Allow is the write colour.
        let deny = Button::new("approval-decline")
            .outline()
            .small()
            .label(DENY)
            .child(key_hint("Esc"))
            .text_color(theme.danger)
            .border_color(theme.danger.opacity(0.6))
            .on_click(cx.listener(|this, _, _, cx| this.answer_approval(false, cx)));
        let run = Button::new("approval-run").small().label(button).child(key_hint("↵")).disabled(!ok);
        let run = if dry_ask { run.primary() } else { run.custom(write_variant(color, cx)).when(ok, |b| b.bg(color)) };
        let run = run.on_click(cx.listener(|this, _, _, cx| this.answer_approval(true, cx)));
        let allow: AnyElement = match always_kind {
            Some(_) => {
                let focus = self.focus.clone();
                // QA run 24 (4b): the plain Allow (↵) allows this once and
                // carries no tooltip: the Always-allow copy described it to
                // a screen reader as a standing permission. The ▾ is named
                // "Always allow writes" (its accessibility label).
                DropdownButton::new("approval-allow")
                    .button(run)
                    .small()
                    .disabled(!ok)
                    .menu_accessibility_label(ALWAYS_ALLOW_WRITES)
                    .dropdown_menu(move |menu, _, _| menu.action_context(focus.clone()).menu(ALWAYS_ALLOW_WRITES, Box::new(crate::CardAlwaysAllow)))
                    .into_any_element()
            }
            None => run.into_any_element(),
        };
        let footer = card_footer(foot, line, dry_ask, theme).child(deny).child(allow);
        Some(
            h_flex()
                .id("terminal-approval")
                .test_support()
                // A click in the card stays in it (the transcript's click
                // focuses the prompt).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .items_start()
                .gap_3()
                .px_4()
                .pb_3()
                // The margin: the agent, and that it waits on you, unless
                // its line above already says so (canvas Permissions 2; live
                // QA 13 Dec: "Waiting for you" twice).
                .map(|d| match (self.agent_line().is_some(), self.narrow()) {
                    (true, true) => d,
                    (true, false) => d.child(super::view::margin_column(theme)),
                    (false, _) => d.child(self.card_margin("terminal-card-agent", &name, true, cx)),
                })
                .child(card_box(line, dry_ask, theme).child(header).child(body).child(footer))
                .into_any_element(),
        )
    }

    /// The Run box (board AN7): ask_to_run's request, under the statement
    /// in your prompt, in the write card's own box: the "Run" tag, "{agent}
    /// asks you to run this", your Autocommit tick at the row's end (it is
    /// your run), the reason, and Run ↵ alone (Esc does nothing; leaving it
    /// is the no). Gone once it is run or its wait ends.
    pub(super) fn render_run_box(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let ask = self.ask()?;
        let name = self.agent_display_name().or_else(|| ask.guest.as_deref().map(|g| self.shown_agent_name(g)))?;
        let theme = cx.theme();
        let color = PromptKind::Write.color(cx);
        let line = color.opacity(0.5);
        let tag = super::view::tag("Run", color, Some(color.opacity(if theme.is_dark() { 0.16 } else { 0.12 })), false, theme);
        let header = card_header(tag, run_title(&name), self.render_autocommit(cx), theme);
        let run = Button::new("ask-run")
            .small()
            .label("Run")
            .child(key_hint("↵"))
            .custom(write_variant(color, cx))
            .bg(color)
            .on_click(cx.listener(|this, _, window, cx| this.answer_ask(true, window, cx)));
        let footer = card_footer(ask.reason.clone(), line, false, theme).child(run);
        Some(
            h_flex()
                .id("terminal-run-box")
                .test_support()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .items_start()
                .gap_3()
                .px_4()
                .pb_3()
                // The prompt's own margin above says Waiting for you.
                .when(!self.narrow(), |d| d.child(super::view::margin_column(theme)))
                .child(card_box(line, false, theme).child(header).child(footer))
                .into_any_element(),
        )
    }

    /// The dry run's outcome, for the real run's card.
    pub fn set_last_dry_run(&mut self, dry: Option<DryRun>) {
        self.collab.last_dry = dry;
        self.collab.show_rows = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{dry_run_short, engine_name, failure_line, held_title, statement_count};
    use crate::block::{Block, BlockAgent};
    use jnana_db::Engine;

    /// Live QA D2: the Commit bar's waiting line showed the held write's
    /// SQL, not the name the agent sent.
    #[test]
    fn a_held_write_is_called_by_the_name_the_agent_sent() {
        let sql = "delete from jnana_tt where id = 99;";
        assert_eq!(held_title(Some("Delete nothing".into()), None, sql), "Delete nothing");
        assert_eq!(held_title(Some("Delete nothing".into()), Some("Other".into()), sql), "Delete nothing");
        assert_eq!(held_title(Some("  ".into()), Some("Known".into()), sql), "Known");
        assert_eq!(held_title(None, None, sql), sql, "SQL only when there is no name");
        assert_eq!(held_title(None, None, "-- note\nupdate t set v = 1;"), "update t set v = 1;");
    }

    fn dry_block(statements: &[&str], added: &[&str]) -> Block {
        let mut b = Block::new(1, "SQL>".into(), String::new());
        b.statements = statements.iter().map(|s| s.to_string()).collect();
        b.agent = Some(BlockAgent {
            name: "Claude Code".into(),
            reason: "r".into(),
            step: None,
            from_history: false,
            dry_run: true,
            approved: None,
            added: added.iter().map(|s| s.to_string()).collect(),
            always_allowed: None,
            sent_by: None,
            code_run: None,
            display: None,
            autocommit: None,
        });
        b
    }

    #[test]
    fn a_single_oracle_write_s_dry_run_counts_its_statement_after_the_run_trims_its_semicolon() {
        // The live sequence: an unterminated SELECT (nothing ran), a PL/SQL
        // dry run that failed (ORA-12899), then a plain INSERT whose dry run
        // worked. The app passes the agent's SQL with its `;` trimmed.
        assert_eq!(statement_count("SELECT id FROM jnana_o", Engine::Oracle), 1);
        let plsql = "BEGIN UPDATE jnana_o SET note = 'way too long for twenty chars' WHERE id = 1; END;\n/";
        assert_eq!(statement_count(plsql, Engine::Oracle), 1);
        let insert = "INSERT INTO jnana_o (id, note) VALUES (3, '')";
        assert_eq!(statement_count(insert, Engine::Oracle), 1, "the trimmed statement still counts");
        let ok = dry_block(&["INSERT INTO jnana_o (id, note) VALUES (3, '')", "ROLLBACK"], &["ROLLBACK;"]);
        assert_eq!(dry_run_short(insert, Engine::Oracle, &ok), None, "a dry run that ran it passes");
        // A PL/SQL block without its `/` line counts as one too.
        assert_eq!(statement_count("BEGIN NULL; END;", Engine::Oracle), 1);
        // Several, the last without `;`.
        assert_eq!(statement_count("INSERT INTO t VALUES (1);\nUPDATE t SET a = 2", Engine::Oracle), 2);
        for engine in [Engine::Postgres, Engine::MySql] {
            assert_eq!(statement_count("UPDATE t SET a = 1 WHERE id = 1", engine), 1, "{engine:?}");
        }
    }

    #[test]
    fn a_plsql_write_whose_dry_run_ran_nothing_is_a_failed_dry_run() {
        let plsql = "BEGIN UPDATE jnana_o SET note = 't' WHERE id = 1; END;\n/";
        assert_eq!(statement_count(plsql, Engine::Oracle), 1, "the block ends at its / line");
        // The broken wrap ("…END;\n/;\nROLLBACK;"): only Jnana's ROLLBACK
        // reached the server, so the UPDATE inside was never tried.
        let nothing = dry_block(&["ROLLBACK"], &["ROLLBACK;"]);
        let why = dry_run_short(plsql, Engine::Oracle, &nothing).expect("never an OK");
        assert!(why.starts_with("The dry run ran 0 of the 1 statement in the input"), "{why}");
        // Wrapped right: the block ran, then the ROLLBACK undid it.
        let ran = dry_block(&["BEGIN UPDATE jnana_o SET note = 't' WHERE id = 1; END;", "ROLLBACK"], &["ROLLBACK;"]);
        assert_eq!(dry_run_short(plsql, Engine::Oracle, &ran), None);
        // Under a savepoint on PostgreSQL, two statements.
        let pg = dry_block(
            &["SAVEPOINT jnana_dry", "UPDATE t SET a = 1 WHERE id = 1", "ROLLBACK TO SAVEPOINT jnana_dry", "RELEASE SAVEPOINT jnana_dry"],
            &["SAVEPOINT jnana_dry;", "ROLLBACK TO SAVEPOINT jnana_dry;", "RELEASE SAVEPOINT jnana_dry;"],
        );
        let two = "UPDATE t SET a = 1 WHERE id = 1; UPDATE t SET a = 2 WHERE id = 2";
        assert!(dry_run_short(two, Engine::Postgres, &pg).is_some_and(|w| w.starts_with("The dry run ran 1 of the 2 statements")));
        assert_eq!(dry_run_short("UPDATE t SET a = 1 WHERE id = 1", Engine::Postgres, &pg), None);
        assert!(dry_run_short("  ", Engine::Postgres, &pg).is_some(), "no statement: no OK");
    }

    #[test]
    fn a_cancelled_approval_says_why_not_the_ten_minutes() {
        assert_eq!(super::cancelled_line("the agent stopped it.", "17:21"), "Not run. Cancelled: the agent stopped it · 17:21");
        // QA Run 3, D7: a held write's line names whose write it was.
        assert_eq!(super::held_cancelled_line("Qa19Bot", Some("Bump row 3"), "the agent's code run ended", "19:43"), "Qa19Bot's “Bump row 3” not run: its code run ended · 19:43");
        assert_eq!(super::held_cancelled_line("Qa19Bot", None, "the agent's code run ended", "19:43"), "Qa19Bot's write not run: its code run ended · 19:43");
    }

    #[test]
    fn every_write_has_one_card_code_blocks_included() {
        use super::{PromptKind, foot_line};
        // The user's call: Edit, Delete, Schema change and Code block are
        // one write card, with one foot line.
        assert_eq!(PromptKind::Write.word(), "Write");
        assert_eq!(foot_line(false, false, "Shop", "Qa21Bot"), "Allow runs it. It commits with Autocommit, or when Qa21Bot sends COMMIT.");
        assert!(!foot_line(false, false, "Shop", "Qa21Bot").contains("Code blocks"));
    }

    #[test]
    fn the_write_card_never_asks_jnana_s_question() {
        use super::{run_title, title_and_button, write_title, ApprovalKind};
        // 16 Dec (the user's call): no safety question on an agent's
        // statement; the card only asks Allow or Deny, Production included.
        let real = ApprovalKind::Real { commits: false };
        assert_eq!(title_and_button(real), ("Allow this write?".to_string(), "Allow".to_string()));
        assert_eq!(title_and_button(ApprovalKind::DryRun).1, "Dry run");
        // Boards WC, AN7: the crisp titles.
        assert_eq!(write_title("Qa21Bot", "Shop"), "Qa21Bot wants to write in Shop");
        assert_eq!(run_title("Qa21Bot"), "Qa21Bot asks you to run this");
    }

    #[test]
    fn engine_names() {
        assert_eq!(engine_name(Engine::MySql), "MySQL");
    }

    #[test]
    fn a_failed_dry_run_says_the_database_s_own_error_line() {
        let ora = ["", "ERROR at line 1:", "ORA-03405: End of query reached; no additional text should follow."];
        assert_eq!(failure_line(ora.into_iter()).as_deref(), Some("ORA-03405: End of query reached; no additional text should follow."));
        let marked = ["insert into nope values (1)", "            *", "ERROR at line 1:", "ORA-00942: table or view does not exist"];
        assert_eq!(failure_line(marked.into_iter()).as_deref(), Some("ORA-00942: table or view does not exist"));
        let pg = ["ERROR:  relation \"nope\" does not exist", "LINE 1: insert into nope values (1)"];
        assert_eq!(failure_line(pg.into_iter()).as_deref(), Some("ERROR:  relation \"nope\" does not exist"));
        let my = ["ERROR 1146 (42S02): Table 'shop.nope' doesn't exist"];
        assert_eq!(failure_line(my.into_iter()).as_deref(), Some("ERROR 1146 (42S02): Table 'shop.nope' doesn't exist"));
        assert_eq!(failure_line(["", "ERROR at line 3:"].into_iter()), None, "nothing but the header: the caller says it failed");
    }
}
