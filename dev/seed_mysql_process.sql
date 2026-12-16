-- Gives the local `jnana` user MariaDB's/MySQL's PROCESS privilege, so Jnana
-- can name the session that blocks a waiting statement (InnoDB's lock
-- tables need it; the live test live_lock_waits_name_the_blocker). With it,
-- live_console_mysql_without_process uses `jnana_noproc` instead
-- (dev/seed_mysql_noprocess.sql). Local test databases only:
--   docker exec -i jnana-mariadb mariadb -u root < dev/seed_mysql_process.sql
GRANT PROCESS ON *.* TO 'jnana'@'%';
FLUSH PRIVILEGES;
