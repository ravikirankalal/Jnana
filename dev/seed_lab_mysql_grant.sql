-- Run once as root (the user runs this; agents never use the root password):
--   docker exec -i jnana-mariadb sh -c 'mariadb -uroot -p"$MARIADB_ROOT_PASSWORD"' < dev/seed_lab_mysql_grant.sql
-- Creates the `lab` database for dev/seed_lab_mysql.sql and lets jnana own it.
CREATE DATABASE IF NOT EXISTS lab CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
GRANT ALL PRIVILEGES ON lab.* TO 'jnana'@'%';
FLUSH PRIVILEGES;
