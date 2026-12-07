use chrono::TimeZone as _;

use super::*;

const PG: Engine = Engine::Postgres;
const MY: Engine = Engine::MySql;
const ORA: Engine = Engine::Oracle;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 6, 12, 0, 0).unwrap()
}

/// A History row run `runs` times, last `days` ago.
fn row(text: &str, runs: u32, days: i64) -> Row {
    Row { text: text.into(), name: None, named_by: None, run_count: runs, last_run: now() - chrono::Duration::days(days) }
}

fn conts(rows: &[Row], typed: &str, engine: Engine) -> Vec<Continuation> {
    let rules = engine.dialect().lex_rules();
    let words: Vec<Vec<NormWord>> = rows.iter().map(|r| norm_words(&r.text, rules)).collect();
    continuations_in(rows.iter().zip(words.iter()), typed, engine, 10, now())
}

/// The inserts, best first.
fn inserts(rows: &[Row], typed: &str, engine: Engine) -> Vec<String> {
    conts(rows, typed, engine).into_iter().map(|c| c.insert).collect()
}

fn one(text: &str, typed: &str, engine: Engine) -> Option<Continuation> {
    conts(&[row(text, 3, 0)], typed, engine).into_iter().next()
}

fn first_word(c: &Continuation) -> &str {
    &c.insert[c.first_word.clone()]
}

const PAID: &str = "select * from orders where status = 'paid' order by placed_at";

#[test]
fn cut_at_the_end_of_the_clause() {
    let c = one(PAID, "select * from orders ", PG).unwrap();
    assert_eq!(c.insert, "where status = 'paid'");
    assert_eq!(first_word(&c), "where");
    // After the clause, the next one.
    assert_eq!(one(PAID, "select * from orders where status = 'paid' ", PG).unwrap().insert, "order by placed_at");
    // The last clause runs to the statement's end.
    assert_eq!(one(PAID, "select * from orders where status = 'paid' order ", PG).unwrap().insert, "by placed_at");
}

#[test]
fn mid_word_and_whole_word_without_a_space() {
    let c = one(PAID, "select * from orders wh", PG).unwrap();
    assert_eq!(c.insert, "ere status = 'paid'");
    assert_eq!(first_word(&c), "ere");
    // The typed word is whole: on from the next word, after a space.
    let c = one(PAID, "select * from orders", PG).unwrap();
    assert_eq!(c.insert, " where status = 'paid'");
    assert_eq!(first_word(&c), " where");
    // No space in History, none inserted: `o.` then `id`.
    let c = one("select o.id from orders o", "select o.", PG).unwrap();
    assert_eq!(c.insert, "id");
}

#[test]
fn the_same_normalisation_as_the_same_query() {
    // Case, line breaks and comments in what is typed don't count.
    assert_eq!(one(PAID, "SELECT  *\nFROM Orders /* all */ ", PG).unwrap().insert, "where status = 'paid'");
    // Literals are kept as written: 'P' is not 'paid'.
    assert!(one(PAID, "select * from orders where status = 'P", PG).is_none());
    assert_eq!(one(PAID, "select * from orders where status = 'pa", PG).unwrap().insert, "id'");
    // A different query continues nothing.
    assert!(one(PAID, "select * from refunds ", PG).is_none());
    // History's spelling is inserted, not a normalised one.
    assert_eq!(one("SELECT * FROM orders WHERE Status = 'paid'", "select * from orders ", PG).unwrap().insert, "WHERE Status = 'paid'");
}

#[test]
fn cut_at_the_end_of_the_line_when_the_clause_goes_on() {
    let text = "select *\nfrom orders\nwhere status = 'paid'\n  and total > 5\norder by 1";
    assert_eq!(one(text, "select * from orders ", PG).unwrap().insert, "where status = 'paid'");
    assert_eq!(one(text, "select * from orders where status = 'paid' ", PG).unwrap().insert, "and total > 5");
    // A line break between the typed word and the next becomes a space.
    assert_eq!(one(text, "select * from orders", PG).unwrap().insert, " where status = 'paid'");
}

#[test]
fn brackets_keep_their_clause() {
    let text = "select * from orders where placed_at >= date_trunc('month', now()) order by 1";
    assert_eq!(one(text, "select * from orders where ", PG).unwrap().insert, "placed_at >= date_trunc('month', now())");
    // Inside a subquery, its own clauses end it, and so does its closing bracket.
    let sub = "select * from orders where id in (select order_id from refunds where amount > 5) and paid";
    assert_eq!(one(sub, "select * from orders where id in (select order_id from refunds ", PG).unwrap().insert, "where amount > 5");
    assert_eq!(one(sub, "select * from orders where id in (select order_id from refunds where ", PG).unwrap().insert, "amount > 5");
    // A window's ORDER BY is inside its brackets, not a clause.
    let win = "select id, row_number() over (order by total) from orders";
    assert_eq!(one(win, "select id, ", PG).unwrap().insert, "row_number() over (order by total)");
}

#[test]
fn joins_end_at_the_next_clause() {
    let text = "select * from orders o left join customers c on c.id = o.customer_id where c.country = 'DE'";
    assert_eq!(one(text, "select * from orders o ", PG).unwrap().insert, "left join customers c on c.id = o.customer_id");
    assert_eq!(one(text, "select * from orders o left join customers c ", PG).unwrap().insert, "on c.id = o.customer_id");
    let inner = "select * from a inner join b using (id) join c on c.id = b.id";
    assert_eq!(one(inner, "select * from a ", PG).unwrap().insert, "inner join b using (id)");
}

#[test]
fn a_statement_ends_the_continuation() {
    assert_eq!(one("select 1; select 2", "select", PG).unwrap().insert, " 1");
    assert!(one("select 1; select 2", "select 1;", PG).is_none());
    assert!(one("select 1", "select 1", PG).is_none(), "nothing left to insert");
}

#[test]
fn nothing_typed_offers_the_first_clause() {
    assert_eq!(inserts(&[row(PAID, 1, 0)], "", PG), vec!["select *"]);
}

#[test]
fn duplicates_merge_and_rank_by_recency_and_runs() {
    let rows = [
        row("select * from orders where status = 'paid'", 2, 3),
        row("SELECT *  FROM orders WHERE status='paid'", 1, 0),
        row("select * from orders where status = 'open'", 9, 40),
        row("select * from orders where total > 100", 1, 1),
    ];
    let cs = conts(&rows, "select * from orders ", PG);
    assert_eq!(cs.len(), 3);
    // The two spellings are one, with the newer spelling and both runs.
    assert_eq!(cs[0].insert, "WHERE status='paid'");
    assert_eq!((cs[0].run_count, cs[0].last_run), (3, now()));
    // Recent outranks often-run-long-ago.
    assert_eq!(cs[1].insert, "where total > 100");
    assert_eq!(cs[2].insert, "where status = 'open'");
    assert!(cs.windows(2).all(|w| w[0].score >= w[1].score));
    // Among equally recent ones, more runs rank first.
    assert!(rank(5, now(), now()) > rank(1, now(), now()));
    assert!(rank(1, now(), now()) > rank(50, now() - chrono::Duration::days(60), now()));
    // The limit holds.
    let rules = PG.dialect().lex_rules();
    let words: Vec<Vec<NormWord>> = rows.iter().map(|r| norm_words(&r.text, rules)).collect();
    assert_eq!(continuations_in(rows.iter().zip(words.iter()), "select * from orders ", PG, 1, now()).len(), 1);
    assert!(continuations_in(rows.iter().zip(words.iter()), "select * from orders ", PG, 0, now()).is_empty());
}

#[test]
fn strong_needs_runs_or_recency_and_enough_typed() {
    let strong = |text: &str, runs: u32, days: i64, typed: &str| conts(&[row(text, runs, days)], typed, PG)[0].strong;
    // Two runs, or one in the last 7 days.
    assert!(strong(PAID, 2, 90, "select * from orders "));
    assert!(strong(PAID, 1, 6, "select * from orders "));
    assert!(!strong(PAID, 1, 8, "select * from orders "));
    // A whole clause keyword is enough typed.
    assert!(strong(PAID, 2, 0, "select * from orders where "));
    assert!(strong(PAID, 2, 0, "select * from orders where"));
    let upd = "update orders set status = 'closed' where id = 2";
    assert!(strong(upd, 2, 0, "update orders set "));
    // Fewer than 6 characters of the clause, not a keyword: weak.
    assert!(!strong(upd, 2, 0, "update orders set s"));
    assert!(!strong(PAID, 5, 0, "sel"));
    // 6 characters or more: strong.
    assert!(strong(upd, 2, 0, "update orders set stat"));
}

#[test]
fn each_engine_its_own_clauses_and_comments() {
    // MySQL: backticks, `#` comments, LIMIT and ON DUPLICATE KEY.
    let my = "select * from `orders` # mine\nwhere status = 'paid' limit 5";
    assert_eq!(one(my, "select * from `orders` ", MY).unwrap().insert, "where status = 'paid'");
    assert_eq!(one(my, "select * from `orders` where status = 'paid' ", MY).unwrap().insert, "limit 5");
    let upsert = "insert into t (a) values (1) on duplicate key update a = 2";
    assert_eq!(one(upsert, "insert into t (a) ", MY).unwrap().insert, "values (1)");
    assert_eq!(one(upsert, "insert into t (a) values (1) ", MY).unwrap().insert, "on duplicate key update a = 2");
    // PostgreSQL: ON CONFLICT and RETURNING.
    let pg = "insert into t (a) values (1) on conflict (a) do nothing returning id";
    assert_eq!(one(pg, "insert into t (a) values (1) ", PG).unwrap().insert, "on conflict (a) do nothing");
    // Oracle: FETCH, CONNECT BY and MINUS are clauses; LIMIT is a name.
    let ora = "select * from orders where status = 'PAID' fetch first 5 rows only";
    assert_eq!(one(ora, "SELECT * FROM ORDERS ", ORA).unwrap().insert, "where status = 'PAID'");
    let tree = "select level from dual connect by level <= 5";
    assert_eq!(one(tree, "select level from dual ", ORA).unwrap().insert, "connect by level <= 5");
    assert_eq!(one("select a from t minus select a from u", "select a from t ", ORA).unwrap().insert, "minus");
    // A SQL*Plus `/` line ends the statement.
    assert_eq!(one("begin\n  null;\nend;\n/\nselect 1 from dual", "begin\n  ", ORA).unwrap().insert, "null");
}

#[test]
fn clause_starts_per_engine() {
    let starts = |sql: &str, engine: Engine| -> Vec<String> {
        let w = norm_words(sql, engine.dialect().lex_rules());
        (0..w.len()).filter(|&i| clause_start(&w, i, engine).is_some()).map(|i| w[i].text.clone()).collect()
    };
    assert_eq!(
        starts("select a from t left outer join u on u.id = t.id where x group by a having y order by a limit 1", PG),
        vec!["select", "from", "left", "where", "group", "having", "order", "limit"]
    );
    assert_eq!(starts("select listagg(a) within group (order by a) from t", ORA), vec!["select", "order", "from"]);
    assert_eq!(starts("select a from t limit 1", ORA), vec!["select", "from"]);
    assert_eq!(starts("select a from t for update", PG), vec!["select", "from", "for"]);
}

#[test]
fn recent_queries_match_fuzzily_by_name_then_sql() {
    let mut named = row("select * from payments where status = 'failed'", 4, 2);
    named.name = Some("Failed payments".into());
    named.named_by = Some(NamedBy::Jnana);
    let rows = [
        row("select *\nfrom   orders\nwhere total > 100", 1, 0),
        named,
        row("select * from refunds", 2, 5),
    ];
    // A name matches with hits on the name.
    let r = recent_matching(&rows, "failed", 10);
    assert_eq!(r[0].name.as_deref(), Some("Failed payments"));
    assert_eq!(r[0].hits, (0..6).collect::<Vec<_>>());
    // SQL as written, whitespace runs as one space; hits map to the SQL as written.
    let r = recent_matching(&rows, "from orders", 10);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].sql, "select *\nfrom   orders\nwhere total > 100");
    let hit: String = r[0].hits.iter().map(|&i| r[0].sql.chars().nth(i).unwrap()).collect();
    assert_eq!(hit.replace(char::is_whitespace, " "), "from orders");
    // A named query found by its SQL has no hits on its heading.
    let r = recent_matching(&rows, "status = 'failed'", 10);
    assert_eq!((r[0].name.as_deref(), r[0].hits.is_empty()), (Some("Failed payments"), true));
    // Nothing typed: newest first, as History keeps them.
    let all = recent_matching(&rows, "", 2);
    assert_eq!(all.len(), 2);
    assert!(all[0].sql.contains("orders"));
    assert!(recent_matching(&rows, "zzzz", 10).is_empty());
}

#[test]
fn share_counts_runs_by_next_word() {
    let rows = [row("select * from orders", 3, 0), row("select * from refunds", 2, 1), row("select id, total from orders", 1, 0)];
    let cs = conts(&rows, "select ", PG);
    let star = cs.iter().find(|c| c.insert == "*").unwrap();
    let ids = cs.iter().find(|c| c.insert == "id, total").unwrap();
    // "*" comes next in 5 of 6 runs, "id" in 1.
    assert!((star.share - 5.0 / 6.0).abs() < 1e-6);
    assert!((ids.share - 1.0 / 6.0).abs() < 1e-6);
    // Right after a bare clause keyword only the dominant one is strong.
    assert!(star.strong);
    assert!(!ids.strong);
    // Normalised: WHERE and where are one next word, whatever follows it.
    let rows = [row("select * from t WHERE a = 1", 1, 0), row("select * from t where b = 2", 1, 0), row("select * from t order by a", 1, 0)];
    let cs = conts(&rows, "select * from t ", PG);
    for c in &cs {
        let expect = if c.insert.to_lowercase().starts_with("where") { 2.0 / 3.0 } else { 1.0 / 3.0 };
        assert!((c.share - expect).abs() < 1e-6, "{}: {}", c.insert, c.share);
    }
    // Shares by word: the two WHERE continuations together, not each.
    let total: f32 = cs.iter().filter(|c| !c.insert.to_lowercase().starts_with("where")).map(|c| c.share).sum();
    assert!((total - 1.0 / 3.0).abs() < 1e-6);
}

#[test]
fn no_dominant_word_after_a_keyword_means_no_strong() {
    // Even split after "select ": neither is grey text, however recent.
    // Both alternatives stay in the list; neither is strong.
    let tied = |cs: &[Continuation], a: &str, b: &str| {
        let mut got: Vec<&str> = cs.iter().map(|c| c.insert.as_str()).collect();
        got.sort();
        assert_eq!(got, [a, b], "both alternatives are kept");
    };
    let rows = [row("select * from orders", 4, 0), row("select id from orders", 4, 0)];
    let cs = conts(&rows, "select ", PG);
    tied(&cs, "*", "id");
    assert!(cs.iter().all(|c| !c.strong && (c.share - 0.5).abs() < 1e-6));
    // After "from " the same.
    let rows = [row("select * from orders", 3, 0), row("select * from refunds", 3, 0)];
    let cs = conts(&rows, "select * from ", PG);
    tied(&cs, "orders", "refunds");
    assert!(cs.iter().all(|c| !c.strong));
    // Once the clause has 6 characters, the earlier rule decides alone.
    assert!(conts(&rows, "select * from o", PG)[0].strong);
    // A keyword typed without a space is a bare keyword too.
    let rows = [row("select * from t where a = 1", 3, 0), row("select * from t where b = 2", 3, 0)];
    let cs = conts(&rows, "select * from t where", PG);
    tied(&cs, " a = 1", " b = 2");
    assert!(cs.iter().all(|c| !c.strong), "two different next words split 50/50");
    // One query alone dominates.
    assert!(conts(&[row(PAID, 2, 0)], "select ", PG)[0].strong);
}

#[test]
fn share_per_engine() {
    // MySQL: backticks are one word as written.
    let my = [row("select * from `orders`", 4, 0), row("select * from `refunds`", 1, 0)];
    let cs = conts(&my, "select * from ", MY);
    let o = cs.iter().find(|c| c.insert == "`orders`").unwrap();
    assert!((o.share - 0.8).abs() < 1e-6 && o.strong);
    // Oracle: upper and lower case are one word.
    let ora = [row("SELECT * FROM ORDERS", 2, 0), row("select * from orders", 2, 0), row("select * from refunds", 1, 0)];
    let cs = conts(&ora, "select * from ", ORA);
    assert_eq!(cs.len(), 2, "the two spellings merge");
    let o = cs.iter().find(|c| c.insert.eq_ignore_ascii_case("orders")).unwrap();
    assert!((o.share - 0.8).abs() < 1e-6 && o.strong);
    // PostgreSQL: an imported query (no runs) counts once.
    let pg = [row("select * from orders", 0, 0), row("select * from refunds", 0, 0)];
    let cs = conts(&pg, "select * from ", PG);
    assert_eq!(cs.len(), 2, "both imported queries are offered");
    assert!(cs.iter().all(|c| (c.share - 0.5).abs() < 1e-6 && !c.strong));
}

#[test]
fn no_continuation_inside_a_comment() {
    let rows = [row("select * from orders where id = 5", 3, 0)];
    // In a line comment, or a block comment not yet closed: nothing.
    assert!(conts(&rows, "select * from orders -- note", PG).is_empty());
    assert!(conts(&rows, "select * from orders /* note", PG).is_empty());
    assert!(conts(&rows, "select * from orders # note", MY).is_empty());
    // A line break ends the line comment; a closed block is behind the caret.
    assert_eq!(inserts(&rows, "select * from orders -- note\n", PG), vec!["where id = 5"]);
    assert_eq!(inserts(&rows, "select * from orders /* note */ ", PG), vec!["where id = 5"]);
    assert_eq!(inserts(&rows, "select * from orders /* note */", ORA), vec!["where id = 5"]);
    // `#` is no comment outside MySQL.
    assert!(conts(&rows, "select * from orders -- x", ORA).is_empty());
}
