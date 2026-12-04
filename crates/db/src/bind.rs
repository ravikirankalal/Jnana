//! Bound values: a generated statement with placeholders and the values sent
//! separately (decision D6 for grid edits, phase 4 step 6.2). Reads stay
//! literal; only grid edits bind.
//!
//! The SQL runs with its placeholders; what people see is the SQL, the
//! bound values ([`BoundStatement::values_line`]) and, for copying, a literal
//! preview ([`BoundStatement::literal`]) that Jnana never runs.

use crate::engine::{BindStyle, LiteralStyle};
use crate::{Engine, ValueKind};

/// Longest value shown in a values line before it is cut with "…" (copy C4).
pub const VALUE_SHOWN_MAX: usize = 120;

/// One bound value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    /// The column it is for: review, messages and the log.
    pub column: String,
    /// `None` is NULL; otherwise the text the grid holds.
    pub value: Option<String>,
    /// From the column type: how the driver sends it and the dialect renders it.
    pub kind: ValueKind,
    /// The column's type as the grid knows it (the literal preview types by it).
    pub type_name: String,
    /// The catalog's base type, when the dialect needs it (PostgreSQL casts).
    pub bind_type: Option<String>,
}

impl Bind {
    pub fn new(column: impl Into<String>, type_name: impl Into<String>, value: Option<String>) -> Self {
        let type_name = type_name.into();
        Self { column: column.into(), value, kind: ValueKind::from_type_name(&type_name), type_name, bind_type: None }
    }

    pub fn with_bind_type(mut self, bind_type: Option<String>) -> Self {
        self.bind_type = bind_type;
        self
    }
}

/// A statement with the engine's placeholders and its values in placeholder order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundStatement {
    pub sql: String,
    pub binds: Vec<Bind>,
}

impl BoundStatement {
    /// A statement with no values (`BEGIN`, a NULL-key DELETE is still bound).
    pub fn plain(sql: impl Into<String>) -> Self {
        Self { sql: sql.into(), binds: Vec::new() }
    }

    /// Display only: the statement with each value written as a literal.
    pub fn literal(&self, engine: Engine, style: LiteralStyle) -> String {
        let dialect = engine.dialect();
        let literals: Vec<String> =
            self.binds.iter().map(|b| dialect.literal(&b.type_name, b.value.as_deref(), style)).collect();
        // Replace each placeholder, in order, by its literal: the placeholders
        // are found by re-rendering them, so a `?` or `$1` inside a quoted
        // identifier is never mistaken for one.
        let mut out = String::with_capacity(self.sql.len() + 16 * literals.len());
        let mut rest = self.sql.as_str();
        for (i, b) in self.binds.iter().enumerate() {
            let ph = dialect.placeholder(i + 1, b);
            match find_placeholder(rest, &ph, engine) {
                Some(at) => {
                    out.push_str(&rest[..at]);
                    out.push_str(&unwrap_placeholder(&ph, &literals[i], engine, b));
                    rest = &rest[at + ph.len()..];
                }
                None => break,
            }
        }
        out.push_str(rest);
        out
    }

    /// `$1 = 'cancelled', $2 = 10`: the values line of the log (copy C3/C4).
    pub fn values_line(&self, engine: Engine, style: LiteralStyle) -> String {
        self.values(engine, style, false, true)
    }

    /// `$1 status = 'cancelled', $2 id = 10`: the values line of Review, with
    /// the column names (copy C2/C4).
    pub fn named_values_line(&self, engine: Engine, style: LiteralStyle) -> String {
        self.values(engine, style, true, true)
    }

    /// The values line without cutting long values (for copies).
    pub fn values_line_full(&self, engine: Engine, style: LiteralStyle) -> String {
        self.values(engine, style, false, false)
    }

    fn values(&self, engine: Engine, style: LiteralStyle, named: bool, cut: bool) -> String {
        let dialect = engine.dialect();
        self.binds
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let label = label(engine, i + 1);
                let mut value = shown_value(dialect.literal(&b.type_name, b.value.as_deref(), style), b);
                if cut && value.chars().count() > VALUE_SHOWN_MAX {
                    value = value.chars().take(VALUE_SHOWN_MAX).collect::<String>() + "…";
                }
                if named { format!("{label} {} = {value}", b.column) } else { format!("{label} = {value}") }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The one-line logged form: the first line of `sql`, then
    /// `  -- ` and the values line (as Oracle's traced reads are logged).
    pub fn logged(&self, engine: Engine, style: LiteralStyle) -> String {
        let first = self.sql.lines().next().unwrap_or("");
        if self.binds.is_empty() { first.to_string() } else { format!("{first}  -- {}", self.values_line(engine, style)) }
    }

    /// The full SQL with the values comment on its own line (Copy cell).
    pub fn copied(&self, engine: Engine, style: LiteralStyle) -> String {
        if self.binds.is_empty() {
            self.sql.clone()
        } else {
            format!("{}\n-- {}", self.sql, self.values_line_full(engine, style))
        }
    }
}

/// How a placeholder is named in a values line: `$1`, `:1`, and MySQL's `?`
/// numbered `1` (copy C4).
fn label(engine: Engine, n: usize) -> String {
    match engine.capabilities().bind_style {
        BindStyle::Dollar => format!("${n}"),
        BindStyle::Colon => format!(":{n}"),
        BindStyle::Question => n.to_string(),
    }
}

/// The value as a values line shows it: numbers and booleans bare, NULL as
/// `NULL`, everything else as its literal. A wrapper (`TO_DATE(…)`,
/// `HEXTORAW(…)`, `DATE '…'`) is shown as the quoted value it wraps.
fn shown_value(literal: String, b: &Bind) -> String {
    let Some(v) = b.value.as_deref() else { return "NULL".into() };
    if literal.starts_with('\'') || literal == "NULL" || !literal.contains('\'') {
        return literal;
    }
    format!("'{}'", v.trim().replace('\'', "''"))
}

/// Where `ph` is in `sql` outside quotes, from the start.
fn find_placeholder(sql: &str, ph: &str, engine: Engine) -> Option<usize> {
    let marker = ph_marker(ph, engine)?;
    for t in engine.dialect().tokenize(sql) {
        if t.kind == crate::sql::TokenKind::Param && &sql[t.start..t.end] == marker {
            // The placeholder may wrap the marker (`CAST($1 AS int)`):
            // find the wrapper's start before it.
            let lead = ph.find(marker)?;
            let start = t.start.checked_sub(lead)?;
            if sql[start..].starts_with(ph) {
                return Some(start);
            }
        }
    }
    None
}

/// The bare parameter inside a placeholder: `$1`, `?`, `:1`.
fn ph_marker(ph: &str, engine: Engine) -> Option<&str> {
    let start = ph.find(['$', '?', ':'])?;
    let rest = &ph[start..];
    let len = match engine.capabilities().bind_style {
        BindStyle::Question => 1,
        _ => 1 + rest[1..].chars().take_while(|c| c.is_ascii_digit()).count(),
    };
    Some(&rest[..len])
}

/// The literal in place of a whole placeholder. A PostgreSQL cast keeps the
/// literal bare (the literal is already typed by the column), as do Oracle's
/// wrappers (the literal carries its own).
fn unwrap_placeholder(_ph: &str, literal: &str, _engine: Engine, _b: &Bind) -> String {
    literal.to_string()
}

/// A value that cannot be bound, found before anything is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindError {
    /// A numeric column's value is not a number (Oracle binds numbers as numbers).
    NotANumber { column: String, value: String },
}

impl BindError {
    /// The Review dialog's message (copy C5).
    pub fn message(&self) -> String {
        match self {
            BindError::NotANumber { column, .. } => format!(
                "{column} needs a number, so these changes weren’t applied. Fix the value in the grid and review again."
            ),
        }
    }
}

impl std::fmt::Display for BindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for BindError {}
