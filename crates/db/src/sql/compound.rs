//! Where a MySQL / MariaDB compound statement ends: a stored program's body,
//! or a compound statement sent on its own (`BEGIN NOT ATOMIC`, `IF`, `CASE`,
//! `LOOP`, `WHILE`, `REPEAT`, `FOR`, a labelled one), whose `;`s are inside
//! it.
//!
//! Not here: tokenizing and splitting (`sql.rs`), the client's `DELIMITER`
//! (`delimiter.rs`).

use super::TokenKind;

/// PostgreSQL's `BEGIN ATOMIC … END`, the body of a SQL function or
/// procedure (14+), read token by token: the `;`s inside it belong to the
/// `CREATE`.
#[derive(Default)]
pub(super) struct AtomicBody {
    /// Whether the statement starts with `CREATE`.
    creating: Option<bool>,
    /// The token before, upper-cased.
    previous: String,
    /// `BEGIN ATOMIC` and every `CASE` still waiting for its `END`. Only
    /// `CASE` nests in such a body: `begin` there is a name.
    open: u32,
}

impl AtomicBody {
    pub(super) fn inside(&self) -> bool {
        self.open > 0
    }

    pub(super) fn read(&mut self, kind: TokenKind, text: &str) {
        if matches!(kind, TokenKind::Whitespace | TokenKind::Comment) {
            return;
        }
        let word = text.to_ascii_uppercase();
        if !*self.creating.get_or_insert(word == "CREATE") {
            return;
        }
        // `t.end`, `AS end`: a name, not the keyword.
        if self.previous != "." && self.previous != "AS" {
            match word.as_str() {
                "ATOMIC" if self.previous == "BEGIN" => self.open = 1,
                "CASE" if self.open > 0 => self.open += 1,
                "END" if self.open > 0 => self.open -= 1,
                _ => {}
            }
        }
        self.previous = word;
    }
}

/// A construct still waiting for its END.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Block,
    CaseValue,
    CaseStatement,
    If,
    Loop,
    While,
    Repeat,
    For,
}

/// What the statement's first words say it is.
#[derive(Clone, Copy, Default, PartialEq)]
enum Lead {
    #[default]
    Start,
    /// `CREATE …`, this many words in.
    Create(u8),
    /// A stored program, before its body starts.
    Header,
    /// `BEGIN`: a transaction unless `NOT ATOMIC` follows.
    Begin,
    BeginNot,
    /// A first word that may be a label.
    Name,
    /// `name:`
    Label,
    /// `;` ends it.
    Plain,
    /// Its constructs are counted.
    Compound,
}

/// Whether a value or a name follows `previous`, so that a `begin` or `end`
/// there is one.
fn expects_value(previous: &str) -> bool {
    matches!(
        previous,
        "SELECT" | "WHEN" | "THEN" | "ELSE" | "AND" | "OR" | "NOT" | "XOR" | "BY" | "WHERE" | "CASE" | "ON" | "HAVING"
            | "SET" | "RETURN" | "DISTINCT" | "IN" | "LIKE" | "BETWEEN" | "FROM" | "UNTIL" | "DIV" | "MOD" | "INTERVAL"
            | "AS" | "." | "(" | ","
    ) || !previous.is_empty() && previous.chars().all(|c| "+-*/<>=!|&%^~@".contains(c))
}

/// Whether `word`, after `previous` in a stored program's header, starts its
/// body with a construct. The words excluded name the program, its table or
/// `IF NOT EXISTS`.
fn starts_body(word: &str, previous: &str) -> bool {
    let naming = matches!(previous, "PROCEDURE" | "FUNCTION" | "TRIGGER" | "EVENT" | "EXISTS" | "ON" | "FOLLOWS" | "PRECEDES" | "." | "AS");
    match word {
        "BEGIN" | "IF" | "CASE" | "LOOP" | "WHILE" | "REPEAT" => !naming,
        // Not `FOR EACH ROW`'s own.
        "FOR" => matches!(previous, ")" | "ROW" | "DATA" | "DETERMINISTIC" | "SQL" | "DEFINER" | "INVOKER" | "DO" | ":"),
        _ => false,
    }
}

/// Whether `word` in a header starts a body that is one plain statement.
fn starts_statement(word: &str, previous: &str) -> bool {
    match word {
        "SELECT" | "CALL" | "RETURN" | "SIGNAL" | "RESIGNAL" => true,
        // `BEFORE UPDATE ON t` is the trigger's event.
        "INSERT" | "UPDATE" | "DELETE" | "REPLACE" => !matches!(previous, "BEFORE" | "AFTER" | "OR"),
        // `CHARACTER SET x` and the type `SET(…)` are the header's.
        "SET" => !matches!(previous, "CHARACTER" | "CHAR" | "RETURNS"),
        _ => false,
    }
}

/// Reads one statement token by token. `END IF`, `END LOOP`, `END WHILE`,
/// `END REPEAT`, `END FOR` and `END CASE` close their own construct; a bare
/// `END` closes a block or a `CASE` value. `BEGIN` and `END` are words a
/// column may be called: they count only where a statement can start (and
/// `END` where a `CASE` value or `UNTIL` can end).
#[derive(Default)]
pub(super) struct Compound {
    lead: Lead,
    open: Vec<Open>,
    /// The next word starts a statement (where `IF` is not the function).
    at_statement: bool,
    /// The last word was END (the next decides what it closed).
    after_end: bool,
    /// The last token was a `.`: the next word is a name.
    after_dot: bool,
    /// The token before, upper-cased.
    previous: String,
    /// A `CREATE` of a procedure, function, trigger or event.
    program: bool,
    /// How deep in the header's parentheses.
    parens: u32,
    /// `DECLARE … HANDLER FOR …`: its statement may be a block.
    handler: bool,
}

impl Compound {
    /// Whether a `;` here is inside the statement.
    pub(super) fn inside(&self) -> bool {
        !self.open.is_empty()
    }

    /// Whether the statement is a stored program or a compound statement.
    pub(super) fn is_compound(&self) -> bool {
        self.program || self.lead == Lead::Compound
    }

    /// A `;` follows: an END just before it closed a block.
    pub(super) fn before_semicolon(&mut self) {
        if std::mem::take(&mut self.after_end) {
            self.open.pop();
        }
    }

    pub(super) fn read(&mut self, kind: TokenKind, text: &str) {
        if matches!(kind, TokenKind::Whitespace | TokenKind::Comment) {
            return;
        }
        let word = matches!(kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function);
        let upper = if word { text.to_ascii_uppercase() } else { String::new() };
        match self.lead {
            Lead::Start => match upper.as_str() {
                "CREATE" => self.lead = Lead::Create(1),
                "BEGIN" => self.lead = Lead::Begin,
                "IF" | "CASE" | "LOOP" | "WHILE" | "REPEAT" | "FOR" => self.enter(&upper, text),
                _ if word => self.lead = Lead::Name,
                _ => self.lead = Lead::Plain,
            },
            Lead::Create(words) if word => {
                self.lead = match upper.as_str() {
                    "PROCEDURE" | "FUNCTION" | "TRIGGER" | "EVENT" => {
                        self.program = true;
                        Lead::Header
                    }
                    "TABLE" | "VIEW" | "INDEX" | "DATABASE" | "SCHEMA" | "USER" | "ROLE" | "SEQUENCE" => Lead::Plain,
                    _ if words < 8 => Lead::Create(words + 1),
                    _ => Lead::Plain,
                }
            }
            // `DEFINER = `root`@`%``.
            Lead::Create(_) => {}
            Lead::Begin => self.lead = if upper == "NOT" { Lead::BeginNot } else { Lead::Plain },
            Lead::BeginNot => {
                if upper == "ATOMIC" {
                    self.lead = Lead::Compound;
                    self.open.push(Open::Block);
                    self.at_statement = true;
                } else {
                    self.lead = Lead::Plain;
                }
            }
            Lead::Name => self.lead = if text == ":" { Lead::Label } else { Lead::Plain },
            Lead::Label => match upper.as_str() {
                "BEGIN" | "LOOP" | "WHILE" | "REPEAT" | "FOR" => self.enter(&upper, text),
                _ => self.lead = Lead::Plain,
            },
            Lead::Header => match text {
                "(" => self.parens += 1,
                ")" => self.parens = self.parens.saturating_sub(1),
                _ if self.parens > 0 => {}
                // The body's first word starts a statement.
                _ if starts_body(&upper, &self.previous) => self.enter(&upper, text),
                _ if starts_statement(&upper, &self.previous) => self.lead = Lead::Plain,
                _ => {}
            },
            Lead::Plain => {}
            Lead::Compound => self.body(&upper, text),
        }
        self.previous = if word { upper } else { text.to_string() };
    }

    /// A compound statement's first construct.
    fn enter(&mut self, upper: &str, text: &str) {
        self.lead = Lead::Compound;
        self.at_statement = true;
        self.body(upper, text);
    }

    fn body(&mut self, upper: &str, text: &str) {
        // `end.column`: the END was a table's name.
        if text == "." {
            self.after_end = false;
        }
        if std::mem::take(&mut self.after_end) {
            let closed = match upper {
                "IF" => Some(Open::If),
                "LOOP" => Some(Open::Loop),
                "WHILE" => Some(Open::While),
                "REPEAT" => Some(Open::Repeat),
                "FOR" => Some(Open::For),
                "CASE" => Some(Open::CaseStatement),
                _ => None,
            };
            match closed {
                Some(kind) => {
                    // One whose opening was not counted closes nothing.
                    if self.open.last() == Some(&kind) {
                        self.open.pop();
                    }
                    self.at_statement = false;
                    return;
                }
                None => {
                    self.open.pop();
                }
            }
        }
        let at = std::mem::replace(&mut self.at_statement, false);
        if std::mem::take(&mut self.after_dot) && !upper.is_empty() {
            return;
        }
        // `THEN` and `ELSE` start a statement, except in a `CASE` value.
        let in_value = self.open.last() == Some(&Open::CaseValue);
        match upper {
            "BEGIN" if at || self.handler => {
                self.handler = false;
                self.open.push(Open::Block);
                self.at_statement = true;
            }
            "HANDLER" => self.handler = true,
            "CASE" if self.previous != "AS" => self.open.push(if at { Open::CaseStatement } else { Open::CaseValue }),
            "IF" if at => self.open.push(Open::If),
            "WHILE" if at => self.open.push(Open::While),
            "FOR" if at => self.open.push(Open::For),
            "LOOP" if at => {
                self.open.push(Open::Loop);
                self.at_statement = true;
            }
            "REPEAT" if at => {
                self.open.push(Open::Repeat);
                self.at_statement = true;
            }
            "DO" => self.at_statement = true,
            "THEN" | "ELSE" => self.at_statement = !in_value,
            "END" => {
                let mid_expression = matches!(self.open.last(), Some(Open::CaseValue | Open::Repeat));
                self.after_end = at || mid_expression && !expects_value(&self.previous);
            }
            "" => {
                // `;` ends a statement; `label:` precedes one.
                if text == ";" {
                    self.handler = false;
                }
                self.at_statement = text == ";" || text == ":";
                self.after_dot = text == ".";
            }
            _ => {}
        }
    }
}
