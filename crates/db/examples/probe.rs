fn main() {
    jnana_db::runtime().block_on(async {
        let cfg = || oracle_rs::Config::new("localhost", 1521, "FREEPDB1", "jnana", "jnana");
        let a = oracle_rs::Connection::connect_with_config(cfg()).await.unwrap();
        let r = a.execute("SELECT * FROM customers", &[]).await.unwrap();
        println!("rows={} more={} cursor={}", r.rows.len(), r.has_more_rows, r.cursor_id);
        let mut total = r.rows.len();
        let mut more = r.has_more_rows;
        while more {
            let n = a.fetch_more(r.cursor_id, &r.columns, 500).await.unwrap();
            total += n.rows.len(); more = n.has_more_rows;
        }
        println!("total={total}");
        for sql in ["SELECT * FROM customers WHERE id < 50", "SELECT 1 FROM dual", "SELECT * FROM customers"] {
            let r = a.execute(sql, &[]).await.unwrap();
            println!("{sql}: rows={} more={} cursor={}", r.rows.len(), r.has_more_rows, r.cursor_id);
        }
        let r = a.execute("SELECT 1 FROM dual", &[]).await.unwrap();
        println!("after abandon: rows={}", r.rows.len());
    });
}
