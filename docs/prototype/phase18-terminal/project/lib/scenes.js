/* Phase 18: the sessions the boards draw. Each block is plain data; TERM.A (after) and TERM.B (before)
   draw the same data, so before and after always show the same session. */
(function () {
  /* A small seeded generator, so every board draws the same numbers. */
  function rng(seed) { var s = seed; return function () { s = (s * 16807) % 2147483647; return (s - 1) / 2147483646; }; }
  function money(x) { return x.toFixed(2); }

  var Q = {};
  Q.sizes = "-- Table sizes\nSELECT relname AS table_name,\n       n_live_tup AS rows,\n       pg_size_pretty(pg_total_relation_size(relid)) AS total_size,\n       pg_size_pretty(pg_indexes_size(relid)) AS index_size\nFROM pg_stat_user_tables\nORDER BY pg_total_relation_size(relid) DESC;";
  Q.byStatus = "SELECT status, count(*) AS orders, sum(total) AS revenue\nFROM orders\nGROUP BY status\nORDER BY orders DESC;";
  Q.revenue = [
    "-- Monthly revenue by country, last 12 months, with growth",
    "WITH paid AS (",
    "  SELECT o.id, o.customer_id, o.total, o.placed_at",
    "  FROM orders o",
    "  WHERE o.status IN ('paid', 'shipped')",
    "    AND o.placed_at >= date_trunc('month', now()) - INTERVAL '12 months'",
    "),",
    "by_country AS (",
    "  SELECT c.country,",
    "         date_trunc('month', p.placed_at) AS month,",
    "         count(*) AS orders,",
    "         count(DISTINCT p.customer_id) AS customers,",
    "         sum(p.total) AS revenue,",
    "         avg(p.total)::numeric(12,2) AS avg_order",
    "  FROM paid p",
    "  JOIN customers c ON c.id = p.customer_id",
    "  GROUP BY c.country, date_trunc('month', p.placed_at)",
    "),",
    "growth AS (",
    "  SELECT *, lag(revenue) OVER (PARTITION BY country ORDER BY month) AS prev",
    "  FROM by_country",
    ")",
    "SELECT country,",
    "       to_char(month, 'YYYY-MM') AS month,",
    "       orders, customers,",
    "       round(revenue, 2) AS revenue,",
    "       avg_order,",
    "       round(prev, 2) AS prev,",
    "       round(100.0 * (revenue - prev) / nullif(prev, 0), 1) AS growth_pct,",
    "       sum(revenue) OVER (PARTITION BY country ORDER BY month) AS running,",
    "       round(100.0 * revenue / sum(revenue) OVER (PARTITION BY month), 1) AS share_pct,",
    "       rank() OVER (PARTITION BY month ORDER BY revenue DESC) AS rank_in_month",
    "FROM growth",
    "WHERE revenue > 1000",
    "ORDER BY month DESC, revenue DESC;"
  ].join('\n');
  Q.cohort = [
    "-- Cohort retention",
    "WITH first_order AS (",
    "  SELECT customer_id, min(placed_at)::date AS first_day",
    "  FROM orders",
    "  GROUP BY customer_id",
    "),",
    "cohorts AS (",
    "  SELECT f.customer_id,",
    "         date_trunc('month', f.first_day)::date AS cohort,",
    "         date_trunc('month', o.placed_at)::date AS active_month",
    "  FROM first_order f",
    "  JOIN orders o USING (customer_id)",
    "  WHERE o.status <> 'cancelled'",
    "),",
    "sized AS (",
    "  SELECT cohort, count(DISTINCT customer_id) AS size",
    "  FROM cohorts",
    "  GROUP BY cohort",
    ")",
    "SELECT c.cohort,",
    "       s.size,",
    "       (extract(year FROM age(c.active_month, c.cohort)) * 12",
    "        + extract(month FROM age(c.active_month, c.cohort)))::int AS month_n,",
    "       count(DISTINCT c.customer_id) AS active,",
    "       round(100.0 * count(DISTINCT c.customer_id) / s.size, 1) AS pct",
    "FROM cohorts c",
    "JOIN sized s USING (cohort)",
    "WHERE c.cohort >= '2026-01-01'",
    "GROUP BY c.cohort, s.size, month_n",
    "ORDER BY c.cohort, month_n;"
  ].join('\n');

  var T = {};
  T.dt = { cols: ['Schema', 'Name', 'Type', 'Owner'], rows: [['public', 'customers', 'table', 'postgres'], ['public', 'order_items', 'table', 'postgres'], ['public', 'orders', 'table', 'postgres'], ['public', 'products', 'table', 'postgres'], ['public', 'refunds', 'table', 'postgres'], ['public', 'revenue_by_country', 'view', 'postgres'], ['audit', 'events', 'table', 'postgres'], ['audit', 'logins', 'table', 'postgres']] };
  T.sizes = { cols: ['table_name', 'rows', 'total_size', 'index_size'], rows: [['orders', '200412', '41 MB', '12 MB'], ['order_items', '611380', '38 MB', '14 MB'], ['customers', '50000', '9800 kB', '2264 kB'], ['events', '88214', '7448 kB', '1960 kB'], ['products', '2140', '416 kB', '96 kB'], ['refunds', '4120', '392 kB', '128 kB']] };
  T.byStatus = { cols: ['status', 'orders', 'revenue'], rows: [['shipped', '88140', '21480312.40'], ['paid', '61207', '14902210.05'], ['pending', '31055', '6214598.12'], ['cancelled', '12880', '2899031.77'], ['refunded', '7130', '1688402.90']] };
  (function () {
    var r = rng(7), countries = ['US', 'DE', 'GB', 'FR', 'NL', 'SE', 'CA', 'AU', 'ES', 'IT'], rows = [];
    countries.forEach(function (cn, i) {
      var orders = Math.round(3200 - i * 260 + r() * 120), cust = Math.round(orders * (0.62 + r() * 0.08));
      var avg = 232 + r() * 40, rev = orders * avg, prev = rev * (0.9 + r() * 0.16);
      rows.push([cn, '2026-11', String(orders), String(cust), money(rev), money(avg), money(prev), (100 * (rev - prev) / prev).toFixed(1), money(rev * (10.5 + r())), (100 * rev / 6.1e6).toFixed(1), String(Math.round(orders * 0.02 * r() + 3)), String(i + 1)]);
    });
    T.revenue = { cols: ['country', 'month', 'orders', 'customers', 'revenue', 'avg_order', 'prev', 'growth_pct', 'running', 'share_pct', 'refunds', 'rank_in_month'], rows: rows };
    var r2 = rng(11), crow = [], sizes = { '2026-01-01': 4120, '2026-02-01': 3870, '2026-03-01': 4410 };
    Object.keys(sizes).forEach(function (k) {
      for (var m = 0; m < 4; m++) { var act = Math.round(sizes[k] * (m === 0 ? 1 : 0.42 - m * 0.05 + r2() * 0.04)); crow.push([k, String(sizes[k]), String(m), String(act), (100 * act / sizes[k]).toFixed(1)]); }
    });
    T.cohort = { cols: ['cohort', 'size', 'month_n', 'active', 'pct'], rows: crow };
  })();

  /* The agent-heavy session: RaviBot's code run c14 on shop-dev, with a few of your own statements. */
  function agentSession() {
    var A = 'RaviBot';
    var small = function (n, step, what, sql, val, at) { return { by: 'agent', agent: A, run: 'c14', step: step, title: 'Check ' + n, reason: what, sql: sql, at: at, ms: (2 + n) + ' ms', status: 'ok', result: { table: { cols: ['count'], rows: [[val]] }, foot: '(1 row)' } }; };
    return [
      { by: 'you', sql: '\\dt', at: '14:01:58', ms: '6 ms', status: 'ok', result: { table: T.dt, foot: '(8 rows)', plain: true } },
      { by: 'agent', agent: A, run: 'c14', step: 1, title: 'Table sizes', reason: 'Size up the tables before the weekly report', sql: Q.sizes, at: '14:02:04', ms: '31 ms', status: 'ok', result: { table: T.sizes, foot: '(6 rows)' } },
      { by: 'agent', agent: A, run: 'c14', step: 2, title: 'Orders by status', reason: 'Check order volume on shop-dev', sql: Q.byStatus, at: '14:02:05', ms: '19 ms', status: 'ok', result: { table: T.byStatus, foot: '(5 rows)' } },
      { by: 'agent', agent: A, run: 'c14', step: 3, title: 'Monthly revenue by country', reason: 'Revenue trend for the weekly report', sql: Q.revenue, at: '14:02:07', ms: '412 ms', status: 'ok', result: { table: T.revenue, foot: '(196 rows)', more: 186, wide: true } },
      small(1, 4, 'no orders without a customer', 'SELECT count(*) FROM orders WHERE customer_id IS NULL;', '0', '14:02:08'),
      small(2, 5, 'no negative totals', 'SELECT count(*) FROM orders WHERE total < 0;', '0', '14:02:08'),
      small(3, 6, 'refunds match orders', 'SELECT count(*) FROM refunds r LEFT JOIN orders o ON o.id = r.order_id WHERE o.id IS NULL;', '0', '14:02:09'),
      { by: 'agent', agent: A, run: 'c14', step: 7, title: 'Items per order', reason: 'Average basket size', sql: 'SELECT round(avg(n), 2) AS avg_items FROM (SELECT count(*) AS n FROM order_item GROUP BY order_id) x;', at: '14:02:09', ms: '1 ms', status: 'err',
        result: { tone: 'danger', text: [[['ERROR:', 'r'], ['  relation "order_item" does not exist']], [['LINE 1: ', 'm'], ['...AS n FROM order_item GROUP BY order_id) x;']], [['                       ^', 'r']]] } },
      { by: 'agent', agent: A, run: 'c14', step: 8, title: 'Items per order', reason: 'Average basket size, table name fixed', sql: 'SELECT round(avg(n), 2) AS avg_items FROM (SELECT count(*) AS n FROM order_items GROUP BY order_id) x;', at: '14:02:10', ms: '88 ms', status: 'ok', result: { table: { cols: ['avg_items'], rows: [['3.05']] }, foot: '(1 row)' } },
      { saved: true, agent: A, run: 'c14', step: 9, text: "Saved code 'order_overview' for reuse", at: '14:02:11' },
      { by: 'you', sql: 'select now();', at: '14:02:30', ms: '1 ms', status: 'ok', result: { table: { cols: ['now'], rows: [['2026-12-12 14:02:30.118+00']] }, foot: '(1 row)' } },
      { by: 'agent', agent: A, run: 'c14', step: 10, title: 'Refund queue', reason: 'How many refunds wait, and for how long', sql: "SELECT count(*) AS waiting, max(now() - created_at) AS oldest\nFROM refunds\nWHERE state = 'queued';", at: '14:02:31', ms: '12.4 s', status: 'run', running: true }
    ];
  }

  /* The user-only session: one person at a plain console, no agent anywhere. */
  function soloSession() {
    return [
      { by: 'you', sql: '\\d orders', at: '09:14:02', ms: '9 ms', status: 'ok', result: { text: [
        [['                         Table "public.orders"', 'b']],
        [['   Column    │           Type           │ Nullable │ Default                  ', 'h']],
        ' id          │ bigint                   │ not null │ nextval(\'orders_id_seq\')',
        ' customer_id │ bigint                   │ not null │',
        ' status      │ text                     │ not null │ \'pending\'',
        ' total       │ numeric(12,2)            │ not null │',
        ' placed_at   │ timestamp with time zone │ not null │ now()',
        [['Indexes:', 'm']],
        '    "orders_pkey" PRIMARY KEY, btree (id)',
        '    "orders_customer_idx" btree (customer_id)'
      ] } },
      { by: 'you', title: 'Cohort retention', rename: true, sql: Q.cohort, at: '09:16:40', ms: '1.84 s', status: 'ok', result: { table: T.cohort, foot: '(2,400 rows)', more: 2388 } },
      { by: 'you', sql: 'select count(*) from orders;', at: '09:17:02', ms: '14 ms', status: 'ok', result: { table: { cols: ['count'], rows: [['200412']] }, foot: '(1 row)' } },
      { by: 'you', sql: "select status, count(*) from orders group by 1 order by 2 desc;", at: '09:17:20', ms: '41 ms', status: 'ok', result: { table: { cols: ['status', 'count'], rows: [['shipped', '88140'], ['paid', '61207'], ['pending', '31055'], ['cancelled', '12880'], ['refunded', '7130']] }, foot: '(5 rows)' } },
      { by: 'you', sql: '\\x', at: '09:17:31', ms: '', status: 'none', result: { text: [[['Expanded display is on.', 'm']]] } },
      { by: 'you', sql: 'select * from customers where id = 4410;', at: '09:17:40', ms: '2 ms', status: 'ok', result: { text: [
        [['-[ RECORD 1 ]─', 'm'], ['┬──────────────────────────', 'f']],
        [['id         ', 'm'], ['│ ', 'f'], ['4410', 'n']], [['name       ', 'm'], ['│ ', 'f'], ['Ada Okafor']], [['email      ', 'm'], ['│ ', 'f'], ['ada@example.com']], [['country    ', 'm'], ['│ ', 'f'], ['GB']], [['tier       ', 'm'], ['│ ', 'f'], ['gold']], [['created_at ', 'm'], ['│ ', 'f'], ['2024-03-18 10:22:04+00']]
      ] } },
      { by: 'you', sql: '\\x', at: '09:17:52', ms: '', status: 'none', result: { text: [[['Expanded display is off.', 'm']]] } },
      { by: 'you', sql: 'selec * from orders limit 5;', at: '09:18:03', ms: '1 ms', status: 'err', result: { tone: 'danger', text: [[['ERROR:', 'r'], ['  syntax error at or near "selec"']], [['LINE 1: ', 'm'], ['selec * from orders limit 5;']], [['        ^', 'r']]] } },
      { by: 'you', sql: 'select id, total from orders order by total desc limit 5;', at: '09:18:10', ms: '96 ms', status: 'ok', result: { table: { cols: ['id', 'total'], rows: [['77210', '9981.40'], ['120118', '9977.05'], ['30144', '9970.80'], ['188002', '9968.12'], ['54470', '9961.33']] }, foot: '(5 rows)' } },
      { by: 'you', sql: 'begin;', at: '09:19:00', ms: '0 ms', status: 'ok', result: { text: [[['BEGIN', 'm']]] } },
      { by: 'you', sql: "update orders set status = 'on_hold' where id = 77210;", at: '09:19:12', ms: '3 ms', status: 'ok', result: { text: [[['UPDATE 1', 'm']]] } }
    ];
  }

  /* Mixed: you and RaviBot taking turns. */
  function mixedSession() {
    var A = 'RaviBot';
    return [
      { by: 'you', sql: 'select count(*) from refunds where state = \'queued\';', at: '15:40:02', ms: '4 ms', status: 'ok', result: { table: { cols: ['count'], rows: [['41']] }, foot: '(1 row)' } },
      { by: 'agent', agent: A, title: 'Oldest queued refunds', reason: 'You asked which refunds wait longest', sql: "SELECT id, order_id, amount, now() - created_at AS waiting\nFROM refunds\nWHERE state = 'queued'\nORDER BY created_at\nLIMIT 5;", at: '15:40:20', ms: '6 ms', status: 'ok',
        result: { table: { cols: ['id', 'order_id', 'amount', 'waiting'], rows: [['3301', '88102', '129.00', '9 days 02:14:10'], ['3307', '88140', '64.50', '8 days 21:03:44'], ['3312', '88177', '412.00', '8 days 04:51:02'], ['3318', '90211', '18.99', '7 days 23:40:19'], ['3320', '90254', '77.10', '7 days 22:12:57']] }, foot: '(5 rows)', mark: [0, 1, 2] },
        after: [] },
      { by: 'you', sql: 'select id, status, total from orders where id in (88102, 88140, 88177);', at: '15:41:05', ms: '2 ms', status: 'ok', result: { table: { cols: ['id', 'status', 'total'], rows: [['88102', 'shipped', '129.00'], ['88140', 'shipped', '64.50'], ['88177', 'paid', '412.00']] }, foot: '(3 rows)' } },
      { by: 'assisted', agent: A, title: 'Refunds by reason', sql: 'SELECT reason, count(*) FROM refunds GROUP BY reason ORDER BY 2 DESC;', at: '15:41:40', ms: '5 ms', status: 'ok', result: { table: { cols: ['reason', 'count'], rows: [['damaged', '19'], ['late', '12'], ['wrong_item', '7'], ['other', '3']] }, foot: '(4 rows)' } },
      { by: 'agent', agent: A, title: 'Hold the three late orders', reason: 'Dry run before asking you', dry: true, status: 'dry', ms: '4 ms', at: '15:42:02',
        sql: "BEGIN;\nUPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);\nROLLBACK;", added: [0, 2],
        result: { text: [[['UPDATE 3', 'm']]], dashed: true }, prose: [['↺ Rolled back. Nothing changed in shop-dev.']] }
    ];
  }

  window.SCENES = { Q: Q, T: T, rng: rng, agentSession: agentSession, soloSession: soloSession, mixedSession: mixedSession };
})();
