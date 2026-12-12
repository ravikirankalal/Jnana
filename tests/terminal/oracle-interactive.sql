-- Jnana terminal standard set: Oracle, interactive part. One case at a time.

-- I01 setup
DROP TABLE IF EXISTS jnana_tt;
CREATE TABLE jnana_tt (id NUMBER PRIMARY KEY, label VARCHAR2(40) NOT NULL, amount NUMBER(8,2));
INSERT INTO jnana_tt SELECT LEVEL, 'row ' || LEVEL, LEVEL * 1.5 FROM dual CONNECT BY LEVEL <= 20;
COMMIT;

-- I02 cancel: press Esc while it runs
BEGIN
  DBMS_SESSION.SLEEP(30);
END;
/

-- I03 write without WHERE: Cancel first ("Not run"), then Run anyway ("Deleted 20 rows")
DELETE FROM jnana_tt;

-- I04 transaction: Oracle opens one on the first DML; commit bar, choose Roll back
INSERT INTO jnana_tt SELECT LEVEL, 'row ' || LEVEL, LEVEL FROM dual CONNECT BY LEVEL <= 5;
UPDATE jnana_tt SET amount = amount * 2 WHERE id <= 3;
SELECT id, amount FROM jnana_tt ORDER BY id;

-- I06 close the tab with an open transaction: Jnana asks first
UPDATE jnana_tt SET label = 'pending' WHERE id = 1;

-- I07 input keys: Enter without terminator, ↑ ↓, ⌃R
SELECT id
FROM jnana_tt
WHERE id = 2;

-- I08 narrow (about 550 px): run I03 and T08 again

DROP TABLE IF EXISTS jnana_tt;
