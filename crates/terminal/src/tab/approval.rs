//! An agent's write waiting for the user's OK (issue #85): on a connection
//! where agents ask before writes, the agent's input shows on its line with
//! a card under it: Deny (Esc) and Allow. On Production, Allow asks for the
//! connection's name. The agent's `run` tool waits for the answer; this
//! keeps the request and draws the card.
//!
//! Not here: what the run leaves behind (`launch.rs`, `outcome.rs`), the
//! always-allow rules (`allow.rs`).

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _, DropdownButton};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_db::console::{FileOp, Step};
use jnana_connections::ConnectionRegistry;
use jnana_db::StatementClass;

use super::TerminalTab;
use super::collab::AgentLine;

/// What an input would do, for the approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteCheck {
    /// It writes: data, schema, or a script file Jnana can't see into.
    pub writes: bool,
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
    /// The run; `commits`: it runs and commits in one step.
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
/// write commits when the agent sends COMMIT; `implicit`: it holds a
/// statement that commits by itself (DDL on MySQL and Oracle), which
/// can't wait.
fn foot_line(held: bool, agent: &str, implicit: bool) -> String {
    if held {
        "Waits for your transaction: Commit or Roll back, then Allow.".into()
    } else if implicit {
        "Allow runs it. It commits by itself and can’t be rolled back.".into()
    } else {
        format!("Allow runs it. It commits when {agent} sends COMMIT.")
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
/// (then it is answered in the terminal).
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
    /// "Waits for your Allow."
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
    /// The card asks about a transaction holding changes of the user's
    /// (`door_card`).
    pub door: Option<super::door_card::DoorCard>,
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
pub const ALWAYS_ALLOW_WRITES: &str = "Always allow writes and commits";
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

/// A button's key hint ("↵", "Esc"), faded beside its label.
fn key_hint(key: &'static str) -> gpui_kit::Div {
    div().ml(rems(0.4667)).opacity(0.72).text_size(rems(0.7333)).child(key)
}

/// The write colour's filled button (Allow, Run): dark ink on it in dark,
/// white in light. The custom variant rests at a 20 % tint, which read as
/// disabled (live QA, 13 Dec): callers fill it solid while enabled.
fn write_variant(color: gpui_kit::Hsla, cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    // The fill is the write's ochre, not the accent: its own white by day.
    let ink = if theme.is_dark() { theme.background } else { theme.warning_foreground };
    ButtonCustomVariant::new(cx).color(color).foreground(ink).hover(color.opacity(0.9)).active(color.opacity(0.8))
}

/// The card's box (the write card and the Run box share it, WC and AN7):
/// the write colour's hairline border on the popover surface.
fn card_box(line: gpui_kit::Hsla, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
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
        .bg(theme.popover)
        .overflow_hidden()
}

/// The card's tag row: the tag and the one title.
fn card_header(tag: AnyElement, title: String, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .px(rems(0.9333))
        .pt(rems(0.6667))
        .pb(rems(0.4))
        .child(tag)
        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(title.clone()).test_text(title))
}

/// The card's foot: a hairline, one muted line (the agent's reason,
/// truncated), then the buttons the caller adds.
fn card_footer(text: String, line: gpui_kit::Hsla, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .mx(rems(0.9333))
        .pt(rems(0.5333))
        .pb(rems(0.6667))
        .border_t_1()
        .border_color(line)
        .text_size(rems(0.8))
        .text_color(theme.muted_foreground)
        .child(div().flex_1().min_w_0().truncate().child(text.clone()).test_text(text))
}

/// "17:21", for answer lines.
pub(super) fn now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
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

impl TerminalTab {
    /// Whether `text` writes: data, schema, or a script file Jnana can't
    /// see into.
    pub fn check_writes(&self, text: &str, _cx: &App) -> WriteCheck {
        let engine = self.engine();
        let steps = self.console.clone().parse(text);
        let mut writes = false;
        for step in &steps {
            match step {
                Step::Sql { text, .. } | Step::Watch { text, .. } => {
                    if matches!(jnana_db::safety::classify(text, engine), StatementClass::Write | StatementClass::Ddl) {
                        writes = true;
                    }
                }
                Step::File(FileOp::Execute { .. } | FileOp::ReadData { .. }) => writes = true,
                _ => {}
            }
        }
        WriteCheck { writes }
    }

    /// Shows the agent's `text` on its line with a card under it, asking to
    /// run it. `confirm_name`: Production, where the run needs the name typed.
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
        let typed = confirm_name.as_ref().map(|name| {
            let placeholder = format!("Type {name} to allow");
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        });
        if let Some(typed) = &typed {
            // The user clicks into it: a card never takes the keyboard.
            cx.observe(typed, |_, _, cx| cx.notify()).detach();
        }
        // Where the user's keyboard and words are, they stay.
        self.collab.prompt_kept = self.prompt_focused(window, cx) || !self.input(cx).is_empty();
        // Shown whole: the card asks about it now.
        self.collab.line = Some(AgentLine::new(text.trim_end().to_string(), None));
        self.collab.approval = Some(Approval {
            sql: text.trim_end().to_string(),
            step,
            kind,
            confirm_name,
            typed: typed.clone(),
            code_run: self.collab.code_run.clone(),
            reason: reason.trim().to_string(),
            door: None,
        });
        self.collab.approval_answer = None;
        // The card takes no key until the user puts the keyboard on it (a
        // click, or Tab to one of its buttons): then ↵ allows and Esc
        // denies. Always allow has no key.
        self.follow(cx);
        cx.notify();
        Ok(())
    }

    /// What Allow does with `sql`, as far as no rollback takes it back: a
    /// statement that commits by itself (with a transaction open, the
    /// question the person's own prompt asks, and whose changes are in it),
    /// else one that takes effect at once; else it waits for `agent`'s COMMIT.
    fn allow_words(&self, sql: &str, agent: &str, cx: &App) -> (String, bool) {
        use jnana_db::Irreversible::{Alone, Commits, Outside};
        use jnana_db::gate::{at_once_words, implicit_commit_question, open_after, stops_server};
        let settings = self.session().and_then(|s| s.server_settings());
        let mut open = match self.block_at(cx).txn {
            crate::prompt::TxnShown::Open { writes, uncounted } => Some((writes, uncounted)),
            _ => None,
        };
        // Each statement with the transaction open before it, as the script
        // leaves it. A BEGIN with none open commits nothing.
        let confirms = ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_none_or(|p| p.confirms_commits());
        let mut found = Vec::new();
        // What a COMMIT of the script saves, said before all else.
        let mut saves = None;
        for statement in jnana_db::sql::split_statements_in(sql, self.engine, settings) {
            let verb = jnana_db::sql::first_keyword(&statement);
            if let Some((writes, uncounted)) = open
                && saves.is_none()
                && (verb == "COMMIT" || verb == "END" && self.engine == jnana_db::Engine::Postgres)
            {
                let mut words = format!("{verb} saves the open transaction ({}).", jnana_db::gate::writes_words(writes, uncounted));
                if self.persons_change_open() {
                    words.push_str(" Your own changes are in it.");
                }
                saves = Some(words);
            }
            match jnana_db::irreversible(&statement, self.engine) {
                Some(Commits(_)) if open.is_none() && !jnana_db::safety::implicit_commit(&statement, self.engine) => {}
                // Inside a transaction it waits for COMMIT like any write.
                Some(Outside(_)) if open.is_some() => {}
                Some(what) => found.push((what, open)),
                None => {}
            }
            open = open_after(open, &statement, self.engine, confirms);
        }
        // The gravest first: what commits or loses an open transaction, what
        // the server refuses inside one, what else takes effect at once.
        let graver = |(what, open): &(jnana_db::Irreversible, Option<(usize, bool)>)| match what {
            Commits(_) if open.is_some() => 0,
            Alone(verb) if open.is_some() && stops_server(verb) => 0,
            Commits(_) => 2,
            Alone(_) | Outside(_) => 3,
        };
        let at_once = |verb: &str| format!("Allow runs it. {verb} {} and can’t be rolled back.", at_once_words(verb));
        // Refused inside a transaction: Allow is off, so nothing it would
        // have done is said.
        if let Some((verb, sessions)) = self.refused_inside_txn(sql, cx) {
            let why = match sessions {
                true => "and one is open: Commit or Roll back first.",
                // The script itself would open it.
                false => "and the statements before it open one. Put a COMMIT before it, or run it on its own.",
            };
            return (format!("{verb} can’t run inside a transaction, {why}"), true);
        }
        let Some((what, open)) = found.iter().min_by_key(|f| graver(f)) else {
            return (saves.map_or_else(|| foot_line(false, agent, false), |saves| format!("Allow runs it. {saves}")), false);
        };
        let words = match what {
            Commits(verb) | Alone(verb) => match implicit_commit_question(verb, *open) {
                Some(mut words) => {
                    let touches = matches!(what, Commits(_)) || stops_server(verb);
                    if touches && self.persons_change_open() {
                        words.push_str(" Your own changes are in it.");
                    }
                    format!("Allow runs it. {words}")
                }
                None if matches!(what, Commits(_)) => foot_line(false, agent, true),
                None => at_once(verb),
            },
            Outside(verb) => at_once(verb),
        };
        let words = match saves {
            Some(saves) => format!("Allow runs it. {saves} {}", words.strip_prefix("Allow runs it. ").unwrap_or(&words)),
            None => words,
        };
        (words, false)
    }

    /// The first statement of `sql` the server refuses because a
    /// transaction is open when it runs, following the script: its verb, and
    /// whether that transaction is the one open now (else the script's own
    /// statements open it).
    pub fn refused_inside_txn(&self, sql: &str, cx: &App) -> Option<(String, bool)> {
        use jnana_db::gate::{ends_txn, open_after, refused_in_txn};
        // Only PostgreSQL refuses any.
        if self.engine != jnana_db::Engine::Postgres {
            return None;
        }
        let settings = self.session().and_then(|s| s.server_settings());
        let confirms = ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_none_or(|p| p.confirms_commits());
        let mut open = match self.block_at(cx).txn {
            crate::prompt::TxnShown::Open { writes, uncounted } => Some((writes, uncounted)),
            _ => None,
        };
        let mut sessions = open.is_some();
        for statement in jnana_db::sql::split_statements_in(sql, self.engine, settings) {
            if open.is_some()
                && let Some(verb) = refused_in_txn(&statement, self.engine)
            {
                return Some((verb, sessions));
            }
            open = open_after(open, &statement, self.engine, confirms);
            sessions = sessions && open.is_some() && !ends_txn(&statement, self.engine);
        }
        None
    }

    /// The answers the prompt waiting here offers, in its buttons' words.
    pub fn prompt_choices(&self) -> Option<&'static str> {
        if self.collab.approval.is_some() {
            Some("Allow or Deny")
        } else if self.collab.ask.is_some() {
            Some("Run it in their prompt, or leave it")
        } else if self.confirm.is_some() {
            Some("Run anyway, or Esc")
        } else {
            None
        }
    }

    /// Whether the prompt's editor has the keyboard.
    pub(super) fn prompt_focused(&self, window: &Window, cx: &App) -> bool {
        use gpui_kit::Focusable as _;
        self.editor.read(cx).focus_handle(cx).contains_focused(window, cx)
    }

    /// Whether ↵ is the card's: the keyboard is on the card itself (or in
    /// its name field), not on one of its buttons, which answers for itself.
    fn card_has_enter(&self, window: &Window, cx: &App) -> bool {
        use gpui_kit::Focusable as _;
        let typing_name = self.collab.approval.as_ref().and_then(|a| a.typed.as_ref()).is_some_and(|t| t.read(cx).focus_handle(cx).is_focused(window));
        self.card_focus.is_focused(window) || typing_name
    }

    /// ↵ on a waiting card: Allow on the write card, Run on the Run box.
    pub(super) fn on_card_allow(&mut self, _: &crate::CardAllow, window: &mut Window, cx: &mut Context<Self>) {
        // A card that would lose changes: ↵ denies, wherever on it the
        // keyboard stands, Allow included (a click, or Tab and Space).
        if self.door_loses() && self.card_focus.has_focus(window, cx) {
            self.answer_approval(false, cx);
        } else if !self.card_has_enter(window, cx) {
            // A focused button's own ↵.
            cx.propagate();
        } else if self.collab.approval.is_some() {
            self.answer_approval(true, cx);
        } else if self.collab.ask.is_some() {
            self.answer_ask(true, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// A door card waits whose Allow would lose changes.
    fn door_loses(&self) -> bool {
        self.collab.approval.as_ref().and_then(|a| a.door.as_ref()).is_some_and(|d| d.ask.door == jnana_db::Door::Loses)
    }

    /// The card's ▾ menu's "Always allow writes and commits": a click only,
    /// no key.
    pub(super) fn on_card_always(&mut self, _: &crate::CardAlwaysAllow, _: &mut Window, cx: &mut Context<Self>) {
        if self.collab.approval.is_some() {
            self.answer_always(cx);
        } else {
            cx.propagate();
        }
    }

    /// Whether a card (the write card or the Run box) waits.
    pub fn card_waits(&self) -> bool {
        self.collab.approval.is_some() || self.collab.ask.is_some()
    }

    /// Phase 19 (option 3): one connection holds one transaction, so while
    /// yours is open here the agent's real run waits: its card's Allow is
    /// off until you Commit or Roll back.
    pub fn approval_held(&self, cx: &App) -> bool {
        // Not the agent's own transaction (its BEGIN): its writes go in it.
        self.collab.approval.is_some() && self.txn(cx).is_some() && self.agent_own_txn().is_none()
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

    /// The answer to the last approval, once given.
    pub fn approval_answer(&self) -> Option<ApprovalAnswer> {
        self.collab.approval_answer
    }

    /// The waiting write, for the Agent page.
    pub fn approval_summary(&self) -> Option<ApprovalSummary> {
        let a = self.collab.approval.as_ref()?;
        let line = "Waits for your Allow.".to_string();
        // The agent's name for it, as its line and its denied block show it.
        let name = self.collab.line.as_ref().and_then(|l| l.title.clone()).or_else(|| self.approval_name()).filter(|n| !n.trim().is_empty());
        let offers_always = match &a.door {
            Some(door) => (door.ask.door != jnana_db::Door::Loses).then_some(jnana_db::AllowKind::Writes),
            None => match self.always_offer_for(a) {
                super::allow::AlwaysOffer::Offer(kind) => Some(kind),
                _ => None,
            },
        };
        Some(ApprovalSummary { step: a.step, sql: a.sql.clone(), name, code_run: a.code_run.clone(), kind: a.kind, needs_name: a.confirm_name.is_some(), line, offers_always })
    }

    /// Whether an approval waits.
    pub fn awaits_approval(&self) -> bool {
        self.collab.approval.is_some() || self.collab.held_write.is_some()
    }

    /// The agent stopped waiting (no answer in time): the card goes, and
    /// nothing runs. Its statement stays as the agent's block, struck,
    /// "⊘ Not run · no answer" (AN9), and the prompt is back.
    pub fn withdraw_approval(&mut self, waited: &str, cx: &mut Context<Self>) {
        self.withdraw_with(format!("Not run. No answer in {waited} · {}", now()), NO_ANSWER.to_string(), cx);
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
            jnana_connections::acts::unanswered(cx.entity_id(), cx);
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
        // A door card is about the user's open transaction: nothing holds it
        // but a statement running now.
        if self.collab.approval.as_ref().is_some_and(|a| a.door.is_some()) {
            return self.running.is_none();
        }
        // A statement of the user's running here (their prompt stayed under
        // the card): the session runs one at a time.
        if self.approval_held(cx) || self.running.is_some() {
            return false;
        }
        match self.collab.approval.as_ref() {
            // Jnana would refuse it with the transaction open.
            Some(a) if self.allow_words(&a.sql, "", cx).1 => false,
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

    /// Allow, or Deny (Esc). On Production Allow needs the name. The answer
    /// stays as one line.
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
        // Allow is a word for what the card shows: one pressed as it changed
        // counts for nothing, and the card shows what is there now.
        if run && self.door_moved(cx) {
            return;
        }
        let always = match self.collab.approval.as_ref() {
            Some(a) if a.door.is_some() => a.door.as_ref().filter(|d| always && d.ask.door != jnana_db::Door::Loses).map(|_| jnana_db::AllowKind::Writes),
            a => match a.map(|a| self.always_offer_for(a)) {
                Some(super::allow::AlwaysOffer::Offer(kind)) if always => Some(kind),
                _ => None,
            },
        };
        let Some(a) = self.collab.approval.take() else { return };
        // The word is for the whole input: its own writes don't spend it.
        self.collab.answered_seen = a.door.as_ref().filter(|_| run).and_then(|d| d.ask.seen.clone().map(|seen| seen.for_input(&d.ask.others)));
        let answered = if run { jnana_connections::acts::Did::Allowed } else { jnana_connections::acts::Did::Denied };
        jnana_connections::acts::by_user(cx.entity_id(), answered, cx);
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
        if run {
            // From this press until it runs, Esc keeps it back.
            self.expect_agent_send();
            self.collab.pending_decided = Some(decided(if always.is_some() { ALWAYS_ALLOWED_WORD } else { ALLOWED_WORD }));
        } else {
            // Live QA (13 Dec): the denied statement stays as the agent's
            // own block, struck through.
            self.push_card_block(&a, decided(DENIED_WORD), cx);
        }
        self.collab.refocus_prompt = true;
        // The agent's line goes; its run draws the block.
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
        let title = line.and_then(|l| l.title.clone()).or_else(|| self.approval_name());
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
            approved: None,
            added: Vec::new(),
            always_allowed: None,
            sent_by: None,
            code_run,
            display,
            autocommit: None,
        });
        self.push_block(b);
        self.save(cx);
    }

    /// What the card offers as Always allow for approval `a`: the kind its
    /// statement is (one kind only), on every connection (Production
    /// too).
    pub(super) fn always_offer_for(&self, a: &Approval) -> super::allow::AlwaysOffer {
        let kind = jnana_db::AllowKind::of_script(&a.sql, self.engine());
        super::allow::always_offer(self.agent.as_ref().map(|g| g.ask_writes), kind)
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

    /// The name of the write an approval is about: the one the agent sent.
    /// The Commit bar says it when the write waits on your transaction.
    pub(super) fn approval_name(&self) -> Option<String> {
        self.collab.mark.names.first().map(|n| crate::names::clean(n)).filter(|n| !n.is_empty())
    }

    /// The write that waits on your open transaction: its name, else its
    /// first line (for the Commit bar's waiting line).
    pub(super) fn held_write_title(&self, cx: &App) -> Option<String> {
        let (sql, sent) = match &self.collab.held_write {
            Some(sql) if self.txn(cx).is_some() => (sql, self.collab.held_write_name.clone()),
            _ if self.approval_held(cx) => (&self.collab.approval.as_ref()?.sql, None),
            _ => return None,
        };
        Some(held_title(sent, self.approval_name(), sql))
    }

    /// Makes `card` a place the keyboard can be put ([`jnana_ui::CardKeys`]):
    /// a click there also lets ↵ in the prompt run a waiting ask.
    fn card_keys(&self, card: gpui_kit::Div, cx: &Context<Self>) -> gpui_kit::Div {
        self.card_focus.hold(card, cx.listener(|this, _, _, cx| this.arm_ask(true, cx)))
    }

    /// The card under the agent's line.
    pub(super) fn render_approval(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let a = self.collab.approval.as_ref()?;
        // Each key's hint shows only while the key works.
        let esc_works = self.card_focus.has_focus(window, cx);
        let enter_works = self.card_has_enter(window, cx);
        let name = self.card_agent_shown()?;
        let theme = cx.theme();
        let connection = a.confirm_name.clone().unwrap_or_else(|| self.connection_name(cx));
        // Phase 19 (canvas permit card): the card asks only who, what kind
        // and where. The statement, its name and step are on the agent's
        // line above it.
        // Board `shared-transaction`: its own card, in the same place.
        if let Some(door) = &a.door {
            let card = self.door_card(door, &connection, &a.reason, cx);
            return Some(
                self.card_keys(h_flex(), cx)
                    .id("terminal-approval")
                    .test_support()
                    .items_start()
                    .gap_3()
                    .px_4()
                    .pb_3()
                    .when(!self.narrow(), |d| d.child(super::view::margin_column(theme)))
                    .child(div().flex_1().min_w_0().child(card))
                    .into_any_element(),
            );
        }
        let held = self.approval_held(cx);
        let kind = a.prompt();
        // One colour per card: the hairline, the tag and Allow.
        let color = kind.color(cx);
        let line = color.opacity(0.5);
        let (_, button) = title_and_button(a.kind);
        // Board WC (crisp): the tag and one title.
        let title = write_title(&name, &connection);
        // Whoever hears the card hears what Allow would run: on the screen
        // the statement stands on the agent's line above.
        let spoken = format!("{title}: {}", a.sql.trim());
        let tag = jnana_ui::system::Tag::new(kind.word()).tone(jnana_ui::Tone::Warning).into_any_element();
        let header = card_header(tag, title, theme);
        let mut rows: Vec<AnyElement> = Vec::new();
        // The card says what allowing does: it doesn't save, unless the
        // statement commits by itself or takes effect at once.
        if !held {
            let (words, _) = self.allow_words(&a.sql, &name, cx);
            // With a role, so that a screen reader hears what Allow does.
            let line = div().id("approval-commit-words").role(gpui_kit::Role::Label).aria_label(words.clone());
            rows.push(line.text_color(theme.muted_foreground).child(words).test_support().into_any_element());
        }
        // A write that joins the user's open transaction: on MySQL and
        // MariaDB a clash over locks rolls all of it back (#282).
        if self.engine == jnana_db::Engine::MySql && self.persons_change_open() {
            let clash = "It joins your open transaction: a clash over locks can cost your unsaved changes too.";
            let line = div().id("approval-deadlock").role(gpui_kit::Role::Label).aria_label(clash);
            rows.push(line.text_color(theme.muted_foreground).child(clash).test_support().into_any_element());
        }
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
        // Always allow writes (code blocks too): never while your transaction
        // holds it (Production alike).
        let always_kind = match offer {
            super::allow::AlwaysOffer::Offer(k) if !held => Some(k),
            _ => None,
        };
        // Board WC (crisp): one line, the agent's reason (truncated); why it
        // waits while your transaction holds it.
        let foot = if held { foot_line(held, &name, false) } else { a.reason.clone() };
        // 16 Dec (the user's call): Deny, then one kit DropdownButton, Allow
        // with ▾ "Always allow writes" (no key). Deny keeps its red outline;
        // Allow is the write colour.
        let deny = Button::new("approval-decline")
            .outline()
            .small()
            .label(DENY)
            .when(esc_works, |b| b.child(key_hint("Esc")))
            .text_color(theme.danger)
            .border_color(theme.danger.opacity(0.6))
            .on_click(cx.listener(|this, _, _, cx| this.answer_approval(false, cx)));
        let run = Button::new("approval-run").small().label(button).when(enter_works, |b| b.child(key_hint("↵"))).disabled(!ok);
        let run = run.custom(write_variant(color, cx)).when(ok, |b| b.bg(color));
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
        let footer = card_footer(foot, line, theme).child(deny).child(allow);
        Some(
            self.card_keys(h_flex(), cx)
                .id("terminal-approval")
                .test_support()
                .role(gpui_kit::Role::Group)
                .aria_label(spoken)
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
                .child(card_box(line, theme).child(header).child(body).child(footer))
                .into_any_element(),
        )
    }

    /// The Run box (board AN7): ask_to_run's request, under the statement
    /// in your prompt, in the write card's own box: the "Run" tag, "{agent}
    /// asks you to run this", your Autocommit tick at the row's end (it is
    /// your run), the reason, and Run alone (Esc does nothing; leaving it
    /// is the no). ↵ runs it only once the user has clicked the box or the
    /// prompt, and only then does the button say ↵. Gone once it is run or
    /// its wait ends.
    pub(super) fn render_run_box(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let ask = self.ask()?;
        let enter_works = !self.ask_unarmed(window, cx);
        let name = self.agent_display_name().or_else(|| ask.guest.as_deref().map(|g| self.shown_agent_name(g)))?;
        let theme = cx.theme();
        let color = PromptKind::Write.color(cx);
        let line = color.opacity(0.5);
        let tag = jnana_ui::system::Tag::new("Run").tone(jnana_ui::Tone::Warning).into_any_element();
        let header = card_header(tag, run_title(&name), theme);
        let run = Button::new("ask-run")
            .small()
            .label("Run")
            .when(enter_works, |b| b.child(key_hint("↵")))
            .custom(write_variant(color, cx))
            .bg(color)
            .on_click(cx.listener(|this, _, window, cx| this.answer_ask(true, window, cx)));
        let footer = card_footer(ask.reason.clone(), line, theme).child(run);
        Some(
            self.card_keys(h_flex(), cx)
                .id("terminal-run-box")
                .test_support()
                .items_start()
                .gap_3()
                .px_4()
                .pb_3()
                // The prompt's own margin above says Waiting for you.
                .when(!self.narrow(), |d| d.child(super::view::margin_column(theme)))
                .child(card_box(line, theme).child(header).child(footer))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::held_title;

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
        assert_eq!(foot_line(false, "Qa21Bot", false), "Allow runs it. It commits when Qa21Bot sends COMMIT.");
        assert_eq!(foot_line(false, "Qa21Bot", true), "Allow runs it. It commits by itself and can’t be rolled back.");
        assert!(!foot_line(false, "Qa21Bot", false).contains("Code blocks"));
    }

    #[test]
    fn the_write_card_never_asks_jnana_s_question() {
        use super::{run_title, title_and_button, write_title, ApprovalKind};
        // 16 Dec (the user's call): no safety question on an agent's
        // statement; the card only asks Allow or Deny, Production included.
        let real = ApprovalKind::Real { commits: false };
        assert_eq!(title_and_button(real), ("Allow this write?".to_string(), "Allow".to_string()));
        // Boards WC, AN7: the crisp titles.
        assert_eq!(write_title("Qa21Bot", "Shop"), "Qa21Bot wants to write in Shop");
        assert_eq!(run_title("Qa21Bot"), "Qa21Bot asks you to run this");
    }

}
