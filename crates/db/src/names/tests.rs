//! The Rules board's cases, the boards' example names, and each engine's
//! comments and commands.

use super::*;

const PG: Engine = Engine::Postgres;
const MY: Engine = Engine::MySql;
const ORA: Engine = Engine::Oracle;

fn g(sql: &str) -> Option<String> {
    generate(sql, PG)
}

// ---------------------------------------------------------------------------
// Names from SQL
// ---------------------------------------------------------------------------

#[test]
fn board_examples() {
    assert_eq!(g("select * from payments where status = 'failed';").as_deref(), Some("Failed payments"));
    assert_eq!(g("select * from payments where status = 'refunded';").as_deref(), Some("Refunded payments"));
    assert_eq!(
        g("select country, sum(amount) as revenue from orders where created_at >= date_trunc('month', now()) group by country").as_deref(),
        Some("Revenue by country this month")
    );
    assert_eq!(
        g("update orders set status = 'closed' where status = 'paid' and created_at >= date_trunc('month', now())").as_deref(),
        Some("Mark this month\u{2019}s paid orders as closed")
    );
    assert_eq!(
        g("select * from refunds where status = 'approved' and created_at > now() - interval '30 days'").as_deref(),
        Some("Approved refunds in the last 30 days")
    );
    assert_eq!(g("select status, count(*) from orders where closed_at is null group by status").as_deref(), Some("Orders still open, by status"));
    assert_eq!(g("select count(*) from payments;").as_deref(), Some("Count of payments"));
    assert_eq!(
        g("select r.id, r.amount, r.created_at, c.full_name\nfrom refunds r\njoin customers c on c.id = r.customer_id\nwhere r.created_at > now() - interval '7 days';").as_deref(),
        Some("Refunds in the last 7 days")
    );
}

#[test]
fn shapes_of_select() {
    assert_eq!(g("select * from orders").as_deref(), Some("Orders"));
    assert_eq!(g("SELECT * FROM shop.order_items").as_deref(), Some("Order items"));
    assert_eq!(g("select * from orders where id = 5").as_deref(), Some("Order 5"));
    assert_eq!(g("select * from orders o join customers c on c.id = o.customer_id").as_deref(), Some("Orders with customers"));
    assert_eq!(g("select * from customers where country = 'DE'").as_deref(), Some("Customers for DE"));
    assert_eq!(g("select * from orders where status <> 'closed'").as_deref(), Some("Orders still open"));
    assert_eq!(g("select * from orders where shipped_at is not null").as_deref(), Some("Shipped orders"));
    assert_eq!(g("select * from users where is_active = true").as_deref(), Some("Active users"));
    assert_eq!(g("select * from orders where status in ('paid', 'shipped')").as_deref(), Some("Paid or shipped orders"));
    assert_eq!(g("select * from orders where created_at >= date_trunc('month', now()) group by status").as_deref(), Some("Orders this month, by status"));
    assert_eq!(g("select * from (select * from orders) t").as_deref(), Some("Orders"));
    assert_eq!(g("with recent as (select * from orders) select * from recent").as_deref(), Some("Recent"));
    assert_eq!(g("select 1").as_deref(), Some("Value"));
    assert_eq!(g("select now()").as_deref(), Some("Value of now"));
}

#[test]
fn other_statements() {
    assert_eq!(g("delete from carts where created_at < now() - interval '90 days'").as_deref(), Some("Delete carts older than 90 days"));
    assert_eq!(g("delete from carts").as_deref(), Some("Delete all carts"));
    assert_eq!(g("insert into audit (a) select a from orders").as_deref(), Some("Copy orders into audit"));
    assert_eq!(g("insert into orders (id) values (1)").as_deref(), Some("Add one order"));
    assert_eq!(g("insert into orders (id) values (1), (2)").as_deref(), Some("Add 2 orders"));
    assert_eq!(g("update products set price = price * 1.1").as_deref(), Some("Update price on products"));
    assert_eq!(g("create table orders (id int)").as_deref(), Some("Create table orders"));
    assert_eq!(g("create unique index orders_ix on orders (id)").as_deref(), Some("Create index on orders"));
    assert_eq!(g("drop table if exists old_orders").as_deref(), Some("Drop table old orders"));
    assert_eq!(g("alter table orders add column note text").as_deref(), Some("Add note to orders"));
    assert_eq!(g("truncate table logs").as_deref(), Some("Empty logs"));
    assert_eq!(g("explain select * from orders").as_deref(), Some("Plan for orders"));
    // Phase 18 QA, bug 6: a DO block is named by its first statement.
    assert_eq!(g("DO $$ BEGIN UPDATE products SET price = upper(label); END $$;").as_deref(), Some("Update price on products (DO block)"));
    assert_eq!(g("do $$ begin perform 1; end $$").as_deref(), Some("DO block"));
}

#[test]
fn commands_are_never_named() {
    for sql in ["SET search_path TO shop", "show tables", "BEGIN", "commit;", "ROLLBACK", "\\d orders", "\\dt", "start transaction", "use shop"] {
        assert_eq!(generate(sql, PG), None, "{sql}");
    }
    assert_eq!(generate("ALTER SESSION SET CURRENT_SCHEMA = shop", ORA), None);
    assert_eq!(generate("SET LINESIZE 200", ORA), None);
    assert_eq!(generate("USE shop", MY), None);
    assert_eq!(generate("", PG), None);
}

#[test]
fn names_are_short_sentence_case_and_deterministic() {
    let long = "select * from customer_lifetime_value_monthly_snapshots_archive where status = 'needs_manual_review_by_finance'";
    let n = g(long).unwrap();
    assert!(n.chars().count() <= 48, "{n}");
    assert!(!n.ends_with('.') && !n.ends_with(' '));
    assert!(n.chars().next().unwrap().is_uppercase());
    assert_eq!(g(long), g(long));
    // Comments, case and spacing make no difference.
    assert_eq!(g("-- a note\nSELECT *\n  FROM Payments WHERE Status = 'failed'"), g("select * from payments where status = 'failed'"));
}

#[test]
fn each_engine() {
    assert_eq!(generate("select * from `payments` where `status` = 'failed'", MY).as_deref(), Some("Failed payments"));
    assert_eq!(generate("# check\nselect * from payments where created_at > now() - interval 7 day", MY).as_deref(), Some("Payments in the last 7 days"));
    assert_eq!(generate("SELECT * FROM payments WHERE created_at > SYSDATE - 30", ORA).as_deref(), Some("Payments in the last 30 days"));
    assert_eq!(generate("REM daily\nSELECT COUNT(*) FROM payments", ORA).as_deref(), Some("Count of payments"));
    assert_eq!(generate("select sysdate from dual", ORA).as_deref(), Some("Value of sysdate"));
}

// ---------------------------------------------------------------------------
// The comment above
// ---------------------------------------------------------------------------

fn at(text: &str, needle: &str) -> usize {
    text.find(needle).unwrap()
}

#[test]
fn above_reads_each_kind() {
    let t = "select 1;\n\nselect * from payments;";
    assert_eq!(above(t, at(t, "select *"), PG).0, Above::Nothing);
    let t = "-- jnana: Failed payments\nselect * from payments;";
    let (a, r) = above(t, at(t, "select"), PG);
    assert_eq!(a, Above::Jnana("Failed payments".into()));
    assert_eq!(&t[r.unwrap()], "-- jnana: Failed payments");
    // A splitter that keeps the comment in the statement: the same answer.
    assert_eq!(above(t, 0, PG).0, Above::Jnana("Failed payments".into()));
    for (text, engine) in [
        ("-- a note\nselect 1", PG),
        ("-- name: GetPayments :many\nselect 1", PG),
        ("/* daily check for support */\nselect 1", PG),
        ("/* a block\n   over lines */\nselect 1", PG),
        ("# a note\nselect 1", MY),
        ("REM a note\nselect 1 from dual", ORA),
        ("rem\nselect 1 from dual", ORA),
    ] {
        assert_eq!(above(text, at(text, "select"), engine).0, Above::OtherComment, "{text}");
    }
    // A blank line between: the comment isn't the statement's.
    let t = "-- Payments checks, Q4\n\nselect count(*) from payments;";
    assert_eq!(above(t, at(t, "select"), PG).0, Above::Nothing);
    // `#` is not a comment outside MySQL; neither is a trailing comment.
    let t = "select 1; -- done\nselect 2";
    assert_eq!(above(t, at(t, "select 2"), PG).0, Above::Nothing);
    // Jnana's table-tab marker is not a name.
    let t = "-- jnana: table-tab connection=x database=shop table=public.orders\nSELECT 1;";
    assert_eq!(above(t, at(t, "SELECT"), PG).0, Above::OtherComment);
    assert_eq!(decide(&above(t, at(t, "SELECT"), PG).0, "SELECT 1", None, None, PG), Decision::Keep);
    // CRLF files.
    let t = "-- jnana: Orders\r\nselect * from orders";
    let (a, r) = above(t, at(t, "select"), PG);
    assert_eq!((a, &t[r.unwrap()]), (Above::Jnana("Orders".into()), "-- jnana: Orders"));
}

// ---------------------------------------------------------------------------
// Decisions (board Rules) and edits
// ---------------------------------------------------------------------------

#[test]
fn rule_nothing_above_adds() {
    let t = "select * from payments where status = 'failed';";
    let d = decide(&above(t, 0, PG).0, t, None, None, PG);
    assert_eq!(d, Decision::Add("Failed payments".into()));
    let (r, s) = edit(t, 0, &d, PG).unwrap();
    let mut out = t.to_string();
    out.replace_range(r, &s);
    assert_eq!(out, "-- jnana: Failed payments\nselect * from payments where status = 'failed';");
    // A command gets nothing.
    assert_eq!(decide(&Above::Nothing, "SET search_path TO shop", None, None, PG), Decision::Keep);
}

#[test]
fn rule_jnana_name_and_changed_query_updates() {
    let old_sql = "select * from payments where status = 'failed';";
    let t = "  -- jnana: Failed payments\n  select * from payments where status = 'refunded';";
    let sql = "select * from payments where status = 'refunded';";
    let named = crate::history::normalize(old_sql, PG);
    let d = decide(&above(t, at(t, "select"), PG).0, sql, Some("Failed payments"), Some(&named), PG);
    assert_eq!(d, Decision::Update { old: "Failed payments".into(), new: "Refunded payments".into() });
    let (r, s) = edit(t, at(t, "select"), &d, PG).unwrap();
    let mut out = t.to_string();
    out.replace_range(r, &s);
    assert_eq!(out, "  -- jnana: Refunded payments\n  select * from payments where status = 'refunded';");
    // Unchanged (spacing and keyword case don't count): left alone.
    let same = "SELECT *\n FROM payments  WHERE status = 'failed'";
    assert_eq!(decide(&Above::Jnana("Failed payments".into()), same, Some("Failed payments"), Some(&named), PG), Decision::Keep);
}

#[test]
fn rule_a_name_you_changed_is_kept() {
    let sql = "select * from payments where status = 'disputed'";
    let named = crate::history::normalize("select * from payments where status = 'failed'", PG);
    let d = decide(&Above::Jnana("Chargebacks to chase".into()), sql, Some("Disputed payments"), Some(&named), PG);
    assert_eq!(d, Decision::Keep);
    // A name Jnana has no record of writing is treated as yours.
    assert_eq!(decide(&Above::Jnana("Anything".into()), sql, None, None, PG), Decision::Keep);
}

#[test]
fn rule_other_comment_is_never_touched() {
    let t = "/* daily check for support */\nselect * from payments where status = 'failed';";
    let a = above(t, at(t, "select"), PG).0;
    assert_eq!(decide(&a, t, None, None, PG), Decision::Keep);
    assert_eq!(edit(t, at(t, "select"), &Decision::Keep, PG), None);
    assert_eq!(edit(t, at(t, "select"), &Decision::Update { old: "x".into(), new: "y".into() }, PG), None);
}

#[test]
fn rule_comment_then_blank_line_adds_below_it() {
    let t = "-- Payments checks, Q4\n\nselect count(*) from payments;";
    let s0 = at(t, "select");
    let d = decide(&above(t, s0, PG).0, &t[s0..], None, None, PG);
    assert_eq!(d, Decision::Add("Count of payments".into()));
    let (r, s) = edit(t, s0, &d, PG).unwrap();
    let mut out = t.to_string();
    out.replace_range(r, &s);
    assert_eq!(out, "-- Payments checks, Q4\n\n-- jnana: Count of payments\nselect count(*) from payments;");
}

#[test]
fn edits_on_a_shared_line_and_in_each_engine() {
    let t = "select 1; select * from orders;";
    let s0 = at(t, "select *");
    let (r, s) = edit(t, s0, &Decision::Add("Orders".into()), PG).unwrap();
    let mut out = t.to_string();
    out.replace_range(r, &s);
    assert_eq!(out, "select 1; \n-- jnana: Orders\nselect * from orders;");
    // The same comment in every engine.
    for e in [MY, ORA] {
        let (_, s) = edit("select 1 from dual", 0, &Decision::Add("Value".into()), e).unwrap();
        assert_eq!(s, "-- jnana: Value\n");
    }
    // A typed name is kept on one line.
    let (_, s) = edit("select 1", 0, &Decision::Add("Two\nlines".into()), PG).unwrap();
    assert_eq!(s, "-- jnana: Two lines\n");
}

#[test]
fn a_short_select_list_shapes_the_name() {
    let week = "from orders where created_at > now() - interval '7 days'";
    let name = |cols: &str| g(&format!("select {cols} {week}"));
    // Lists over the same rows no longer look alike.
    assert_eq!(name("*").as_deref(), Some("Orders in the last 7 days"));
    assert_eq!(name("total").as_deref(), Some("Order totals in the last 7 days"));
    assert_eq!(name("count(*)").as_deref(), Some("Count of orders in the last 7 days"));
    assert_eq!(name("id, total").as_deref(), Some("Order ids and totals, last 7 days"));
    assert_eq!(name("o.id, o.total, o.status").as_deref(), Some("Order ids, totals and statuses, last 7 days"));
    // `order_id` on orders is the order's id; an alias names the column.
    assert_eq!(name("order_id").as_deref(), Some("Order ids in the last 7 days"));
    assert_eq!(name("total as amount").as_deref(), Some("Order amounts in the last 7 days"));
    assert_eq!(name("created_at").as_deref(), Some("Order created times in the last 7 days"));
    // Four columns, expressions and DISTINCT keep the table-only name.
    assert_eq!(name("id, total, status, country").as_deref(), Some("Orders in the last 7 days"));
    assert_eq!(name("upper(country)").as_deref(), Some("Orders in the last 7 days"));
    assert_eq!(name("distinct country").as_deref(), Some("Orders in the last 7 days"));
    assert_eq!(name("o.*").as_deref(), Some("Orders in the last 7 days"));
    // Without a time, with adjectives, and per engine.
    assert_eq!(g("select email from customers").as_deref(), Some("Customer emails"));
    assert_eq!(g("select amount from refunds where status = 'approved'").as_deref(), Some("Approved refund amounts"));
    assert_eq!(generate("select `id`, `total` from `orders`", MY).as_deref(), Some("Order ids and totals"));
    assert_eq!(generate("SELECT ID, TOTAL FROM ORDERS WHERE CREATED_AT > SYSDATE - 30", ORA).as_deref(), Some("Order ids and totals, last 30 days"));
    // A name that would not fit falls back to the table's.
    let long = "select customer_lifetime_value_estimate, customer_acquisition_channel_name from customers";
    assert_eq!(g(long).as_deref(), Some("Customers"));
    // Deterministic.
    assert_eq!(name("id, total"), name("id, total"));
}

/// QA build 5: "with a amount" read wrong; the article follows the word.
#[test]
fn is_not_null_takes_a_or_an() {
    let an = g("select * from jnana_tt where amount is not null").unwrap_or_default();
    assert!(an.contains("with an amount") && !an.contains("a amount"), "{an}");
    let a = g("select * from jnana_tt where label is not null").unwrap_or_default();
    assert!(a.contains("with a label"), "{a}");
}
