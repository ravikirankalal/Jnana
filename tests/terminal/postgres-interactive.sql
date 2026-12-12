-- Jnana terminal standard set: PostgreSQL, interactive part.
-- Type or paste one case at a time: each needs a person to answer or press a key.
-- Database: shop. Writes only to the scratch table jnana_tt.

-- I01 setup for the cases below
DROP TABLE IF EXISTS jnana_tt;
CREATE TABLE jnana_tt (id int PRIMARY KEY, label text NOT NULL, amount numeric(8,2));
INSERT INTO jnana_tt SELECT g, 'row ' || g, g * 1.5 FROM generate_series(1, 20) g;

-- I02 cancel: press Esc while it runs. Block reads Cancelled, muted, prompt returns
SELECT pg_sleep(30);

-- I03 write without WHERE: warning "DELETE has no WHERE…" with Run anyway / Cancel.
-- Choose Cancel: "Not run", nothing deleted. Run it again and choose Run anyway: "Deleted 20 rows".
DELETE FROM jnana_tt;

-- I04 transaction: commit bar under the block (Commit / Roll back); prompt shows shop=*>
INSERT INTO jnana_tt SELECT g, 'row ' || g, g FROM generate_series(1, 5) g;
BEGIN;
UPDATE jnana_tt SET amount = amount * 2 WHERE id <= 3;
-- choose Roll back: amounts unchanged
SELECT id, amount FROM jnana_tt ORDER BY id;

-- I05 failed transaction: error inside a transaction, failed-transaction bar, prompt shop=!>
BEGIN;
UPDATE jnana_tt SET amount = 1 WHERE id = 1;
SELECT 1 / 0;
SELECT 'ignored until rollback' AS next;
ROLLBACK;

-- I06 closing the tab with an open transaction asks first
BEGIN;
UPDATE jnana_tt SET label = 'pending' WHERE id = 1;
-- now close the tab (⌘W): Jnana asks Commit / Roll back / Cancel

-- I07 input keys: Enter without a terminator adds a line; ↑ ↓ recall; ⌃R searches history
SELECT id
FROM jnana_tt
WHERE id = 2;

-- I08 narrow: resize the window to about 550 px wide, then run I03 and T08 again.
-- Bar text wraps, buttons fold under it, prompt placeholder reads "Type SQL", tabs keep their names.

-- I09 a new terminal starts at the top and follows new output (does not stick to the bottom
-- while you scroll up to read): run T07 from postgres.sql, scroll up, run T01.

-- cleanup
DROP TABLE IF EXISTS jnana_tt;
