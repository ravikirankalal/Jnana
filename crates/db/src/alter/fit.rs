//! How a type would suit a column of a draft ([`Draft::type_fit`]), for the
//! type list: every value fits, some may not, the server will refuse, or
//! nothing is claimed. Worked out from the table as read, with no read per
//! entry. `Fits` is only said where a rule is known.
//!
//! Not here: counting the values in the way (`check`), the refusals said on a
//! plan's step (`engine/<name>/alter.rs`, `convert`).

use super::convert::{oracle_crosses_character_sets, oracle_needs_empty, postgres_base, postgres_name, postgres_wont_convert};
use super::diff::digits;
use super::draft::{Draft, LineId, same_type};
use super::read::KeyTarget;
use super::table::{DependentKind, KeyKind};
use crate::Engine;
use crate::catalog::ForeignKey;

/// What the page knows besides the table: all may be left empty.
#[derive(Debug, Clone, Copy, Default)]
pub struct FitContext<'a> {
    /// What keys can point to (`Connection::key_targets`).
    pub targets: &'a [KeyTarget],
    /// Foreign keys of other tables (`Connection::foreign_keys`).
    pub incoming: &'a [ForeignKey],
    /// The table is known to have no rows (read, not estimated).
    pub empty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeFit {
    /// Every value converts and fits.
    Fits,
    /// It converts, but values may be refused, cut or rounded; the draft's
    /// checks count them once it is chosen.
    DependsOnValues(Risk),
    /// The server will refuse it.
    WontConvert(Unfit),
    /// Nothing is claimed.
    Unknown,
}

/// What may happen to a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    /// Longer than the new length.
    Longer,
    /// Outside the new range or digits.
    OutOfRange,
    Rounded,
    /// Part of it is left behind (a time of day, say).
    Cut,
    /// It has to read as the new type.
    Parsed,
    /// Oracle: a number gets narrower only while the column is empty.
    HasValues,
    /// The type has a condition of its own (a domain).
    Constrained,
}

/// Why the server will refuse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    /// PostgreSQL can't convert it by itself: it needs a `USING`.
    NeedsUsing,
    /// Oracle: another kind of type only while the column has no values.
    NeedsEmpty,
    /// The column is a foreign key to a column of this type.
    TargetType { table: String, column: String, type_sql: String },
    /// Another table's foreign key points at the column.
    Referenced { table: String },
    /// The column is numbered by the server.
    Identity,
    /// Its default isn't a value of the type.
    Default,
    /// PostgreSQL: a view uses the column.
    UsedByView,
    /// PostgreSQL: a policy, trigger or generated column uses it.
    UsedBy { kind: DependentKind, name: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Whole { digits: i32, bytes: u8, unsigned: bool },
    Exact(Option<(i32, i32)>),
    Approx(u8),
    /// `len`: characters (`None`: any); `chars`: Oracle counts characters.
    Text { len: Option<u64>, chars: bool },
    Bytes(Option<u64>),
    Bool,
    Date,
    Time,
    Stamp { precision: u8 },
    /// MySQL `timestamp`: ends in 2038.
    Moment,
    Interval,
    /// A type that only equals itself.
    Own(String),
}

fn size(type_sql: &str) -> Option<u64> {
    type_sql.split_once('(')?.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn exact(type_sql: &str) -> Option<Kind> {
    let (precision, scale) = digits(type_sql)?;
    Some(Kind::Exact(scale.map(|s| (precision, s))))
}

fn postgres_kind(type_sql: &str, draft: &Draft) -> Option<Kind> {
    let limits = &draft.base().limits;
    let name = postgres_base(postgres_name(type_sql), limits);
    let whole = |digits, bytes| Some(Kind::Whole { digits, bytes, unsigned: false });
    Some(match name.as_str() {
        "smallint" => return whole(5, 2),
        "integer" => return whole(10, 4),
        "bigint" => return whole(19, 8),
        "numeric" => return exact(type_sql).filter(|_| postgres_name(type_sql) == "numeric").or(Some(Kind::Exact(None))),
        "real" => Kind::Approx(4),
        "double precision" => Kind::Approx(8),
        "text" => Kind::Text { len: None, chars: true },
        "character varying" => Kind::Text { len: size(type_sql), chars: true },
        "character" => Kind::Text { len: Some(size(type_sql).unwrap_or(1)), chars: true },
        "boolean" => Kind::Bool,
        "date" => Kind::Date,
        "time without time zone" | "time with time zone" => Kind::Time,
        "timestamp without time zone" | "timestamp with time zone" => {
            Kind::Stamp { precision: size(type_sql).map_or(6, |p| p.min(6) as u8) }
        }
        "interval" => Kind::Interval,
        "uuid" | "json" | "jsonb" | "bytea" => Kind::Own(name.clone()),
        other if limits.type_bases.iter().any(|(t, base)| t == other && base.is_empty()) => Kind::Own(other.to_string()),
        _ => return None,
    })
}

fn mysql_kind(type_sql: &str) -> Option<Kind> {
    let t = type_sql.trim().to_ascii_lowercase();
    let base = t.split(['(', ' ']).next().unwrap_or_default();
    let unsigned = t.contains("unsigned");
    let whole = |digits, bytes| Some(Kind::Whole { digits, bytes, unsigned });
    let text = |len: u64| Some(Kind::Text { len: Some(len), chars: true });
    Some(match base {
        "tinyint" => return whole(3, 1),
        "bool" | "boolean" => return Some(Kind::Whole { digits: 3, bytes: 1, unsigned: false }),
        "smallint" => return whole(5, 2),
        "mediumint" => return whole(8, 3),
        "int" | "integer" => return whole(10, 4),
        "bigint" => return whole(20, 8),
        "decimal" | "numeric" => {
            let mut numbers = t.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<i32>().ok());
            Kind::Exact(Some((numbers.next().unwrap_or(10), numbers.next().unwrap_or(0))))
        }
        "float" => Kind::Approx(4),
        "double" | "real" => Kind::Approx(8),
        "char" => return text(size(&t).unwrap_or(1)),
        // A row holds 65,535 bytes: a longer varchar is refused or remade.
        "varchar" => return text(size(&t).filter(|n| *n <= 16_383)?),
        "tinytext" => return text(63),
        "text" => return text(16_383),
        "mediumtext" => return text(4_000_000),
        "longtext" => return text(1_000_000_000),
        "binary" => Kind::Bytes(Some(size(&t).unwrap_or(1))),
        "varbinary" => Kind::Bytes(Some(size(&t)?)),
        "tinyblob" => Kind::Bytes(Some(255)),
        "blob" => Kind::Bytes(Some(65_535)),
        "mediumblob" | "longblob" => Kind::Bytes(None),
        "date" => Kind::Date,
        "datetime" => Kind::Stamp { precision: size(&t).map_or(0, |p| p.min(6) as u8) },
        "timestamp" => Kind::Moment,
        "time" => Kind::Time,
        "year" | "json" | "bit" | "enum" | "set" => Kind::Own(t.clone()),
        _ => return None,
    })
}

fn oracle_kind(type_sql: &str) -> Option<Kind> {
    let t = type_sql.trim().to_ascii_uppercase();
    let base = t.split('(').next().unwrap_or_default().trim();
    let text = |chars: bool| Kind::Text { len: Some(size(&t).unwrap_or(1)), chars };
    Some(match base {
        "NUMBER" | "NUMERIC" | "DECIMAL" | "INTEGER" | "INT" | "SMALLINT" => return exact(&t),
        "VARCHAR2" | "VARCHAR" | "CHAR" => text(t.contains("CHAR)")),
        "NVARCHAR2" | "NCHAR" => text(true),
        "DATE" => Kind::Date,
        "TIMESTAMP" => Kind::Stamp { precision: size(&t).map_or(6, |p| p.min(9) as u8) },
        "RAW" => Kind::Bytes(Some(size(&t)?)),
        "CLOB" | "BLOB" | "BINARY_FLOAT" | "BINARY_DOUBLE" => Kind::Own(base.to_string()),
        _ => return None,
    })
}

/// The characters a value takes when written as text.
fn width(kind: &Kind) -> u64 {
    match kind {
        Kind::Whole { digits, .. } => *digits as u64 + 1,
        Kind::Exact(Some((precision, scale))) => (*precision + (-*scale).max(0) + 3) as u64,
        Kind::Bool => 5,
        Kind::Date => 10,
        Kind::Time => 21,
        Kind::Stamp { .. } | Kind::Moment => 35,
        Kind::Approx(_) => 24,
        _ => 200,
    }
}

/// What may happen to values of `from` stored as `to`, where the server
/// converts between them.
fn by_values(from: &Kind, to: &Kind) -> TypeFit {
    use Kind::*;
    let may = |risk| TypeFit::DependsOnValues(risk);
    let fits_if = |ok: bool, risk| if ok { TypeFit::Fits } else { may(risk) };
    match (from, to) {
        (Whole { bytes: a, unsigned: ua, .. }, Whole { bytes: b, unsigned: ub, .. }) => {
            fits_if((ua == ub && b >= a) || (*ua && !*ub && b > a), Risk::OutOfRange)
        }
        (Whole { .. }, Exact(None)) => TypeFit::Fits,
        (Whole { digits, .. }, Exact(Some((p, s)))) => fits_if(p - s >= *digits, Risk::OutOfRange),
        (Exact(Some((p, 0))), Whole { digits, .. }) if p < digits => TypeFit::Fits,
        (Exact(_), Whole { .. }) => may(Risk::Rounded),
        (Exact(_), Exact(None)) => TypeFit::Fits,
        (Exact(None), Exact(Some(_))) => may(Risk::OutOfRange),
        (Exact(Some((p, s))), Exact(Some((q, t)))) if t < s => may(if q - t < p - s { Risk::OutOfRange } else { Risk::Rounded }),
        (Exact(Some((p, s))), Exact(Some((q, t)))) => fits_if(q - t >= p - s, Risk::OutOfRange),
        (Approx(a), Approx(b)) => fits_if(b >= a, Risk::Rounded),
        (Whole { digits, .. }, Approx(b)) => fits_if(*b == 8 && *digits <= 10, Risk::Rounded),
        (Approx(_) | Exact(_), Approx(_) | Exact(_) | Whole { .. }) => may(Risk::Rounded),
        (Text { .. }, Text { len: None, .. }) => TypeFit::Fits,
        // Characters counted as bytes may no longer fit.
        (Text { len: Some(a), chars: ca }, Text { len: Some(b), chars: cb }) => fits_if(a <= b && (*cb || !*ca), Risk::Longer),
        (Text { len: None, .. }, Text { .. }) => may(Risk::Longer),
        (Text { .. }, _) => may(Risk::Parsed),
        (_, Text { len: None, .. }) => TypeFit::Fits,
        (Bytes(_) | Own(_), Text { .. }) => may(Risk::Parsed),
        (other, Text { len: Some(b), .. }) => fits_if(*b >= width(other), Risk::Longer),
        (Bytes(_), Bytes(None)) => TypeFit::Fits,
        (Bytes(Some(a)), Bytes(Some(b))) => fits_if(a <= b, Risk::Longer),
        (Bytes(None), Bytes(Some(_))) => may(Risk::Longer),
        (Date, Stamp { .. }) => TypeFit::Fits,
        (Date | Stamp { .. }, Moment) => may(Risk::OutOfRange),
        (Moment, Stamp { .. }) => TypeFit::Fits,
        (Stamp { .. } | Moment, Date | Time) => may(Risk::Cut),
        (Stamp { precision: a }, Stamp { precision: b }) => fits_if(b >= a, Risk::Rounded),
        (Time, Interval) => TypeFit::Fits,
        (Interval, Time) => may(Risk::Cut),
        (a, b) if a == b => TypeFit::Fits,
        _ => TypeFit::Unknown,
    }
}

/// Whether a foreign key's column of type `own` can point at one of type
/// `target`; `None` when it isn't sure.
fn pairs(engine: Engine, own: &Kind, target: &Kind) -> Option<bool> {
    use Kind::*;
    match (engine, own, target) {
        (Engine::Oracle, Exact(_), Exact(_)) | (_, Text { .. }, Text { .. }) => Some(true),
        (Engine::Postgres, Whole { .. }, Whole { .. }) => Some(true),
        // PostgreSQL compares some numbers across types: left to the server.
        (Engine::Postgres, Whole { .. } | Exact(_) | Approx(_), Whole { .. } | Exact(_) | Approx(_)) => None,
        // MySQL and MariaDB want the same size and sign.
        (_, a, b) => Some(a == b),
    }
}

impl Draft {
    /// The type of the column a foreign key on `column` points at, for the
    /// head of the type list.
    pub fn target_type(&self, column: LineId, context: &FitContext) -> Option<String> {
        self.target(column, context).map(|(_, _, type_sql)| type_sql)
    }

    /// `(table, column, type)` of what `column`'s foreign key points at.
    fn target(&self, column: LineId, context: &FitContext) -> Option<(String, String, String)> {
        self.keys().iter().filter(|k| !k.dropped).find_map(|k| {
            let KeyKind::Foreign(f) = &k.value.kind else { return None };
            let at = k.value.columns.iter().position(|c| c.column == column)?;
            let to = f.columns.get(at)?;
            let type_sql = if f.schema == self.base().schema && f.table == self.base().name {
                self.base().column(to)?.type_sql.clone()
            } else {
                context.targets.iter().filter(|t| t.schema == f.schema && t.table == f.table).find_map(|t| {
                    let at = t.columns.iter().position(|c| c == to)?;
                    t.types.get(at).cloned()
                })?
            };
            Some((f.table.clone(), to.clone(), type_sql))
        })
    }

    /// How `wanted` would suit the column `column`, compared with the type the
    /// server has (not one typed in between).
    pub fn type_fit(&self, column: LineId, wanted: &str, context: &FitContext) -> TypeFit {
        let Some(line) = self.column(column) else { return TypeFit::Unknown };
        let engine = self.base().engine;
        let was = self.column_was(column);
        if was.is_some_and(|w| same_type(engine, wanted, &w.type_sql)) {
            return TypeFit::Fits;
        }
        let kind = |type_sql: &str| match engine {
            Engine::Postgres => postgres_kind(type_sql, self),
            Engine::MySql => mysql_kind(type_sql),
            Engine::Oracle => oracle_kind(type_sql),
        };
        let Some(to) = kind(wanted) else { return TypeFit::Unknown };
        let limits = &self.base().limits;
        if engine == Engine::Postgres
            && was.is_some_and(|w| postgres_wont_convert(&w.type_sql, wanted, limits))
        {
            return TypeFit::WontConvert(Unfit::NeedsUsing);
        }

        // What the column is, whatever its values.
        if line.value.identity.is_some() {
            let numbered = match engine {
                Engine::Postgres => matches!(to, Kind::Whole { .. }),
                Engine::MySql => matches!(to, Kind::Whole { .. } | Kind::Approx(_)),
                Engine::Oracle => matches!(to, Kind::Exact(_)),
            };
            if !numbered {
                return TypeFit::WontConvert(Unfit::Identity);
            }
        }
        if let Some(text) = line.value.default.as_deref().and_then(|d| d.strip_prefix('\'')?.split_once('\'').map(|(t, _)| t)) {
            let not_a_number = matches!(to, Kind::Whole { .. } | Kind::Exact(_) | Kind::Approx(_)) && text.parse::<f64>().is_err();
            let too_long = matches!(to, Kind::Text { len: Some(n), .. } if text.chars().count() as u64 > n);
            if not_a_number || too_long {
                return TypeFit::WontConvert(Unfit::Default);
            }
        }
        if let Some((table, target, type_sql)) = self.target(column, context) {
            match kind(&type_sql).and_then(|t| pairs(engine, &to, &t)) {
                Some(true) => {}
                Some(false) => return TypeFit::WontConvert(Unfit::TargetType { table, column: target, type_sql }),
                None => return TypeFit::Unknown,
            }
        }

        let Some(was) = was else { return TypeFit::Fits };
        if engine == Engine::Postgres {
            if limits.viewed_columns.contains(&was.name) {
                return TypeFit::WontConvert(Unfit::UsedByView);
            }
            let used = limits.dependents.iter().find(|d| {
                d.column == was.name
                    && matches!(d.kind, DependentKind::Policy | DependentKind::Trigger | DependentKind::GeneratedColumn)
            });
            if let Some(d) = used {
                return TypeFit::WontConvert(Unfit::UsedBy { kind: d.kind, name: d.name.clone() });
            }
        }
        let Some(from) = kind(&was.type_sql) else { return TypeFit::Unknown };
        // Text to text, number to number: what keys and conditions still take.
        let same_family = std::mem::discriminant(&from) == std::mem::discriminant(&to);
        let referencing = context.incoming.iter().find(|f| {
            f.to.0 == self.base().schema && f.to.1 == self.base().name && f.to_cols.contains(&was.name)
        });
        if let Some(f) = referencing {
            let refused = match engine {
                Engine::MySql => !matches!((&from, &to), (Kind::Text { .. }, Kind::Text { .. })),
                Engine::Postgres => !same_family,
                Engine::Oracle => false,
            };
            if refused {
                return TypeFit::WontConvert(Unfit::Referenced { table: f.from.1.clone() });
            }
        }
        let conditioned = self.base().keys.iter().any(|k| {
            (matches!(k.kind, KeyKind::Check(_)) || k.drop_only.is_some()) && k.columns.iter().any(|c| c.name == was.name)
        });
        if engine == Engine::Postgres && conditioned && !same_family {
            return TypeFit::Unknown;
        }
        let keyed = self.keys().iter().any(|k| {
            !k.dropped && k.value.kind == KeyKind::Primary && k.value.columns.iter().any(|c| c.column == column)
        });
        let long = |t: &str| ["text", "blob"].iter().any(|k| t.to_ascii_lowercase().ends_with(k));
        if engine == Engine::MySql && keyed && long(wanted) {
            return TypeFit::Unknown;
        }
        // Oracle refuses some changes to or from a LOB with no values at all.
        let lob = |k: &Kind| matches!(k, Kind::Own(name) if name == "CLOB" || name == "BLOB");
        if engine == Engine::Oracle && from != to && (lob(&from) || lob(&to)) && context.empty {
            return TypeFit::Unknown;
        }
        if context.empty {
            return TypeFit::Fits;
        }
        if engine == Engine::Oracle {
            // National and database character types: neither certainty.
            if oracle_crosses_character_sets(&was.type_sql, wanted) {
                let shorter = size(wanted).zip(size(&was.type_sql)).is_some_and(|(new, old)| new < old);
                return TypeFit::DependsOnValues(if shorter { Risk::Longer } else { Risk::Parsed });
            }
            if oracle_needs_empty(&was.type_sql, wanted) {
                return TypeFit::WontConvert(Unfit::NeedsEmpty);
            }
            if let (Kind::Exact(a), Kind::Exact(b)) = (&from, &to) {
                let narrower = match (a, b) {
                    (_, None) => false,
                    (None, Some(_)) => true,
                    (Some((p, s)), Some((q, t))) => q < p || t < s || q - t < p - s,
                };
                return if narrower { TypeFit::DependsOnValues(Risk::HasValues) } else { TypeFit::Fits };
            }
            // Only these are measured or documented to go with values.
            return match (&from, &to) {
                (Kind::Text { .. }, Kind::Text { .. }) | (Kind::Date, Kind::Stamp { .. }) => by_values(&from, &to),
                (Kind::Stamp { precision: a }, Kind::Stamp { precision: b }) if b >= a => TypeFit::Fits,
                (Kind::Bytes(_), Kind::Bytes(_)) => by_values(&from, &to),
                _ => TypeFit::Unknown,
            };
        }
        // A domain's condition is checked on every value.
        if engine == Engine::Postgres
            && limits.type_bases.iter().any(|(t, base)| !base.is_empty() && *t == postgres_name(wanted))
        {
            return TypeFit::DependsOnValues(Risk::Constrained);
        }
        // Characters are counted from the text type the server has.
        if let (Kind::Text { len: None, .. }, Kind::Text { len: Some(_), .. }) = (&from, &to) {
            return TypeFit::DependsOnValues(Risk::Longer);
        }
        by_values(&from, &to)
    }
}
