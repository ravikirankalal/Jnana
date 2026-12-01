-- Pins every volatile value dev/seed_postgres.sql generates (now(), random(),
-- gen_random_uuid()) so the visual suite sees the same rows on every run.
-- Applied by script/regress.sh right after the seed, in database jnana_regress.
UPDATE customers
   SET created_at = timestamptz '2026-06-01 12:00:00+00' - (id || ' minutes')::interval;
UPDATE products
   SET price = round(((id * 7919) % 50000) / 100.0, 2),
       stock = (id * 104729) % 1000;
UPDATE orders
   SET total     = round(((id * 15485863) % 200000) / 100.0, 2),
       placed_at = timestamptz '2026-06-01 12:00:00+00' - (id || ' seconds')::interval,
       ref       = md5('order' || id)::uuid;
-- Stable sizes and row counts (the sidebar and inspector show both): no
-- autovacuum to change them mid-run; VACUUM FULL drops the dead tuples the
-- updates left; a plain VACUUM then creates the free-space and visibility
-- maps up front and stores exact row counts; ANALYZE (column statistics only:
-- inside VACUUM it leaves the counts alone).
ALTER TABLE customers   SET (autovacuum_enabled = false);
ALTER TABLE products    SET (autovacuum_enabled = false);
ALTER TABLE orders      SET (autovacuum_enabled = false);
ALTER TABLE order_items SET (autovacuum_enabled = false);
VACUUM FULL;
VACUUM ANALYZE;
