fn main() {
    jnana_db::runtime().block_on(async {
        let cfg = || oracle_rs::Config::new("localhost", 1521, "FREEPDB1", "jnana", "jnana");
        let a = oracle_rs::Connection::connect_with_config(cfg()).await.unwrap();
        let r = a.execute("SELECT * FROM customers", &[]).await.unwrap();
        println!("rows={} more={} cursor={}", r.rows.len(), r.has_more_rows, r.cursor_id);
        let n = a.fetch_more(r.cursor_id, &r.columns, 500).await.unwrap();
        println!("rows={} more={} cursor={}", n.rows.len(), n.has_more_rows, n.cursor_id);
        let r = a.execute("SELECT * FROM customers WHERE id < 50", &[]).await.unwrap();
        println!("rows={} more={} cursor={}", r.rows.len(), r.has_more_rows, r.cursor_id);
        let r = a.execute("SELECT 1 FROM dual", &[]).await.unwrap();
        println!("rows={} more={} cursor={}", r.rows.len(), r.has_more_rows, r.cursor_id);
        println!("{:?}", a.server_info().await);
    });
}
