-- Jnana terminal standard set: MariaDB, batch part.
-- Runs end to end with no input: source tests/terminal/mariadb.sql
-- Database: shop (dev/seed_mysql.sql). Writes only to the scratch table jnana_tt.
-- Case numbers match postgres.sql where the case exists on both. See tests/terminal/README.md.

-- T01 small read
SELECT id, email, full_name, country FROM customers ORDER BY id LIMIT 5;

-- T02 empty result
SELECT id, email FROM customers WHERE id < 0;

-- T03 single value
SELECT COUNT(*) AS customers FROM customers;

-- T04 null, empty, unicode
SELECT NULL AS nothing, '' AS empty, 'Ada Lovelace' AS ascii, 'Zoë Ñúñez' AS accents, '日本語のテキスト' AS cjk, 'a  b' AS two_spaces;

-- T05 types: enum, decimal, datetime, tinyint(1), text with NULLs
SELECT o.id, o.status, o.total, o.placed_at, c.is_active, c.balance, o.notes
FROM orders o JOIN customers c ON c.id = o.customer_id ORDER BY o.id LIMIT 5;

-- T06 wide
SELECT o.*, c.*, o.total * 1.18 AS total_with_tax, UPPER(c.full_name) AS shout
FROM orders o JOIN customers c ON c.id = o.customer_id ORDER BY o.id LIMIT 3;

-- T07 long: 500 rows
SELECT id, customer_id, status, total FROM orders ORDER BY id LIMIT 500;

-- T08 long value
SELECT 1 AS id, REPEAT('lorem ipsum ', 50) AS long_text;

-- T09 aggregate
SELECT country, COUNT(*) AS customers, SUM(balance) AS balance FROM customers GROUP BY country ORDER BY balance DESC;

-- T10 syntax palette: `backtick identifiers` stay in ink, strings in string colour
SELECT `id` AS `Customer Id`, LOWER(email) AS email, /* inline comment */ 'it''s a string' AS str,
       42 AS n, 3.14e2 AS f, TRUE AS t, CONCAT(country, '-', id) AS tag
FROM `customers` WHERE id BETWEEN 10 AND 12 AND email LIKE 'user%' -- trailing comment
ORDER BY 1;

-- T11 multi-line statement with a CTE
WITH recent AS (
  SELECT customer_id, SUM(total) AS spent, COUNT(*) AS n
  FROM orders
  WHERE status IN ('paid', 'shipped')
  GROUP BY customer_id
)
SELECT c.full_name, r.spent, r.n
FROM recent r JOIN customers c ON c.id = r.customer_id
ORDER BY r.spent DESC
LIMIT 5;

-- T12 two statements on one line
SELECT 1 AS first; SELECT 2 AS second;

-- T13 server warning: division by zero gives NULL plus a warning, not an error
SELECT 1 / 0 AS soft;
SHOW WARNINGS;

-- T14 client commands
SHOW TABLES;
DESCRIBE customers;
SELECT id, email, full_name FROM customers ORDER BY id LIMIT 2\G
status

-- T15 scratch writes, auto-commit
DROP TABLE IF EXISTS jnana_tt;
CREATE TABLE jnana_tt (id INT PRIMARY KEY, label VARCHAR(40) NOT NULL, amount DECIMAL(8,2));
INSERT INTO jnana_tt VALUES (1, 'one', 10.50), (2, 'two', NULL), (3, 'three', 0);
UPDATE jnana_tt SET amount = 20 WHERE id = 2;
DELETE FROM jnana_tt WHERE id = 3;
SELECT * FROM jnana_tt ORDER BY id;

-- T16 code block (anonymous compound statement): no row count shown
delimiter //
BEGIN NOT ATOMIC UPDATE jnana_tt SET label = UPPER(label); END //
delimiter ;

-- T17 errors
-- T17a syntax error
SELEC id FROM customers;
-- T17b missing table
SELECT * FROM no_such_table;
-- T17d constraint violation
INSERT INTO jnana_tt VALUES (1, 'duplicate', 0);

DROP TABLE IF EXISTS jnana_tt;
