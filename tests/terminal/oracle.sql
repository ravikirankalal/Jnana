-- Jnana terminal standard set: Oracle, batch part.
-- Runs end to end with no input: @tests/terminal/oracle.sql
-- Schema: jnana in FREEPDB1 (dev/seed_oracle.sql). Writes only to the scratch table jnana_tt.
-- Case numbers match postgres.sql where the case exists on both. See tests/terminal/README.md.

-- T01 small read
SELECT id, email, full_name, country FROM customers ORDER BY id FETCH FIRST 5 ROWS ONLY;

-- T02 empty result
SELECT id, email FROM customers WHERE id < 0;

-- T03 single value
SELECT COUNT(*) AS customers FROM customers;

-- T04 null and unicode ('' is NULL in Oracle: both columns show (null))
SELECT NULL AS nothing, '' AS empty, 'Ada Lovelace' AS ascii, 'Zoë Ñúñez' AS accents, '日本語のテキスト' AS cjk FROM dual;

-- T05 types: NUMBER, TIMESTAMP, CHAR, interval
SELECT id, balance, created_at, country, SYSTIMESTAMP - created_at AS age FROM customers ORDER BY id FETCH FIRST 3 ROWS ONLY;

-- T06 wide
SELECT c.*, c.balance * 1.18 AS balance_with_tax, UPPER(c.full_name) AS shout, LENGTH(c.email) AS email_len, c.id * 2 AS twice
FROM customers c ORDER BY c.id FETCH FIRST 3 ROWS ONLY;

-- T07 long: 500 rows
SELECT id, email, country, balance FROM customers ORDER BY id FETCH FIRST 500 ROWS ONLY;

-- T07b LIMIT is rewritten: block shows "Ran as" with FETCH FIRST / OFFSET
SELECT id, email FROM customers ORDER BY id LIMIT 5 OFFSET 2;

-- T08 long value
SELECT 1 AS id, RPAD('lorem ipsum ', 600, 'lorem ipsum ') AS long_text FROM dual;

-- T09 view
SELECT country, n, balance FROM customers_by_country ORDER BY balance DESC;

-- T10 syntax palette: "quoted identifiers" stay in ink
SELECT "ID" AS "Customer Id", LOWER(email) AS email, /* inline comment */ 'it''s a string' AS str,
       42 AS n, 3.14e2 AS f, country || '-' || id AS tag
FROM "CUSTOMERS" WHERE id BETWEEN 10 AND 12 AND email LIKE 'user%' -- trailing comment
ORDER BY 1;

-- T11 multi-line statement with a CTE
WITH recent AS (
  SELECT country, SUM(balance) AS spent, COUNT(*) AS n
  FROM customers
  WHERE balance > 500
  GROUP BY country
)
SELECT country, spent, n
FROM recent
ORDER BY spent DESC;

-- T12 two statements on one line
SELECT 1 AS first FROM dual; SELECT 2 AS second FROM dual;

-- T13 server output from a PL/SQL block (runs on /)
SET SERVEROUTPUT ON
BEGIN
  DBMS_OUTPUT.PUT_LINE('output from a PL/SQL block');
END;
/

-- T14 client commands
DESCRIBE customers
SHOW USER

-- T15 scratch writes (DDL commits; DML opens a transaction, committed at the end)
DROP TABLE IF EXISTS jnana_tt;
CREATE TABLE jnana_tt (id NUMBER PRIMARY KEY, label VARCHAR2(40) NOT NULL, amount NUMBER(8,2));
INSERT INTO jnana_tt VALUES (1, 'one', 10.50);
INSERT INTO jnana_tt VALUES (2, 'two', NULL);
INSERT INTO jnana_tt VALUES (3, 'three', 0);
UPDATE jnana_tt SET amount = 20 WHERE id = 2;
DELETE FROM jnana_tt WHERE id = 3;
COMMIT;
SELECT * FROM jnana_tt ORDER BY id;

-- T16 code block: no row count shown
BEGIN
  UPDATE jnana_tt SET label = UPPER(label);
  COMMIT;
END;
/

-- T17 errors
-- T17a syntax error
SELEC id FROM customers;
-- T17b missing table
SELECT * FROM no_such_table;
-- T17c runtime error (ORA-01476)
SELECT 1 / 0 AS boom FROM dual;
-- T17d constraint violation
INSERT INTO jnana_tt VALUES (1, 'duplicate', 0);
ROLLBACK;

DROP TABLE IF EXISTS jnana_tt;
