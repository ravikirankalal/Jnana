-- Jnana terminal standard set: MariaDB, interactive part. One case at a time.

-- I01 setup
DROP TABLE IF EXISTS jnana_tt;
CREATE TABLE jnana_tt (id INT PRIMARY KEY, label VARCHAR(40) NOT NULL, amount DECIMAL(8,2));
INSERT INTO jnana_tt SELECT seq, CONCAT('row ', seq), seq * 1.5 FROM seq_1_to_20;

-- I02 cancel: press Esc while it runs
SELECT SLEEP(30);

-- I03 write without WHERE: Cancel first ("Not run"), then Run anyway ("Deleted 20 rows")
DELETE FROM jnana_tt;

-- I04 transaction: commit bar; choose Roll back
INSERT INTO jnana_tt SELECT seq, CONCAT('row ', seq), seq FROM seq_1_to_5;
START TRANSACTION;
UPDATE jnana_tt SET amount = amount * 2 WHERE id <= 3;
SELECT id, amount FROM jnana_tt ORDER BY id;

-- I06 close the tab with an open transaction: Jnana asks first
START TRANSACTION;
UPDATE jnana_tt SET label = 'pending' WHERE id = 1;

-- I07 input keys: Enter without terminator, ↑ ↓, ⌃R
SELECT id
FROM jnana_tt
WHERE id = 2;

-- I08 narrow (about 550 px): run I03 and T08 again

DROP TABLE IF EXISTS jnana_tt;
