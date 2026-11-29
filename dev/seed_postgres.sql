-- Sample dataset for local development: psql -h localhost -U postgres -d shop -f dev/seed_postgres.sql
DROP TABLE IF EXISTS order_items, orders, products, customers CASCADE;
CREATE TABLE customers (
  id          bigserial PRIMARY KEY,
  email       text NOT NULL UNIQUE,
  full_name   text NOT NULL,
  country     char(2) NOT NULL,
  is_active   boolean NOT NULL DEFAULT true,
  metadata    jsonb,
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE products (
  id        serial PRIMARY KEY,
  sku       text NOT NULL UNIQUE,
  name      text NOT NULL,
  price     numeric(10,2) NOT NULL,
  stock     integer NOT NULL DEFAULT 0
);
CREATE TABLE orders (
  id           bigserial PRIMARY KEY,
  customer_id  bigint NOT NULL REFERENCES customers(id),
  status       text NOT NULL,
  total        numeric(12,2) NOT NULL,
  placed_at    timestamptz NOT NULL,
  ref          uuid NOT NULL DEFAULT gen_random_uuid()
);
CREATE INDEX orders_customer_idx ON orders(customer_id);
CREATE TABLE order_items (
  order_id   bigint REFERENCES orders(id),
  product_id int REFERENCES products(id),
  qty        int NOT NULL,
  PRIMARY KEY (order_id, product_id)
);
INSERT INTO customers (email, full_name, country, is_active, metadata, created_at)
SELECT 'user' || g || '@example.com',
       (ARRAY['Ada','Linus','Grace','Ken','Barbara','Edsger','Margaret','Dennis'])[1 + g % 8] || ' ' ||
       (ARRAY['Lovelace','Torvalds','Hopper','Thompson','Liskov','Dijkstra','Hamilton','Ritchie'])[1 + (g / 8) % 8],
       (ARRAY['IN','US','DE','JP','BR','GB','FR','SE'])[1 + g % 8],
       g % 7 <> 0,
       CASE WHEN g % 3 = 0 THEN jsonb_build_object('tier', 'gold', 'score', g % 100) END,
       now() - (g || ' minutes')::interval
FROM generate_series(1, 50000) g;
INSERT INTO products (sku, name, price, stock)
SELECT 'SKU-' || lpad(g::text, 5, '0'), 'Product ' || g, round((random() * 500)::numeric, 2), (random() * 1000)::int
FROM generate_series(1, 2000) g;
INSERT INTO orders (customer_id, status, total, placed_at)
SELECT 1 + (g * 7919) % 50000,
       (ARRAY['pending','paid','shipped','delivered','refunded'])[1 + g % 5],
       round((random() * 2000)::numeric, 2),
       now() - (g || ' seconds')::interval
FROM generate_series(1, 200000) g;
CREATE VIEW revenue_by_country AS
  SELECT c.country, count(*) AS orders, sum(o.total) AS revenue
  FROM orders o JOIN customers c ON c.id = o.customer_id GROUP BY c.country;
ANALYZE;
