//! The card that asks before an agent ends a transaction holding changes of
//! the user's (#282, board `shared-transaction`): when it is due, its words,
//! and that a press counts only while the transaction is as it was shown.
//!
//! Not here: the card's look (`jnana_ui::system::WriteCard`, `TxnParts`),
//! whose a change is and whether a word is needed (`jnana-db`'s session), the
//! keys and the answer (`approval`), the app's wait and what the agent is
//! told.

use gpui_kit::{AnyElement, App, Context, IntoElement as _, Window};
use jnana_db::{AgentNote, Asked, Door, Engine, Party, Seen, Stake, Verdict, Who};
use jnana_ui::system::{TxnChange, TxnParts, WriteAnswer, WriteCard};

use super::TerminalTab;
use super::approval::ApprovalKind;

/// What an agent's statement needs the user's word for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoorAsk {
    pub door: Door,
    /// What is in the transaction, the user's first.
    pub parts: Vec<Stake>,
    /// What the card shows it as; Allow is a word for exactly this. `None`:
    /// no session's judgement stands behind it (a test).
    pub seen: Option<Seen>,
    /// The statement of the input that needs the word.
    pub statement: String,
    /// The input's other statements, which the word covers too.
    pub others: Vec<String>,
    /// The agent is always allowed to write, from before that covered
    /// commits: the card says that it would now.
    pub widens: bool,
}

impl DoorAsk {
    fn of(asked: Asked, statement: &str, others: Vec<String>) -> Self {
        Self { door: asked.door, parts: asked.parts, seen: Some(asked.seen), statement: statement.to_string(), others, widens: false }
    }
}

/// The door card waiting under an agent's line.
pub(crate) struct DoorCard {
    pub ask: DoorAsk,
    /// The agent's session, as the session judges it.
    session: Option<String>,
    agent: String,
    /// What is shown changed after it was first asked.
    changed: bool,
}

/// The card's words for one ask.
struct Words {
    title: String,
    does: String,
    unknown: Option<&'static str>,
}

fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql => "MySQL",
        Engine::Oracle => "Oracle",
    }
}

fn words(ask: &DoorAsk, agent: &str, connection: &str, engine: Engine) -> Words {
    let leading = jnana_db::sql::leading_keywords(&ask.statement, 3);
    let word = |i: usize| leading.get(i).map(String::as_str).unwrap_or("");
    let first = word(0);
    let verb = match first {
        "CREATE" | "ALTER" | "DROP" | "RENAME" | "TRUNCATE" | "LOCK" if !word(1).is_empty() => format!("{first} {}", word(1)),
        _ => first.to_string(),
    };
    let yours: usize = ask.parts.iter().filter(|s| s.by == Party::You).map(|s| s.writes.len()).sum();
    let total: usize = ask.parts.iter().map(|s| s.writes.len()).sum();
    let uncounted = ask.parts.iter().any(|s| s.uncounted);
    let object = if uncounted || total == 0 {
        format!("the open transaction on {connection}, your changes in it")
    } else {
        let changes = jnana_db::fmt::counted(total as u64, "change");
        let of = if yours == total { "all yours".to_string() } else { format!("{yours} of them yours") };
        format!("{changes} on {connection}, {of}")
    };
    let savepoint = first == "ROLLBACK" && leading.iter().any(|w| w == "TO");
    let (title, does) = match ask.door {
        Door::Saves if matches!(first, "COMMIT" | "END") => (
            format!("{agent} wants to commit {object}"),
            if uncounted || total == 0 { "Allow saves all of it for good. A commit can’t be undone." } else { "Allow saves them all for good. A commit can’t be undone." }.to_string(),
        ),
        Door::Saves => {
            let then = if verb == "CREATE TABLE" { "creates the table" } else { "runs it" };
            (
                format!("{agent} wants to run {verb}, which commits {object}"),
                format!("On {}, {verb} first commits whatever is open. Allow saves these changes for good, then {then}. Neither can be rolled back.", engine_name(engine)),
            )
        }
        Door::Loses if savepoint => (
            format!("{agent} wants to go back to a savepoint on {connection}, past changes of yours"),
            "Allow undoes what came after the savepoint, yours too. Deny keeps it.".to_string(),
        ),
        Door::Loses => {
            let what = match first {
                "ROLLBACK" | "ABORT" => format!("{agent} wants to roll back {object}"),
                _ => format!("{agent} wants to run {verb}, which would lose {object}"),
            };
            (what, "Allow undoes them all, and nothing brings them back. Deny keeps them.".to_string())
        }
        Door::CantTell => {
            let yours = match yours {
                0 => "your changes".to_string(),
                1 => "your change".to_string(),
                n => format!("your {n} changes"),
            };
            (
                format!("{agent} wants to run {verb}, which may commit or roll back your changes on {connection}"),
                format!("This may commit or roll back {yours}; Jnana can’t see what it does."),
            )
        }
    };
    let unknown = if uncounted {
        Some("Whether it holds more isn’t known.")
    } else if ask.parts.iter().any(|s| s.locked) {
        Some("Rows or tables are locked in it too.")
    } else if ask.parts.iter().any(|s| s.setting) {
        Some("A setting of the session was changed in it too.")
    } else {
        None
    };
    Words { title, does, unknown }
}

fn parts(ask: &DoorAsk) -> TxnParts {
    ask.parts.iter().fold(TxnParts::new("door-parts"), |parts, stake| {
        let changes = stake.writes.iter().map(|w| TxnChange::new(w.sql.clone(), w.rows));
        match &stake.by {
            Party::You => parts.yours(changes),
            Party::Agent(agent) => parts.agents(agent.name.to_string(), changes),
        }
    })
}

impl TerminalTab {
    /// What the session asks the user before `sql` runs in this terminal for
    /// the agent with `session` (`guest`: one working in the user's own):
    /// `None` where it needs no word. One card for the whole input.
    pub fn door(&self, sql: &str, session: Option<&str>, guest: Option<&str>) -> Option<DoorAsk> {
        let user = self.session()?;
        let program = guest.map(str::to_string).or_else(|| self.agent_name().map(str::to_string))?;
        let who = Who::Agent(Some(AgentNote {
            agent_name: Some(self.shown_agent_name(&program).into()),
            name: program.into(),
            session: session.map(Into::into),
            ..Default::default()
        }));
        let statements = jnana_db::sql::split_statements_in(sql, self.engine, user.server_settings());
        statements.iter().enumerate().find_map(|(at, statement)| match user.judge(statement, &who) {
            Verdict::NeedsWord(asked) => {
                let others = statements.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, s)| s.clone()).collect();
                Some(DoorAsk::of(*asked, statement, others))
            }
            Verdict::Runs(_) | Verdict::NotSent => None,
        })
    }

    /// Asks the user, on a card under the agent's line, before its `sql`
    /// ends or saves the transaction `ask` describes. `session` and `guest`
    /// as for [`Self::door`].
    #[allow(clippy::too_many_arguments)]
    pub fn ask_door(&mut self, sql: &str, reason: &str, step: Option<u32>, guest: Option<&str>, session: Option<&str>, ask: DoorAsk, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.ask_approval(sql, reason, step, ApprovalKind::Real { commits: true }, None, guest, window, cx)?;
        let agent = guest.map(str::to_string).or_else(|| self.agent_name().map(str::to_string)).unwrap_or_default();
        if let Some(approval) = self.collab.approval.as_mut() {
            approval.door = Some(DoorCard { ask, session: session.map(str::to_string), agent, changed: false });
        }
        self.collab.answered_seen = None;
        cx.notify();
        Ok(())
    }

    /// Looks again at what the waiting door card shows: `false` where the
    /// statement needs no word any more (the transaction ended), and the
    /// card shows what is there now where that changed.
    pub fn door_stands(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(card) = self.collab.approval.as_ref().and_then(|a| a.door.as_ref()) else { return false };
        // Nothing to compare with: it stands as asked.
        if card.ask.seen.is_none() {
            return true;
        }
        let guest = self.agent.is_none().then(|| card.agent.clone());
        // Judged as its one statement; the input's others stay with it.
        let now = self.door(&card.ask.statement, card.session.as_deref(), guest.as_deref()).map(|now| DoorAsk { others: card.ask.others.clone(), ..now });
        let Some(now) = now else { return false };
        if let Some(card) = self.collab.approval.as_mut().and_then(|a| a.door.as_mut())
            && card.ask.seen != now.seen
        {
            card.ask = DoorAsk { widens: card.ask.widens, ..now };
            card.changed = true;
            cx.notify();
        }
        true
    }

    /// Whether the transaction moved since the card was drawn: the press
    /// then counts for nothing.
    pub(super) fn door_moved(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = |tab: &Self| tab.collab.approval.as_ref().and_then(|a| a.door.as_ref()).map(|d| d.ask.seen.clone());
        let before = shown(self);
        before.is_some() && (!self.door_stands(cx) || shown(self) != before)
    }

    /// What the transaction was shown as when the user pressed Allow on a
    /// door card.
    pub fn answered_seen(&self) -> Option<Seen> {
        self.collab.answered_seen.clone()
    }

    pub(super) fn door_card(&self, card: &DoorCard, connection: &str, reason: &str, cx: &Context<Self>) -> AnyElement {
        let ask = &card.ask;
        let agent = self.card_agent_shown().unwrap_or_else(|| card.agent.clone());
        let words = words(ask, &agent, connection, self.engine);
        let parts = match words.unknown {
            Some(unknown) => parts(ask).unknown(unknown),
            None => parts(ask),
        };
        let built = WriteCard::new("door-card", words.title).reason(reason.to_string());
        let built = match ask.door {
            Door::Loses => built.rolls_back(words.does, parts),
            Door::Saves | Door::CantTell => built.commits(words.does, parts),
        };
        let mut note: Vec<&str> = Vec::new();
        if card.changed {
            note.push("Changed since you were asked.");
        }
        if ask.widens && ask.door != Door::Loses {
            note.push("“Always allow” would now cover commits too.");
        }
        let built = if note.is_empty() { built } else { built.note(note.join(" ")) };
        let tab = cx.entity().downgrade();
        built
            .on_answer(move |answer, _, cx: &mut App| {
                _ = tab.update(cx, |tab, cx| match answer {
                    WriteAnswer::Deny => tab.answer_approval(false, cx),
                    WriteAnswer::Allow => tab.answer_approval(true, cx),
                    WriteAnswer::Always => tab.answer_always(cx),
                });
            })
            .into_any_element()
    }
}
