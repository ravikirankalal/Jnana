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
-- Column statistics first, then a rewrite: VACUUM FULL drops the dead tuples
-- the updates left (stable relation sizes) and stores exact row counts.
ANALYZE;
VACUUM FULL;
