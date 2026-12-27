//! What was typed in a cell, put into the draft, or why it can't be kept.
//!
//! Not here: the open field (`typing`), what each cell takes (`grid`).

use jnana_db::alter::{ColumnDefault, Draft, DraftLine, ForeignRef, KeyKind, KeyTarget, LineId, Offer, OnDelete};

use super::grid::{self, At, Part};

fn no_target(value: &str) -> String {
    format!("No key can point to “{value}”: it isn’t a table’s primary key or a unique column.")
}

/// A type cell as people write a column: "numeric(10,2) not null default 0".
struct TypeLine {
    kind: String,
    not_null: Option<bool>,
    default: Option<String>,
}

impl TypeLine {
    /// What can't be split is all type, for the server to judge.
    fn read(value: &str) -> Self {
        Self::split(value).unwrap_or_else(|| Self { kind: value.into(), not_null: None, default: None })
    }

    fn split(value: &str) -> Option<Self> {
        let words = words_of(value);
        let is = |at: usize, word: &str| words.get(at).is_some_and(|(_, w)| w.eq_ignore_ascii_case(word));
        let not_null = |at: usize| is(at, "not") && is(at + 1, "null");
        let mut at = (1..words.len()).find(|at| not_null(*at) || is(*at, "null") || is(*at, "default"))?;
        let kind = value[..words[at].0].trim().to_string();
        let mut line = Self { kind, not_null: None, default: None };
        while at < words.len() {
            if not_null(at) && line.not_null.is_none() {
                (line.not_null, at) = (Some(true), at + 2);
            } else if is(at, "null") && line.not_null.is_none() {
                (line.not_null, at) = (Some(false), at + 1);
            } else if is(at, "default") && line.default.is_none() && at + 1 < words.len() {
                // The expression runs to the end, or to "not null".
                let end = (at + 2..words.len()).find(|end| not_null(*end)).unwrap_or(words.len());
                let stop = words.get(end).map_or(value.len(), |word| word.0);
                line.default = Some(value[words[at + 1].0..stop].trim().to_string());
                at = end;
            } else {
                return None;
            }
        }
        Some(line)
    }
}

/// The words outside quotes and brackets, each with where it starts; a quoted
/// or bracketed part belongs to the word it is in.
fn words_of(value: &str) -> Vec<(usize, &str)> {
    let mut words = Vec::new();
    let (mut start, mut depth, mut quote) = (None, 0usize, None);
    for (at, c) in value.char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, c) if c.is_whitespace() && depth == 0 => {
                if let Some(from) = start.take() {
                    words.push((from, &value[from..at]));
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(at);
    }
    if let Some(from) = start {
        words.push((from, &value[from..]));
    }
    words
}

/// The target called `label`, with the rules of `was`.
fn target(draft: &Draft, targets: &[KeyTarget], label: &str, was: Option<&ForeignRef>) -> Option<ForeignRef> {
    let found = targets.iter().find(|target| {
        grid::target_label(draft, &target.schema, &target.table, &target.columns).eq_ignore_ascii_case(label)
            || super::offers::full(target).eq_ignore_ascii_case(label)
    })?;
    Some(ForeignRef {
        schema: found.schema.clone(),
        table: found.table.clone(),
        columns: found.columns.clone(),
        on_delete: was.map(|was| was.on_delete).unwrap_or_default(),
        on_update: was.map(|was| was.on_update).unwrap_or_default(),
    })
}

/// "a, b desc" as the key's columns.
fn key_columns(draft: &Draft, value: &str) -> Result<Vec<(LineId, bool)>, String> {
    // A dropped column a key still names stays in its list: the plan says so.
    let named = |name: &str| {
        let found = |dropped: bool| {
            let mut columns = draft.columns().iter().filter(|column| column.dropped == dropped);
            columns
                .clone()
                .find(|column| column.value.name == name)
                .or_else(|| columns.find(|column| column.value.name.eq_ignore_ascii_case(name)))
        };
        found(false).or_else(|| found(true)).map(|column| column.id)
    };
    let mut columns = Vec::new();
    for part in value.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let (name, descending) = match named(part) {
            Some(_) => (part, false),
            None => match part.rsplit_once(' ') {
                Some((name, order)) if order.eq_ignore_ascii_case("desc") => (name.trim(), true),
                Some((name, order)) if order.eq_ignore_ascii_case("asc") => (name.trim(), false),
                _ => (part, false),
            },
        };
        let Some(id) = named(name) else { return Err(format!("The table has no column called “{name}”.")) };
        columns.push((id, descending));
    }
    Ok(columns)
}

/// Writes `value` into the cell at `at`. `had`: what the cell held.
pub(super) fn write(draft: &mut Draft, offer: &Offer, targets: &[KeyTarget], at: At, had: &str, value: &str) -> Result<(), String> {
    match grid::line(draft, offer, at) {
        Some(DraftLine::Table) => match at.cell {
            grid::TABLE_NAME if value.is_empty() && !draft.is_new_table() => return Err(format!("A table needs a name, so it is {had} again.")),
            grid::TABLE_NAME => draft.set_name(value),
            _ => draft.set_comment(value),
        },
        Some(DraftLine::Column(id)) => match at.cell {
            grid::NAME if value.is_empty() => return Err(format!("A column needs a name, so it is {had} again.")),
            grid::NAME => draft.set_column_name(id, value),
            grid::KIND if value.is_empty() => return Err(format!("A column needs a type, so it is {had} again.")),
            grid::KIND => {
                let line = TypeLine::read(value);
                if let Some(missing) = super::offers::not_whole(&line.kind) {
                    return Err(format!("{} needs {missing}, so it is {had} again.", line.kind));
                }
                draft.set_column_type(id, &line.kind);
                if let Some(not_null) = line.not_null {
                    draft.set_nullable(id, !not_null);
                }
                if let Some(default) = line.default {
                    draft.set_default(id, ColumnDefault::Expression(default));
                }
            }
            grid::DEFAULT => {
                let identity = grid::identity_word(draft, offer, id).is_some_and(|word| word.eq_ignore_ascii_case(value));
                draft.set_default(
                    id,
                    match value {
                        "" => ColumnDefault::None,
                        _ if identity => ColumnDefault::Identity(offer.identity.0),
                        expression => ColumnDefault::Expression(expression.into()),
                    },
                );
            }
            grid::TARGET if value.is_empty() => draft.set_points_to(id, None),
            grid::TARGET => {
                let was = match grid::foreign_of(draft, id).map(|key| &key.value.kind) {
                    Some(KeyKind::Foreign(to)) => Some(to.clone()),
                    _ => None,
                };
                let to = target(draft, targets, value, was.as_ref()).filter(|to| to.columns.len() == 1).ok_or_else(|| no_target(value))?;
                draft.set_points_to(id, Some(to));
            }
            grid::COMMENT => draft.set_column_comment(id, value),
            _ => {}
        },
        Some(DraftLine::Key(id)) => {
            let Some(kind) = draft.key(id).map(|key| key.value.kind.clone()) else { return Ok(()) };
            match (grid::part(at), kind) {
                (Some(Part::Over), KeyKind::Check(_)) => draft.set_check(id, value),
                (Some(Part::Over), _) => {
                    let columns = key_columns(draft, value)?;
                    draft.set_key_columns(id, &columns);
                }
                (Some(Part::Target), KeyKind::Foreign(was)) => {
                    let to = target(draft, targets, value, Some(&was)).ok_or_else(|| no_target(value))?;
                    draft.set_target(id, to);
                }
                (Some(Part::Rule), KeyKind::Foreign(was)) => {
                    let rules = grid::rules(offer);
                    let restrict = [OnDelete::Restrict].into_iter().filter(|_| super::words::names_rule(value, OnDelete::Restrict));
                    let Some(rule) = rules.iter().map(|(rule, _)| *rule).find(|rule| super::words::names_rule(value, *rule)).or_else(|| {
                        // RESTRICT typed is the same refusal.
                        restrict.map(|_| OnDelete::NoAction).next()
                    }) else {
                        let words: Vec<&str> = rules.iter().map(|(_, word)| *word).collect();
                        return Err(format!("On delete is one of: {}.", words.join(", ")));
                    };
                    // "refuse" is two rules to the server: the one it has stays.
                    let refuses = |rule| matches!(rule, OnDelete::NoAction | OnDelete::Restrict);
                    if !(refuses(rule) && refuses(was.on_delete)) {
                        draft.set_on_delete(id, rule);
                    }
                }
                (Some(Part::Name), _) => draft.set_key_name(id, value),
                _ => {}
            }
        }
        None => {}
    }
    Ok(())
}
