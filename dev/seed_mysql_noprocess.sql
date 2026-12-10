-- A local MariaDB/MySQL user without the PROCESS privilege, for the live test
-- live_console_mysql_without_process (crates/db/tests/console_live.rs) when
-- `jnana` itself holds PROCESS. Local test databases only:
--   mysql -u root < dev/seed_mysql_noprocess.sql
CREATE USER IF NOT EXISTS 'jnana_noproc'@'%' IDENTIFIED BY 'jnana';
GRANT ALL PRIVILEGES ON shop.* TO 'jnana_noproc'@'%';
