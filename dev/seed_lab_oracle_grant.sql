-- Run once as a DBA in FREEPDB1 (the user runs this; agents never use DBA
-- credentials). From the container's OS account:
--   docker exec -i oracle sqlplus -s / as sysdba < dev/seed_lab_oracle_grant.sql
-- Creates the LAB schema for dev/seed_lab_oracle.sql (test password: lab) and
-- lets jnana read and write its tables, so a jnana connection shows them.
WHENEVER SQLERROR EXIT FAILURE
ALTER SESSION SET CONTAINER = FREEPDB1;
CREATE USER IF NOT EXISTS lab IDENTIFIED BY lab DEFAULT TABLESPACE users QUOTA UNLIMITED ON users;
GRANT CREATE SESSION, CREATE TABLE, CREATE VIEW, CREATE SEQUENCE TO lab;
GRANT SELECT ANY TABLE ON SCHEMA lab TO jnana;
GRANT INSERT ANY TABLE ON SCHEMA lab TO jnana;
GRANT UPDATE ANY TABLE ON SCHEMA lab TO jnana;
GRANT DELETE ANY TABLE ON SCHEMA lab TO jnana;
EXIT;
