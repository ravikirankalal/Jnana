-- Sample dataset for local development (run as APP_USER jnana in FREEPDB1).
CREATE TABLE customers (
  id         NUMBER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  email      VARCHAR2(255) NOT NULL UNIQUE,
  full_name  VARCHAR2(255) NOT NULL,
  country    CHAR(2) NOT NULL,
  balance    NUMBER(12,2) DEFAULT 0 NOT NULL,
  created_at TIMESTAMP DEFAULT SYSTIMESTAMP NOT NULL
);
INSERT INTO customers (email, full_name, country, balance, created_at)
SELECT 'user' || LEVEL || '@example.com',
       DECODE(MOD(LEVEL, 4), 0, 'Ada Lovelace', 1, 'Grace Hopper', 2, 'Ken Thompson', 'Edsger Dijkstra'),
       DECODE(MOD(LEVEL, 4), 0, 'IN', 1, 'US', 2, 'DE', 'JP'),
       ROUND(DBMS_RANDOM.VALUE(0, 1000), 2),
       SYSTIMESTAMP - NUMTODSINTERVAL(LEVEL, 'MINUTE')
FROM dual CONNECT BY LEVEL <= 20000;
COMMIT;
CREATE VIEW customers_by_country AS SELECT country, COUNT(*) AS n, SUM(balance) AS balance FROM customers GROUP BY country;
-- Planner statistics, so row estimates (all_tables.num_rows) are not empty.
EXEC DBMS_STATS.GATHER_SCHEMA_STATS(USER);
EXIT;
