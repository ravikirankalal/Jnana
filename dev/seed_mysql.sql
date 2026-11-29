-- Sample dataset for local development: mysql -u root shop < dev/seed_mysql.sql
DROP TABLE IF EXISTS orders, customers;
CREATE TABLE customers (
  id         BIGINT AUTO_INCREMENT PRIMARY KEY,
  email      VARCHAR(255) NOT NULL UNIQUE,
  full_name  VARCHAR(255) NOT NULL,
  country    CHAR(2) NOT NULL,
  is_active  TINYINT(1) NOT NULL DEFAULT 1,
  balance    DECIMAL(12,2) NOT NULL DEFAULT 0,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE orders (
  id          BIGINT AUTO_INCREMENT PRIMARY KEY,
  customer_id BIGINT NOT NULL,
  status      ENUM('pending','paid','shipped','delivered','refunded') NOT NULL,
  total       DECIMAL(12,2) NOT NULL,
  placed_at   DATETIME NOT NULL,
  notes       TEXT NULL,
  INDEX (customer_id),
  FOREIGN KEY (customer_id) REFERENCES customers(id)
);
INSERT INTO customers (email, full_name, country, is_active, balance, created_at)
SELECT CONCAT('user', seq, '@example.com'),
       CONCAT(ELT(1 + seq % 4, 'Ada','Linus','Grace','Ken'), ' ', ELT(1 + seq % 3, 'Lovelace','Hopper','Ritchie')),
       ELT(1 + seq % 4, 'IN','US','DE','JP'), seq % 5 <> 0, ROUND(RAND() * 1000, 2),
       NOW() - INTERVAL seq MINUTE
FROM seq_1_to_20000;
INSERT INTO orders (customer_id, status, total, placed_at, notes)
SELECT 1 + (seq * 31) % 20000, ELT(1 + seq % 5, 'pending','paid','shipped','delivered','refunded'),
       ROUND(RAND() * 900, 2), NOW() - INTERVAL seq SECOND, IF(seq % 4 = 0, NULL, CONCAT('note ', seq))
FROM seq_1_to_100000;
