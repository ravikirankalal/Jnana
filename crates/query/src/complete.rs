//! SQL completions: keywords, schemas and tables from the connection's schema
//! snapshot, and columns of the tables the statement names (fetched on first
//! use and cached per tab).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Result;
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt as _};
use gpui_kit::{App, Task, WeakEntity, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::sql::{TokenKind, completion_keywords, statement_at};
use jnana_db::{ColumnInfo, Engine, MetaRequest, MetaSlot};
use lsp_types::{CompletionContext, CompletionTriggerKind, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, TextEdit};

use crate::tab::QueryTab;

/// Most items one request returns.
const MAX_ITEMS: usize = 300;

/// Columns by lower-cased `(schema, table)`.
pub type ColumnCache = Rc<RefCell<HashMap<(String, String), Rc<Vec<ColumnInfo>>>>>;

pub struct SqlCompletions {
    tab: WeakEntity<QueryTab>,
    columns: ColumnCache,
    /// The tab's latest-wins slot on the metadata lane.
    slot: MetaSlot,
}

impl SqlCompletions {
    pub fn new(tab: WeakEntity<QueryTab>) -> Self {
        Self { tab, columns: Rc::default(), slot: MetaSlot::new() }
    }
}

/// What is being completed: the word before the cursor, and the name before
/// a dot, if any (`public.cu` → qualifier `public`, prefix `cu`).
#[derive(Debug, PartialEq, Eq)]
pub struct Site {
    /// Byte offset where the prefix starts; the completion replaces from here.
    pub start: usize,
    pub qualifier: Option<String>,
    pub prefix: String,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '#'
}

pub fn site(text: &str, offset: usize) -> Site {
    let before = &text[..offset.min(text.len())];
    let start = before.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(before.len(), |(i, _)| i);
    let prefix = before[start..].to_string();
    let qualifier = before[..start].strip_suffix('.').map(|q| {
        let q_start = q.char_indices().rev().take_while(|(_, c)| is_word(*c) || *c == '"' || *c == '`').last().map_or(q.len(), |(i, _)| i);
        q[q_start..].trim_matches(|c| c == '"' || c == '`').to_string()
    });
    Site { start, qualifier: qualifier.filter(|q| !q.is_empty()), prefix }
}

/// A table the statement names, with its alias.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct TableRef {
    pub schema: Option<String>,
    pub table: String,
    pub alias: Option<String>,
}

/// Tables after FROM, JOIN, UPDATE and INTO, with `AS alias` or a bare alias.
pub fn referenced_tables(stmt: &str) -> Vec<TableRef> {
    let tokens: Vec<_> = crate::logic::tokenize_unknown(stmt)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |i: usize| stmt[tokens[i].start..tokens[i].end].to_string();
    let is_name = |i: usize| i < tokens.len() && matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function);
    let unquote = |s: String| s.trim_matches(|c| c == '"' || c == '`').to_string();
    let mut out = Vec::new();
    // Inside a FROM clause, `a, b` lists more tables.
    let mut in_from = false;
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].kind == TokenKind::Keyword {
            match text(i).to_ascii_uppercase().as_str() {
                "FROM" | "JOIN" => in_from = true,
                "WHERE" | "GROUP" | "ORDER" | "HAVING" | "LIMIT" | "UNION" | "EXCEPT" | "INTERSECT" | "SET"
                | "VALUES" | "RETURNING" | "WINDOW" | "FETCH" | "OFFSET" | "SELECT" => in_from = false,
                _ => {}
            }
        }
        let after_table_kw = tokens[i].kind == TokenKind::Keyword
            && matches!(text(i).to_ascii_uppercase().as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO");
        // `FROM a, b`
        let after_comma = in_from && text(i) == ",";
        if (after_table_kw || after_comma) && is_name(i + 1) {
            let mut parts = vec![unquote(text(i + 1))];
            let mut j = i + 2;
            while j + 1 < tokens.len() && text(j) == "." && is_name(j + 1) {
                parts.push(unquote(text(j + 1)));
                j += 2;
            }
            if j < tokens.len() && tokens[j].kind == TokenKind::Keyword && text(j).eq_ignore_ascii_case("AS") {
                j += 1;
            }
            let alias = is_name(j).then(|| unquote(text(j)));
            let table = parts.pop().unwrap_or_default();
            let schema = parts.pop();
            out.push(TableRef { schema, table, alias });
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

fn matches_prefix(candidate: &str, prefix: &str) -> bool {
    candidate.len() >= prefix.len()
        && candidate.is_char_boundary(prefix.len())
        && candidate[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Identifiers are inserted as written by the server, quoted only when the
/// engine needs it (MySQL never needs backticks for ordinary names).
fn insert_ident(name: &str, engine: Option<Engine>) -> String {
    match engine {
        Some(engine) => engine.dialect().completion_ident(name),
        // No engine: no dialect-specific quoting.
        None => name.to_string(),
    }
}

struct Candidate {
    label: String,
    insert: String,
    kind: CompletionItemKind,
    detail: Option<String>,
    rank: u8,
}

impl CompletionProvider for SqlCompletions {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        context: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let empty = || Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        let Some(tab) = self.tab.upgrade() else { return empty() };
        let source = text.to_string();
        let site = site(&source, offset);
        // While typing, offer names only after two characters or a dot; an
        // explicit request (ShowCompletions) always lists.
        if context.trigger_kind != CompletionTriggerKind::INVOKED && site.qualifier.is_none() && site.prefix.chars().count() < 2 {
            return empty();
        }
        let connections = ConnectionRegistry::global(cx);
        let connection_id = tab.read(cx).connection(cx);
        let state = connections.read(cx);
        let engine = connection_id.and_then(|id| state.profile(id)).map(|p| p.engine);
        let schema = connection_id.and_then(|id| jnana_connections::SchemaCatalog::global(cx).read(cx).snapshot(id));
        let connection = connection_id.and_then(|id| state.connection(id));

        let stmt = match engine {
            Some(engine) => statement_at(&source, offset, engine),
            None => jnana_db::sql::statement_at_by(&source, offset, &jnana_db::sql::LexRules::STANDARD),
        }
        .map(|r| source[r].to_string())
        .unwrap_or_default();
        let refs = referenced_tables(&stmt);
        // Which tables' columns to offer: after `x.`, the table or alias `x`;
        // otherwise every table the statement names.
        let column_tables: Vec<TableRef> = match &site.qualifier {
            Some(q) => refs
                .iter()
                .filter(|r| r.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q)) || r.table.eq_ignore_ascii_case(q))
                .cloned()
                .collect(),
            None => refs.clone(),
        };
        // Resolve each to a schema: written, else the snapshot's match by name.
        let resolve = |r: &TableRef| -> Option<(String, String)> {
            match &r.schema {
                Some(s) => Some((s.clone(), r.table.clone())),
                None => schema.as_ref()?.objects.iter().find(|o| o.name.eq_ignore_ascii_case(&r.table)).map(|o| (o.schema.clone(), o.name.clone())),
            }
        };
        let wanted: Vec<(String, String)> = column_tables.iter().filter_map(resolve).collect();

        let mut fixed = Vec::new();
        match &site.qualifier {
            Some(q) => {
                // `schema.` → its tables.
                if let Some(snapshot) = &schema {
                    for o in snapshot.objects.iter().filter(|o| o.schema.eq_ignore_ascii_case(q)) {
                        fixed.push(Candidate {
                            label: o.name.clone(),
                            insert: insert_ident(&o.name, engine),
                            kind: CompletionItemKind::STRUCT,
                            detail: Some(o.kind.label().to_string()),
                            rank: 1,
                        });
                    }
                }
            }
            None => {
                if let Some(snapshot) = &schema {
                    for s in snapshot.schemas() {
                        fixed.push(Candidate { label: s.to_string(), insert: insert_ident(s, engine), kind: CompletionItemKind::MODULE, detail: Some("schema".into()), rank: 2 });
                    }
                    for o in &snapshot.objects {
                        fixed.push(Candidate {
                            label: o.name.clone(),
                            insert: insert_ident(&o.name, engine),
                            kind: CompletionItemKind::STRUCT,
                            detail: Some(format!("{} in {}", o.kind.label(), o.schema)),
                            rank: 1,
                        });
                    }
                }
                for kw in completion_keywords() {
                    fixed.push(Candidate { label: kw.to_string(), insert: kw.to_string(), kind: CompletionItemKind::KEYWORD, detail: None, rank: 3 });
                }
            }
        }

        let cache = self.columns.clone();
        let missing: Vec<(String, String)> = wanted
            .iter()
            .filter(|k| !cache.borrow().contains_key(&(k.0.to_lowercase(), k.1.to_lowercase())))
            .cloned()
            .collect();
        // One request per missing table, `Now`, in this tab's slot.
        let slot = self.slot;
        let fetch = match (&connection, missing.is_empty()) {
            (Some(conn), false) => {
                let tickets: Vec<_> = missing
                    .iter()
                    .map(|(s, t)| ((s.clone(), t.clone()), conn.list_columns(s, t, MetaRequest::now(Some(slot)))))
                    .collect();
                Some(async move {
                    let mut out = Vec::new();
                    for (key, ticket) in tickets {
                        if let Ok(cols) = ticket.await {
                            out.push((key, cols));
                        }
                    }
                    out
                })
            }
            _ => None,
        };
        let start_pos = text.offset_to_position(site.start);
        let end_pos = text.offset_to_position(offset);
        let prefix = site.prefix.clone();

        cx.spawn(async move |_| {
            if let Some(fetch) = fetch {
                for ((s, t), cols) in fetch.await {
                    cache.borrow_mut().insert((s.to_lowercase(), t.to_lowercase()), Rc::new((*cols).clone()));
                }
            }
            let mut candidates = Vec::new();
            for (s, t) in &wanted {
                if let Some(cols) = cache.borrow().get(&(s.to_lowercase(), t.to_lowercase())) {
                    for c in cols.iter() {
                        candidates.push(Candidate {
                            label: c.name.clone(),
                            insert: insert_ident(&c.name, engine),
                            kind: CompletionItemKind::FIELD,
                            detail: Some(format!("{} · {t}", c.data_type)),
                            rank: 0,
                        });
                    }
                }
            }
            candidates.extend(fixed);
            candidates.retain(|c| matches_prefix(&c.label, &prefix));
            candidates.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())));
            candidates.dedup_by(|a, b| a.rank == b.rank && a.label == b.label);
            candidates.truncate(MAX_ITEMS);
            let items = candidates
                .into_iter()
                .enumerate()
                .map(|(i, c)| CompletionItem {
                    label: c.label,
                    kind: Some(c.kind),
                    detail: c.detail,
                    sort_text: Some(format!("{i:04}")),
                    filter_text: None,
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                        range: lsp_types::Range { start: start_pos, end: end_pos },
                        new_text: c.insert,
                    })),
                    ..Default::default()
                })
                .collect();
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text.chars().last().is_some_and(|c| is_word(c) || c == '.')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites() {
        assert_eq!(site("select na", 9), Site { start: 7, qualifier: None, prefix: "na".into() });
        assert_eq!(site("from public.cu", 14), Site { start: 12, qualifier: Some("public".into()), prefix: "cu".into() });
        assert_eq!(site("select o.", 9), Site { start: 9, qualifier: Some("o".into()), prefix: String::new() });
        assert_eq!(site("x \"My\".a", 8), Site { start: 7, qualifier: Some("My".into()), prefix: "a".into() });
        assert_eq!(site("select ", 7), Site { start: 7, qualifier: None, prefix: String::new() });
    }

    #[test]
    fn tables_and_aliases() {
        let refs = referenced_tables("select * from shop.orders o join customers as c on true, items where 1=1");
        assert_eq!(
            refs,
            vec![
                TableRef { schema: Some("shop".into()), table: "orders".into(), alias: Some("o".into()) },
                TableRef { schema: None, table: "customers".into(), alias: Some("c".into()) },
                TableRef { schema: None, table: "items".into(), alias: None },
            ]
        );
        assert_eq!(referenced_tables("update t set a = 1")[0].table, "t");
        assert_eq!(referenced_tables("select a from t order by a, b").len(), 1);
        assert_eq!(referenced_tables("insert into logs(a) values (1)")[0].table, "logs");
    }

    #[test]
    fn quoted_names_deletes_and_joins_name_their_tables() {
        assert_eq!(
            referenced_tables("select * from \"Sales\".\"Order Lines\" as ol"),
            vec![TableRef { schema: Some("Sales".into()), table: "Order Lines".into(), alias: Some("ol".into()) }]
        );
        assert_eq!(
            referenced_tables("select * from `shop`.`orders` o"),
            vec![TableRef { schema: Some("shop".into()), table: "orders".into(), alias: Some("o".into()) }]
        );
        assert_eq!(referenced_tables("delete from logs where id = 1")[0], TableRef { schema: None, table: "logs".into(), alias: None });
        // A join keyword after a table is not its alias.
        let refs = referenced_tables("select * from orders left join items i on i.order_id = orders.id natural join notes");
        assert_eq!(
            refs.iter().map(|r| (r.table.as_str(), r.alias.as_deref())).collect::<Vec<_>>(),
            [("orders", None), ("items", Some("i")), ("notes", None)]
        );
        // A subquery names no table of its own; the tables inside it count.
        let refs = referenced_tables("select * from (select * from customers) c");
        assert_eq!(refs.iter().map(|r| r.table.as_str()).collect::<Vec<_>>(), ["customers"]);
        assert!(referenced_tables("select 1").is_empty());
    }

    #[test]
    fn a_qualifier_after_a_quoted_name_and_completions_inside_words() {
        // Inside a word: the prefix is what is before the cursor.
        assert_eq!(site("select custo_id", 10), Site { start: 7, qualifier: None, prefix: "cus".into() });
        assert_eq!(site("from `shop`.or", 14), Site { start: 12, qualifier: Some("shop".into()), prefix: "or".into() });
        // Non-ASCII names are words.
        assert_eq!(site("select prénom", 12), Site { start: 7, qualifier: None, prefix: "prén".into() });
        // An offset past the end is the end.
        assert_eq!(site("select a", 99).prefix, "a");
    }

    #[test]
    fn inserted_names_are_quoted_only_when_the_engine_needs_it() {
        assert_eq!(insert_ident("orders", None), "orders");
        assert_eq!(insert_ident("ORDERS", Some(Engine::Oracle)), "ORDERS");
        assert_eq!(insert_ident("orders", Some(Engine::Oracle)), "\"orders\"");
        assert_eq!(insert_ident("Order Lines", Some(Engine::Postgres)), "\"Order Lines\"");
        assert_eq!(insert_ident("orders", Some(Engine::MySql)), "orders");
        assert_eq!(insert_ident("order lines", Some(Engine::MySql)), "`order lines`");
    }

    #[test]
    fn prefixes() {
        assert!(matches_prefix("customers", "CUS"));
        assert!(matches_prefix("x", ""));
        assert!(!matches_prefix("id", "idx"));
        assert!(!matches_prefix("ä", "a"));
    }
}
