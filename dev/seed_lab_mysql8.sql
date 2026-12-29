-- dev/seed_lab_mysql.sql for Oracle's MySQL (8.0 and later): the same tables
-- and row counts, without what only MariaDB has (sequence tables, the UUID and
-- INET6 types). Sequence tables are temporary tables of the same names; UUIDs
-- are CHAR(36) and addresses VARCHAR(45). Made-up rows, the same on each run.
--
-- Once, as root: dev/seed_lab_mysql_grant.sql. Then, as jnana:
--   mysql -h127.0.0.1 -ujnana -pjnana lab < dev/seed_lab_mysql8.sql
-- With the binary log on (MySQL's default), a user without SUPER can create
-- functions and triggers only with log_bin_trust_function_creators = 1 (as
-- root: SET PERSIST log_bin_trust_function_creators = 1).
SET SESSION cte_max_recursion_depth = 100000;
DROP TEMPORARY TABLE IF EXISTS seq_1_to_200, seq_1_to_1000, seq_1_to_1500, seq_1_to_2000, seq_1_to_3000, seq_1_to_10000;
CREATE TEMPORARY TABLE seq_1_to_200 (seq BIGINT PRIMARY KEY);
CREATE TEMPORARY TABLE seq_1_to_1000 (seq BIGINT PRIMARY KEY);
CREATE TEMPORARY TABLE seq_1_to_1500 (seq BIGINT PRIMARY KEY);
CREATE TEMPORARY TABLE seq_1_to_2000 (seq BIGINT PRIMARY KEY);
CREATE TEMPORARY TABLE seq_1_to_3000 (seq BIGINT PRIMARY KEY);
CREATE TEMPORARY TABLE seq_1_to_10000 (seq BIGINT PRIMARY KEY);
INSERT INTO seq_1_to_10000 WITH RECURSIVE s (seq) AS (SELECT 1 UNION ALL SELECT seq + 1 FROM s WHERE seq < 10000) SELECT seq FROM s;
INSERT INTO seq_1_to_200 SELECT seq FROM seq_1_to_10000 WHERE seq <= 200;
INSERT INTO seq_1_to_1000 SELECT seq FROM seq_1_to_10000 WHERE seq <= 1000;
INSERT INTO seq_1_to_1500 SELECT seq FROM seq_1_to_10000 WHERE seq <= 1500;
INSERT INTO seq_1_to_2000 SELECT seq FROM seq_1_to_10000 WHERE seq <= 2000;
INSERT INTO seq_1_to_3000 SELECT seq FROM seq_1_to_10000 WHERE seq <= 3000;
SET time_zone = '+00:00';
SET FOREIGN_KEY_CHECKS = 0;
DROP VIEW IF EXISTS item_overview;
DROP TABLE IF EXISTS reviews, payments, shipments, cart_lines, carts, shoppers, stock_levels, catalog_items, warehouses, suppliers;
SET FOREIGN_KEY_CHECKS = 1;

CREATE TABLE suppliers (
  id            INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  code          CHAR(6)       NOT NULL UNIQUE,
  name          VARCHAR(80)   NOT NULL,
  country       CHAR(2)       NOT NULL,
  rating        DECIMAL(3,2)  NULL CHECK (rating BETWEEN 0 AND 5),
  is_active     BOOLEAN       NOT NULL DEFAULT TRUE,
  founded       YEAR          NULL,
  founded_on    DATE          NULL,
  contact_email VARCHAR(120)  NOT NULL,
  phone         VARCHAR(20)   NULL,
  credit_limit  DECIMAL(12,2) NOT NULL,
  lead_time     TIME          NULL,
  notes         TEXT          NULL,
  created_at    TIMESTAMP     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at    DATETIME      NULL
);

CREATE TABLE warehouses (
  id              INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  code            CHAR(5)           NOT NULL UNIQUE,
  city            VARCHAR(40)       NOT NULL,
  country         CHAR(2)           NOT NULL,
  latitude        DOUBLE            NOT NULL,
  longitude       DOUBLE            NOT NULL,
  capacity_m3     MEDIUMINT UNSIGNED NOT NULL,
  dock_doors      TINYINT UNSIGNED  NOT NULL,
  opened_on       DATE              NOT NULL,
  opens_at        TIME              NOT NULL,
  closes_at       TIME              NOT NULL,
  temp_controlled BOOLEAN           NOT NULL,
  address         JSON              NOT NULL,
  created_at      TIMESTAMP         NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE catalog_items (
  id              BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  sku             VARCHAR(16)   NOT NULL UNIQUE,
  supplier_id     INT UNSIGNED  NOT NULL,
  name            VARCHAR(120)  NOT NULL,
  category        ENUM('kitchen','garden','office','toys','outdoor','lighting','bath','pets') NOT NULL,
  price           DECIMAL(10,2) NOT NULL CHECK (price > 0),
  weight_kg       FLOAT         NOT NULL,
  dims            JSON          NULL,
  tags            SET('bestseller','gift','eco','new','handmade','sale') NOT NULL DEFAULT '',
  barcode         CHAR(13)      NOT NULL,
  is_fragile      BOOLEAN       NOT NULL,
  launched_on     DATE          NOT NULL,
  discontinued_at DATETIME      NULL,
  description     TEXT          NULL,
  INDEX catalog_items_category_idx (category, price),
  CONSTRAINT catalog_items_supplier_fk FOREIGN KEY (supplier_id) REFERENCES suppliers (id)
);

-- Composite key: one row per (warehouse, item).
CREATE TABLE stock_levels (
  warehouse_id     INT UNSIGNED     NOT NULL,
  item_id          BIGINT UNSIGNED  NOT NULL,
  on_hand          INT              NOT NULL,
  reserved         SMALLINT         NOT NULL DEFAULT 0,
  reorder_point    INT              NOT NULL,
  bin_code         CHAR(6)          NOT NULL,
  status           ENUM('in_stock','low','out','discontinued') NOT NULL,
  valuation        DECIMAL(14,2)    NOT NULL,
  shelf_life_days  SMALLINT UNSIGNED NULL,
  last_counted     DATETIME         NOT NULL,
  last_counted_utc TIMESTAMP        NOT NULL DEFAULT CURRENT_TIMESTAMP,
  note             VARCHAR(200)     NULL,
  PRIMARY KEY (warehouse_id, item_id),
  INDEX stock_levels_item_idx (item_id),
  CONSTRAINT stock_levels_warehouse_fk FOREIGN KEY (warehouse_id) REFERENCES warehouses (id),
  CONSTRAINT stock_levels_item_fk FOREIGN KEY (item_id) REFERENCES catalog_items (id)
);

CREATE TABLE shoppers (
  id               BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  public_id        CHAR(36)      NOT NULL UNIQUE,
  email            VARCHAR(120)  NOT NULL UNIQUE,
  display_name     VARCHAR(60)   NOT NULL,
  birth_date       DATE          NULL,
  loyalty          ENUM('none','bronze','silver','gold','platinum') NOT NULL DEFAULT 'none',
  points           BIGINT        NOT NULL DEFAULT 0,
  marketing_opt_in BOOLEAN       NOT NULL,
  prefs            JSON          NULL,
  avatar           BLOB          NULL,
  last_ip          VARCHAR(45)   NULL,
  timezone         VARCHAR(40)   NOT NULL,
  signup_at        TIMESTAMP     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  last_seen        DATETIME      NULL
);

CREATE TABLE carts (
  id             BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  shopper_id     BIGINT UNSIGNED NOT NULL,
  token          CHAR(36)      NOT NULL UNIQUE,
  channel        ENUM('web','ios','android','store','phone') NOT NULL,
  currency       CHAR(3)       NOT NULL,
  subtotal       DECIMAL(12,2) NOT NULL DEFAULT 0,
  discount       DECIMAL(10,2) NOT NULL DEFAULT 0,
  coupon         VARCHAR(16)   NULL,
  is_abandoned   BOOLEAN       NOT NULL,
  session_length TIME          NOT NULL,
  meta           JSON          NULL,
  created_at     DATETIME(3)   NOT NULL,
  updated_at     TIMESTAMP(3)  NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  INDEX carts_shopper_idx (shopper_id),
  CONSTRAINT carts_shopper_fk FOREIGN KEY (shopper_id) REFERENCES shoppers (id)
);

CREATE TABLE cart_lines (
  id         BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  cart_id    BIGINT UNSIGNED  NOT NULL,
  item_id    BIGINT UNSIGNED  NOT NULL,
  sort_order TINYINT UNSIGNED NOT NULL,
  qty        SMALLINT         NOT NULL CHECK (qty > 0),
  unit_price DECIMAL(10,2)    NOT NULL,
  line_total DECIMAL(12,2)    AS (qty * unit_price) STORED,
  gift_wrap  BOOLEAN          NOT NULL DEFAULT FALSE,
  options    JSON             NULL,
  note       TEXT             NULL,
  added_at   DATETIME         NOT NULL,
  updated_at TIMESTAMP        NULL,
  INDEX cart_lines_cart_idx (cart_id),
  INDEX cart_lines_item_idx (item_id),
  CONSTRAINT cart_lines_cart_fk FOREIGN KEY (cart_id) REFERENCES carts (id) ON DELETE CASCADE,
  CONSTRAINT cart_lines_item_fk FOREIGN KEY (item_id) REFERENCES catalog_items (id)
);

CREATE TABLE shipments (
  id            BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  cart_id       BIGINT UNSIGNED NOT NULL,
  warehouse_id  INT UNSIGNED  NOT NULL,
  carrier       ENUM('DHL','FedEx','UPS','BlueDart','Royal Mail','PostNL') NOT NULL,
  tracking_no   VARCHAR(24)   NOT NULL UNIQUE,
  shipped_on    DATE          NOT NULL,
  ship_time     TIME          NOT NULL,
  delivered_at  TIMESTAMP     NULL,
  transit_hours SMALLINT      NULL,
  weight_kg     DOUBLE        NOT NULL,
  cost          DECIMAL(8,2)  NOT NULL,
  label_printed BOOLEAN       NOT NULL,
  flags         BIT(4)        NOT NULL DEFAULT b'0000',
  signature     VARBINARY(32) NULL,
  INDEX shipments_cart_idx (cart_id),
  INDEX shipments_warehouse_idx (warehouse_id, shipped_on),
  CONSTRAINT shipments_cart_fk FOREIGN KEY (cart_id) REFERENCES carts (id),
  CONSTRAINT shipments_warehouse_fk FOREIGN KEY (warehouse_id) REFERENCES warehouses (id)
);

CREATE TABLE payments (
  id            BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  cart_id       BIGINT UNSIGNED NOT NULL,
  ref           CHAR(36)      NOT NULL UNIQUE,
  method        ENUM('card','upi','paypal','bank_transfer','gift_card','cod') NOT NULL,
  amount        DECIMAL(12,2) NOT NULL,
  fee           FLOAT         NOT NULL,
  currency      CHAR(3)       NOT NULL,
  attempts      TINYINT       NOT NULL DEFAULT 1,
  succeeded     BOOLEAN       NOT NULL,
  card_last4    CHAR(4)       NULL,
  gateway_raw   JSON          NULL,
  authorized_at TIMESTAMP(6)  NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
  settled_on    DATE          NULL,
  INDEX payments_cart_idx (cart_id),
  CONSTRAINT payments_cart_fk FOREIGN KEY (cart_id) REFERENCES carts (id)
);

CREATE TABLE reviews (
  id                BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  item_id           BIGINT UNSIGNED NOT NULL,
  shopper_id        BIGINT UNSIGNED NOT NULL,
  stars             TINYINT       NOT NULL CHECK (stars BETWEEN 1 AND 5),
  title             VARCHAR(120)  NOT NULL,
  body              MEDIUMTEXT    NULL,
  helpful_votes     INT           NOT NULL DEFAULT 0,
  verified_purchase BOOLEAN       NOT NULL,
  lang              CHAR(2)       NOT NULL,
  photo_urls        JSON          NULL,
  sentiment         DOUBLE        NULL,
  posted_at         DATETIME      NOT NULL,
  posted_at_utc     TIMESTAMP     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  INDEX reviews_item_idx (item_id, stars),
  INDEX reviews_shopper_idx (shopper_id),
  CONSTRAINT reviews_item_fk FOREIGN KEY (item_id) REFERENCES catalog_items (id),
  CONSTRAINT reviews_shopper_fk FOREIGN KEY (shopper_id) REFERENCES shoppers (id)
);

-- Data. Every value comes from the row number seq, so each run is the same.
-- UUIDs are hashes shaped as version 4: 32 hex digits of SHA-256, MySQL
-- 26.10 having no MD5().
INSERT INTO suppliers (id, code, name, country, rating, is_active, founded, founded_on, contact_email, phone, credit_limit, lead_time, notes, created_at, updated_at)
SELECT seq,
       CONCAT('SUP', LPAD(seq, 3, '0')),
       CONCAT(ELT(1 + seq % 10, 'Northwind', 'Bluefield', 'Copper', 'Evergreen', 'Harbor', 'Summit', 'Lantern', 'Riverbend', 'Granite', 'Saffron'), ' ',
              ELT(1 + (seq DIV 10) % 7, 'Trading', 'Supply', 'Goods', 'Works', 'Imports', 'Crafts', 'Wholesale'), ' ',
              ELT(1 + seq % 6, 'Ltd', 'GmbH', 'Pvt Ltd', 'Inc', 'BV', 'KK')),
       ELT(1 + (seq * 7) % 10, 'IN', 'DE', 'US', 'JP', 'NL', 'GB', 'BR', 'SE', 'FR', 'VN'),
       IF(seq % 13 = 0, NULL, ROUND(2.5 + (seq * 37 % 250) / 100, 2)),
       seq % 9 <> 0,
       IF(seq % 17 = 0, NULL, YEAR(DATE '1975-01-01' + INTERVAL (seq * 173 % 17000) DAY)),
       IF(seq % 17 = 0, NULL, DATE '1975-01-01' + INTERVAL (seq * 173 % 17000) DAY),
       CONCAT('orders@sup', seq, '.example.com'),
       IF(seq % 11 = 0, NULL, CONCAT('+', 10 + seq % 80, ' ', LPAD(seq * 7919 % 100000000, 8, '0'))),
       5000 + (seq * 1337) % 95000,
       SEC_TO_TIME((2 + seq % 30) * 3600 * 8),
       IF(seq % 4 = 0, CONCAT('Ships ', ELT(1 + seq % 4, 'weekly', 'on Mondays', 'twice a month', 'on request')), NULL),
       TIMESTAMP '2026-06-01 12:00:00' - INTERVAL (30 + (seq * 7) % 900) DAY - INTERVAL seq MINUTE,
       IF(seq % 5 = 0, NULL, TIMESTAMP '2026-06-01 12:00:00' - INTERVAL seq % 30 DAY - INTERVAL seq % 24 HOUR)
FROM seq_1_to_200;

INSERT INTO warehouses (id, code, city, country, latitude, longitude, capacity_m3, dock_doors, opened_on, opens_at, closes_at, temp_controlled, address, created_at)
SELECT seq,
       CONCAT('WH', LPAD(seq, 3, '0')),
       ELT(1 + seq % 10, 'Pune', 'Rotterdam', 'Leipzig', 'Memphis', 'Osaka', 'Sao Paulo', 'Birmingham', 'Gothenburg', 'Lyon', 'Chennai'),
       ELT(1 + seq % 10, 'IN', 'NL', 'DE', 'US', 'JP', 'BR', 'GB', 'SE', 'FR', 'IN'),
       ROUND(ELT(1 + seq % 10, 18.52, 51.92, 51.34, 35.15, 34.69, -23.55, 52.49, 57.71, 45.76, 13.08) + (seq % 7) * 0.013, 5),
       ROUND(ELT(1 + seq % 10, 73.85, 4.48, 12.37, -90.05, 135.50, -46.63, -1.89, 11.97, 4.84, 80.27) - (seq % 5) * 0.017, 5),
       2000 + (seq * 4513) % 48000,
       2 + seq % 18,
       DATE '2005-03-01' + INTERVAL (seq * 97 % 7000) DAY,
       TIME '05:00' + INTERVAL 30 * (seq % 6) MINUTE,
       TIME '18:00' + INTERVAL 30 * (seq % 9) MINUTE,
       seq % 4 = 0,
       JSON_OBJECT('street', CONCAT(10 + seq % 190, ' ', ELT(1 + seq % 5, 'Dock Road', 'Mill Lane', 'Harbour St', 'Ring Road', 'Station Ave')),
                   'postcode', LPAD(seq * 389 % 99999, 5, '0'), 'unit', IF(seq % 3 = 0, CONCAT('B', seq % 9), NULL)),
       TIMESTAMP '2026-06-01 12:00:00' - INTERVAL (400 + seq * 3) DAY
FROM seq_1_to_200;

INSERT INTO catalog_items (id, sku, supplier_id, name, category, price, weight_kg, dims, tags, barcode, is_fragile, launched_on, discontinued_at, description)
SELECT seq,
       CONCAT('LAB-', LPAD(seq, 5, '0')),
       1 + (seq * 31) % 200,
       CONCAT(ELT(1 + seq % 10, 'Bamboo', 'Steel', 'Ceramic', 'Linen', 'Oak', 'Copper', 'Glass', 'Recycled', 'Cork', 'Walnut'), ' ',
              ELT(1 + (seq DIV 10) % 12, 'Bowl', 'Lamp', 'Planter', 'Notebook', 'Kettle', 'Rack', 'Tray', 'Mug', 'Basket', 'Clock', 'Stool', 'Brush'),
              ELT(1 + seq % 3, ' Mini', '', ' XL')),
       1 + seq % 8,
       ROUND(2.99 + (seq * 7919 % 49900) / 100, 2),
       0.05 + (seq * 13 % 2500) / 100,
       IF(seq % 10 = 0, NULL, JSON_OBJECT('w', 5 + seq % 60, 'h', 3 + seq % 45, 'd', 2 + seq % 30, 'unit', 'cm')),
       ELT(1 + seq % 5, 'bestseller,gift', 'eco', 'new,eco,handmade', '', 'sale'),
       CONCAT(LPAD((890000000000 + seq * 104729) % 1000000000000, 12, '0'), seq % 10),
       seq % 3 = 2,
       DATE '2019-01-01' + INTERVAL (seq * 11 % 2700) DAY,
       IF(seq % 23 = 0, TIMESTAMP '2026-03-01 00:00:00' + INTERVAL seq % 60 DAY + INTERVAL seq % 24 HOUR, NULL),
       IF(seq % 6 = 0, NULL, CONCAT('A ', ELT(1 + seq % 5, 'sturdy', 'light', 'handmade', 'compact', 'classic'), ' piece for everyday use.'))
FROM seq_1_to_1000;

-- 10 items per warehouse: (k * 97 + w * 13) mod 1000 is distinct for k = 0..9.
INSERT INTO stock_levels (warehouse_id, item_id, on_hand, reserved, reorder_point, bin_code, status, valuation, shelf_life_days, last_counted, last_counted_utc, note)
SELECT w, i, on_hand, on_hand * (g % 4) DIV 10, 20 + g % 80,
       CONCAT(CHAR(65 + g % 26), LPAD(g % 99, 2, '0'), '-', g % 9, CHAR(65 + g % 5)),
       CASE WHEN g % 47 = 0 THEN 'discontinued' WHEN on_hand = 0 THEN 'out' WHEN on_hand < 40 THEN 'low' ELSE 'in_stock' END,
       ROUND(on_hand * (2.99 + (i * 7919 % 49900) / 100), 2),
       IF(g % 3 = 0, 90 + g % 600, NULL),
       TIMESTAMP '2026-05-01 06:00:00' + INTERVAL g % 30 DAY + INTERVAL (g * 7) % 600 MINUTE,
       TIMESTAMP '2026-05-01 06:00:00' + INTERVAL g % 30 DAY + INTERVAL (g * 7) % 600 MINUTE,
       IF(g % 19 = 0, CONCAT('Recount: ', g % 7, ' damaged'), NULL)
FROM (SELECT seq AS g, 1 + (seq - 1) DIV 10 AS w,
             1 + (((seq - 1) % 10) * 97 + ((seq - 1) DIV 10) * 13) % 1000 AS i,
             IF(seq % 29 = 0, 0, (seq * 61) % 900) AS on_hand
      FROM seq_1_to_2000) s;

INSERT INTO shoppers (id, public_id, email, display_name, birth_date, loyalty, points, marketing_opt_in, prefs, avatar, last_ip, timezone, signup_at, last_seen)
SELECT g,
       CONCAT_WS('-', SUBSTR(h, 1, 8), SUBSTR(h, 9, 4), CONCAT('4', SUBSTR(h, 14, 3)), CONCAT('8', SUBSTR(h, 18, 3)), SUBSTR(h, 21)),
       CONCAT(LOWER(f), '.', LOWER(l), g, '@example.net'),
       CONCAT(f, ' ', LEFT(l, 1), '.'),
       IF(g % 8 = 0, NULL, DATE '1960-01-01' + INTERVAL (g * 211 % 16000) DAY),
       1 + (g * 3) % 5,
       (g * 389) % 25000,
       g % 3 <> 0,
       IF(g % 4 = 0, NULL, JSON_OBJECT('theme', ELT(1 + g % 2, 'light', 'dark'), 'newsletter', g % 2 = 0, 'sizes', JSON_ARRAY('M', 'L'))),
       IF(g % 5 = 0, UNHEX(LEFT(SHA2(CONCAT('avatar-', g), 256), 32)), NULL),
       IF(g % 6 = 0, NULL, CONCAT('10.', g % 250, '.', (g DIV 250) % 250, '.', 1 + g % 200)),
       ELT(1 + g % 6, 'Asia/Kolkata', 'Europe/Berlin', 'America/New_York', 'Asia/Tokyo', 'Europe/London', 'America/Sao_Paulo'),
       TIMESTAMP '2026-06-01 12:00:00' - INTERVAL (g * 13) % 1500 DAY - INTERVAL g * 37 SECOND,
       IF(g % 7 = 0, NULL, TIMESTAMP '2026-06-01 12:00:00' - INTERVAL (g * 5) % 2000 HOUR)
FROM (SELECT seq AS g, LEFT(SHA2(CONCAT('shopper-', seq), 256), 32) AS h,
             ELT(1 + seq % 12, 'Asha', 'Bruno', 'Chen', 'Divya', 'Elif', 'Farah', 'Gustav', 'Hana', 'Ivan', 'Jaya', 'Kofi', 'Lena') AS f,
             ELT(1 + (seq DIV 12) % 12, 'Rao', 'Silva', 'Wang', 'Iyer', 'Kaya', 'Haddad', 'Berg', 'Sato', 'Petrov', 'Menon', 'Mensah', 'Vogel') AS l
      FROM seq_1_to_1000) s;

INSERT INTO carts (id, shopper_id, token, channel, currency, coupon, is_abandoned, session_length, meta, created_at, updated_at)
SELECT g,
       1 + (g * 7) % 1000,
       CONCAT_WS('-', SUBSTR(h, 1, 8), SUBSTR(h, 9, 4), CONCAT('4', SUBSTR(h, 14, 3)), CONCAT('8', SUBSTR(h, 18, 3)), SUBSTR(h, 21)),
       1 + g % 5,
       ELT(1 + g % 5, 'INR', 'EUR', 'USD', 'JPY', 'GBP'),
       IF(g % 6 = 0, CONCAT('SAVE', 5 * (1 + g % 4)), NULL),
       g % 5 = 0,
       SEC_TO_TIME((1 + g % 55) * 60 + g % 60),
       IF(g % 3 = 0, NULL, JSON_OBJECT('utm', ELT(1 + g % 4, 'newsletter', 'search', 'social', 'direct'), 'ab', g % 2)),
       c,
       c + INTERVAL (1 + g % 55) MINUTE
FROM (SELECT seq AS g, LEFT(SHA2(CONCAT('cart-', seq), 256), 32) AS h,
             TIMESTAMP '2026-06-01 12:00:00' - INTERVAL seq % 180 DAY - INTERVAL (seq * 11) % 1440 MINUTE AS c
      FROM seq_1_to_2000) s;

INSERT INTO cart_lines (id, cart_id, item_id, sort_order, qty, unit_price, gift_wrap, options, note, added_at, updated_at)
SELECT s.g, s.c, s.i, 1 + (s.g - 1) % 5, 1 + s.g % 4, ci.price,
       s.g % 11 = 0,
       IF(s.g % 4 = 0, JSON_OBJECT('colour', ELT(1 + s.g % 4, 'natural', 'black', 'white', 'sage')), NULL),
       IF(s.g % 17 = 0, 'Please gift wrap separately', NULL),
       ca.created_at + INTERVAL 20 * ((s.g - 1) % 5 + 1) SECOND,
       IF(s.g % 3 = 0, ca.created_at + INTERVAL 2 MINUTE, NULL)
FROM (SELECT seq AS g, 1 + (seq - 1) DIV 5 AS c, 1 + ((seq - 1) % 5 * 211 + (seq - 1) DIV 5 * 7) % 1000 AS i FROM seq_1_to_10000) s
JOIN catalog_items ci ON ci.id = s.i
JOIN carts ca ON ca.id = s.c
WHERE (s.c % 4) + 2 > (s.g - 1) % 5;   -- 2 to 5 lines per cart

UPDATE carts c
JOIN (SELECT cart_id, SUM(line_total) AS total FROM cart_lines GROUP BY cart_id) l ON l.cart_id = c.id
SET c.subtotal = l.total, c.discount = IF(c.coupon IS NULL, 0, ROUND(l.total * 0.05, 2));

INSERT INTO shipments (id, cart_id, warehouse_id, carrier, tracking_no, shipped_on, ship_time, delivered_at, transit_hours, weight_kg, cost, label_printed, flags, signature)
SELECT s.g, c.id, 1 + (c.id * 13) % 200,
       1 + s.g % 6,
       CONCAT(UPPER(LEFT(SHA2(CONCAT('track-', s.g), 256), 4)), LPAD(s.g * 7919 % 100000000, 10, '0')),
       DATE(c.created_at) + INTERVAL 1 DAY,
       TIME '07:00' + INTERVAL (s.g * 17) % 660 MINUTE,
       IF(s.g % 9 = 0, NULL, c.created_at + INTERVAL 2 + s.g % 6 DAY + INTERVAL s.g % 10 HOUR),
       IF(s.g % 9 = 0, NULL, (1 + s.g % 6) * 24 + s.g % 10),
       ROUND(0.3 + (s.g * 29 % 3000) / 100, 3),
       ROUND(4.5 + (s.g * 7 % 2000) / 100, 2),
       s.g % 10 <> 0,
       s.g % 16,
       IF(s.g % 9 <> 0 AND s.g % 2 = 0, UNHEX(SHA2(CONCAT('sig-', s.g), 256)), NULL)
FROM (SELECT seq AS g FROM seq_1_to_1500) s
JOIN carts c ON c.id = (s.g * 4) DIV 3;   -- 3 of every 4 carts ship

INSERT INTO payments (id, cart_id, ref, method, amount, fee, currency, attempts, succeeded, card_last4, gateway_raw, authorized_at, settled_on)
SELECT s.g, c.id,
       CONCAT_WS('-', SUBSTR(s.h, 1, 8), SUBSTR(s.h, 9, 4), CONCAT('4', SUBSTR(s.h, 14, 3)), CONCAT('8', SUBSTR(s.h, 18, 3)), SUBSTR(s.h, 21)),
       1 + s.g % 6,
       c.subtotal - c.discount,
       ROUND((c.subtotal - c.discount) * 0.018 + 0.30, 2),
       c.currency,
       1 + (s.g % 7 = 0) + (s.g % 21 = 0),
       s.g % 12 <> 0,
       IF(s.g % 6 = 0, LPAD(s.g * 37 % 10000, 4, '0'), NULL),
       JSON_OBJECT('gateway', ELT(1 + s.g % 3, 'razorpay', 'adyen', 'stripe'), 'code', IF(s.g % 12 = 0, 'declined', 'ok'), 'risk', s.g % 100),
       c.updated_at + INTERVAL 5 + s.g % 50 SECOND,
       IF(s.g % 12 = 0 OR s.g % 10 = 0, NULL, DATE(c.updated_at) + INTERVAL 2 DAY)
FROM (SELECT seq AS g, LEFT(SHA2(CONCAT('pay-', seq), 256), 32) AS h FROM seq_1_to_2000) s
JOIN carts c ON c.id = s.g;

INSERT INTO reviews (id, item_id, shopper_id, stars, title, body, helpful_votes, verified_purchase, lang, photo_urls, sentiment, posted_at, posted_at_utc)
SELECT g, 1 + (g * 7) % 1000, 1 + (g * 11) % 1000, s,
       ELT(s, 'Not for me', 'Could be better', 'Does the job', 'Really nice', 'Love it'),
       IF(g % 5 = 0, NULL, ELT(s, 'Broke within a week.', 'Smaller than expected.', 'Fine for the price.', 'Good finish, quick delivery.', 'Exactly as pictured, would buy again.')),
       (g * 13) % 140,
       g % 4 <> 0,
       ELT(1 + g % 6, 'en', 'de', 'hi', 'ja', 'pt', 'sv'),
       IF(g % 7 = 0, JSON_ARRAY(CONCAT('https://img.example.com/r/', g, '-1.jpg'), CONCAT('https://img.example.com/r/', g, '-2.jpg')), NULL),
       IF(g % 10 = 0, NULL, ROUND((s - 3) / 2 + ((g % 21) - 10) / 100, 3)),
       TIMESTAMP '2026-06-01 12:00:00' - INTERVAL g % 400 DAY - INTERVAL (g * 7) % 1440 MINUTE,
       TIMESTAMP '2026-06-01 12:00:00' - INTERVAL g % 400 DAY - INTERVAL (g * 7) % 1440 MINUTE
FROM (SELECT CAST(seq AS SIGNED) AS g, CAST(1 + CASE WHEN seq % 10 < 5 THEN 4 WHEN seq % 10 < 8 THEN 3 ELSE (seq DIV 10) % 5 END AS SIGNED) AS s
      FROM seq_1_to_3000) r;

CREATE VIEW item_overview AS
SELECT ci.id, ci.sku, ci.name, ci.category, ci.price, s.name AS supplier,
       COALESCE(st.on_hand, 0) AS on_hand, COALESCE(st.warehouses, 0) AS warehouses,
       r.reviews, r.avg_stars
FROM catalog_items ci
JOIN suppliers s ON s.id = ci.supplier_id
LEFT JOIN (SELECT item_id, SUM(on_hand) AS on_hand, COUNT(*) AS warehouses FROM stock_levels GROUP BY item_id) st ON st.item_id = ci.id
LEFT JOIN (SELECT item_id, COUNT(*) AS reviews, ROUND(AVG(stars), 2) AS avg_stars FROM reviews GROUP BY item_id) r ON r.item_id = ci.id;

ANALYZE TABLE suppliers, warehouses, catalog_items, stock_levels, shoppers, carts, cart_lines, shipments, payments, reviews;

SELECT 'suppliers' AS `table`, COUNT(*) AS `rows` FROM suppliers UNION ALL
SELECT 'warehouses', COUNT(*) FROM warehouses UNION ALL
SELECT 'catalog_items', COUNT(*) FROM catalog_items UNION ALL
SELECT 'stock_levels', COUNT(*) FROM stock_levels UNION ALL
SELECT 'shoppers', COUNT(*) FROM shoppers UNION ALL
SELECT 'carts', COUNT(*) FROM carts UNION ALL
SELECT 'cart_lines', COUNT(*) FROM cart_lines UNION ALL
SELECT 'shipments', COUNT(*) FROM shipments UNION ALL
SELECT 'payments', COUNT(*) FROM payments UNION ALL
SELECT 'reviews', COUNT(*) FROM reviews;
