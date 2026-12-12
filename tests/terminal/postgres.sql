-- Jnana terminal standard set: PostgreSQL, batch part.
-- Runs end to end with no input: \i tests/terminal/postgres.sql
-- Database: shop (dev/seed_postgres.sql). Writes only to the scratch table jnana_tt.
-- Each case starts with "-- Tnn name: what the terminal should show". See tests/terminal/README.md.

-- T01 small read: aligned columns, "5 rows", ok mark, time at the right
SELECT id, email, full_name, country FROM customers ORDER BY id LIMIT 5;

-- T02 empty result: header only, "0 rows", no error tone
SELECT id, email FROM customers WHERE id < 0;

-- T03 single value: one column, one row
SELECT count(*) AS customers FROM customers;

-- T04 null, empty, unicode: NULL muted as (null), '' blank, accents and CJK aligned
SELECT NULL::text AS nothing, '' AS empty, 'Ada Lovelace' AS ascii, 'Zoë Ñúñez' AS accents, '日本語のテキスト' AS cjk, 'a  b' AS two_spaces;

-- T05 types: jsonb, uuid, numeric, boolean, timestamptz, interval, array
SELECT c.id, c.is_active, c.metadata, o.ref, o.total, o.placed_at, now() - o.placed_at AS age, ARRAY[1, 2, 3] AS arr
FROM customers c JOIN orders o ON o.customer_id = c.id
WHERE c.metadata IS NOT NULL ORDER BY o.id LIMIT 3;

-- T06 wide: many columns, no soft wrap, block scrolls sideways
SELECT o.*, c.*, o.total * 1.18 AS total_with_tax, upper(c.full_name) AS shout
FROM orders o JOIN customers c ON c.id = o.customer_id ORDER BY o.id LIMIT 3;

-- T07 long: 500 rows, paged inside its block, footer keeps the count
SELECT id, sku, name, price, stock FROM products ORDER BY id LIMIT 500;

-- T08 long value: one 600-character cell (cut, with a way to see the rest)
SELECT 1 AS id, repeat('lorem ipsum ', 50) AS long_text;

-- T09 view and aggregate
SELECT country, orders, revenue FROM revenue_by_country ORDER BY revenue DESC;

-- T10 syntax palette: keywords, functions, strings, numbers, comments,
-- operators and "quoted identifiers" (quoted names stay in ink, not string colour)
SELECT "id" AS "Customer Id", lower(email) AS email, /* inline comment */ 'it''s a string' AS str,
       42 AS n, 3.14e2 AS f, TRUE AS t, country || '-' || id::text AS tag
FROM "customers" WHERE id BETWEEN 10 AND 12 AND email LIKE 'user%' -- trailing comment
ORDER BY 1;

-- T11 multi-line statement with a CTE: continuation lines indent under the first
WITH recent AS (
  SELECT customer_id, sum(total) AS spent, count(*) AS n
  FROM orders
  WHERE status IN ('paid', 'shipped')
  GROUP BY customer_id
)
SELECT c.full_name, r.spent, r.n
FROM recent r JOIN customers c ON c.id = r.customer_id
ORDER BY r.spent DESC
LIMIT 5;

-- T12 two statements on one line: two blocks, in order
SELECT 1 AS first; SELECT 2 AS second;

-- T13 server notice: notice lines shown in the block, muted
DO $$ BEGIN RAISE NOTICE 'notice from a DO block'; END $$;

-- T14 client commands: native psql listings and settings
\dt
\d customers
\x on
SELECT id, email, full_name, metadata FROM customers WHERE metadata IS NOT NULL ORDER BY id LIMIT 2;
\x off
\timing on
SELECT pg_sleep(0.2) AS slept;
\timing off

-- T15 scratch writes, auto-commit: DDL, then "Inserted 3 rows", "Updated 1 row", "Deleted 1 row"
DROP TABLE IF EXISTS jnana_tt;
CREATE TABLE jnana_tt (id int PRIMARY KEY, label text NOT NULL, amount numeric(8,2));
INSERT INTO jnana_tt VALUES (1, 'one', 10.50), (2, 'two', NULL), (3, 'three', 0);
UPDATE jnana_tt SET amount = 20 WHERE id = 2;
DELETE FROM jnana_tt WHERE id = 3;
SELECT * FROM jnana_tt ORDER BY id;

-- T16 code block: no row count shown ("Changed 0 rows" is wrong for DO)
DO $$ BEGIN UPDATE jnana_tt SET label = upper(label); END $$;

-- T17 errors (last, in case a script stops on the first error)
-- T17a syntax error: error tone, position points into the typed text
SELEC id FROM customers;
-- T17b missing table
SELECT * FROM no_such_table;
-- T17c runtime error
SELECT 1 / 0 AS boom;
-- T17d constraint violation on the scratch table
INSERT INTO jnana_tt VALUES (1, 'duplicate', 0);

DROP TABLE IF EXISTS jnana_tt;
