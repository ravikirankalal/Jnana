//! A table tab's table query as the session keeps it (14l): its filters
//! (all or any), sorts and limit, so a table tab comes back the way it was
//! left when its connection is reopened. States saved before the query was
//! always shown also hold `view=pills|sql`; it is skipped.
//!
//! [`TableState::to_line`] writes one line of tab-separated `key=value`
//! fields, escaped so it never holds a newline. [`TableState::from_line`]
//! reads it back, skipping fields it doesn't know (a newer Jnana's) and
//! keeping the defaults for fields that are missing (an older one's):
//!
//! ```text
//! limit=100	any=0	sort=total|desc	filter=status|text|eq|paid|
//! ```
//!
//! Inside a field, `|` separates parts; `\` escapes `\`, `|`, tab, newline
//! and carriage return (`\\`, `\p`, `\t`, `\n`, `\r`).

use jnana_db::sql::{Filter, FilterOp, TableQuery};

/// What a table tab's table query bar holds that is cheap to restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableState {
    /// The filters, in the order the bar shows them.
    pub filters: Vec<Filter>,
    /// Join the filters with OR instead of AND.
    pub any: bool,
    /// Column and descending, in priority order.
    pub sorts: Vec<(String, bool)>,
    /// `None` is "No limit".
    pub limit: Option<usize>,
    /// The column the rows are grouped by (phase 22).
    pub group: Option<String>,
}

impl Default for TableState {
    fn default() -> Self {
        Self::from_query(&TableQuery::default())
    }
}

impl TableState {
    pub fn from_query(query: &TableQuery) -> Self {
        Self {
            filters: query.filters.clone(),
            any: query.any,
            sorts: query.sorts.clone(),
            limit: query.limit,
            group: query.group.clone(),
        }
    }

    /// The table query it restores.
    pub fn to_query(&self) -> TableQuery {
        TableQuery {
            filters: self.filters.clone(),
            any: self.any,
            sorts: self.sorts.clone(),
            limit: self.limit,
            group: self.group.clone(),
            style: Default::default(),
        }
    }

    /// Whether it is what a new table tab starts with (nothing worth keeping).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// One line, tab-separated, without newlines (see the module docs).
    pub fn to_line(&self) -> String {
        let mut fields = vec![
            format!("limit={}", self.limit.map_or_else(|| "none".to_string(), |l| l.to_string())),
            format!("any={}", u8::from(self.any)),
        ];
        if let Some(group) = &self.group {
            fields.push(format!("group={}", escape(group)));
        }
        for (column, desc) in &self.sorts {
            fields.push(format!("sort={}|{}", escape(column), if *desc { "desc" } else { "asc" }));
        }
        for f in &self.filters {
            fields.push(format!(
                "filter={}|{}|{}|{}|{}",
                escape(&f.column),
                escape(&f.type_name),
                op_name(f.op),
                escape(&f.value),
                escape(&f.value2)
            ));
        }
        fields.join("\t")
    }

    /// Reads [`Self::to_line`]'s form. Never fails: unknown fields, unknown
    /// operators and malformed values are skipped, missing fields keep the
    /// defaults (an empty line is the default state).
    pub fn from_line(line: &str) -> Self {
        let mut state = Self::default();
        for field in line.trim_end_matches(['\r', '\n']).split('\t') {
            let Some((key, value)) = field.split_once('=') else { continue };
            match key.trim() {
                "limit" => match value.trim() {
                    "none" => state.limit = None,
                    v => {
                        if let Ok(l) = v.parse::<usize>()
                            && l > 0
                        {
                            state.limit = Some(l);
                        }
                    }
                },
                "any" => state.any = matches!(value.trim(), "1" | "true"),
                "group" => {
                    let parts = split_parts(value);
                    state.group = parts.into_iter().next().filter(|c| !c.is_empty());
                }
                "sort" => {
                    let parts = split_parts(value);
                    let Some(column) = parts.first().filter(|c| !c.is_empty()) else { continue };
                    let desc = parts.get(1).is_some_and(|d| d == "desc");
                    if !state.sorts.iter().any(|(c, _)| c == column) {
                        state.sorts.push((column.clone(), desc));
                    }
                }
                "filter" => {
                    let parts = split_parts(value);
                    let (Some(column), Some(type_name), Some(op)) =
                        (parts.first(), parts.get(1), parts.get(2).and_then(|o| op_from_name(o)))
                    else {
                        continue;
                    };
                    if column.is_empty() {
                        continue;
                    }
                    let mut filter = Filter::new(column.clone(), type_name.clone(), op, parts.get(3).cloned().unwrap_or_default());
                    filter.value2 = parts.get(4).cloned().unwrap_or_default();
                    state.filters.push(filter);
                }
                _ => {}
            }
        }
        state
    }
}

/// The operator's stable name in the line form.
fn op_name(op: FilterOp) -> &'static str {
    match op {
        FilterOp::Eq => "eq",
        FilterOp::Ne => "ne",
        FilterOp::Gt => "gt",
        FilterOp::Lt => "lt",
        FilterOp::Ge => "ge",
        FilterOp::Le => "le",
        FilterOp::Between => "between",
        FilterOp::Contains => "contains",
        FilterOp::NotContains => "not_contains",
        FilterOp::StartsWith => "starts_with",
        FilterOp::EndsWith => "ends_with",
        FilterOp::IsTrue => "is_true",
        FilterOp::IsFalse => "is_false",
        FilterOp::IsNull => "is_null",
        FilterOp::IsNotNull => "is_not_null",
    }
}

fn op_from_name(name: &str) -> Option<FilterOp> {
    Some(match name.trim() {
        "eq" => FilterOp::Eq,
        "ne" => FilterOp::Ne,
        "gt" => FilterOp::Gt,
        "lt" => FilterOp::Lt,
        "ge" => FilterOp::Ge,
        "le" => FilterOp::Le,
        "between" => FilterOp::Between,
        "contains" => FilterOp::Contains,
        "not_contains" => FilterOp::NotContains,
        "starts_with" => FilterOp::StartsWith,
        "ends_with" => FilterOp::EndsWith,
        "is_true" => FilterOp::IsTrue,
        "is_false" => FilterOp::IsFalse,
        "is_null" => FilterOp::IsNull,
        "is_not_null" => FilterOp::IsNotNull,
        _ => return None,
    })
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\p"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// Splits a field's value on unescaped `|` and unescapes each part. An
/// unknown escape keeps its character; a trailing `\` is dropped.
fn split_parts(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('p') => current.push('|'),
                Some('t') => current.push('\t'),
                Some('n') => current.push('\n'),
                Some('r') => current.push('\r'),
                Some(other) => current.push(other),
                None => {}
            },
            '|' => parts.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    parts.push(current);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::sql::DEFAULT_TABLE_LIMIT;

    fn sample() -> TableState {
        let mut between = Filter::new("total", "numeric", FilterOp::Between, "10");
        between.value2 = "99.5".into();
        TableState {
            filters: vec![
                Filter::new("status", "text", FilterOp::Eq, "paid"),
                between,
                Filter::new("note", "varchar", FilterOp::Contains, "a|b\tc\nd\\e\r=f"),
                Filter::new("shipped_at", "timestamp", FilterOp::IsNull, ""),
                Filter::new("weird|col\tname", "text", FilterOp::NotContains, ""),
            ],
            any: true,
            sorts: vec![("total".into(), true), ("id".into(), false)],
            limit: Some(500),
            group: Some("status|x".into()),
        }
    }

    #[test]
    fn round_trips() {
        let state = sample();
        let line = state.to_line();
        assert!(!line.contains('\n') && !line.contains('\r'), "{line:?}");
        assert_eq!(TableState::from_line(&line), state);
    }

    #[test]
    fn round_trips_every_operator() {
        use FilterOp::*;
        for op in [Eq, Ne, Gt, Lt, Ge, Le, Between, Contains, NotContains, StartsWith, EndsWith, IsTrue, IsFalse, IsNull, IsNotNull] {
            let state = TableState { filters: vec![Filter::new("c", "int4", op, "1")], ..TableState::default() };
            assert_eq!(TableState::from_line(&state.to_line()), state, "{op:?}");
        }
    }

    #[test]
    fn round_trips_defaults_and_no_limit() {
        let state = TableState::default();
        assert!(state.is_default());
        assert_eq!(state.limit, Some(DEFAULT_TABLE_LIMIT));
        assert_eq!(TableState::from_line(&state.to_line()), state);
        let none = TableState { limit: None, ..TableState::default() };
        assert_eq!(TableState::from_line(&none.to_line()), none);
    }

    #[test]
    fn query_round_trip() {
        let state = sample();
        assert_eq!(TableState::from_query(&state.to_query()), state);
    }

    /// A state saved by a Jnana with the Pills / SQL switch still loads.
    #[test]
    fn a_saved_sql_view_still_loads() {
        let state = TableState::from_line("limit=100\tany=0\tview=sql\tsort=id|desc");
        assert_eq!((state.limit, state.sorts), (Some(100), vec![("id".to_string(), true)]));
    }

    #[test]
    fn empty_or_garbage_is_the_default() {
        assert_eq!(TableState::from_line(""), TableState::default());
        assert_eq!(TableState::from_line("\n"), TableState::default());
        assert_eq!(TableState::from_line("nonsense\t\t=\tlimit"), TableState::default());
    }

    #[test]
    fn unknown_fields_are_skipped() {
        let line = "future=1\tlimit=1000\tcolor=red|blue\tsort=id|asc\twidths=1|2|3";
        let state = TableState::from_line(line);
        assert_eq!(state.limit, Some(1000));
        assert_eq!(state.sorts, vec![("id".to_string(), false)]);
        assert!(state.filters.is_empty());
    }

    #[test]
    fn missing_fields_keep_defaults() {
        let state = TableState::from_line("sort=total|desc");
        assert_eq!(state.limit, Some(DEFAULT_TABLE_LIMIT));
        assert!(!state.any);
        assert_eq!(state.sorts, vec![("total".to_string(), true)]);
    }

    #[test]
    fn bad_values_are_skipped() {
        let line = "limit=lots\tlimit=0\tsort=\tsort=|desc\tfilter=a|text|likeish|x\tfilter=|text|eq|x\tfilter=b|text";
        let state = TableState::from_line(line);
        assert_eq!(state.limit, Some(DEFAULT_TABLE_LIMIT));
        assert!(state.sorts.is_empty());
        assert!(state.filters.is_empty());
    }

    #[test]
    fn short_filters_fill_in_values() {
        let state = TableState::from_line("filter=flag|bool|is_true");
        assert_eq!(state.filters, vec![Filter::new("flag", "bool", FilterOp::IsTrue, "")]);
    }

    #[test]
    fn duplicate_sorts_keep_the_first() {
        let state = TableState::from_line("sort=id|desc\tsort=id|asc");
        assert_eq!(state.sorts, vec![("id".to_string(), true)]);
    }

    #[test]
    fn tolerates_a_trailing_newline_and_stray_backslash() {
        let state = TableState::from_line("filter=a|text|eq|x\\\n");
        assert_eq!(state.filters, vec![Filter::new("a", "text", FilterOp::Eq, "x")]);
    }
}
